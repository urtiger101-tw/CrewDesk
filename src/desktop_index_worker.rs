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
                handle.publish_snapshot(rows, index_state, snapshot.sources, snapshot.generation);
                first = false;
                wait = Duration::from_millis(if snapshot.scanning {
                    crate::desktop_sessions::BURST_MS
                } else {
                    crate::desktop_sessions::POLL_MS
                });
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

impl Drop for IndexWorker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.refresh.1.notify_all();
    }
}
