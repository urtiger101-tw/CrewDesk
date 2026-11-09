//! The multiplexer server: owns sessions, windows, panes (ptys) and renders frames for clients.
use crate::commands::{self, Cmd};
use crate::config::{Config, config_path};
use crate::copy::{self, CopyState};
use crate::ipc;
use crate::keys;
use crate::layout::{Dir, Move, Node, Rect, neighbor};
use crate::proto::{ClientMsg, Command, ServerMsg, read_msg, write_msg};
use crate::render::{Frame, chooser_entries, render_client};
use anyhow::{Result, anyhow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use interprocess::local_socket::prelude::*;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

mod arrangements;
#[cfg(test)]
pub(crate) use arrangements::tests::mock_pane_state;
pub(crate) mod autofocus;
pub(crate) mod chrome;
pub(crate) mod desktop;
pub(crate) mod host;
pub(crate) mod input_writer;
mod model;
mod mru;
pub(crate) mod plugin_paths;
mod reorder;
pub use model::*;

pub struct State {
    pub(crate) desktop: desktop::Hub,
    pub autofocus: autofocus::Tracker,
    pub chrome: chrome::Cache,
    pub diagnostics: serde_json::Value,
    pub events: crate::events::Journal,
    pub metadata: crate::metadata::Store,
    pub subagents: crate::subagent::Store,
    /// Canonical checkouts reserved by an in-flight removal; pane creation shares this lock.
    pub removing_worktrees: std::collections::HashSet<std::path::PathBuf>,
    pub cfg: Config,
    pub bindings: BTreeMap<String, String>,
    pub buffer: Option<String>,
    /// `:` prompt history, oldest first (max 50)
    pub history: Vec<String>,
    pub panes: HashMap<usize, Pane>,
    pub sessions: Vec<Session>,
    pub clients: HashMap<usize, Client>,
    pub next_id: usize,
    /// Last allocated stable workspace/tab ids; also persisted after deletions.
    pub next_workspace_id: usize,
    pub next_tab_id: usize,
    pub dirty: bool,
    /// Per session id: (current window id, previously used window id), for `choose-window`.
    pub window_mru: HashMap<usize, (usize, Option<usize>)>,
    notify: mpsc::Sender<()>,
}

/// Output within this time after spawn (shell banner, prompt) is not "unseen work".
const ATTENTION_GRACE: Duration = Duration::from_secs(2);
/// Wait after a pane's output EOF before deciding whether its console host was lost.
const HOST_EXIT_GRACE: Duration = Duration::from_millis(300);

pub type Shared = Arc<Mutex<State>>;

/// The client starts the daemon with CREATE_NEW_PROCESS_GROUP, which sets the
/// ignore-Ctrl-C attribute, and every pane child inherits it: Ctrl-C then cannot stop a
/// native program such as `ping -t`. Clear it once so panes get normal Ctrl-C handling
/// whether or not the UTF-8 bootstrap runs. The daemon has no console, so it never receives
/// a Ctrl-C event itself.
fn enable_child_ctrl_c() {
    #[cfg(windows)]
    // SAFETY: a NULL handler with FALSE only clears this process's inherited ignore flag.
    unsafe {
        if windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) == 0 {
            crate::log!(
                "could not enable Ctrl-C for panes: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

/// Environment variables that identify the agent session which happened to start the server,
/// never meant for the independent programs in its panes. Explicit `--env` values still win.
fn is_agent_session_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "CLAUDECODE"
        || upper.starts_with("CLAUDE_CODE_")
        || matches!(upper.as_str(), "CLAUDE_PID" | "CLAUDE_EFFORT")
}

/// The user-supplied pane variables, minus the retired `TMUXLIKE*` names. Restored sessions and
/// old state can carry such names, and a pane must never receive them.
fn pane_user_env(env: &BTreeMap<String, String>) -> impl Iterator<Item = (&String, &String)> {
    env.iter()
        .filter(|(key, _)| !crate::brand::is_legacy_env_name(key))
}

/// Options for creating one side of a split.
#[derive(Default)]
pub(crate) struct SplitOptions {
    pub env: BTreeMap<String, String>,
    pub profile: Option<String>,
    pub profile_env: Option<BTreeMap<String, String>>,
    pub ratio: Option<f32>,
    pub cwd: Option<String>,
    pub focus: bool,
    pub shell: Option<Vec<String>>,
}

/// In-memory state for handler tests; no listener, PTY or background thread is started.
#[cfg(test)]
pub(crate) fn test_state() -> State {
    // legacy geometry (panes from row 0); toolbar tests turn it on explicitly
    let cfg = Config {
        toolbar: false,
        pane_utf8: false,
        sidebar_side: crate::config::SidebarSide::Right,
        ..Config::default()
    };
    let (bindings, _) = cfg.bindings();
    let (notify, _) = mpsc::channel();
    State {
        desktop: desktop::Hub::default(),
        autofocus: Default::default(),
        chrome: chrome::Cache::default(),
        diagnostics: crate::doctor::snapshot(),
        events: crate::events::Journal::default(),
        metadata: crate::metadata::Store::default(),
        subagents: crate::subagent::Store::default(),
        removing_worktrees: Default::default(),
        cfg,
        bindings,
        buffer: None,
        history: Vec::new(),
        panes: HashMap::new(),
        sessions: Vec::new(),
        clients: HashMap::new(),
        next_id: 0,
        next_workspace_id: 0,
        next_tab_id: 0,
        dirty: false,
        window_mru: HashMap::new(),
        notify,
    }
}

/// Session `name` of `cols`x`rows` with one window holding pane id `pane` (no PTY behind it).
#[cfg(test)]
pub(crate) fn test_session(name: &str, cols: u16, rows: u16, pane: usize) -> Session {
    Session {
        id: 1,
        name: name.into(),
        windows: vec![Window {
            id: 1,
            name: "w".into(),
            manual_name: true,
            layout: Node::Leaf(pane),
            active: pane,
            zoomed: false,
            layout_preset: None,
        }],
        active: 0,
        cols,
        rows,
        sidebar: false,
        cwd: None,
        env: BTreeMap::new(),
        last_used: Instant::now(),
    }
}

/// Client attached to `session` that writes nowhere.
#[cfg(test)]
pub(crate) fn test_client(session: &str) -> Client {
    Client {
        focus: Default::default(),
        session: session.into(),
        sender: Box::new(std::io::sink()),
        prefix: false,
        frame: Frame::default(),
        prompt: None,
        chooser: None,
        popup: None,
        message: None,
        drag: None,
        env: crate::theme::ClientEnv::default(),
    }
}

/// `pane-titles` policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleMode {
    Off,
    /// only in split, unzoomed windows, for panes at least 6 rows high that have an agent
    /// report or a label
    Auto,
    /// every visible pane with room for a title and content row
    Always,
}

/// Whether a pane gets a title row (UX-10 / ui-spec §3.4). Pure: `split` = the window has at
/// least 2 panes, `rect_h` = the pane's layout height including the title row.
pub fn wants_title(
    mode: TitleMode,
    split: bool,
    zoomed: bool,
    rect_h: u16,
    has_info: bool,
) -> bool {
    match mode {
        TitleMode::Off => false,
        TitleMode::Always => rect_h >= 2,
        TitleMode::Auto => split && !zoomed && rect_h >= 6 && has_info,
    }
}

impl State {
    fn id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    pub fn sidebar_width(&self, s: &Session) -> u16 {
        if s.sidebar && s.cols > self.cfg.sidebar_width + 20 {
            self.cfg.sidebar_width
        } else {
            0
        }
    }

    pub(crate) fn sidebar_x(&self, s: &Session) -> u16 {
        if self.cfg.sidebar_side.is_left() {
            self.tree_width(s)
        } else {
            s.cols - self.sidebar_width(s)
        }
    }

    pub(crate) fn files_x(&self, s: &Session) -> u16 {
        s.cols
            - self.files_width(s)
            - if self.cfg.sidebar_side.is_right() {
                self.sidebar_width(s)
            } else {
                0
            }
    }

    /// Whether the toolbar row is drawn for `s`: the option is on and the session has at least
    /// 5 rows (toolbar, separator, 2 pane rows, status bar).
    pub fn toolbar_shown(&self, s: &Session) -> bool {
        self.cfg.toolbar && s.rows >= 5
    }

    pub(crate) fn aurora(&self) -> bool {
        self.cfg.theme.preset == "aurora"
    }

    pub(crate) fn tab_row(&self, s: &Session) -> u16 {
        s.rows.saturating_sub(1)
    }

    pub(crate) fn tree_width(&self, s: &Session) -> u16 {
        if self.aurora()
            && self.cfg.workspace_tree
            && s.rows >= 4
            && s.cols > self.sidebar_width(s) + self.cfg.sidebar_width + 20
        {
            self.cfg.sidebar_width
        } else {
            0
        }
    }

    pub(crate) fn files_width(&self, s: &Session) -> u16 {
        let width = self.cfg.changed_files_width.clamp(16, 60);
        if self.aurora()
            && self.cfg.changed_files
            && s.cols >= self.sidebar_width(s) + self.tree_width(s) + width + 40
        {
            width
        } else {
            0
        }
    }

    /// Columns and rows the panes share: below the toolbar and divider (when shown), above the status
    /// row, excluding the configured sidebar and auxiliary rails.
    pub fn pane_area(&self, s: &Session) -> Rect {
        let top = 2 * u16::from(self.toolbar_shown(s));
        let sidebar = self.sidebar_width(s);
        Rect {
            x: self.tree_width(s)
                + if self.cfg.sidebar_side.is_left() {
                    sidebar
                } else {
                    0
                },
            y: top,
            w: s.cols - sidebar - self.tree_width(s) - self.files_width(s),
            h: s.rows.saturating_sub(1 + top).max(1),
        }
    }

    /// Pane rects from the layout tree, before title rows are reserved. Zoom gives the active
    /// pane the whole area.
    fn layout_rects(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let area = self.desktop.native_viewport(s.id).map_or_else(
            || self.pane_area(s),
            |viewport| Rect {
                x: 0,
                y: 0,
                w: viewport.cols,
                h: viewport.rows,
            },
        );
        if w.zoomed {
            return vec![(w.active, area)];
        }
        let mut v = vec![];
        w.layout.layout(area, &mut v);
        v
    }

    fn title_mode(&self) -> TitleMode {
        match self.cfg.pane_titles.as_str() {
            "off" => TitleMode::Off,
            "always" => TitleMode::Always,
            _ => TitleMode::Auto,
        }
    }

    fn pane_has_info(&self, pid: usize) -> bool {
        self.panes.get(&pid).is_some_and(|p| {
            p.agent.is_some()
                || p.detected_agent.is_some()
                || p.label.as_deref().is_some_and(|l| !l.is_empty())
                || (!self.cfg.pane_template.is_empty()
                    && !self
                        .metadata
                        .values(crate::metadata::Key::Pane(pid), Instant::now())
                        .is_empty())
                || crate::metadata::display::pane(self, pid, crate::i18n::Lang::En).is_some_and(
                    |display| {
                        display.presentation.title.is_some()
                            || display.presentation.display_agent.is_some()
                    },
                )
        })
    }

    /// Panes whose layout rect starts with a title row.
    fn titled_panes(&self, w: &Window, rects: &[(usize, Rect)]) -> Vec<usize> {
        let mode = self.title_mode();
        let split = w.panes().len() >= 2;
        rects
            .iter()
            .filter(|(pid, r)| wants_title(mode, split, w.zoomed, r.h, self.pane_has_info(*pid)))
            .map(|(pid, _)| *pid)
            .collect()
    }

    /// Content rects of the visible panes. A titled pane's first row is its title, so its
    /// rect starts one row lower (PTY size and mouse hit-tests use this rect).
    pub fn visible_rects(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let rects = self.layout_rects(s, w);
        if self.desktop.native_viewport(s.id).is_some() {
            return rects;
        }
        let titled = self.titled_panes(w, &rects);
        rects
            .into_iter()
            .map(|(pid, r)| {
                if titled.contains(&pid) {
                    (
                        pid,
                        Rect {
                            y: r.y + 1,
                            h: r.h - 1,
                            ..r
                        },
                    )
                } else {
                    (pid, r)
                }
            })
            .collect()
    }

    /// The title row of each titled pane (1 row, same columns as the pane).
    pub fn title_rows(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let rects = self.layout_rects(s, w);
        let titled = self.titled_panes(w, &rects);
        rects
            .into_iter()
            .filter(|(pid, _)| titled.contains(pid))
            .map(|(pid, r)| (pid, Rect { h: 1, ..r }))
            .collect()
    }

    pub(crate) fn sidx(&self, name: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.name == name)
    }

    pub(crate) fn client_si(&self, cid: usize) -> Option<usize> {
        self.clients.get(&cid).and_then(|c| self.sidx(&c.session))
    }

    pub(crate) fn active_pane(&self, si: usize) -> usize {
        let s = &self.sessions[si];
        s.windows[s.active].active
    }

    pub(crate) fn message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), false);
    }

    pub(crate) fn error_message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), true);
    }

    /// Success notice (copied, sourced): shown with the ok glyph.
    pub(crate) fn ok_message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), false);
        if let Some(m) = self.clients.get_mut(&cid).and_then(|c| c.message.as_mut()) {
            m.ok = true;
        }
    }

    fn set_message(&mut self, cid: usize, text: String, error: bool) {
        if let Some(c) = self.clients.get_mut(&cid) {
            c.message = Some(Message {
                text,
                at: Instant::now(),
                error,
                ok: false,
            });
        }
        self.mark_dirty();
    }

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

    fn spawn_pane_with_shell(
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
        let mut reader = pair.master.try_clone_reader().map_err(|e| anyhow!("{e}"))?;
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
        let shared = shared.clone();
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
                        let replies = crate::keys::query_replies(
                            &buf[..n],
                            p.parser.screen().cursor_position(),
                        );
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

    pub(crate) fn new_session(
        &mut self,
        shared: &Shared,
        name: Option<String>,
        cols: u16,
        rows: u16,
        cwd: Option<String>,
    ) -> Result<String> {
        self.new_workspace(shared, name, (cols, rows), cwd, Launch::default(), true)
    }

    pub(crate) fn allocate_workspace_id(&mut self) -> Result<usize> {
        self.next_workspace_id = self
            .next_workspace_id
            .checked_add(1)
            .ok_or_else(|| anyhow!("workspace identifiers exhausted"))?;
        Ok(self.next_workspace_id)
    }

    pub(crate) fn allocate_tab_id(&mut self) -> Result<usize> {
        self.next_tab_id = self
            .next_tab_id
            .checked_add(1)
            .ok_or_else(|| anyhow!("tab identifiers exhausted"))?;
        Ok(self.next_tab_id)
    }

    pub(crate) fn new_workspace(
        &mut self,
        shared: &Shared,
        name: Option<String>,
        size: (u16, u16),
        cwd: Option<String>,
        launch: Launch,
        focus: bool,
    ) -> Result<String> {
        let Launch {
            env,
            shell,
            profile,
            profile_env,
        } = launch;
        let name = match name {
            Some(n) => {
                if self.sidx(&n).is_some() {
                    return Err(anyhow!(
                        "duplicate session: {n}; attach to it with: crew attach -t {}",
                        commands::quote(&n)
                    ));
                }
                n
            }
            None => (0..)
                .map(|i: u32| i.to_string())
                .find(|n| self.sidx(n).is_none())
                .unwrap(),
        };
        let id = self.allocate_workspace_id()?;
        let old_recent = self.sessions.iter().map(|s| s.last_used).min();
        let sidebar = self.cfg.sidebar;
        self.sessions.push(Session {
            id,
            name: name.clone(),
            windows: vec![],
            active: 0,
            cols: size.0.max(10),
            rows: size.1.max(3),
            sidebar,
            cwd,
            env,
            last_used: Instant::now(),
        });
        let si = self.sessions.len() - 1;
        if let Err(e) = self.new_tab(
            shared,
            si,
            None,
            None,
            Launch {
                shell,
                profile,
                profile_env,
                ..Launch::default()
            },
            true,
        ) {
            self.sessions.pop();
            return Err(e);
        }
        if !focus && let Some(old) = old_recent {
            self.sessions[si].last_used = old.checked_sub(Duration::from_nanos(1)).unwrap_or(old);
        }
        self.events.record(
            "workspace.created",
            None,
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(id), "name": name,
            }),
        );
        Ok(name)
    }

    pub(crate) fn new_window(
        &mut self,
        shared: &Shared,
        si: usize,
        name: Option<String>,
        command: Option<String>,
    ) -> Result<usize> {
        let shell = crate::workspace::startup_shell(self, command.as_deref())
            .map_err(|e| anyhow!(e.message))?;
        let native_startup = shell.is_some();
        self.new_tab(
            shared,
            si,
            name,
            None,
            Launch {
                shell,
                ..Launch::default()
            },
            true,
        )?;
        let pid = self.active_pane(si);
        Self::submit_startup(shared, pid, command, native_startup);
        Ok(pid)
    }

    /// Create a tab with optional cwd/env overrides without changing another tab's identity.
    pub(crate) fn new_tab(
        &mut self,
        shared: &Shared,
        si: usize,
        name: Option<String>,
        cwd: Option<String>,
        launch: Launch,
        focus: bool,
    ) -> Result<usize> {
        let area = self.pane_area(&self.sessions[si]);
        let cwd = cwd.or_else(|| self.sessions[si].cwd.clone());
        let explicit_env = launch.env;
        let profile = launch.profile;
        let workspace_env =
            crate::workspace::merged_env(&self.sessions[si].env, explicit_env.clone());
        let env =
            crate::workspace::merged_env(&launch.profile_env.unwrap_or_default(), workspace_env);
        let tid = self.allocate_tab_id()?;
        let id = if env.is_empty() && launch.shell.is_none() {
            self.spawn_pane(shared, area.h, area.w, cwd.as_deref())?
        } else {
            self.spawn_pane_with_shell(
                shared,
                area.h,
                area.w,
                cwd.as_deref(),
                &env,
                launch.shell.as_deref(),
            )?
        };
        let pane = self.panes.get_mut(&id).expect("newly spawned pane");
        if profile.is_some() {
            pane.env = explicit_env;
        }
        pane.profile = profile;
        let manual = name.is_some();
        let name = name.unwrap_or_else(|| self.shell_name());
        let s = &mut self.sessions[si];
        s.windows.push(Window {
            id: tid,
            name,
            manual_name: manual,
            layout: Node::Leaf(id),
            active: id,
            zoomed: false,
            layout_preset: None,
        });
        if focus {
            s.active = s.windows.len() - 1;
        }
        self.events.record(
            "tab.created",
            Some(id),
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(s.id),
                "tab_id": crate::workspace::tab_id_str(tid),
            }),
        );
        self.relayout(si);
        Ok(tid)
    }

    fn split(
        &mut self,
        shared: &Shared,
        si: usize,
        dir: Dir,
        command: Option<String>,
    ) -> Result<usize> {
        let pid = self.active_pane(si);
        let shell = crate::workspace::startup_shell(self, command.as_deref())
            .map_err(|e| anyhow!(e.message))?;
        let native_startup = shell.is_some();
        let new_id = self.split_pane(
            shared,
            pid,
            dir,
            SplitOptions {
                focus: true,
                shell,
                ..SplitOptions::default()
            },
        )?;
        Self::submit_startup(shared, new_id, command, native_startup);
        Ok(new_id)
    }

    /// The command executor holds the state lock. Submit after it releases the lock.
    fn submit_startup(shared: &Shared, pid: usize, command: Option<String>, native_startup: bool) {
        if !native_startup && let Some(command) = command {
            let shared = shared.clone();
            std::thread::spawn(move || {
                if let Err(error) = crate::api::pane::submit(&shared, pid, &command, 30) {
                    crate::log!("pane {pid}: startup command failed: {}", error.message);
                }
            });
        }
    }

    /// Split pane `pid` (the new pane goes right/below). `ratio` = share of the existing pane.
    /// cwd defaults to the source pane's start dir. Returns the new pane id.
    pub(crate) fn split_pane(
        &mut self,
        shared: &Shared,
        pid: usize,
        dir: Dir,
        opts: SplitOptions,
    ) -> Result<usize> {
        let (si, wi) = self.locate(pid).ok_or_else(|| anyhow!("pane not found"))?;
        let s = &self.sessions[si];
        let current = &s.windows[wi];
        let pending_id = self.next_id + 1;
        let mut layout = current.layout.clone();
        layout.split_with(
            pid,
            pending_id,
            dir,
            opts.ratio.unwrap_or(0.5).clamp(0.05, 0.95),
        );
        let preview = Window {
            id: current.id,
            name: current.name.clone(),
            manual_name: current.manual_name,
            layout,
            active: current.active,
            zoomed: false,
            layout_preset: None,
        };
        // ConPTY can retain its creation width through shell startup even after an
        // immediate resize. Start at the final body size so wrapping matches the parser.
        let body = self
            .visible_rects(s, &preview)
            .into_iter()
            .find(|(id, _)| *id == pending_id)
            .unwrap()
            .1;
        let cwd = opts
            .cwd
            .or_else(|| self.panes.get(&pid).and_then(|p| p.cwd.clone()))
            .or_else(|| self.sessions[si].cwd.clone());
        let inherited_env = self
            .panes
            .get(&pid)
            .map(|p| p.env.clone())
            .unwrap_or_default();
        let requested_profile = opts.profile.is_some();
        let profile = opts
            .profile
            .or_else(|| self.panes.get(&pid).and_then(|p| p.profile.clone()));
        let explicit_env = if profile.is_some() {
            crate::workspace::merged_env(&inherited_env, opts.env)
        } else {
            let mut env = inherited_env;
            env.extend(opts.env);
            env
        };
        let profile_env = match opts.profile_env {
            Some(env) => env,
            None => match profile.as_deref() {
                Some(name) => {
                    match crate::profile::resolve(self, name, BTreeMap::new(), None, cwd.clone()) {
                        Ok(resolved) => resolved.env,
                        Err(error) if !requested_profile && error.code == "profile_not_found" => {
                            BTreeMap::new()
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                None => BTreeMap::new(),
            },
        };
        let env = if profile.is_some() {
            let workspace_env =
                crate::workspace::merged_env(&self.sessions[si].env, explicit_env.clone());
            crate::workspace::merged_env(&profile_env, workspace_env)
        } else {
            explicit_env.clone()
        };
        let id = self.spawn_pane_with_shell(
            shared,
            body.h,
            body.w,
            cwd.as_deref(),
            &env,
            opts.shell.as_deref(),
        )?;
        let pane = self.panes.get_mut(&id).expect("newly spawned split pane");
        if profile.is_some() {
            pane.env = explicit_env;
        }
        pane.profile = profile;
        let w = &mut self.sessions[si].windows[wi];
        w.layout = preview.layout;
        w.layout_preset = None;
        w.zoomed = false;
        if opts.focus {
            self.focus_pane(id);
        }
        self.relayout(si);
        Ok(id)
    }

    /// Make `pid` the focused pane of its window/session and mark it seen.
    pub(crate) fn focus_pane(&mut self, pid: usize) -> bool {
        let Some((si, wi)) = self.locate(pid) else {
            return false;
        };
        let s = &mut self.sessions[si];
        s.active = wi;
        s.last_used = Instant::now();
        let w = &mut s.windows[wi];
        if w.active != pid {
            w.zoomed = false;
        }
        w.active = pid;
        if let Some(p) = self.panes.get_mut(&pid) {
            p.attention = false;
            p.done_since = None;
        }
        self.relayout(si);
        true
    }

    /// Close one pane (kills its process) and clean up its window/session.
    pub(crate) fn kill_pane(&mut self, pid: usize) -> bool {
        if !self.panes.contains_key(&pid) {
            return false;
        }
        self.pane_exited(pid);
        true
    }

    /// Remove an orphan: a layout leaf whose pane is no longer in `panes`. There is no
    /// process left to close, so `kill_pane` refuses it, yet the leaf still has to leave
    /// its tab. Returns false for a live pane or for a pid that is in no layout.
    pub(crate) fn remove_orphan_leaf(&mut self, pid: usize) -> bool {
        if self.panes.contains_key(&pid) || self.locate(pid).is_none() {
            return false;
        }
        self.subagents.pane_removed(pid);
        self.desktop.pane_removed(pid);
        self.pane_exited(pid);
        true
    }

    pub fn relayout(&mut self, si: usize) {
        let s = &self.sessions[si];
        let mut all = vec![];
        for w in &s.windows {
            all.extend(self.visible_rects(s, w));
        }
        if all
            .iter()
            .any(|(id, r)| self.panes.get(id).is_some_and(|p| p.rect != *r))
        {
            for c in self.clients.values_mut().filter(|c| c.session == s.name) {
                if matches!(c.drag, Some(Drag::Pane { .. } | Drag::Tab { .. })) {
                    c.drag = None;
                }
            }
        }
        let scrollback = self.cfg.scrollback;
        for (id, r) in all {
            if let Some(p) = self.panes.get_mut(&id)
                && p.rect != r
                && r.w > 0
                && r.h > 0
            {
                p.rect = r;
                let reset = p
                    .vt(scrollback, |vt| vt.screen_mut().set_size(r.h, r.w))
                    .is_none();
                let _ = p.master.resize(PtySize {
                    rows: r.h,
                    cols: r.w,
                    pixel_width: 0,
                    pixel_height: 0,
                });
                if let Some(c) = &mut p.copy {
                    c.cx = c.cx.min(r.w - 1);
                    c.cy = c.cy.min(r.h - 1);
                }
                let size = p.parser.screen().size();
                let alternate = p.parser.screen().alternate_screen();
                self.desktop.pane_changed(id, size, alternate, reset);
            }
        }
        self.mark_dirty();
    }

    fn relayout_all(&mut self) {
        for si in 0..self.sessions.len() {
            self.relayout(si);
        }
        for c in self.clients.values_mut() {
            c.frame.invalidate();
        }
    }

    /// Recompute the layout of `pid`'s session (titles may appear/disappear after an agent
    /// report or rename, which changes the pane's rect and PTY size). Marks dirty either way.
    pub(crate) fn relayout_pane(&mut self, pid: usize) {
        match self.locate(pid) {
            Some((si, _)) => self.relayout(si),
            None => self.mark_dirty(),
        }
    }

    /// UI language for client `cid` (config `lang` + its locale); English when unknown.
    pub(crate) fn client_lang(&self, cid: usize) -> crate::i18n::Lang {
        let env = self.clients.get(&cid).and_then(|c| c.env.lang);
        crate::i18n::Lang::resolve(&self.cfg.lang, env)
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
        let _ = self.notify.send(());
    }

    pub(crate) fn locate(&self, pid: usize) -> Option<(usize, usize)> {
        for (si, s) in self.sessions.iter().enumerate() {
            for (wi, w) in s.windows.iter().enumerate() {
                if w.layout.contains(pid) {
                    return Some((si, wi));
                }
            }
        }
        None
    }

    /// Remove a pane (after its process exited or it was killed) and clean up empty windows/sessions.
    pub fn pane_exited(&mut self, pid: usize) {
        if let Some(mut p) = self.panes.remove(&pid) {
            self.subagents.pane_removed(pid);
            self.desktop.pane_removed(pid);
            self.events
                .record("pane.closed", Some(pid), serde_json::json!({}));
            if let Err(error) = host::kill_tree(&p) {
                crate::log!("pane {pid}: cleanup refused: {error}");
                self.events.record(
                    "pane.cleanup_failed",
                    Some(pid),
                    serde_json::json!({"error": error}),
                );
            }
            let _ = p.child.kill();
        }
        let Some((si, wi)) = self.locate(pid) else {
            return;
        };
        let s = &mut self.sessions[si];
        let w = &mut s.windows[wi];
        if matches!(w.layout, Node::Leaf(_)) {
            let closed = s.windows.remove(wi);
            self.events.record(
                "tab.closed",
                Some(pid),
                serde_json::json!({
                    "workspace_id": crate::workspace::workspace_id_str(s.id),
                    "tab_id": crate::workspace::tab_id_str(closed.id),
                }),
            );
            if (wi < s.active || s.active >= s.windows.len()) && s.active > 0 {
                s.active -= 1;
            }
        } else {
            w.layout.remove(pid);
            w.layout_preset = None;
            if w.active == pid {
                w.active = w.panes()[0];
            }
            w.zoomed = false;
        }
        if self.sessions[si].windows.is_empty() {
            let closed = self.sessions.remove(si);
            self.events.record("workspace.closed", None, serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(closed.id), "name": closed.name,
            }));
            self.drop_clients_of(&closed.name, "exited");
        } else {
            self.relayout(si);
        }
        self.mark_dirty();
    }

    fn drop_clients_of(&mut self, session: &str, reason: &str) {
        // Move clients to another session if one exists (like tmux detach-on-destroy off)
        let other = self
            .sessions
            .iter()
            .max_by_key(|s| (s.last_used, s.id))
            .map(|s| s.name.clone());
        let ids: Vec<usize> = self
            .clients
            .iter()
            .filter(|(_, c)| c.session == session)
            .map(|(i, _)| *i)
            .collect();
        for id in ids {
            let lang = self.client_lang(id);
            if let Some(o) = &other {
                let c = self.clients.get_mut(&id).unwrap();
                c.session = o.clone();
                c.drag = None;
                c.frame.invalidate();
                c.message = Some(Message {
                    text: commands::session_ended_text(
                        &crate::theme::Theme::resolve(&self.cfg.theme, &c.env),
                        lang,
                        session,
                        o,
                    ),
                    at: Instant::now(),
                    error: false,
                    ok: false,
                });
                continue;
            }
            if let Some(mut c) = self.clients.remove(&id) {
                let text = commands::localize(lang, reason);
                let _ = write_msg(&mut c.sender, &ServerMsg::Exit(text));
            }
        }
    }

    pub(crate) fn kill_session(&mut self, si: usize) {
        let s = self.sessions.remove(si);
        for w in &s.windows {
            self.events.record(
                "tab.closed",
                None,
                serde_json::json!({
                    "workspace_id": crate::workspace::workspace_id_str(s.id),
                    "tab_id": crate::workspace::tab_id_str(w.id),
                }),
            );
            for pid in w.panes() {
                if let Some(mut p) = self.panes.remove(&pid) {
                    self.subagents.pane_removed(pid);
                    self.desktop.pane_removed(pid);
                    self.events
                        .record("pane.closed", Some(pid), serde_json::json!({}));
                    let _ = p.child.kill();
                }
            }
        }
        self.events.record(
            "workspace.closed",
            None,
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(s.id), "name": s.name,
            }),
        );
        self.drop_clients_of(&s.name, "session killed");
        self.mark_dirty();
    }

    pub(crate) fn write_pane(&mut self, pid: usize, bytes: &[u8]) {
        if let Some(p) = self.panes.get_mut(&pid) {
            if !bytes.is_empty() {
                p.restored_shell = false;
            }
            if p.copy.is_some() {
                p.copy = None;
                p.parser.screen_mut().set_scrollback(0);
                self.dirty = true;
            }
            let _ = p.writer.write_all(bytes);
            let _ = p.writer.flush();
        }
    }

    fn paste_data(&self, pid: usize, text: &str) -> String {
        let bp = self
            .panes
            .get(&pid)
            .is_some_and(|p| p.parser.screen().bracketed_paste());
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bp {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text
        }
    }

    pub(crate) fn paste(&mut self, pid: usize, text: &str) {
        let data = self.paste_data(pid, text);
        self.write_pane(pid, data.as_bytes());
    }

    /// Checked writes for pane submit, which must distinguish partial delivery from success.
    pub(crate) fn write_pane_checked(
        &mut self,
        pid: usize,
        bytes: &[u8],
    ) -> std::io::Result<input_writer::Receipt> {
        let p = self
            .panes
            .get_mut(&pid)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "pane closed"))?;
        if p.copy.is_some() {
            p.copy = None;
            p.parser.screen_mut().set_scrollback(0);
            self.dirty = true;
        }
        if !bytes.is_empty() {
            p.restored_shell = false;
        }
        p.writer.submit(bytes.to_vec())
    }

    pub(crate) fn paste_checked(
        &mut self,
        pid: usize,
        text: &str,
    ) -> std::io::Result<input_writer::Receipt> {
        let data = self.paste_data(pid, text);
        self.write_pane_checked(pid, data.as_bytes())
    }

    /// An app in a pane copied text with OSC 52 (e.g. a TUI's own mouse selection).
    /// The daemon never writes the system clipboard and does no client I/O here, under
    /// the server lock. Desktop clients showing the pane's workspace get the text through
    /// their own worker and write it only while their window has focus and the pane is on
    /// screen, as Windows Terminal does. Only the active pane of its window may copy, and
    /// `osc52 = false` turns app copies off. Terminal clients are not forwarded OSC 52:
    /// their writes run under this lock, so that needs a per-client writer first.
    pub(crate) fn app_clipboard(&mut self, pane: usize, text: String) -> usize {
        if text.is_empty() || !self.cfg.osc52 {
            return 0;
        }
        let Some((si, _)) = self.locate(pane) else {
            return 0;
        };
        if self.active_pane(si) != pane {
            return 0;
        }
        let workspace = self.sessions[si].id;
        self.desktop.app_clipboard(workspace, pane, &text)
    }

    pub(crate) fn set_clipboard(&mut self, cid: usize, text: String) {
        let n = text.chars().count();
        if self.cfg.osc52 {
            let seq = copy::osc52(&text);
            for c in self.clients.values_mut() {
                let _ = write_msg(&mut c.sender, &ServerMsg::Output(seq.clone()));
            }
        }
        self.buffer = Some(text);
        let lang = self.client_lang(cid);
        let copied = crate::i18n::trf(
            lang,
            "messages.copied",
            &[("n", &n as &dyn std::fmt::Display)],
        );
        self.ok_message(cid, copied);
    }

    pub(crate) fn switch_session(&mut self, cid: usize, ni: usize) {
        let Some(si) = self.client_si(cid) else {
            return;
        };
        let previous_workspace = self.sessions[si].id;
        let selected_workspace = self.sessions[ni].id;
        self.desktop
            .shared_workspace_changed(previous_workspace, selected_workspace);
        let (cols, rows) = (self.sessions[si].cols, self.sessions[si].rows);
        let s = &mut self.sessions[ni];
        s.cols = cols;
        s.rows = rows;
        s.last_used = Instant::now();
        let name = s.name.clone();
        if let Some(c) = self.clients.get_mut(&cid) {
            c.session = name;
            c.drag = None;
            c.frame.invalidate();
        }
        self.relayout(ni);
    }

    pub fn reload_config(&mut self, path: Option<&str>) -> Result<String, String> {
        let p = match path {
            Some(p) => crate::brand::external_path(std::path::Path::new(p))
                .map_err(|error| error.message)?,
            None => config_path().map_err(|error| error.message)?,
        };
        let is_toml = p.extension().is_some_and(|e| e == "toml");
        if is_toml {
            let cfg = if p.exists() {
                Config::load_from(&p)?
            } else {
                Config::default()
            };
            self.cfg = cfg;
            let (b, errs) = self.cfg.bindings();
            self.bindings = b;
            let mut errs = errs;
            for c in self.cfg.commands.clone() {
                if let Err(e) = commands::parse(&c).and_then(|cmd| self.exec_global(cmd)) {
                    errs.push(e);
                }
            }
            self.relayout_all();
            if errs.is_empty() {
                Ok(format!("sourced {}", p.display()))
            } else {
                Err(errs.join("; "))
            }
        } else {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut errs = vec![];
            for line in text.lines() {
                if commands::tokenize(line).is_empty() {
                    continue;
                }
                if let Err(e) = commands::parse(line).and_then(|cmd| self.exec_global(cmd)) {
                    errs.push(e);
                }
            }
            self.relayout_all();
            if errs.is_empty() {
                Ok(format!("sourced {}", p.display()))
            } else {
                Err(errs.join("; "))
            }
        }
    }

    pub(crate) fn target_session(&self, target: Option<&str>) -> Result<usize, String> {
        match target {
            Some(t) => {
                let name = t.split([':', '.']).next().unwrap_or(t);
                self.sidx(name)
                    .ok_or_else(|| format!("can't find session: {name}"))
            }
            None => self
                .sessions
                .iter()
                .enumerate()
                .max_by_key(|(_, s)| (s.last_used, s.id))
                .map(|(i, _)| i)
                .ok_or_else(|| "no sessions".to_string()),
        }
    }

    /// Visible text of the active pane of a session (like `tmux capture-pane -p`).
    pub fn capture(&self, target: Option<&str>) -> Result<String, String> {
        let si = self.target_session(target)?;
        let p = self.panes.get(&self.active_pane(si)).ok_or("no pane")?;
        let mut out = String::new();
        for line in p.parser.screen().contents().lines() {
            out.push_str(line.trim_end());
            out.push('\n');
        }
        while out.ends_with("\n\n") {
            out.pop();
        }
        Ok(out)
    }

    /// Commands that do not need a client/session.
    fn exec_global(&mut self, cmd: Cmd) -> Result<(), String> {
        match cmd {
            Cmd::Set(k, v) => {
                let old_defaults = matches!(k.replace('_', "-").as_str(), "theme" | "theme-preset")
                    .then(|| self.cfg.bindings().0);
                self.cfg.set(&k, &v)?;
                if let Some(old_defaults) = old_defaults {
                    let new_defaults = self.cfg.bindings().0;
                    for key in ["n", "N", "b", "B"] {
                        if self.bindings.get(key) == old_defaults.get(key) {
                            if let Some(value) = new_defaults.get(key) {
                                self.bindings.insert(key.into(), value.clone());
                            } else {
                                self.bindings.remove(key);
                            }
                        }
                    }
                }
                if k == "persist" && !self.cfg.persist {
                    crate::persist::clear();
                }
                if k == "sidebar" {
                    let sb = self.cfg.sidebar;
                    for s in &mut self.sessions {
                        s.sidebar = sb;
                    }
                }
                self.relayout_all();
                self.autofocus_update(Instant::now());
            }
            Cmd::BindKey(k, c) => {
                self.bindings.insert(k, c);
            }
            Cmd::UnbindKey(k) => {
                if k == "*" {
                    self.bindings.clear();
                } else {
                    self.bindings.remove(&k);
                }
            }
            Cmd::SourceFile(p) => {
                self.reload_config(p.as_deref())?;
            }
            Cmd::SendKeys {
                target,
                literal,
                keys,
            } => {
                let si = self.target_session(target.as_deref())?;
                let pid = self.active_pane(si);
                let bytes: Vec<u8> = keys
                    .iter()
                    .flat_map(|k| commands::send_key_bytes(k, literal))
                    .collect();
                self.write_pane(pid, &bytes);
            }
            Cmd::CapturePane { target, .. } => {
                let text = self.capture(target.as_deref())?;
                self.buffer = Some(text);
            }
            Cmd::KillSession { target: Some(t) } => {
                let si = self.session_index_for_kill(&t)?;
                self.kill_session(si);
            }
            Cmd::KillWindow { target: Some(t) } => {
                let (si, wi) = self.window_for(None, Some(t.as_str()))?;
                self.kill_window_at(si, wi);
            }
            Cmd::NextAttention { backward } => {
                commands::headless_attention(self, backward)?;
            }
            Cmd::ToggleAutoFocus => {
                let next = if self.cfg.auto_focus == autofocus::Mode::Off {
                    "on"
                } else {
                    "off"
                };
                self.exec_global(Cmd::Set("auto-focus".into(), next.into()))?;
            }
            Cmd::SelectLayout(_) | Cmd::NextLayout => {
                let si = self.target_session(None)?;
                let wi = self.sessions[si].active;
                let preset = match cmd {
                    Cmd::SelectLayout(preset) => preset,
                    _ => self.sessions[si].windows[wi]
                        .layout_preset
                        .map(crate::layout::Preset::next)
                        .unwrap_or(crate::layout::Preset::EvenHorizontal),
                };
                self.select_layout(si, wi, preset);
            }
            Cmd::ConfirmBefore { command, .. } => {
                // no client to ask: run the command as typed
                self.exec_global(commands::parse(&command)?)?;
            }
            other => return Err(format!("\"{}\" needs an attached client", other.name())),
        }
        Ok(())
    }

    pub fn exec(&mut self, shared: &Shared, cid: usize, cmd: Cmd) -> Result<(), String> {
        let Some(si) = self.client_si(cid) else {
            return self.exec_global(cmd);
        };
        let e = |e: anyhow::Error| e.to_string();
        match cmd {
            Cmd::SplitWindow {
                horizontal,
                command,
            } => {
                self.split(
                    shared,
                    si,
                    if horizontal { Dir::H } else { Dir::V },
                    command,
                )
                .map_err(e)?;
            }
            Cmd::NewWindow { name, command } => {
                self.new_window(shared, si, name, command).map_err(e)?;
            }
            Cmd::RenameWindow(None) | Cmd::RenameSession(None) | Cmd::CommandPrompt => {
                let s = &self.sessions[si];
                let (kind, buf) = match cmd {
                    Cmd::RenameWindow(_) => {
                        (PromptKind::RenameWindow, s.windows[s.active].name.clone())
                    }
                    Cmd::RenameSession(_) => (PromptKind::RenameSession, s.name.clone()),
                    _ => (PromptKind::Command, String::new()),
                };
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.prompt = Some(Prompt::new(kind, buf));
                }
            }
            Cmd::RenameWindow(Some(n)) => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                w.manual_name = !n.is_empty();
                if !n.is_empty() {
                    w.name = n;
                }
            }
            Cmd::RenameSession(Some(n)) => {
                if n.is_empty() || n.contains(':') {
                    return Err("invalid session name".into());
                }
                if self.sidx(&n).is_some_and(|i| i != si) {
                    return Err(format!("duplicate session: {n}"));
                }
                let old = std::mem::replace(&mut self.sessions[si].name, n.clone());
                for c in self.clients.values_mut() {
                    if c.session == old {
                        c.session = n.clone();
                    }
                }
            }
            Cmd::KillPane => {
                let pid = self.active_pane(si);
                self.pane_exited(pid);
            }
            Cmd::KillWindow { target } => {
                let (s, w) = self.window_for(Some(si), target.as_deref())?;
                self.kill_window_at(s, w);
            }
            Cmd::KillSession { target } => {
                let s = self.kill_session_target(si, target.as_deref())?;
                self.kill_session(s);
            }
            Cmd::NextAttention { backward } => self.next_attention(cid, si, backward),
            Cmd::LastPane => self.last_pane(cid),
            Cmd::ConfirmBefore { prompt, command } => {
                if !self.cfg.confirm_close {
                    // confirm-close off: the command runs at once, as if typed
                    return self.exec(shared, cid, commands::parse(&command)?);
                }
                // the target is bound now: `y` later runs `pending`, and kill-pane also
                // refuses when the active pane has moved (`expect_pane`)
                let target = self.confirm_target(si, &command)?;
                let lang = self.client_lang(cid);
                let text = match prompt {
                    Some(p) => p,
                    None => self.confirm_prompt_text(si, &command, lang)?,
                };
                if let Some(c) = self.clients.get_mut(&cid) {
                    let mut p = Prompt::confirm(text, target.pending);
                    p.expect_pane = target.expect_pane;
                    c.prompt = Some(p);
                }
            }
            Cmd::KillServer => {
                crate::persist::clear();
                while !self.sessions.is_empty() {
                    self.kill_session(0);
                }
                std::process::exit(0);
            }
            Cmd::SelectPane(m) => {
                let s = &self.sessions[si];
                let w = &s.windows[s.active];
                let rects = self.visible_rects(s, w);
                if let Some(n) = neighbor(&rects, w.active, m) {
                    let s = &mut self.sessions[si];
                    let w = &mut s.windows[s.active];
                    w.active = n;
                    w.zoomed = false;
                    self.relayout(si);
                }
            }
            Cmd::NextPane => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                let panes = w.panes();
                let i = panes.iter().position(|p| *p == w.active).unwrap_or(0);
                w.active = panes[(i + 1) % panes.len()];
                if w.zoomed {
                    self.relayout(si);
                }
            }
            Cmd::SwapPane {
                source,
                target,
                backward,
            } => {
                let source = source.unwrap_or_else(|| self.active_pane(si));
                let target = match target {
                    Some(target) => target,
                    None => {
                        let (psi, wi) = self.locate(source).ok_or("no such pane")?;
                        let panes = self.sessions[psi].windows[wi].panes();
                        let index = panes.iter().position(|id| *id == source).unwrap();
                        panes[(index + if backward { panes.len() - 1 } else { 1 }) % panes.len()]
                    }
                };
                self.swap_panes(source, target)?;
            }
            Cmd::MoveWindow { backward } => {
                let s = &self.sessions[si];
                let from = s.active;
                let slot = if backward {
                    from.saturating_sub(1)
                } else {
                    (from + 2).min(s.windows.len())
                };
                crate::workspace::order::tab(self, si, from, slot).map_err(|e| e.message)?;
            }
            Cmd::ResizePane(m, n) => {
                let area = self.pane_area(&self.sessions[si]);
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                let (dir, sign, total) = match m {
                    Move::Left => (Dir::H, -1.0, area.w),
                    Move::Right => (Dir::H, 1.0, area.w),
                    Move::Up => (Dir::V, -1.0, area.h),
                    Move::Down => (Dir::V, 1.0, area.h),
                };
                let target = w.active;
                w.layout
                    .resize(target, dir, sign * n as f32 / total.max(1) as f32);
                self.relayout(si);
            }
            Cmd::Zoom => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                w.zoomed = !w.zoomed && w.panes().len() > 1;
                self.relayout(si);
            }
            Cmd::SelectLayout(_) | Cmd::NextLayout => {
                let wi = self.sessions[si].active;
                let preset = match cmd {
                    Cmd::SelectLayout(preset) => preset,
                    _ => self.sessions[si].windows[wi]
                        .layout_preset
                        .map(crate::layout::Preset::next)
                        .unwrap_or(crate::layout::Preset::EvenHorizontal),
                };
                self.select_layout(si, wi, preset);
            }
            Cmd::NextWindow | Cmd::PrevWindow | Cmd::SelectWindow(_) => {
                let s = &mut self.sessions[si];
                let n = s.windows.len();
                s.active = match cmd {
                    Cmd::NextWindow => (s.active + 1) % n,
                    Cmd::PrevWindow => (s.active + n - 1) % n,
                    Cmd::SelectWindow(i) if i < n => i,
                    _ => return Err("no such window".into()),
                };
                self.relayout(si);
            }
            Cmd::CopyMode { page_up } => {
                let pid = self.active_pane(si);
                if let Some(p) = self.panes.get_mut(&pid) {
                    let (cy, cx) = p.parser.screen().cursor_position();
                    let c = p.copy.get_or_insert(CopyState {
                        cx,
                        cy,
                        anchor: None,
                        line: false,
                    });
                    if page_up {
                        let off = p.parser.screen().scrollback() + p.rect.h as usize;
                        p.parser.screen_mut().set_scrollback(off);
                        c.cy = 0;
                    }
                }
            }
            Cmd::PasteBuffer => {
                if let Some(b) = self.buffer.clone() {
                    let pid = self.active_pane(si);
                    self.paste(pid, &b);
                } else {
                    return Err("no buffer".into());
                }
            }
            Cmd::ResumePane => {
                let pid = self.active_pane(si);
                let requested =
                    crate::api::pane::resume_pane(self, pid).map_err(|error| error.message)?;
                let key = if requested {
                    "messages.resume_requested"
                } else {
                    "messages.resume_already_requested"
                };
                self.message(cid, crate::i18n::tr(self.client_lang(cid), key));
            }
            Cmd::Detach => {
                let lang = self.client_lang(cid);
                if let Some(mut c) = self.clients.remove(&cid) {
                    let text = crate::i18n::trf(
                        lang,
                        "messages.detached",
                        &[("session", &c.session as &dyn std::fmt::Display)],
                    );
                    let _ = write_msg(&mut c.sender, &ServerMsg::Exit(text));
                }
            }
            Cmd::ChooseTree => {
                let entries = chooser_entries(self);
                let cur = self.sessions[si].active;
                let sel = entries
                    .iter()
                    .position(|e| e.0 == si && e.1 == Some(cur))
                    .unwrap_or(0);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.chooser = Some(sel);
                }
            }
            Cmd::ChooseWindow => {
                let raw = self.window_switcher(si);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.chooser = Some(raw);
                }
            }
            Cmd::ToggleSidebar => {
                let s = &mut self.sessions[si];
                s.sidebar = !s.sidebar;
                self.relayout(si);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.frame.invalidate();
                }
            }
            Cmd::ToggleTree => {
                self.cfg.workspace_tree = !self.cfg.workspace_tree;
                self.relayout_all();
            }
            Cmd::SourceFile(p) => {
                let lang = self.client_lang(cid);
                let m = self.reload_config(p.as_deref())?;
                self.ok_message(cid, commands::localize(lang, &m));
            }
            Cmd::SwitchClient { next } => {
                let n = self.sessions.len();
                if n > 1 {
                    let ni = if next { (si + 1) % n } else { (si + n - 1) % n };
                    self.switch_session(cid, ni);
                }
            }
            Cmd::SendPrefix => {
                let (c, ctrl) = {
                    let p = self.cfg.prefix_name();
                    match p.strip_prefix("C-") {
                        Some(r) if r.len() == 1 => (r.chars().next().unwrap(), true),
                        _ => (p.chars().next().unwrap_or('b'), false),
                    }
                };
                let k = KeyEvent::new(
                    KeyCode::Char(c),
                    if ctrl {
                        KeyModifiers::CONTROL
                    } else {
                        KeyModifiers::NONE
                    },
                );
                let pid = self.active_pane(si);
                self.write_pane(pid, &keys::encode(&k, false));
            }
            Cmd::DisplayMessage(m) => self.message(cid, m),
            Cmd::ListKeys => {
                let lines = commands::key_lines(self, self.client_lang(cid));
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.popup = Some((lines, 0));
                }
            }
            other => self.exec_global(other)?,
        }
        self.mark_dirty();
        Ok(())
    }
}

