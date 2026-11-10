//! Pane process creation: builds the child command, starts its output reader and registers the pane.

use crate::server::*;

/// Environment variables that identify the agent session which happened to start the server,
/// never meant for the independent programs in its panes. Explicit `--env` values still win.
pub(super) fn is_agent_session_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "CLAUDECODE"
        || upper.starts_with("CLAUDE_CODE_")
        || matches!(upper.as_str(), "CLAUDE_PID" | "CLAUDE_EFFORT")
}

/// The user-supplied pane variables, minus the retired `TMUXLIKE*` names. Restored sessions and
/// old state can carry such names, and a pane must never receive them.
pub(super) fn pane_user_env(
    env: &BTreeMap<String, String>,
) -> impl Iterator<Item = (&String, &String)> {
    env.iter()
        .filter(|(key, _)| !crate::brand::is_legacy_env_name(key))
}

impl State {
    pub(crate) fn spawn_pane(
        &mut self,
        shared: &Shared,
        rows: u16,
        cols: u16,
        cwd: Option<&str>,
    ) -> Result<usize> {
        self.spawn_pane_with_env(shared, rows, cols, cwd, &BTreeMap::new())
    }

    pub(crate) fn spawn_pane_with_env(
        &mut self,
        shared: &Shared,
        rows: u16,
        cols: u16,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
    ) -> Result<usize> {
        self.spawn_pane_with_shell(shared, rows, cols, cwd, env, None)
    }

    pub(super) fn spawn_pane_with_shell(
        &mut self,
        shared: &Shared,
        rows: u16,
        cols: u16,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
        startup_shell: Option<&[String]>,
    ) -> Result<usize> {
        let id = self.id();
        let pty = native_pty_system();
        let size = PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty.openpty(size).map_err(|e| anyhow!("{e}"))?;
        let shell = self.cfg.default_shell();
        let words = commands::tokenize(&shell);
        let words = startup_shell.unwrap_or(&words);
        let program = words.first().map(|s| s.as_str()).unwrap_or("sh");
        let mut cmd = if cfg!(windows) && self.cfg.pane_utf8 {
            let mut bootstrap = CommandBuilder::new(crate::brand::cli_executable()?);
            bootstrap.arg("__pane_utf8");
            bootstrap.arg(program);
            bootstrap
        } else {
            CommandBuilder::new(program)
        };
        for a in words.iter().skip(1) {
            cmd.arg(a);
        }
        apply_pane_env(&mut cmd, env);
        let mut plugin_paths = plugin_paths::current();
        plugin_paths::apply(&mut cmd, &mut plugin_paths);
        for diagnostic in &plugin_paths.diagnostics {
            crate::log!("pane {id}: {diagnostic}");
        }
        let child_path = crate::brand::child_path(cmd.get_env("PATH"))?;
        cmd.env("PATH", child_path);
        cmd.env("CREW_SOCKET", ipc::guard_base_name());
        cmd.env("CREWDESK", format!("{id}"));
        cmd.env("CREWDESK_PANE_ID", crate::api::pane_id_str(id));
        cmd.env("CREWDESK_SOCKET", ipc::base_name());
        cmd.env("CREWDESK_HOME", &crate::brand::paths()?.home);
        #[cfg(windows)]
        cmd.env(
            "USERPROFILE",
            crate::process_path::for_child(
                crate::brand::windows_profile().map_err(anyhow::Error::msg)?,
            )?,
        );
        cmd.env("CREWDESK_SERVER_PID", std::process::id().to_string());
        let start_dir = match cwd {
            Some(d) if std::path::Path::new(d).is_dir() => Some(d.to_string()),
            Some(d) => return Err(anyhow!("cwd is not a directory: {d}")),
            None => dirs::home_dir().map(|h| h.to_string_lossy().into_owned()),
        };
        if let Some(d) = &start_dir {
            let canonical = std::path::Path::new(d).canonicalize()?;
            if self
                .removing_worktrees
                .iter()
                .any(|path| canonical.starts_with(path))
            {
                return Err(anyhow!(
                    "worktree removal is in progress: {}",
                    canonical.display()
                ));
            }
            let process_cwd = crate::process_path::for_child(std::path::Path::new(d))
                .map_err(|error| anyhow!(error.message))?;
            cmd.cwd(process_cwd);
        }
        #[cfg(windows)]
        if self.cfg.pane_utf8 {
            // The bootstrap itself can start even when its shell cannot. Resolve the
            // shell first so API callers receive a synchronous missing-shell error.
            let resolved = crate::pane_utf8::resolve_shell(program, &cmd)?;
            cmd.get_argv_mut()[2] = resolved.into_os_string();
        }
        crate::log!("pane {id}: spawning {shell:?} {}x{}", size.cols, size.rows);
        let child = pair.slave.spawn_command(cmd).map_err(|e| {
            crate::log!("pane {id}: spawn failed: {e}");
            anyhow!("{e}")
        })?;
        let root_identity = child.process_id().and_then(crate::process_tree::capture);
        crate::log!("pane {id}: spawned pid {:?}", child.process_id());
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|e| anyhow!("{e}"))?;
        let writer = input_writer::QueuedWriter::new(
            pair.master.take_writer().map_err(|e| anyhow!("{e}"))?,
        )?;
        let pane = Pane {
            parser: PaneParser::new_with_callbacks(
                size.rows,
                size.cols,
                self.cfg.scrollback,
                PaneCallbacks::default(),
            ),
            master: pair.master,
            writer,
            child,
            root_identity,
            rect: Rect {
                x: 0,
                y: 0,
                w: size.cols,
                h: size.rows,
            },
            last_output: Instant::now(),
            done_since: None,
            attention: false,
            auto_focus_disabled: false,
            started: Instant::now(),
            copy: None,
            agent: None,
            resume_requested: false,
            restored_shell: false,
            profile: None,
            detected_agent: None,
            label: None,
            cwd: start_dir,
            env: env.clone(),
            plugin_path_dirs: plugin_paths
                .dirs
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            plugin_path_diagnostics: plugin_paths.diagnostics,
            host_lost: None,
            root_exited: None,
        };
        self.panes.insert(id, pane);
        self.desktop
            .pane_changed(id, (size.rows, size.cols), false, false);
        self.events
            .record("pane.created", Some(id), serde_json::json!({}));
        spawn_pane_reader(shared.clone(), id, reader);
        Ok(id)
    }

    pub(crate) fn shell_name(&self) -> String {
        let s = self.cfg.default_shell();
        let first = commands::tokenize(&s)
            .into_iter()
            .next()
            .unwrap_or_else(|| "sh".into());
        std::path::Path::new(&first)
            .file_stem()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or(first)
    }
}

