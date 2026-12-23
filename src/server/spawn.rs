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
        self.spawn_pane_with_env(shared, rows, cols, cwd, &BTreeMap::new(), None)
    }

    pub(crate) fn spawn_pane_with_env(
        &mut self,
        shared: &Shared,
        rows: u16,
        cols: u16,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
        account: Option<&str>,
    ) -> Result<usize> {
        self.spawn_pane_with_shell(shared, rows, cols, cwd, env, None, account)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_pane_with_shell(
        &mut self,
        shared: &Shared,
        rows: u16,
        cols: u16,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
        startup_shell: Option<&[String]>,
        account: Option<&str>,
    ) -> Result<usize> {
        // Resolved before anything is allocated: an unregistered account never falls back to
        // the default login.
        let account_env = account.map(crate::account::resolve).transpose()?;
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
        let mut child_path = crate::brand::child_path(cmd.get_env("PATH"))?;
        // CrewDesk's agent shims go in front of every inherited directory. A parent agent
        // session's markers never leak into a new pane.
        cmd.env_remove(crate::shim_core::INJECTED_ENV);
        cmd.env_remove(crate::shim_core::MANIFEST_ENV);
        cmd.env_remove(crate::agent_inject::CODEX_HOOKS_ACTIVE_ENV);
        if let Some(injection) = crate::agent_inject::current() {
            match crate::process_path::for_child(&injection.shim_dir).map(|dir| {
                std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&child_path)))
            }) {
                Ok(Ok(path)) => {
                    child_path = path;
                    cmd.env(crate::shim_core::MANIFEST_ENV, &injection.manifest);
                }
                Ok(Err(error)) => crate::log!("pane {id}: agent shims not on PATH: {error}"),
                Err(error) => crate::log!("pane {id}: agent shims not on PATH: {}", error.message),
            }
        }
        cmd.env("PATH", child_path);
        apply_account_env(&mut cmd, account_env.as_ref());
        cmd.env("CREW_SOCKET", ipc::guard_base_name());
        cmd.env("CREWDESK", format!("{id}"));
        cmd.env("CREWDESK_PANE_ID", crate::api::pane_id_str(id));
        cmd.env("CREWDESK_SOCKET", ipc::base_name());
        bind_image_preview_cli(&mut cmd, crate::brand::cli_executable());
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
            turns: Default::default(),
            subagent_hold: None,
            claude_hooks: Default::default(),
            resume_requested: false,
            restored_shell: false,
            profile: None,
            account: account.map(str::to_owned),
            detected_agent: None,
            prompt_hint: None,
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
    strip_inherited_account_env(cmd, std::env::var_os(crate::account::MARKER_ENV).is_some());
    for (key, value) in pane_user_env(env) {
        cmd.env(key, value);
    }
}

/// A hub started from inside an account pane inherits that account's tool homes. Without this,
/// every plain pane would silently use that login while claiming none. Only the inherited
/// layer is cleared, and only then: user layers applied afterwards still win, and a hub whose
/// own environment carries no marker keeps passing globally set tool homes through as before.
fn strip_inherited_account_env(cmd: &mut CommandBuilder, hub_has_account: bool) {
    if hub_has_account {
        for key in crate::account::ENV_KEYS {
            cmd.env_remove(key);
        }
    }
}

/// The account's tool homes win over every user layer (hub, profile, workspace and explicit
/// `--env`), so the account a pane shows is the account in effect. A pane without an account
/// never inherits the marker from the hub's own environment.
fn apply_account_env(cmd: &mut CommandBuilder, account_env: Option<&BTreeMap<String, String>>) {
    cmd.env_remove(crate::account::MARKER_ENV);
    for (key, value) in account_env.into_iter().flatten() {
        cmd.env(key, value);
    }
}

fn bind_image_preview_cli(cmd: &mut CommandBuilder, resolved: anyhow::Result<std::path::PathBuf>) {
    let normalized = resolved
        .and_then(|path| crate::process_path::for_child(&path).map_err(|error| anyhow!("{error}")));
    match normalized {
        Ok(path) => {
            cmd.env("CREWDESK_IMAGE_PREVIEW_CLI", path);
        }
        Err(err) => {
            cmd.env_remove("CREWDESK_IMAGE_PREVIEW_CLI");
            let id = cmd
                .get_env("CREWDESK")
                .map(|v| v.to_string_lossy())
                .unwrap_or_else(|| "?".into());
            crate::log!("pane {id}: image preview CLI unavailable: {err}");
        }
    }
}

pub(super) fn record_command_finished(st: &mut State, id: usize, finished: Vec<Option<i32>>) {
    for exit_code in finished {
        st.events.record(
            "pane.command_finished",
            Some(id),
            serde_json::json!({
                "pane": crate::api::pane_id_str(id),
                "exit_code": exit_code,
            }),
        );
    }
}