// The caller must keep this State lock through client registration. A daemon
// restart may reuse an ID even when the replacement also has the old name.
fn workspace_attach_name(st: &State, id: usize, epoch: Option<&str>) -> Result<String> {
    if epoch.is_some_and(|expected| expected != st.events.epoch()) {
        return Err(anyhow!(
            "server changed since selection; refresh federation and select again"
        ));
    }
    st.sessions
        .iter()
        .find(|session| session.id == id)
        .map(|s| s.name.clone())
        .ok_or_else(|| anyhow!("can't find workspace: w{id}"))
}

fn event_may_spawn(st: &State, cid: usize, event: &crossterm::event::Event) -> bool {
    use crossterm::event::{Event, KeyEventKind, MouseButton, MouseEventKind};

    let Some(client) = st.clients.get(&cid) else {
        return false;
    };
    let Some(si) = st.client_si(cid) else {
        return false;
    };
    if client.popup.is_some() || client.chooser.is_some() {
        return false;
    }
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if let Some(prompt) = &client.prompt {
                return match prompt.kind {
                    PromptKind::Command => key.code == KeyCode::Enter,
                    PromptKind::Confirm => {
                        matches!(key.code, KeyCode::Char('y' | 'Y'))
                            && !key
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    }
                    _ => false,
                };
            }
            if client.prefix {
                if st.cfg.is_prefix(key) {
                    return false;
                }
                let line = commands::key_name(key)
                    .and_then(|name| st.bindings.get(&name).cloned())
                    .or_else(|| st.toolbar_fkey_line(si, key));
                return line.is_some_and(|line| {
                    let mut command = commands::parse(&line);
                    loop {
                        match command {
                            Ok(Cmd::SplitWindow { .. } | Cmd::NewWindow { .. }) => break true,
                            Ok(Cmd::ConfirmBefore { command: inner, .. })
                                if !st.cfg.confirm_close =>
                            {
                                command = commands::parse(&inner);
                            }
                            _ => break false,
                        }
                    }
                });
            }
            st.cfg.toolbar_fkeys && st.toolbar_fkey_line(si, key).is_some()
        }
        Event::Mouse(mouse)
            if st.cfg.mouse
                && client.prompt.is_none()
                && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) =>
        {
            let session = &st.sessions[si];
            crate::render::toolbar_hit_at(st, client, session, mouse.column, mouse.row).is_some()
        }
        _ => false,
    }
}

