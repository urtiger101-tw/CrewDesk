//! Hub patch stream over the private native-grid socket: a client that negotiates `patch`
//! gets a Full, then patches against the frame it acknowledged; a client that does not gets
//! only Full transactions. Runs against a private daemon in a temporary home.
#![cfg(all(windows, target_arch = "x86_64"))]

mod common;

use crew::desktop_protocol::{
    self as grid, DeliveryStatus, GridClientMessage, GridError, GridHello, GridServerMessage,
    GridTarget, SnapshotBegin, SnapshotEnd, TransactionAssembler, TransactionKind,
};
use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MARKER: &str = "zq7";
const LIMIT: Duration = Duration::from_secs(90);

struct Fixture {
    root: PathBuf,
    socket: String,
    started: bool,
}

impl Fixture {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "crewdesk-grid-patch-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let socket = format!("crewdesk-grid-patch-{}-{stamp}.sock", std::process::id());
        Self {
            root,
            socket,
            started: false,
        }
    }

    fn command(&self) -> std::process::Command {
        let mut command = common::command(&self.root);
        command
            .current_dir(&self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREW_SOCKET", "crew-fake-original.sock")
            .env("CREW_STATE", self.root.join("forbidden-state.json"))
            .env("TMUXLIKE_SOCKET", "tmuxlike-fake-original.sock");
        command
    }

    fn start(&mut self) {
        fs::write(
            self.root.join("config.toml"),
            "persist = false\npane_utf8 = false\nagent_detection = false\nshell = 'powershell.exe -NoLogo -NoProfile'\n",
        )
        .unwrap();
        self.started = true;
        let output = self
            .command()
            .args(["workspace", "create", "grid-patch-fixture"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.started {
            let stopped = self.command().args(["server", "stop"]).output();
            if !stopped.is_ok_and(|output| output.status.success()) {
                eprintln!(
                    "private daemon cleanup failed; retaining {}",
                    self.root.display()
                );
                return;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::remove_dir_all(&self.root).is_err() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

struct Client {
    stream: Stream,
    epoch: String,
    capabilities: Vec<String>,
    assembler: TransactionAssembler,
    next_request: u64,
    input_seq: u64,
    text_request: u64,
    retype: bool,
}

/// One complete transaction as the hub wrote it.
struct Transaction {
    begin: SnapshotBegin,
    end: SnapshotEnd,
}

impl Client {
    fn attach(socket: &str, optional: &[&str]) -> Self {
        let name = socket.to_owned().to_ns_name::<GenericNamespaced>().unwrap();
        let mut stream = Stream::connect(name).unwrap();
        let hello = GridHello {
            required_capabilities: vec!["full".into()],
            optional_capabilities: optional.iter().map(|c| (*c).into()).collect(),
            ..GridHello::default()
        };
        grid::write_frame(
            &mut stream,
            &json!({"Hello":{"AttachGrid":hello}}),
            grid::MAX_FRAME_BYTES,
        )
        .unwrap();
        let envelope: Value = grid::read_frame(&mut stream, grid::MAX_FRAME_BYTES).unwrap();
        let welcome = match serde_json::from_value(envelope["Grid"].clone()).unwrap() {
            GridServerMessage::Welcome(welcome) => welcome,
            other => panic!("expected welcome: {other:?}"),
        };
        Self {
            stream,
            assembler: TransactionAssembler::new(welcome.daemon_epoch.clone(), welcome.limits)
                .unwrap(),
            epoch: welcome.daemon_epoch,
            capabilities: welcome.enabled_capabilities,
            next_request: 100,
            input_seq: 0,
            text_request: 0,
            retype: false,
        }
    }

    fn send(&mut self, message: GridClientMessage) {
        grid::write_frame(
            &mut self.stream,
            &json!({"Grid": message}),
            grid::MAX_FRAME_BYTES,
        )
        .unwrap();
    }

    fn receive(&mut self) -> GridServerMessage {
        let envelope: Value = grid::read_frame(&mut self.stream, grid::MAX_FRAME_BYTES).unwrap();
        serde_json::from_value(envelope["Grid"].clone()).unwrap()
    }

    fn request(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    /// The next complete transaction, applied to this client's assembler unless it belongs
    /// to `skip_stream` (one written before a resync was read). Not acknowledged.
    fn transaction(&mut self, skip_stream: Option<u64>) -> Transaction {
        let mut begin = None;
        loop {
            let message = self.receive();
            let stream = match &message {
                GridServerMessage::SnapshotBegin(b) => Some(b.stream_id),
                GridServerMessage::SnapshotChunk(c) => Some(c.stream_id),
                GridServerMessage::SnapshotEnd(e) => Some(e.stream_id),
                GridServerMessage::ResyncRequired(error) => panic!("unexpected resync: {error:?}"),
                GridServerMessage::Reply(reply) => {
                    self.note_reply(reply);
                    None
                }
                _ => None,
            };
            let Some(stream) = stream else { continue };
            if skip_stream == Some(stream) {
                continue;
            }
            match &message {
                GridServerMessage::SnapshotBegin(b) => begin = Some(b.clone()),
                GridServerMessage::SnapshotEnd(end) => {
                    let end = end.clone();
                    let applied = self.assembler.push(message).unwrap().unwrap();
                    assert_eq!((applied.stream_id, applied.seq), (end.stream_id, end.seq));
                    return Transaction {
                        begin: begin.expect("a transaction starts with its beginning"),
                        end,
                    };
                }
                _ => {}
            }
            assert!(self.assembler.push(message).unwrap().is_none());
        }
    }

    /// A typed marker can be refused when the pane was replaced (shell start-up resizes it);
    /// it is typed again against the next acknowledged frame.
    fn note_reply(&mut self, reply: &grid::GridReply) {
        if reply.request_id == self.text_request {
            self.retype = reply.status != DeliveryStatus::Delivered;
        } else {
            assert_eq!(reply.status, DeliveryStatus::Delivered, "{reply:?}");
        }
    }

    fn ack(&mut self, stream_id: u64, applied_seq: u64) {
        let request_id = self.request();
        self.send(GridClientMessage::Ack {
            request_id,
            stream_id,
            applied_seq,
        });
    }

    fn type_marker(&mut self) {
        let frame = &self.assembler.current().unwrap().frame;
        let pane = frame.active_pane.expect("the fixture has an active pane");
        let grid_epoch = frame
            .panes
            .iter()
            .find(|p| p.pane_id == pane)
            .unwrap()
            .grid_epoch;
        let target = GridTarget {
            daemon_epoch: self.epoch.clone(),
            pane_id: pane,
            grid_epoch,
        };
        self.input_seq += 1;
        self.retype = false;
        let request_id = self.request();
        self.text_request = request_id;
        let input_seq = self.input_seq;
        self.send(GridClientMessage::TextCommit {
            request_id,
            target,
            input_seq,
            text: MARKER.into(),
        });
    }

    fn shows_marker(&self) -> bool {
        self.assembler
            .current()
            .unwrap()
            .frame
            .panes
            .iter()
            .any(|pane| {
                pane.row_data.iter().any(|row| {
                    row.cells
                        .iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>()
                        .contains(MARKER)
                })
            })
    }

    fn cells(&self) -> u64 {
        let frame = &self.assembler.current().unwrap().frame;
        frame
            .panes
            .iter()
            .map(|pane| u64::from(pane.rows) * u64::from(pane.cols))
            .sum()
    }
}

/// Runs `body` on its own thread so a hub that stops answering fails the test instead of
/// hanging it; the fixture (and its private daemon) is cleaned up on this thread either way.
fn bounded(body: impl FnOnce() + Send + 'static) {
    let (done, finished) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        body();
        let _ = done.send(());
    });
    match finished.recv_timeout(LIMIT) {
        Ok(()) => worker.join().unwrap(),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            if let Err(panic) = worker.join() {
                std::panic::resume_unwind(panic);
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("the hub stopped answering"),
    }
}

fn is_full(begin: &SnapshotBegin) -> bool {
    begin.kind == TransactionKind::Full && begin.seq == 1 && begin.base_seq.is_none()
}

#[test]
fn negotiated_patches_follow_the_acknowledged_frame_and_resync_restarts_with_a_full() {
    let mut fixture = Fixture::new();
    fixture.start();
    let socket = fixture.socket.clone();
    bounded(move || {
        let mut client = Client::attach(&socket, &["text", "patch"]);
        assert!(client.capabilities.iter().any(|c| c == "patch"));
        let first = client.transaction(None);
        assert!(is_full(&first.begin), "the first transaction is a Full");
        let stream = first.begin.stream_id;
        client.ack(stream, 1);
        client.type_marker();

        let mut seq = 1;
        let mut wrong_ack_checked = false;
        loop {
            let next = client.transaction(None);
            assert_eq!(next.begin.kind, TransactionKind::Patch);
            assert_eq!(next.begin.stream_id, stream, "a patch stays on its stream");
            assert_eq!(next.begin.seq, seq + 1);
            assert_eq!(
                next.begin.base_seq,
                Some(seq),
                "based on the acknowledged frame"
            );
            seq = next.begin.seq;
            if !wrong_ack_checked {
                // An acknowledgement of a sequence the hub never sent is refused and the
                // pending transaction stays pending.
                let request_id = client.request();
                client.send(GridClientMessage::Ack {
                    request_id,
                    stream_id: stream,
                    applied_seq: seq + 5,
                });
                loop {
                    match client.receive() {
                        GridServerMessage::Reply(reply) if reply.request_id == request_id => {
                            assert_eq!(reply.status, DeliveryStatus::Rejected);
                            assert_eq!(reply.error, Some(GridError::WrongSequence));
                            break;
                        }
                        GridServerMessage::Reply(reply) => client.note_reply(&reply),
                        other => panic!("expected the rejection: {other:?}"),
                    }
                }
                wrong_ack_checked = true;
            }
            client.ack(stream, seq);
            if client.retype {
                client.type_marker();
            }
            if client.shows_marker() {
                assert!(
                    next.end.cells < client.cells(),
                    "a few typed cells travel as a patch, not as the whole grid"
                );
                break;
            }
        }

        let request_id = client.request();
        client.send(GridClientMessage::Resync {
            request_id,
            last_applied_seq: Some(seq),
            reason: GridError::WrongBase,
        });
        let full = client.transaction(Some(stream));
        assert!(is_full(&full.begin), "a resync restarts with a Full");
        assert!(full.begin.stream_id > stream, "on a new stream");
        client.ack(full.begin.stream_id, 1);
        client.send(GridClientMessage::Detach { request_id: 1 });
    });
}

#[test]
fn a_client_without_the_patch_capability_gets_only_full_transactions() {
    let mut fixture = Fixture::new();
    fixture.start();
    let socket = fixture.socket.clone();
    bounded(move || {
        let mut client = Client::attach(&socket, &["text"]);
        assert!(!client.capabilities.iter().any(|c| c == "patch"));
        let mut previous = client.transaction(None);
        assert!(is_full(&previous.begin));
        client.ack(previous.begin.stream_id, 1);
        client.type_marker();
        loop {
            let next = client.transaction(None);
            assert!(is_full(&next.begin), "only Full transactions");
            assert!(next.begin.stream_id > previous.begin.stream_id);
            client.ack(next.begin.stream_id, 1);
            if client.retype {
                client.type_marker();
            }
            let done = client.shows_marker();
            previous = next;
            if done {
                break;
            }
        }
        client.send(GridClientMessage::Detach { request_id: 1 });
    });
}
