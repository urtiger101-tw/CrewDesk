//! One cancellable metadata worker; unchanged visible rows never wake the GUI.
use crate::desktop_backend::{SessionEntry, SessionsHandle};
use crate::desktop_model::SessionIndexState;
use crate::desktop_sessions::{RefreshRequest, SessionConfig, SessionService, SystemClock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

struct Stop(Arc<AtomicBool>);
impl crewdesk_sessions::Cancel for Stop {
    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) struct IndexWorker {
    stopped: Arc<AtomicBool>,
    refresh: Arc<(Mutex<bool>, Condvar)>,
}

impl IndexWorker {
    pub(crate) fn start(handle: SessionsHandle) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        let refresh = Arc::new((Mutex::new(true), Condvar::new()));
        let cancel = Stop(stopped.clone());
        let trigger = refresh.clone();
        std::thread::spawn(move || {
            let config = match SessionConfig::from_environment() {
                Ok(config) => config,
                Err(_) => {
                    handle.publish_index(Vec::new(), SessionIndexState::Unavailable);
                    return;
                }
            };
            let clock = SystemClock::default();
            let mut service = SessionService::new(config);
            let mut first = true;
            let mut wait = Duration::ZERO;
            let mut last_rows: Option<Vec<crate::desktop_sessions::SessionRow>> = None;
            loop {
                let (lock, signal) = &*trigger;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let (mut guard, _) = signal
                    .wait_timeout_while(guard, wait, |requested| {
                        !*requested && !crewdesk_sessions::Cancel::cancelled(&cancel)
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if crewdesk_sessions::Cancel::cancelled(&cancel) {
                    break;
                }
                let forced = *guard;
                *guard = false;
                drop(guard);
                let snapshot = service.refresh(
                    RefreshRequest {
                        force: forced,
                        privacy: false,
                    },
                    &clock,
                    &cancel,
                );
                let index_state = if snapshot.scanning && (first || forced) {
                    SessionIndexState::Scanning
                } else if snapshot.rows.is_empty() && !snapshot.diagnostics.is_empty() {
                    SessionIndexState::Unavailable
                } else if snapshot.partial {
                    SessionIndexState::Partial
                } else {
                    SessionIndexState::Ready
                };
                let rows = snapshot
                    .rows
                    .into_iter()
                    .map(|row| SessionEntry { row })
                    .collect();
                let rows: Vec<SessionEntry> = rows;
                let summary: Vec<_> = rows.iter().map(|entry| entry.row.clone()).collect();
                handle.publish_snapshot(rows, index_state, snapshot.sources, snapshot.generation);
                first = false;
                wait = if snapshot.scanning {
                    Duration::from_millis(crate::desktop_sessions::BURST_MS)
                } else {
                    // A complete walk that changed nothing doubles the next wait (up to
                    // IDLE_MAX); any change or an explicit refresh returns to POLL_MS. An
                    // idle machine then re-walks the stores every two minutes, not every
                    // ten seconds.
                    let quiet = !forced && last_rows.as_ref() == Some(&summary);
                    last_rows = Some(summary);
                    next_poll(quiet, wait)
                };
            }
        });
        Self { stopped, refresh }
    }

    pub(crate) fn refresh_callback(&self) -> Arc<dyn Fn() + Send + Sync> {
        let refresh = self.refresh.clone();
        Arc::new(move || {
            *refresh.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
            refresh.1.notify_one();
        })
    }
}

/// Longest wait between idle walks of the conversation stores.
const IDLE_MAX: Duration = Duration::from_secs(120);

/// The wait after a complete walk: back off while nothing changes.
fn next_poll(quiet: bool, previous: Duration) -> Duration {
    let base = Duration::from_millis(crate::desktop_sessions::POLL_MS);
    if quiet {
        previous.max(base).saturating_mul(2).min(IDLE_MAX)
    } else {
        base
    }
}

impl Drop for IndexWorker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.refresh.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_walks_back_off_to_two_minutes_and_reset_on_change() {
        let base = Duration::from_millis(crate::desktop_sessions::POLL_MS);
        assert_eq!(next_poll(false, Duration::ZERO), base);
        let mut wait = Duration::from_millis(crate::desktop_sessions::BURST_MS);
        let mut seen = Vec::new();
        for _ in 0..6 {
            wait = next_poll(true, wait);
            seen.push(wait.as_secs());
        }
        assert_eq!(seen, [20, 40, 80, 120, 120, 120]);
        assert_eq!(next_poll(false, wait), base, "a change polls quickly again");
    }
}