fn handle_client_event(shared: &Shared, cid: usize, event: crossterm::event::Event) -> bool {
    let mut plugin_paths = None;
    loop {
        let mut st = crate::api::lock(shared);
        if !st.clients.contains_key(&cid) {
            return false;
        }
        if plugin_paths.is_none() && event_may_spawn(&st, cid, &event) {
            drop(st);
            plugin_paths = Some(plugin_paths::prepare());
            continue;
        }
        st.handle_event(shared, cid, event);
        return true;
    }
}

fn handle_conn(shared: Shared, cid: usize, stream: interprocess::local_socket::Stream) {
    let cmd = {
        let mut initial = &stream;
        let Ok(cmd) = crate::proto::read_hello(&mut initial) else {
            return;
        };
        cmd
    };
    if let Command::AttachGrid(hello) = cmd {
        desktop::attach(hello, Arc::new(stream), shared);
        return;
    }
    let (mut r, mut w) = stream.split();
    // Keep both the stable ID and the observed daemon epoch until the same lock
    // that registers the client. Separate preflight reads could race a restart.
    let (cmd, workspace_id, expected_epoch) = match cmd {
        Command::AttachWorkspaceEpoch {
            workspace_id,
            epoch,
            cols,
            rows,
            env,
        } => (
            Command::Attach {
                session: None,
                create: false,
                cols,
                rows,
                cwd: None,
                detached: false,
                env,
            },
            Some(workspace_id),
            Some(epoch),
        ),
        Command::AttachWorkspace {
            workspace_id,
            cols,
            rows,
            env,
        } => (
            Command::Attach {
                session: None,
                create: false,
                cols,
                rows,
                cwd: None,
                detached: false,
                env,
            },
            Some(workspace_id),
            None,
        ),
        other => (other, None, None),
    };
    match cmd {
        Command::List => {
            let st = crate::api::lock(&shared);
            let mut out = String::new();
            for s in &st.sessions {
                let n = st.clients.values().filter(|c| c.session == s.name).count();
                out += &format!(
                    "{}: {} windows ({}x{}){}\n",
                    s.name,
                    s.windows.len(),
                    s.cols,
                    s.rows,
                    if n > 0 { " (attached)" } else { "" }
                );
            }
            let _ = write_msg(&mut w, &ServerMsg::Text(out));
        }
        Command::Kill { session } => {
            let mut st = crate::api::lock(&shared);
            match st.sidx(&session) {
                Some(si) => {
                    st.kill_session(si);
                    let _ = write_msg(&mut w, &ServerMsg::Text(String::new()));
                }
                None => {
                    let _ = write_msg(
                        &mut w,
                        &ServerMsg::Error(format!("can't find session: {session}")),
                    );
                }
            }
        }
        Command::KillServer => {
            let mut st = crate::api::lock(&shared);
            // under the lock so the render tick cannot autosave it back before exit
            crate::persist::clear();
            while !st.sessions.is_empty() {
                st.kill_session(0);
            }
            let _ = write_msg(&mut w, &ServerMsg::Text(String::new()));
            std::process::exit(0);
        }
        Command::Api(req) => {
            let stop = matches!(req, crate::api::Request::ServerStop);
            // handlers lock `shared` themselves so waits can release it between polls
            let reply = crate::api::handle(&shared, req);
            let _ = write_msg(&mut w, &ServerMsg::Api(reply));
            if stop {
                // the state file was saved by the handler; pane processes do not survive
                let mut st = crate::api::lock(&shared);
                while !st.sessions.is_empty() {
                    st.kill_session(0);
                }
                std::process::exit(0);
            }
        }
        Command::Run { line } => {
            let parsed = commands::parse(&line);
            let _plugin_paths =
                matches!(&parsed, Ok(Cmd::SplitWindow { .. } | Cmd::NewWindow { .. }))
                    .then(plugin_paths::prepare);
            let mut st = crate::api::lock(&shared);
            let res = parsed.and_then(|c| match c {
                Cmd::CapturePane {
                    target,
                    print: true,
                } => st.capture(target.as_deref()),
                Cmd::DebugFrame { target, opts } => {
                    commands::debug_frame(&mut st, target.as_deref(), &opts)
                }
                // headless: the CLI gets the chosen pane on its own line
                Cmd::NextAttention { backward } => {
                    commands::headless_attention(&mut st, backward).map(|t| format!("{t}\n"))
                }
                Cmd::SplitWindow {
                    horizontal,
                    command,
                } => {
                    let si = st.target_session(None)?;
                    st.split(
                        &shared,
                        si,
                        if horizontal { Dir::H } else { Dir::V },
                        command,
                    )
                    .map(|id| format!("{}\n", crate::api::pane_id_str(id)))
                    .map_err(|e| e.to_string())
                }
                Cmd::NewWindow { name, command } => {
                    let si = st.target_session(None)?;
                    st.new_window(&shared, si, name, command)
                        .map(|id| format!("{}\n", crate::api::pane_id_str(id)))
                        .map_err(|e| e.to_string())
                }
                c => st.exec_global(c).map(|_| String::new()),
            });
            let msg = match res {
                Ok(t) => ServerMsg::Text(t),
                Err(e) => ServerMsg::Error(e),
            };
            let _ = write_msg(&mut w, &msg);
        }
        Command::Attach {
            session,
            create,
            cols,
            rows,
            cwd,
            detached,
            env,
        } => {
            let _plugin_paths = create.then(plugin_paths::prepare);
            let mut st = crate::api::lock(&shared);
            let name = match workspace_id {
                Some(id) => workspace_attach_name(&st, id, expected_epoch.as_deref()),
                None => match session {
                    Some(n) if st.sidx(&n).is_some() && !create => Ok(n),
                    Some(n) if !create => Err(anyhow!("can't find session: {n}")),
                    None if !create => st
                        .sessions
                        .iter()
                        .max_by_key(|s| (s.last_used, s.id))
                        .map(|s| s.name.clone())
                        .ok_or_else(|| anyhow!("no sessions")),
                    n => st.new_session(&shared, n, cols, rows, cwd),
                },
            };
            let name = match name {
                Ok(n) => n,
                Err(e) => {
                    let _ = write_msg(&mut w, &ServerMsg::Error(e.to_string()));
                    return;
                }
            };
            let si = st.sidx(&name).unwrap();
            if detached {
                let _ = write_msg(&mut w, &ServerMsg::Text(String::new()));
                return;
            }
            {
                let s = &mut st.sessions[si];
                s.cols = cols.max(10);
                s.rows = rows.max(3);
                s.last_used = Instant::now();
            }
            st.relayout(si);
            st.clients.insert(
                cid,
                Client {
                    focus: Default::default(),
                    session: name,
                    sender: Box::new(w),
                    prefix: false,
                    frame: Frame::default(),
                    prompt: None,
                    chooser: None,
                    popup: None,
                    message: None,
                    drag: None,
                    env,
                },
            );
            let first = commands::first_attach();
            if first && st.cfg.hints && !st.aurora() {
                commands::attach_hint(&mut st, cid);
            }
            st.mark_dirty();
            drop(st);
            drop(_plugin_paths);
            while let Ok(msg) = read_msg::<ClientMsg>(&mut r) {
                match msg {
                    ClientMsg::Event(ev) => {
                        if !handle_client_event(&shared, cid, ev) {
                            break;
                        }
                    }
                    ClientMsg::Hello(Command::Run { line }) => {
                        // Only local UI notices are accepted on the attached stream.
                        if let Ok(Cmd::DisplayMessage(text)) = commands::parse(&line) {
                            crate::api::lock(&shared).message(cid, text);
                        }
                    }
                    ClientMsg::Hello(_) => {}
                    ClientMsg::Grid(_) => break,
                }
            }
            crate::api::lock(&shared).clients.remove(&cid);
        }
        Command::AttachGrid(_) => {
            unreachable!("native attachment was routed before the ANSI split")
        }
        Command::AttachWorkspace { .. } | Command::AttachWorkspaceEpoch { .. } => {
            unreachable!("workspace attachment was normalized above")
        }
    }
}