const PROGRAM_REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";

fn apply_program_report(
    p: &mut Pane,
    cfg: &Config,
    events: &mut crate::events::Journal,
    id: usize,
    report: Option<ProgramStatus>,
) {
    if p.parser.callbacks().program_status == report {
        return;
    }
    let before = crate::api::agent::status(p, cfg);
    p.parser.callbacks_mut().program_status = report;
    crate::api::agent::record_program_change(p, cfg, events, id, before);
}

impl State {
    pub(crate) fn clear_program_status(&mut self, id: usize) {
        if let Some(p) = self.panes.get_mut(&id) {
            apply_program_report(p, &self.cfg, &mut self.events, id, None);
        }
    }
}

/// Process one PTY read under the state lock. The writer receives one FIFO job with
/// all replies, after the corresponding terminal bytes have been processed.
fn process_pane_output(st: &mut State, id: usize, stream: &mut ProgramOsc, bytes: &[u8]) {
    let Some(p) = st.panes.get_mut(&id) else {
        return;
    };
    let mut reset = false;
    let mut replies = Vec::new();
    let mut query_tail = std::mem::take(&mut stream.query_tail);
    stream.process(bytes, |part| match part {
        PaneOutput::Terminal(data) => {
            reset |= p.vt(st.cfg.scrollback, |vt| vt.process(data)).is_none();
            replies.extend(crate::keys::query_replies(
                data,
                p.parser.screen().cursor_position(),
                &mut query_tail,
            ));
            p.last_output = Instant::now();
            if p.started.elapsed() >= ATTENTION_GRACE {
                p.attention = true;
            }
        }
        PaneOutput::ProgramStart => {
            // The report also interrupts a query that was cut off before it.
            query_tail = Default::default();
            // Cancel an incomplete preceding VT sequence without feeding the unbounded
            // payload to vt100. Protocol traffic alone is not visible pane activity.
            reset |= p
                .vt(st.cfg.scrollback, |vt| vt.process(b"\x1b]7501;\x07"))
                .is_none();
        }
        PaneOutput::Report(report) => {
            if p.root_exited.is_none() && p.host_lost.is_none() {
                apply_program_report(p, &st.cfg, &mut st.events, id, report);
            }
        }
        PaneOutput::Query(end) => {
            replies.extend_from_slice(PROGRAM_REPLY);
            replies.extend_from_slice(end);
        }
    });
    stream.query_tail = query_tail;
    if !replies.is_empty()
        && let Err(err) = p.writer.submit(replies)
    {
        crate::log!("pane {id}: terminal query reply failed: {err}");
    }
    let size = p.parser.screen().size();
    let alternate = p.parser.screen().alternate_screen();
    let callbacks = p.parser.callbacks_mut();
    let clipboard = callbacks.clipboard.take();
    let finished = std::mem::take(&mut callbacks.command_finished);
    st.desktop.pane_changed(id, size, alternate, reset);
    if let Some(text) = clipboard {
        st.app_clipboard(id, text);
    }
    record_command_finished(st, id, finished);
    st.events.record(
        "pane.output",
        Some(id),
        serde_json::json!({"bytes": bytes.len()}),
    );
    st.autofocus_update(Instant::now());
    st.mark_dirty();
}

fn spawn_pane_reader(shared: Shared, id: usize, mut reader: Box<dyn Read + Send>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 16384];
        let mut stream = ProgramOsc::default();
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
                    if !st.panes.contains_key(&id) {
                        return;
                    }
                    process_pane_output(&mut st, id, &mut stream, &buf[..n]);
                }
            }
        }
        // A normal exit can deliver EOF a moment before the shell is gone; let it finish
        // (without holding the lock) so only a real host loss keeps the pane.
        std::thread::sleep(HOST_EXIT_GRACE);
        let mut st = crate::api::lock(&shared);
        st.clear_program_status(id);
        st.pane_host_ended(id);
    });
}

