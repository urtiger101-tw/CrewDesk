//! Client connection handling: the first request on a socket, attach and the attached client event loop.

use crate::server::*;

// The caller must keep this State lock through client registration. A daemon
// restart may reuse an ID even when the replacement also has the old name.
pub(super) fn workspace_attach_name(st: &State, id: usize, epoch: Option<&str>) -> Result<String> {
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

/// Bounds a client-reported terminal size to the grid limits the desktop protocol
/// already enforces, so one hostile or buggy attach cannot size every pane layout
/// and render buffer to `u16::MAX`. The lower bounds keep layout arithmetic sane.
pub(crate) fn clamp_client_size(cols: u16, rows: u16) -> (u16, u16) {
    let limits = crate::desktop_protocol::GridLimits::default();
    (
        cols.clamp(10, limits.max_cols),
        rows.clamp(3, limits.max_rows),
    )
}

impl State {
    /// Record a client's reported size on session `si` (clamped).
    pub(crate) fn set_client_size(&mut self, si: usize, cols: u16, rows: u16) {
        let (cols, rows) = clamp_client_size(cols, rows);
        let s = &mut self.sessions[si];
        s.cols = cols;
        s.rows = rows;
    }
}

pub(super) fn event_may_spawn(st: &State, cid: usize, event: &crossterm::event::Event) -> bool {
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

pub(super) fn handle_client_event(
    shared: &Shared,
    cid: usize,
    event: crossterm::event::Event,
) -> bool {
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

pub(super) fn handle_conn(shared: Shared, cid: usize, stream: interprocess::local_socket::Stream) {
    let cmd = {
        let mut initial = &stream;
        let Ok(cmd) = crate::proto::read_hello(&mut initial) else {
            return;
        };
        cmd
    };
    if let Command::AttachGrid(hello) = cmd {
        desktop::attach(hello, Arc::new(stream), shared, true);
        return;
    }
    let mut w = &stream;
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
        Command::List => conn_list(&shared, w),
        Command::Kill { session } => conn_kill(&shared, w, session),
        Command::KillServer => conn_kill_server(&shared, w),
        Command::Api(req) => conn_api(&shared, w, req, &|| peer_closed(&stream)),
        Command::Run { line } => conn_run(&shared, w, line),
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
                    drop(st);
                    let _ = write_msg(&mut w, &ServerMsg::Error(e.to_string()));
                    return;
                }
            };
            let si = st.sidx(&name).unwrap();
            if detached {
                drop(st);
                let _ = write_msg(&mut w, &ServerMsg::Text(String::new()));
                return;
            }
            let stream = Arc::new(stream);
            let sender = match client_outbox::Outbox::attach(stream.clone()) {
                Ok(sender) => sender,
                Err(err) => {
                    drop(st);
                    let _ = write_msg(&mut &*stream, &ServerMsg::Error(err.to_string()));
                    return;
                }
            };
            {
                st.set_client_size(si, cols, rows);
                st.sessions[si].last_used = Instant::now();
            }
            st.relayout(si);
            st.clients.insert(
                cid,
                Client {
                    focus: Default::default(),
                    session: name,
                    sender: Box::new(sender),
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
            pump_client_messages(&shared, cid, &*stream);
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

fn conn_list(shared: &Shared, mut w: impl Write) {
    let st = crate::api::lock(shared);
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

fn conn_kill(shared: &Shared, mut w: impl Write, session: String) {
    let mut st = crate::api::lock(shared);
    let reply = match st.sidx(&session) {
        Some(si) => {
            st.kill_session(si);
            ServerMsg::Text(String::new())
        }
        None => ServerMsg::Error(format!("can't find session: {session}")),
    };
    // Keep the lock through the reply when no sessions are left: the render tick then exits the
    // daemon as soon as it gets the lock, so the reply must already be written.
    if !st.sessions.is_empty() {
        drop(st);
    }
    let _ = write_msg(&mut w, &reply);
}

fn conn_kill_server(shared: &Shared, mut w: impl Write) {
    let mut st = crate::api::lock(shared);
    // under the lock so the render tick cannot autosave it back before exit
    crate::persist::clear();
    while !st.sessions.is_empty() {
        st.kill_session(0);
    }
    let _ = write_msg(&mut w, &ServerMsg::Text(String::new()));
    st.finish_shutdown();
}

/// True once the client closed its end. Only API waits ask: a request is one hello, so a live
/// client has nothing more to send and this never consumes anything.
#[cfg(windows)]
fn peer_closed(stream: &interprocess::local_socket::Stream) -> bool {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::Foundation::{
        ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED,
    };
    let interprocess::local_socket::Stream::NamedPipe(pipe) = stream;
    // SAFETY: the handle is borrowed from the live accepted pipe, and every out-pointer is
    // null, so the call only queries the pipe's state.
    let open = unsafe {
        windows_sys::Win32::System::Pipes::PeekNamedPipe(
            pipe.as_handle().as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    open == 0
        && std::io::Error::last_os_error()
            .raw_os_error()
            .is_some_and(|code| {
                [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED]
                    .contains(&(code as u32))
            })
}

/// True once the client closed its end. `POLLHUP` needs both directions closed, so a caller
/// that only finished writing is still waiting for its reply.
#[cfg(unix)]
fn peer_closed(stream: &interprocess::local_socket::Stream) -> bool {
    use std::os::fd::{AsFd, AsRawFd};
    let interprocess::local_socket::Stream::UdSocket(socket) = stream;
    let mut poll = libc::pollfd {
        fd: socket.as_fd().as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: one valid pollfd for a descriptor the stream owns; a zero timeout never blocks.
    let ready = unsafe { libc::poll(&mut poll, 1, 0) };
    ready > 0 && poll.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

fn conn_api(
    shared: &Shared,
    mut w: impl Write,
    req: crate::api::Request,
    gone: &dyn Fn() -> bool,
) {
    let expected_epoch = match &req {
        crate::api::Request::ServerStop => Some(None),
        crate::api::Request::ServerStopForRestart { expected_epoch } => {
            Some(Some(expected_epoch.as_str()))
        }
        _ => None,
    };
    if let Some(expected_epoch) = expected_epoch {
        // Keep the state lock from the epoch check and snapshot through teardown, so no
        // mutation or render tick can replace the snapshot before the daemon exits.
        let mut st = crate::api::lock(shared);
        let reply = crate::api::prepare_server_stop(&st, expected_epoch, crate::persist::save_now);
        let stop = reply.is_ok();
        if let Err(error) = &reply {
            crate::log!(
                "server_stop rejected: code={} message={}",
                error.code,
                error.message
            );
        }
        let _ = write_msg(&mut w, &ServerMsg::Api(reply));
        if stop {
            while !st.sessions.is_empty() {
                st.kill_session(0);
            }
            st.finish_shutdown();
        }
    } else {
        // Other handlers lock `shared` themselves so waits can release it between polls.
        let reply = crate::api::handle_for(shared, req, gone);
        let _ = write_msg(&mut w, &ServerMsg::Api(reply));
    }
}

fn conn_run(shared: &Shared, mut w: impl Write, line: String) {
    let parsed = commands::parse(&line);
    let _plugin_paths = matches!(&parsed, Ok(Cmd::SplitWindow { .. } | Cmd::NewWindow { .. }))
        .then(plugin_paths::prepare);
    // The config file is read and parsed before the hub lock; only applying it locks.
    let source = match &parsed {
        Ok(Cmd::SourceFile(path)) => Some(super::control::load_config_source(path.as_deref())),
        _ => None,
    };
    let mut st = crate::api::lock(shared);
    let mut typed = None;
    let res = match (parsed, source) {
        (Ok(Cmd::SourceFile(_)), Some(source)) => source
            .and_then(|source| st.apply_config_source(source))
            .map(|_| String::new()),
        (
            Ok(Cmd::SendKeys {
                target,
                literal,
                keys,
            }),
            _,
        ) => st
            .queue_send_keys(target.as_deref(), literal, &keys, true)
            .map(|receipt| {
                typed = Some(receipt);
                String::new()
            }),
        (parsed, _) => parsed.and_then(|c| run_cli_command(&mut st, shared, c)),
    };
    let mut msg = match res {
        Ok(t) => ServerMsg::Text(t),
        Err(e) => ServerMsg::Error(e),
    };
    // Keep the lock through the reply when no sessions are left (see conn_kill).
    if !st.sessions.is_empty() {
        drop(st);
    }
    // send-keys never empties the sessions, so the lock is already released here.
    if let Some(receipt) = typed
        && let Err(error) = receipt.wait_timeout(Duration::from_secs(2))
    {
        msg = ServerMsg::Error(format!("send-keys was not confirmed: {error}"));
    }
    let _ = write_msg(&mut w, &msg);
}

/// Runs one parsed CLI command against the locked hub state.
fn run_cli_command(st: &mut State, shared: &Shared, c: Cmd) -> Result<String, String> {
    match c {
        Cmd::CapturePane {
            target,
            print: true,
        } => st.capture(target.as_deref()),
        Cmd::DebugFrame { target, opts } => commands::debug_frame(st, target.as_deref(), &opts),
        // headless: the CLI gets the chosen pane on its own line
        Cmd::NextAttention { backward } => {
            commands::headless_attention(st, backward).map(|t| format!("{t}\n"))
        }
        Cmd::SplitWindow {
            horizontal,
            command,
        } => {
            let si = st.target_session(None)?;
            cli_startup_command_guard(st, si, command.as_deref())?;
            st.split(
                shared,
                si,
                if horizontal { Dir::H } else { Dir::V },
                command,
                StartupSource::Programmatic,
            )
            .map(|id| format!("{}\n", crate::api::pane_id_str(id)))
            .map_err(|e| e.to_string())
        }
        Cmd::NewWindow { name, command } => {
            let si = st.target_session(None)?;
            cli_startup_command_guard(st, si, command.as_deref())?;
            st.new_window(shared, si, name, command, StartupSource::Programmatic)
                .map(|id| format!("{}\n", crate::api::pane_id_str(id)))
                .map_err(|e| e.to_string())
        }
        // The CLI is API-shaped input: `send-keys` (and a `confirm-before` that runs it)
        // must obey an active hold or pause-all. The human `:` prompt and
        // `ClientMsg::Event` key paths call `exec`, not this function, and stay exempt.
        c => st.exec_global_input(c).map(|_| String::new()),
    }
}

/// Guard a legacy CLI `split-window --command` / `new-window --command`.
///
/// `State::split` and `State::new_window` type the command into the new pane (or pass it as the
/// shell's startup argv), which never passes through input admission. Like `api::pane::layout`
/// and `workspace::handle`, the command is checked against pause-all and the command rules before
/// anything is created. `si`'s active pane is the source pane the new one is created beside.
fn cli_startup_command_guard(
    st: &mut State,
    si: usize,
    command: Option<&str>,
) -> Result<(), String> {
    let Some(command) = command else {
        return Ok(());
    };
    let pane = st.active_pane(si);
    crate::guard::admit_startup_command(st, Some(pane), command, "cli split/new --command")
        .map_err(|error| format!("{}: {}", error.code, error.message))
}

fn pump_client_messages(shared: &Shared, cid: usize, mut r: impl Read) {
    while let Ok(msg) = read_msg::<ClientMsg>(&mut r) {
        match msg {
            ClientMsg::Event(ev) => {
                if !handle_client_event(shared, cid, ev) {
                    break;
                }
            }
            ClientMsg::Hello(Command::Run { line }) => {
                // Only local UI notices are accepted on the attached stream.
                if let Ok(Cmd::DisplayMessage(text)) = commands::parse(&line) {
                    crate::api::lock(shared).message(cid, text);
                }
            }
            ClientMsg::Hello(_) => {}
            ClientMsg::Grid(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn clamp_client_size_bounds_both_axes() {
        assert_eq!(clamp_client_size(0, 0), (10, 3));
        assert_eq!(clamp_client_size(120, 30), (120, 30));
        assert_eq!(clamp_client_size(u16::MAX, u16::MAX), (512, 256));
        assert_eq!(clamp_client_size(u16::MAX, 1), (512, 3));
        assert_eq!(clamp_client_size(5, u16::MAX), (10, 256));
    }

    /// Stands in for the CLI socket. Each write records whether the hub lock was held, which
    /// is the window in which the render tick can still be blocked from exiting the daemon.
    struct LockProbe {
        shared: Shared,
        held: Vec<bool>,
    }

    impl Write for LockProbe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.held.push(self.shared.try_lock().is_err());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn hub_with_sessions(names: &[&str]) -> Shared {
        let mut st = crate::server::test_state();
        for (i, name) in names.iter().enumerate() {
            st.sessions
                .push(crate::server::test_session(name, 80, 24, i + 1));
        }
        Arc::new(Mutex::new(st))
    }

    fn probe(shared: &Shared) -> LockProbe {
        LockProbe {
            shared: shared.clone(),
            held: Vec::new(),
        }
    }

    #[test]
    fn stale_restart_stop_returns_error_without_stopping_the_hub() {
        let shared = hub_with_sessions(&["only"]);
        let mut bytes = Vec::new();
        conn_api(
            &shared,
            &mut bytes,
            crate::api::Request::ServerStopForRestart {
                expected_epoch: "stale".into(),
            },
            &|| false,
        );
        let message: ServerMsg = crate::proto::read_msg(&mut bytes.as_slice()).unwrap();
        let ServerMsg::Api(Err(error)) = message else {
            panic!("expected a typed API error");
        };
        assert_eq!(error.code, "stale_epoch");
        assert_eq!(crate::api::lock(&shared).sessions.len(), 1);
    }

    #[test]
    fn reply_to_the_last_session_kill_is_written_while_the_hub_is_locked() {
        let shared = hub_with_sessions(&["only"]);
        let mut w = probe(&shared);
        conn_kill(&shared, &mut w, "only".to_string());
        assert!(crate::api::lock(&shared).sessions.is_empty());
        assert!(!w.held.is_empty(), "the reply was written");
        assert!(
            w.held.iter().all(|&held| held),
            "the lock stays held: the tick may exit the daemon once the sessions are gone"
        );
    }

    #[test]
    fn reply_to_a_kill_that_leaves_sessions_is_written_after_unlock() {
        let shared = hub_with_sessions(&["a", "b"]);
        let mut w = probe(&shared);
        conn_kill(&shared, &mut w, "a".to_string());
        assert_eq!(crate::api::lock(&shared).sessions.len(), 1);
        assert!(!w.held.is_empty(), "the reply was written");
        assert!(
            w.held.iter().all(|&held| !held),
            "the lock is released before the reply"
        );
    }

    #[test]
    fn run_that_kills_the_last_session_keeps_the_lock_for_the_reply() {
        let shared = hub_with_sessions(&["only"]);
        let mut w = probe(&shared);
        conn_run(&shared, &mut w, "kill-session -t only".to_string());
        assert!(crate::api::lock(&shared).sessions.is_empty());
        assert!(!w.held.is_empty(), "the reply was written");
        assert!(w.held.iter().all(|&held| held));
    }

    #[test]
    fn legacy_send_keys_reports_a_failed_pane_write() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (mut state, _, _) = crate::server::mock_pane_state();
        state.panes.get_mut(&9).unwrap().writer =
            crate::server::input_writer::QueuedWriter::new(Box::new(Broken)).unwrap();
        let shared = Arc::new(Mutex::new(state));
        let mut bytes = Vec::new();
        conn_run(&shared, &mut bytes, "send-keys x".to_string());
        match crate::proto::read_msg(&mut bytes.as_slice()).unwrap() {
            ServerMsg::Error(error) => assert!(error.contains("send-keys"), "{error}"),
            other => panic!("expected an error reply, got {other:?}"),
        }
    }

    /// A connected client and the hub's end of its socket.
    fn socket_pair() -> (
        interprocess::local_socket::Stream,
        interprocess::local_socket::Stream,
    ) {
        use interprocess::local_socket::{
            GenericFilePath, GenericNamespaced, ListenerOptions, Stream, prelude::*,
        };
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let file = format!(
            "crewdesk-unit-conn-{}-{}.sock",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let name = if GenericNamespaced::is_supported() {
            file.to_ns_name::<GenericNamespaced>().unwrap()
        } else {
            std::env::temp_dir()
                .join(file)
                .to_fs_name::<GenericFilePath>()
                .unwrap()
        };
        let listener = ListenerOptions::new()
            .name(name.clone())
            .create_sync()
            .unwrap();
        let client = std::thread::spawn(move || Stream::connect(name).unwrap());
        let server = listener.accept().unwrap();
        (client.join().unwrap(), server)
    }

    #[test]
    fn a_wait_stops_when_its_client_disconnects() {
        use crate::api::{Pattern, ReadSource, Request, Status, Target, WaitSpec};
        for request in [
            Request::AgentWait {
                target: Target::Pane(9),
                wait: WaitSpec {
                    until: vec![Status::Working],
                    timeout_ms: None,
                },
            },
            Request::PaneWaitOutput {
                pane: 9,
                pattern: Pattern::Match("never printed".into()),
                source: ReadSource::Visible,
                lines: None,
                timeout_ms: None,
            },
        ] {
            let (mut state, _, _) = crate::server::mock_pane_state();
            state.panes.get_mut(&9).unwrap().agent = Some(crate::api::AgentInfo {
                instance: 3,
                source: "test".into(),
                agent: "claude".into(),
                state: Status::Idle,
                message: None,
                seq: None,
                name: None,
                resume: Vec::new(),
            });
            let shared = Arc::new(Mutex::new(state));
            let (client, server) = socket_pair();
            let (done, ended) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                handle_conn(shared, 1, server);
                let _ = done.send(());
            });
            let name = format!("{request:?}");
            write_msg(&mut &client, &ClientMsg::Hello(Command::Api(request))).unwrap();
            assert!(
                ended.recv_timeout(Duration::from_millis(500)).is_err(),
                "{name}: ended while its client was still connected"
            );
            drop(client);
            ended
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("{name}: kept waiting after the client left"));
        }
    }

    /// The legacy CLI `split-window --command` / `new-window --command` type the command into a
    /// new pane (or pass it as the shell's startup argv), so they must obey pause-all and the
    /// command rules exactly like the JSON API's `PaneSplit` / `WorkspaceCreate` / `TabCreate`.
    /// Both paths are refused before anything is spawned, so no PTY is created here.
    #[test]
    fn cli_creation_commands_are_refused_before_they_spawn() {
        fn reply(shared: &Shared, line: &str) -> ServerMsg {
            let mut bytes = Vec::new();
            conn_run(shared, &mut bytes, line.to_string());
            crate::proto::read_msg(&mut bytes.as_slice()).unwrap()
        }
        let shared = hub_with_sessions(&["only"]);

        // The command rules apply to a create command regardless of any pane hold.
        match reply(&shared, "split-window --command \"git push --force\"") {
            ServerMsg::Error(error) => {
                assert!(error.starts_with("command_blocked: "), "{error}");
            }
            other => panic!("expected an error reply, got {other:?}"),
        }
        assert!(
            crate::api::lock(&shared).panes.is_empty(),
            "no pane spawned"
        );

        // Pause-all refuses even a harmless command, before any pane exists.
        crate::api::lock(&shared).guard.paused_all = Some(crate::guard::Hold {
            reason: Some("incident".into()),
            since_ms: 2,
        });
        for line in [
            "split-window --command \"echo hi\"",
            "new-window --command \"echo hi\"",
        ] {
            match reply(&shared, line) {
                ServerMsg::Error(error) => {
                    assert!(error.starts_with("guard_paused: "), "{line}: {error}");
                    assert!(error.contains("incident"), "{line}: {error}");
                }
                other => panic!("{line}: expected an error reply, got {other:?}"),
            }
            assert!(
                crate::api::lock(&shared).panes.is_empty(),
                "{line}: no pane spawned"
            );
        }

        // No command means the create path is untouched by the guard.
        {
            let mut st = crate::api::lock(&shared);
            st.guard.paused_all = None;
        }
        match reply(&shared, "new-window -n free") {
            ServerMsg::Text(id) => assert!(id.trim().starts_with('p'), "{id:?}"),
            other => panic!("expected a pane id, got {other:?}"),
        }
        // Tear the spawned shell down so the test leaks no child process.
        while !crate::api::lock(&shared).sessions.is_empty() {
            crate::api::lock(&shared).kill_session(0);
        }
    }
}
