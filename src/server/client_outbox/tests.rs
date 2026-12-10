use super::*;
use crate::proto::read_msg;
use crate::server::{mock_pane_state, test_client};
use std::sync::mpsc::{self, Receiver};

const TIMEOUT: Duration = Duration::from_secs(5);

// The first write can be parked until the test releases it. Record real protocol bytes.
fn capture(gate: Option<Receiver<()>>) -> (Outbox, Receiver<Vec<u8>>) {
    let (tx, rx) = mpsc::channel();
    let mut gate = gate;
    let outbox = Outbox::start(
        move |msg| {
            if let Some(gate) = gate.take() {
                gate.recv_timeout(TIMEOUT).expect("first write released");
            }
            let mut bytes = Vec::new();
            write_msg(&mut bytes, msg)?;
            tx.send(bytes).map_err(|_| io::ErrorKind::BrokenPipe.into())
        },
        || {},
    )
    .unwrap();
    (outbox, rx)
}

fn receive(rx: &Receiver<Vec<u8>>) -> ServerMsg {
    let bytes = rx.recv_timeout(TIMEOUT).expect("writer made progress");
    read_msg(&mut bytes.as_slice()).unwrap()
}

fn output(rx: &Receiver<Vec<u8>>) -> String {
    let ServerMsg::Output(text) = receive(rx) else {
        panic!("expected ANSI output");
    };
    text
}

