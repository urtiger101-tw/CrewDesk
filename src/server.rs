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
mod conn;
mod control;
mod create;
mod exec;
mod geometry;
mod lookup;
mod pane_io;
mod panes;
mod relayout;
mod spawn;
mod split;
mod teardown;
#[cfg(test)]
use conn::{event_may_spawn, handle_client_event, workspace_attach_name};
#[cfg(test)]
use spawn::{is_agent_session_var, pane_user_env};
/// Who asked for a create whose command runs in the new pane: the guard applies to programmatic
/// creates only. See `split::submit_startup`.
pub(crate) use split::StartupSource;

pub struct State {
    pub(crate) desktop: desktop::Hub,
    pub(crate) autofocus: autofocus::Tracker,
    pub(crate) chrome: chrome::Cache,
    pub(crate) diagnostics: serde_json::Value,
    pub(crate) events: crate::events::Journal,
    pub(crate) metadata: crate::metadata::Store,
    pub(crate) subagents: crate::subagent::Store,
    pub(crate) agent_sessions: crate::agent_session::Store,
    pub(crate) image_previews: crate::image_preview::Store,
    /// Automatic previews of image links seen on pane screens (`image-links`).
    pub(crate) image_links: crate::image_preview::auto::Auto,
    pub(crate) claude_compact: crate::claude_compact::Store,
    pub(crate) guard: crate::guard::GuardState,
    /// Canonical checkouts reserved by an in-flight removal; pane creation shares this lock.
    pub(crate) removing_worktrees: std::collections::HashSet<std::path::PathBuf>,
    pub(crate) cfg: Config,
    pub(crate) bindings: BTreeMap<String, String>,
    pub(crate) buffer: Option<String>,
    /// `:` prompt history, oldest first (max 50)
    pub(crate) history: Vec<String>,
    pub(crate) panes: HashMap<usize, Pane>,
    pub(crate) sessions: Vec<Session>,
    pub(crate) clients: HashMap<usize, Client>,
    pub(crate) next_id: usize,
    /// Last allocated stable workspace/tab ids; also persisted after deletions.
    pub(crate) next_workspace_id: usize,
    pub(crate) next_tab_id: usize,
    pub(crate) dirty: bool,
    /// Per session id: (current window id, previously used window id), for `choose-window`.
    pub(crate) window_mru: HashMap<usize, (usize, Option<usize>)>,
    pub(crate) notify: mpsc::Sender<()>,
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
        agent_sessions: crate::agent_session::Store::default(),
        image_previews: crate::image_preview::Store::default(),
        image_links: Default::default(),
        claude_compact: crate::claude_compact::Store::default(),
        guard: crate::guard::GuardState::default(),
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
        agent_sessions: crate::agent_session::Store::default(),
        image_previews: crate::image_preview::Store::default(),
        image_links: Default::default(),
        claude_compact: crate::claude_compact::Store::default(),
        guard: crate::guard::GuardState::default(),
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
            // Coalesce only after a real notification; a timeout is just the periodic tick.
            match rx.recv_timeout(Duration::from_millis(500)) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => std::thread::sleep(Duration::from_millis(8)),
            }
            while rx.try_recv().is_ok() {}
            if last_tick.elapsed() > Duration::from_millis(500) {
                crate::agent_detection::refresh(&sh);
                crate::attention::refresh(&sh);
            }
            if last_collab.elapsed() > Duration::from_secs(2) {
                last_collab = Instant::now();
                crate::collab::tick(&sh);
            }
            let mut st = crate::api::lock(&sh);
            // Queue a link scan for panes whose output went quiet; the work runs off the lock.
            crate::image_preview::auto::scan(&sh, &mut st, Instant::now());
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
                    // Serialize under the lock; the file write runs after it is released.
                    let plan = crate::persist::plan_autosave(&st, last_saved.as_deref());
                    drop(st);
                    crate::persist::commit_autosave(plan, &mut last_saved);
                    st = crate::api::lock(&sh);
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
                crate::agent_session::stop_all(&mut st);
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
        std::thread::spawn(move || conn::handle_conn(sh, id, conn));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
