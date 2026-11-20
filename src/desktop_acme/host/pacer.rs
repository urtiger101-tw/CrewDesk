//! Wakes the UI loop at a requested instant, for a repaint the host deferred (coalesced
//! drag-select motion). One lazily started thread: none exists until a repaint is deferred.
use super::Remote;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Pacer {
    requests: Option<Sender<Instant>>,
}

impl Pacer {
    /// Wake the UI loop at `at`, or at an earlier instant already requested. False when no
    /// wake can be scheduled; the caller must then repaint now instead of deferring.
    pub(super) fn wake_at(&mut self, at: Instant, remote: &Remote) -> bool {
        if let Some(requests) = &self.requests
            && requests.send(at).is_ok()
        {
            return true;
        }
        self.requests = None;
        let (requests, receiver) = channel();
        let remote = remote.clone();
        let spawned = std::thread::Builder::new()
            .name("crewdesk-frame-pacer".into())
            .spawn(move || run(&receiver, &remote));
        if spawned.is_err() || requests.send(at).is_err() {
            return false;
        }
        self.requests = Some(requests);
        true
    }
}

fn run(requests: &Receiver<Instant>, remote: &Remote) {
    // Ends when the host drops its sender.
    while let Ok(mut at) = requests.recv() {
        loop {
            let wait = at.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                break;
            }
            match requests.recv_timeout(wait) {
                Ok(next) => at = at.min(next),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        remote.wake();
    }
}