fn register(st: &mut State, id: usize, outbox: Outbox) -> Arc<Writer> {
    let writer = outbox.0.clone();
    let mut client = test_client("private");
    client.sender = Box::new(outbox);
    st.clients.insert(id, client);
    writer
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "writer did not reach expected state"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn stalled_writer_skips_frames_while_peer_updates_then_repaints_the_latest_screen() {
    let (mut st, _, _) = mock_pane_state();
    st.cfg.theme.preset = "classic".into();
    let pane = st.panes.get_mut(&9).unwrap();
    pane.copy = None;
    pane.parser.process(b"\x1b[2J\x1b[Hold");
    let (release, gate) = mpsc::channel();
    let (slow, slow_rx) = capture(Some(gate));
    let slow = register(&mut st, 1, slow);
    let (fast, fast_rx) = capture(None);
    let fast = register(&mut st, 2, fast);
    st.render_ansi_clients();
    let mut healthy = vt100::Parser::new(11, 40, 0);
    healthy.process(output(&fast_rx).as_bytes());
    wait_for(|| !fast.lock().frame && slow.lock().items.is_empty());
    st.panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(b"\x1b[2;1Hintermediate");
    st.render_ansi_clients();
    let diff = output(&fast_rx);
    assert!(!diff.contains("\x1b[2J"));
    healthy.process(diff.as_bytes());
    assert!(healthy.screen().contents().contains("intermediate"));

    // Exercise the normal render pass repeatedly while no socket progress is possible.
    // Keep the healthy client on its last screen for this part of the workload.
    let fast_client = st.clients.remove(&2).unwrap();
    let started = Instant::now();
    for revision in 0..1000 {
        st.panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(format!("\x1b[3;1Hlatest-{revision}").as_bytes());
        st.render_ansi_clients();
    }
    let elapsed = started.elapsed();
    {
        let q = slow.lock();
        assert!(q.frame && q.items.is_empty() && q.controls == 0);
    }
    assert!(slow_rx.try_recv().is_err());
    eprintln!("1000 stalled render passes (including pane updates): {elapsed:?}");
    st.clients.insert(2, fast_client);
    wait_for(|| !fast.lock().frame);
    st.render_ansi_clients();
    healthy.process(output(&fast_rx).as_bytes());
    assert!(healthy.screen().contents().contains("latest-999"));

    release.send(()).unwrap();
    let mut resumed = vt100::Parser::new(11, 40, 0);
    resumed.process(output(&slow_rx).as_bytes());
    wait_for(|| !slow.lock().frame);
    st.render_ansi_clients();
    let repaint = output(&slow_rx);
    assert!(
        repaint.contains("\x1b[2J"),
        "the stale baseline was invalidated"
    );
    resumed.process(repaint.as_bytes());
    assert_eq!(
        resumed.screen().state_formatted(),
        healthy.screen().state_formatted()
    );
    assert!(resumed.screen().contents().contains("intermediate"));
    assert!(slow_rx.try_recv().is_err());
}

#[test]
fn detach_delivers_frame_then_clipboard_then_exit_and_closes() {
    let (mut st, _, _) = mock_pane_state();
    st.cfg.osc52 = true;
    let (release, gate) = mpsc::channel();
    let (outbox, rx) = capture(Some(gate));
    let writer = register(&mut st, 1, outbox);
    st.render_ansi_clients();
    st.set_clipboard(1, "clipboard".into());
    let shared = Arc::new(Mutex::new(st));
    let mut st = shared.lock().unwrap();
    st.exec(&shared, 1, crate::commands::Cmd::Detach).unwrap();
    assert!(!st.clients.contains_key(&1));
    assert!(st.closing_ansi[0].pending());
    release.send(()).unwrap();
    assert!(output(&rx).contains("\x1b[2J"));
    assert_eq!(output(&rx), crate::copy::osc52("clipboard"));
    assert!(matches!(receive(&rx), ServerMsg::Exit(reason) if reason.contains("private")));
    wait_for(|| writer.lock().closed);
    assert!(matches!(
        rx.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert!(!st.closing_ansi[0].pending());
}

#[test]
fn count_and_byte_overflow_disconnect_even_with_a_control_in_flight() {
    for (size, count) in [(1, MAX_CONTROLS), (MAX_CONTROL_BYTES / 2, 2)] {
        let (cancel, gate) = mpsc::channel();
        let outbox = Outbox::start(
            move |_| {
                gate.recv_timeout(TIMEOUT)
                    .expect("overflow canceled blocked write");
                Err(io::ErrorKind::BrokenPipe.into())
            },
            move || cancel.send(()).unwrap(),
        )
        .unwrap();
        let text = "x".repeat(size);
        outbox.clipboard(&text);
        wait_for(|| outbox.0.lock().items.is_empty());
        for _ in 1..count {
            outbox.clipboard(&text);
        }
        {
            let q = outbox.0.lock();
            assert!(!q.closed);
            assert_eq!((q.controls, q.control_bytes), (count, size * count));
        }
        outbox.clipboard("x");
        let q = outbox.0.lock();
        assert!(q.closed && q.items.is_empty());
    }
}

#[test]
fn failed_writer_is_removed_on_the_next_render() {
    let (mut st, _, _) = mock_pane_state();
    let outbox = Outbox::start(|_| Err(io::ErrorKind::BrokenPipe.into()), || {}).unwrap();
    let writer = register(&mut st, 1, outbox);
    st.render_ansi_clients();
    wait_for(|| writer.lock().closed);
    st.render_ansi_clients();
    assert!(st.clients.is_empty());
}

/// A test-owned listener, independent of the configured hub socket.
fn socket_pair() -> (Arc<Stream>, Stream) {
    use interprocess::local_socket::{
        GenericFilePath, GenericNamespaced, ListenerOptions, prelude::*,
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!("crewdesk-ansi-{}-{stamp}.sock", std::process::id());
    let name = if GenericNamespaced::is_supported() {
        base.to_ns_name::<GenericNamespaced>().unwrap()
    } else {
        std::env::temp_dir()
            .join(base)
            .to_fs_name::<GenericFilePath>()
            .unwrap()
    };
    let listener = ListenerOptions::new()
        .name(name.clone())
        .create_sync()
        .unwrap();
    let peer = Stream::connect(name).unwrap();
    (Arc::new(listener.accept().unwrap()), peer)
}

#[test]
fn last_session_exit_is_read_before_the_private_socket_closes() {
    let (socket, mut peer) = socket_pair();
    let mut st = crate::server::test_state();
    st.sessions
        .push(crate::server::test_session("private", 40, 11, 9));
    register(&mut st, 1, Outbox::attach(socket).unwrap());
    st.render_ansi_clients();
    st.kill_session(0);
    assert!(st.clients.is_empty() && st.sessions.is_empty());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut messages = Vec::new();
        while let Ok(msg) = read_msg::<ServerMsg>(&mut peer) {
            messages.push(msg);
        }
        tx.send(messages).unwrap();
    });
    st.closing_ansi[0].drain();
    let messages = rx.recv_timeout(TIMEOUT).unwrap();
    assert!(
        matches!(messages.as_slice(), [ServerMsg::Output(frame), ServerMsg::Exit(reason)] if frame.contains("\x1b[2J") && !reason.is_empty())
    );
}

#[test]
fn expired_exit_cancels_a_blocked_socket_and_releases_the_writer() {
    use std::io::Read;
    let (socket, mut peer) = socket_pair();
    let released = Arc::downgrade(&socket);
    let outbox = Outbox::attach(socket).unwrap();
    outbox.push_frame("x".repeat(2 * MAX_CONTROL_BYTES));
    // Read just the length so cancellation races actual socket I/O, after serialization.
    let (started, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut length = [0; 4];
        peer.read_exact(&mut length).unwrap();
        started.send((u32::from_le_bytes(length), peer)).unwrap();
    });
    let (length, peer) = rx.recv_timeout(TIMEOUT).unwrap();
    assert!(length as usize >= 2 * MAX_CONTROL_BYTES);
    assert!(outbox.0.lock().frame);
    let mut st = crate::server::test_state();
    let mut client = test_client("private");
    client.sender = Box::new(outbox);
    st.exit_ansi_client(client, "closed".into());
    let mut closing = st.closing_ansi.pop().unwrap();
    closing.deadline = Instant::now();
    assert!(!closing.pending());
    drop(closing);
    wait_for(|| released.upgrade().is_none());
    drop(peer);
}
