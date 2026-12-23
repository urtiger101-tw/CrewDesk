//! API input must report a failed pane write, and must not hold the hub lock while it waits.
use super::*;
use crate::server::input_writer::QueuedWriter;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A pane that stops reading: each write blocks until the test drops the release sender.
struct Stuck {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl Write for Stuck {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let _ = self.started.send(());
        let _ = self.release.recv();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fixture(writer: impl Write + Send + 'static) -> Shared {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let pane = state.panes.get_mut(&9).unwrap();
    pane.writer = QueuedWriter::new(Box::new(writer)).unwrap();
    pane.agent = Some(AgentInfo {
        instance: 7,
        source: "test".into(),
        agent: "claude".into(),
        state: Status::Idle,
        message: None,
        seq: None,
        name: None,
        resume: Vec::new(),
    });
    Arc::new(Mutex::new(state))
}

fn inputs() -> Vec<Request> {
    vec![
        Request::PaneSendText {
            pane: 9,
            text: "x".into(),
        },
        Request::PaneSendKeys {
            pane: 9,
            keys: vec!["enter".into()],
        },
        Request::PaneRun {
            pane: 9,
            command: "echo hi".into(),
        },
        Request::AgentSendKeys {
            target: Target::Pane(9),
            keys: vec!["enter".into()],
        },
        Request::AgentPrompt {
            target: Target::Pane(9),
            text: "hello".into(),
            wait: None,
        },
    ]
}

#[test]
fn a_failed_pane_write_is_reported_by_every_api_input() {
    for request in inputs() {
        let shared = fixture(Broken);
        let name = format!("{request:?}");
        let reply = handle(&shared, request);
        assert!(
            matches!(&reply, Err(error) if error.code == "pane_input_failed"),
            "{name}: {reply:?}"
        );
    }
}

#[test]
fn a_slow_pane_is_waited_for_without_the_hub_lock_and_then_reported() {
    let (started, writing) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let shared = fixture(Stuck {
        started,
        release: gate,
    });
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || {
        handle(
            &worker_shared,
            Request::PaneSendText {
                pane: 9,
                text: "x".into(),
            },
        )
    });
    writing.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut free = false;
    let until = Instant::now() + Duration::from_millis(500);
    while !free && Instant::now() < until {
        free = shared.try_lock().is_ok();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(free, "the hub lock is held while the pane write is pending");
    assert!(
        !worker.is_finished(),
        "the reply was sent before the write finished"
    );
    let reply = worker.join().unwrap();
    assert!(
        matches!(&reply, Err(error) if error.code == "pane_input_failed"),
        "{reply:?}"
    );
    drop(release);
}