#[cfg(test)]
#[path = "osc7501_tests.rs"]
mod osc7501_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Only the parent agent's session variables are stripped, using
        /// case-insensitive matching. Explicit overrides still apply
        /// (80e1075, 437c66d).
        #[test]
        fn prop_pane_environment_separates_session_markers_and_explicit_color(
            suffix in "[A-Za-z_]{1,22}",
            color in prop::option::of("[a-z0-9]{1,12}"),
            lower in any::<bool>(),
        ) {
            let mark = format!("claude_code_{suffix}");
            let key = if lower { mark.to_ascii_lowercase() } else { mark.to_ascii_uppercase() };
            prop_assert!(is_agent_session_var(&key));
            let user_key = format!("claude_config_{suffix}");
            prop_assert!(!is_agent_session_var(&user_key));
            let mut command = CommandBuilder::new("fixture");
            command.env("NO_COLOR", "inherited");
            let mut env = BTreeMap::from([(key.clone(), "explicit".into())]);
            if let Some(value) = &color {
                env.insert("NO_COLOR".into(), value.clone());
            }
            apply_pane_env(&mut command, &env);
            prop_assert_eq!(command.get_env("COLORTERM"), Some(std::ffi::OsStr::new("truecolor")));
            prop_assert_eq!(command.get_env("NO_COLOR"), color.as_deref().map(std::ffi::OsStr::new));
            prop_assert_eq!(command.get_env(&key), Some(std::ffi::OsStr::new("explicit")));
        }
    }

    #[test]
    fn account_env_beats_explicit_and_profile_values_and_marker_never_leaks() {
        let home = Path::new(if cfg!(windows) {
            r"C:\crew-home"
        } else {
            "/crew-home"
        });
        let account = crate::account::env_for_in(home, "work");
        // The user layers as the create paths merge them: profile env, then explicit --env.
        let profile_env = BTreeMap::from([
            ("CODEX_HOME".to_string(), "PROFILE_CODEX".to_string()),
            ("PROFILE_ONLY".to_string(), "kept".to_string()),
        ]);
        let explicit = BTreeMap::from([
            ("CODEX_HOME".to_string(), "EXPLICIT_CODEX".to_string()),
            (
                "CLAUDE_CONFIG_DIR".to_string(),
                "EXPLICIT_CLAUDE".to_string(),
            ),
        ]);
        let env = crate::workspace::merged_env(&profile_env, explicit);
        assert_eq!(env["CODEX_HOME"], "EXPLICIT_CODEX");
        let mut cmd = CommandBuilder::new("sh");
        apply_pane_env(&mut cmd, &env);
        apply_account_env(&mut cmd, Some(&account));
        for (key, value) in &account {
            assert_eq!(cmd.get_env(key), Some(std::ffi::OsStr::new(value)), "{key}");
        }
        assert_eq!(
            cmd.get_env("PROFILE_ONLY"),
            Some(std::ffi::OsStr::new("kept"))
        );
        // A differently cased user key cannot shadow the account on Windows either.
        if cfg!(windows) {
            let mut cmd = CommandBuilder::new("sh");
            let lower = BTreeMap::from([("codex_home".to_string(), "LOWER".to_string())]);
            apply_pane_env(&mut cmd, &lower);
            apply_account_env(&mut cmd, Some(&account));
            assert_eq!(
                cmd.get_env("CODEX_HOME"),
                Some(std::ffi::OsStr::new(&account["CODEX_HOME"]))
            );
        }
        // Without an account the user's values stay as they were, and an inherited marker
        // is removed so a plain pane never claims an account.
        let mut cmd = CommandBuilder::new("sh");
        cmd.env(crate::account::MARKER_ENV, "inherited");
        apply_pane_env(&mut cmd, &env);
        apply_account_env(&mut cmd, None);
        assert_eq!(cmd.get_env(crate::account::MARKER_ENV), None);
        assert_eq!(
            cmd.get_env("CODEX_HOME"),
            Some(std::ffi::OsStr::new("EXPLICIT_CODEX"))
        );
    }

    #[test]
    fn plain_panes_of_a_hub_started_in_an_account_pane_drop_its_tool_homes() {
        let inherit = |cmd: &mut CommandBuilder| {
            for key in crate::account::ENV_KEYS {
                cmd.env(key, format!("HUB_{key}"));
            }
        };
        // The hub carries an account: the inherited homes go, user layers still apply.
        let mut cmd = CommandBuilder::new("sh");
        inherit(&mut cmd);
        strip_inherited_account_env(&mut cmd, true);
        for (key, value) in pane_user_env(&BTreeMap::from([(
            "CODEX_HOME".to_string(),
            "USER_CODEX".to_string(),
        )])) {
            cmd.env(key, value);
        }
        apply_account_env(&mut cmd, None);
        for key in crate::account::ENV_KEYS {
            let expected = (key == "CODEX_HOME").then(|| std::ffi::OsStr::new("USER_CODEX"));
            assert_eq!(cmd.get_env(key), expected, "{key}");
        }
        // A hub without an account keeps globally set tool homes exactly as before.
        let mut cmd = CommandBuilder::new("sh");
        inherit(&mut cmd);
        strip_inherited_account_env(&mut cmd, false);
        apply_account_env(&mut cmd, None);
        for key in crate::account::ENV_KEYS {
            let expected = format!("HUB_{key}");
            assert_eq!(cmd.get_env(key), Some(std::ffi::OsStr::new(&expected)));
        }
        // An account pane of such a hub gets its own homes regardless.
        let account = crate::account::env_for_in(Path::new("/h"), "work");
        let mut cmd = CommandBuilder::new("sh");
        inherit(&mut cmd);
        strip_inherited_account_env(&mut cmd, true);
        apply_account_env(&mut cmd, Some(&account));
        for key in crate::account::ENV_KEYS {
            assert_eq!(cmd.get_env(key), Some(std::ffi::OsStr::new(&account[key])));
        }
    }

    #[test]
    fn inherited_value_is_replaced_by_resolved_path() {
        let mut cmd = CommandBuilder::new("sh");
        cmd.env("CREWDESK_IMAGE_PREVIEW_CLI", "evil");
        let target = if cfg!(windows) {
            PathBuf::from(r"C:\bin\crewdesk-hub.exe")
        } else {
            PathBuf::from("/bin/crewdesk-hub")
        };
        bind_image_preview_cli(&mut cmd, Ok(target.clone()));
        assert_eq!(
            cmd.get_env("CREWDESK_IMAGE_PREVIEW_CLI"),
            Some(target.as_os_str())
        );
    }

    #[test]
    fn pane_configured_value_is_replaced_by_resolved_path() {
        let mut cmd = CommandBuilder::new("sh");
        let mut env = BTreeMap::new();
        env.insert(
            "CREWDESK_IMAGE_PREVIEW_CLI".to_string(),
            "pane_evil".to_string(),
        );
        apply_pane_env(&mut cmd, &env);
        assert_eq!(
            cmd.get_env("CREWDESK_IMAGE_PREVIEW_CLI"),
            Some(std::ffi::OsStr::new("pane_evil"))
        );

        let target = if cfg!(windows) {
            PathBuf::from(r"C:\bin\crewdesk-hub.exe")
        } else {
            PathBuf::from("/bin/crewdesk-hub")
        };
        bind_image_preview_cli(&mut cmd, Ok(target.clone()));
        assert_eq!(
            cmd.get_env("CREWDESK_IMAGE_PREVIEW_CLI"),
            Some(target.as_os_str())
        );
    }

    #[test]
    fn bound_value_is_absolute_and_matches_normalized_cli_executable() {
        let mut cmd = CommandBuilder::new("sh");
        let target = if cfg!(windows) {
            PathBuf::from(r"\\?\C:\bin\crewdesk-hub.exe")
        } else {
            PathBuf::from("/bin/crewdesk-hub")
        };
        bind_image_preview_cli(&mut cmd, Ok(target));
        let val = cmd
            .get_env("CREWDESK_IMAGE_PREVIEW_CLI")
            .expect("should be set");
        let val_str = val.to_str().expect("valid utf-8");
        let val_path = Path::new(val_str);
        assert!(val_path.is_absolute());
        #[cfg(windows)]
        {
            assert!(!val_str.starts_with(r"\\?\"));
            assert_eq!(val_str, r"C:\bin\crewdesk-hub.exe");
        }
        #[cfg(not(windows))]
        {
            assert_eq!(val_str, "/bin/crewdesk-hub");
        }

        if let Ok(cli) = crate::brand::cli_executable() {
            let mut cmd2 = CommandBuilder::new("sh");
            bind_image_preview_cli(&mut cmd2, Ok(cli.clone()));
            let val = cmd2
                .get_env("CREWDESK_IMAGE_PREVIEW_CLI")
                .expect("should be set");
            let val_str = val.to_str().expect("valid utf-8");
            let val_path = Path::new(val_str);
            assert!(val_path.is_absolute());
            #[cfg(windows)]
            assert!(!val_str.starts_with(r"\\?\"));
            let expected = crate::process_path::for_child(&cli).expect("normalize expected");
            assert_eq!(val_path, expected);
        }
    }

    #[test]
    fn resolution_error_removes_variable_with_no_fallback() {
        let mut cmd = CommandBuilder::new("sh");
        cmd.env("CREWDESK", "1");
        cmd.env("CREWDESK_IMAGE_PREVIEW_CLI", "inherited_or_configured");
        bind_image_preview_cli(
            &mut cmd,
            Err(anyhow::anyhow!("missing binary in package dir")),
        );
        assert_eq!(cmd.get_env("CREWDESK_IMAGE_PREVIEW_CLI"), None);

        #[cfg(windows)]
        {
            let mut cmd2 = CommandBuilder::new("sh");
            cmd2.env("CREWDESK", "2");
            cmd2.env("CREWDESK_IMAGE_PREVIEW_CLI", "inherited_or_configured");
            bind_image_preview_cli(&mut cmd2, Ok(PathBuf::from(r"\\.\device_not_supported")));
            assert_eq!(cmd2.get_env("CREWDESK_IMAGE_PREVIEW_CLI"), None);
        }
    }
}