fn apply_pane_env(cmd: &mut CommandBuilder, env: &BTreeMap<String, String>) {
    cmd.env("TERM", "xterm-256color");
    // Crew re-renders pane cells with 24-bit SGR, so advertise truecolor to children.
    cmd.env("COLORTERM", "truecolor");
    // NO_COLOR inherited by the long-lived server (from whichever shell first started it)
    // would silently strip color from every program in every pane. Crew's own chrome
    // still honours each client's NO_COLOR; a pane that wants it sets it via --env.
    cmd.env_remove("NO_COLOR");
    // A server started from inside an agent's tool shell inherits that agent's session
    // identity (Claude Code's session id, child-session flag and messaging token). Every
    // pane would then look like a child of that one session and could reach its socket.
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(is_agent_session_var) {
            cmd.env_remove(&key);
        }
    }
    // A stale TMUXLIKE* value from an old parent shell must not reach the pane.
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(crate::brand::is_legacy_env_name) {
            cmd.env_remove(&key);
        }
    }
    for (key, value) in pane_user_env(env) {
        cmd.env(key, value);
    }
}

fn spawn_pane_reader(shared: Shared, id: usize, mut reader: Box<dyn Read + Send>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 16384];
        let mut logged = 0usize;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => {
                    crate::log!("pane {id}: EOF");
                    break;
                }
                Err(e) => {
                    crate::log!("pane {id}: read error {e}");
                    break;
                }
                Ok(n) => {
                    if logged < 8 {
                        logged += 1;
                        crate::log!(
                            "pane {id}: read {n} bytes: {:?}",
                            String::from_utf8_lossy(&buf[..n.min(300)])
                        );
                    }
                    let mut st = crate::api::lock(&shared);
                    let scrollback = st.cfg.scrollback;
                    let Some(p) = st.panes.get_mut(&id) else {
                        return;
                    };
                    let reset = p.vt(scrollback, |vt| vt.process(&buf[..n])).is_none();
                    let app_clipboard = p.parser.callbacks_mut().clipboard.take();
                    // Answer terminal queries (ConPTY and many apps block waiting for these).
                    let replies =
                        crate::keys::query_replies(&buf[..n], p.parser.screen().cursor_position());
                    if !replies.is_empty() {
                        crate::log!(
                            "pane {id}: answering queries {:?}",
                            String::from_utf8_lossy(&replies)
                        );
                        let _ = p.writer.write_all(&replies);
                        let _ = p.writer.flush();
                    }
                    p.last_output = Instant::now();
                    if p.started.elapsed() >= ATTENTION_GRACE {
                        p.attention = true;
                    }
                    let size = p.parser.screen().size();
                    let alternate = p.parser.screen().alternate_screen();
                    st.desktop.pane_changed(id, size, alternate, reset);
                    if let Some(text) = app_clipboard {
                        st.app_clipboard(id, text);
                    }
                    st.events
                        .record("pane.output", Some(id), serde_json::json!({"bytes": n}));
                    st.autofocus_update(Instant::now());
                    st.dirty = true;
                    let _ = st.notify.send(());
                }
            }
        }
        // A normal exit can deliver EOF a moment before the shell is gone; let it finish
        // (without holding the lock) so only a real host loss keeps the pane.
        std::thread::sleep(HOST_EXIT_GRACE);
        let mut st = crate::api::lock(&shared);
        st.pane_host_ended(id);
    });
}