pub fn run() -> Result<()> {
    crate::log!("server starting, pid {}", std::process::id());
    enable_child_ctrl_c();
    let listener = ipc::listen().inspect_err(|e| crate::log!("listen failed: {e}"))?;
    let _lan = crate::net::server::start(crate::ipc::base_name());
    let (tx, rx) = mpsc::channel();
    let cfg = Config::load()?;
    let (bindings, _) = cfg.bindings();
    let shared: Shared = Arc::new(Mutex::new(State {
        desktop: desktop::Hub::default(),
        autofocus: Default::default(),
        chrome: chrome::Cache::default(),
        diagnostics: crate::doctor::snapshot(),
        events: crate::events::Journal::default(),
        metadata: crate::metadata::Store::default(),
        subagents: crate::subagent::Store::default(),
        removing_worktrees: Default::default(),
        cfg,
        bindings,
        buffer: None,
        history: Vec::new(),
        panes: HashMap::new(),
        sessions: vec![],
        clients: HashMap::new(),
        next_id: 0,
        next_workspace_id: 0,
        next_tab_id: 0,
        dirty: false,
        window_mru: HashMap::new(),
        notify: tx,
    }));
    {
        let mut st = crate::api::lock(&shared);
        st.events.record(
            "server.started",
            None,
            serde_json::json!({"version": env!("CARGO_PKG_VERSION")}),
        );
        for c in st.cfg.commands.clone() {
            let _ = commands::parse(&c).and_then(|cmd| st.exec_global(cmd));
        }
    }
    if crate::api::lock(&shared).cfg.persist {
        let _plugin_paths = plugin_paths::prepare();
        match crate::persist::restore_on_start(&shared) {
            Ok(n) => crate::log!("restored {n} sessions"),
            Err(e) => crate::log!("restore failed: {e}"),
        }
    }

    // Render / housekeeping thread.
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut ever_had_session = false;
        let mut last_tick = Instant::now();
        let mut last_collab = Instant::now();
        let mut last_saved: Option<String> = None;
        loop {
            let _ = rx.recv_timeout(Duration::from_millis(500));
            std::thread::sleep(Duration::from_millis(8));
            while rx.try_recv().is_ok() {}
            if last_tick.elapsed() > Duration::from_millis(500) {
                crate::agent_detection::refresh(&sh);
            }
            if last_collab.elapsed() > Duration::from_secs(2) {
                last_collab = Instant::now();
                crate::collab::tick(&sh);
            }
            let mut st = crate::api::lock(&sh);
            let tick = last_tick.elapsed() > Duration::from_millis(500);
            if tick {
                last_tick = Instant::now();
                crate::metadata::sweep(&mut st, last_tick);
                // detect exited children (ConPTY may not deliver EOF)
                let dead: Vec<usize> = st
                    .panes
                    .iter_mut()
                    // a host-lost pane closes when its whole tree is gone, not just the root
                    .filter(|(_, p)| p.host_lost.is_none() && p.root_exited.is_none())
                    .filter_map(|(id, p)| match p.child.try_wait() {
                        Ok(Some(status)) => {
                            crate::log!("pane {id}: child exited {status:?}");
                            Some(*id)
                        }
                        _ => None,
                    })
                    .collect();
                // The root can exit while programs under it still run, on a live console host
                // or one that died with it: keep the pane while anything under it runs.
                // Only the reader's EOF concludes that the host was lost.
                for id in dead {
                    st.pane_root_exited(id);
                }
                st.reap_host_lost();
                // automatic window names
                if st.cfg.automatic_rename {
                    let st = &mut *st;
                    for s in &mut st.sessions {
                        for w in &mut s.windows {
                            if w.manual_name {
                                continue;
                            }
                            if let Some(n) =
                                st.panes.get(&w.active).and_then(|p| p.foreground_name())
                                && !n.is_empty()
                                && n != w.name
                            {
                                w.name = n;
                                st.dirty = true;
                            }
                        }
                    }
                }
                if st.cfg.persist {
                    crate::persist::autosave(&st, &mut last_saved);
                }
                for c in st.clients.values_mut() {
                    if c.message.as_ref().is_some_and(|m| m.at.elapsed() > m.ttl()) {
                        c.message = None;
                    }
                }
            }
            if !st.sessions.is_empty() {
                ever_had_session = true;
            } else if ever_had_session {
                // every session was closed by the user: nothing to restore next time
                if st.cfg.persist {
                    crate::persist::clear();
                }
                std::process::exit(0);
            }
            if st.cfg.theme.preset == "aurora" {
                let mut directories = Vec::new();
                if st.cfg.changed_files {
                    for c in st.clients.values() {
                        if let Some(si) = st.sidx(&c.session)
                            && let Some(cwd) = st
                                .panes
                                .get(&st.active_pane(si))
                                .and_then(|p| p.cwd.clone())
                        {
                            directories.push(cwd);
                        }
                    }
                }
                directories.sort();
                directories.dedup();
                if st.chrome.refresh(directories) {
                    st.dirty = true;
                }
            }
            if !st.dirty && !tick {
                continue;
            }
            st.autofocus_update(Instant::now());
            if st.dirty {
                st.desktop.invalidate();
            }
            st.dirty = false;
            st.track_window_mru();
            // clear attention for panes being looked at
            let viewed: Vec<usize> = st
                .clients
                .values()
                .filter_map(|c| st.sessions.iter().find(|s| s.name == c.session))
                .map(|s| s.windows[s.active].active)
                .collect();
            for id in viewed {
                if let Some(p) = st.panes.get_mut(&id) {
                    p.attention = false;
                    p.done_since = None;
                }
            }
            let mut clients = std::mem::take(&mut st.clients);
            let mut gone = vec![];
            for (id, c) in clients.iter_mut() {
                if let Some(out) = render_client(&st, c)
                    && !out.is_empty()
                    && write_msg(&mut c.sender, &ServerMsg::Output(out)).is_err()
                {
                    gone.push(*id);
                }
            }
            for id in gone {
                clients.remove(&id);
            }
            st.clients = clients;
        }
    });

    for (cid, conn) in listener.incoming().flatten().enumerate() {
        // The upper half is reserved for native subscription viewer identities.
        if cid >= usize::MAX / 2 {
            continue;
        }
        let sh = shared.clone();
        let id = cid + 1;
        std::thread::spawn(move || handle_conn(sh, id, conn));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
