//! A window keeps every hub connected and presents only the active hub's state.
use crate::desktop_backend::{Backend, HubTarget};
use crate::desktop_model::{
    ConnectionState, DesktopBackend, GuiAction, GuiState, HubInfo, HubRestartStatus,
};
use crate::remote::store::{self, MachineKind};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

mod restart;

/// First wait before reconnecting a dropped local connection.
const RECONNECT_BASE: Duration = Duration::from_secs(1);
/// Longest wait between reconnection attempts.
const RECONNECT_MAX: Duration = Duration::from_secs(15);
/// A connection that stayed up this long resets the wait to `RECONNECT_BASE`. A hub that
/// drops every new connection right away therefore backs off instead of looping hot.
const RECONNECT_STABLE: Duration = Duration::from_secs(30);

/// Automatic reconnection of the local hub connection.
struct Reconnect {
    /// Wait before the next attempt.
    delay: Duration,
    /// When the scheduled attempt is due; `None` when none is scheduled.
    due: Option<Instant>,
    /// When the current connection reached `Connected`.
    connected_since: Option<Instant>,
}

impl Default for Reconnect {
    fn default() -> Self {
        Self {
            delay: RECONNECT_BASE,
            due: None,
            connected_since: None,
        }
    }
}

/// What the reconnection loop does on one poll.
#[derive(Debug, PartialEq, Eq)]
enum ReconnectStep {
    Idle,
    /// Wake the window after this wait so the attempt runs on time.
    Schedule(Duration),
    Attempt,
}

impl Reconnect {
    fn step(&mut self, connection: ConnectionState, blocked: bool, now: Instant) -> ReconnectStep {
        match connection {
            ConnectionState::Connected => {
                self.connected_since.get_or_insert(now);
                self.due = None;
                return ReconnectStep::Idle;
            }
            // An attempt (or the first connection) is still in flight.
            ConnectionState::Connecting => return ReconnectStep::Idle,
            ConnectionState::Disconnected | ConnectionState::Unavailable => {}
        }
        if let Some(since) = self.connected_since.take()
            && now.saturating_duration_since(since) >= RECONNECT_STABLE
        {
            self.delay = RECONNECT_BASE;
        }
        if blocked {
            self.due = None;
            return ReconnectStep::Idle;
        }
        match self.due {
            None => {
                self.due = Some(now + self.delay);
                ReconnectStep::Schedule(self.delay)
            }
            Some(due) if now < due => ReconnectStep::Idle,
            Some(_) => {
                self.due = None;
                self.delay = (self.delay * 2).min(RECONNECT_MAX);
                ReconnectStep::Attempt
            }
        }
    }
}

struct Entry {
    info: HubInfo,
    target: HubTarget,
    backend: Option<Box<dyn DesktopBackend>>,
    state: GuiState,
    profiles_requested: bool,
    /// Profile and account names from the hub; an older hub without accounts yields none.
    profiles: Option<mpsc::Receiver<(Vec<String>, Vec<String>)>>,
}

pub struct HubSet {
    entries: Vec<Entry>,
    active: String,
    changed: bool,
    repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    index: Option<crate::desktop_index_worker::IndexWorker>,
    restart: Option<(String, mpsc::Receiver<restart::Outcome>)>,
    awaiting_frame: Option<(String, Instant, bool)>,
    restart_status: HubRestartStatus,
    uncertain_epoch: Option<String>,
    reconnect: Reconnect,
}

impl HubSet {
    pub fn with_local(mut backend: Backend) -> Self {
        let index = crate::desktop_index_worker::IndexWorker::start(backend.sessions_handle());
        backend.set_session_refresh_callback(index.refresh_callback());
        let mut hubs = Self {
            entries: vec![Entry {
                info: HubInfo {
                    id: "local".into(),
                    label: "Local".into(),
                    lan: false,
                    connection: ConnectionState::Connecting,
                    profiles: Vec::new(),
                    accounts: Vec::new(),
                },
                target: HubTarget::Local,
                backend: Some(Box::new(backend)),
                state: GuiState::default(),
                profiles_requested: false,
                profiles: None,
            }],
            active: "local".into(),
            changed: true,
            repaint: None,
            index: Some(index),
            restart: None,
            awaiting_frame: None,
            restart_status: HubRestartStatus::Idle,
            uncertain_epoch: None,
            reconnect: Reconnect::default(),
        };
        if let Err(error) = hubs.refresh() {
            hubs.entries[0].state.notice = Some(error);
        }
        hubs
    }

    fn refresh(&mut self) -> Result<(), String> {
        let catalog = store::path()
            .and_then(|path| store::load(&path))
            .map_err(|e| e.to_string())?;
        let mut old = std::mem::take(&mut self.entries);
        let local = old.remove(0);
        self.entries.push(local);
        for machine in catalog
            .machines
            .into_iter()
            .filter(|m| m.enabled && m.kind == MachineKind::Lan)
        {
            let mut entry = if let Some(index) = old.iter().position(|e| e.info.id == machine.id) {
                old.remove(index)
            } else {
                Entry {
                    info: HubInfo {
                        id: machine.id.clone(),
                        label: machine.label.clone(),
                        lan: true,
                        connection: ConnectionState::Connecting,
                        profiles: Vec::new(),
                        accounts: Vec::new(),
                    },
                    target: HubTarget::Lan {
                        machine_id: machine.id.clone(),
                    },
                    backend: None,
                    state: GuiState::default(),
                    profiles_requested: false,
                    profiles: None,
                }
            };
            entry.info.label = machine.label;
            if entry.backend.is_none()
                || matches!(
                    entry.state.connection,
                    ConnectionState::Disconnected | ConnectionState::Unavailable
                )
            {
                match Backend::with_target(entry.target.clone(), None) {
                    Ok(mut backend) => {
                        if let Some(callback) = &self.repaint {
                            backend.set_repaint_callback(callback.clone());
                        }
                        entry.backend = Some(Box::new(backend));
                        entry.state = GuiState::default();
                    }
                    Err(_) => {
                        entry.state.connection = ConnectionState::Unavailable;
                    }
                }
            }
            entry.profiles_requested = false;
            entry.profiles = None;
            self.entries.push(entry);
        }
        self.entries[0].profiles_requested = false;
        self.entries[0].profiles = None;
        if !self.entries.iter().any(|e| e.info.id == self.active) {
            self.active = "local".into();
        }
        self.changed = true;
        if let Some(callback) = &self.repaint {
            callback();
        }
        Ok(())
    }

    /// Make `backend` the local hub connection, carrying the recent-session rows over so the
    /// sidebar does not empty while the new connection starts.
    fn install_local(&mut self, mut backend: Backend) {
        let previous = &self.entries[0].state;
        backend.sessions_handle().publish_snapshot(
            previous
                .recent
                .iter()
                .cloned()
                .map(|row| crate::desktop_backend::SessionEntry { row })
                .collect(),
            previous.session_index,
            previous.session_sources.clone(),
            0,
        );
        let index = crate::desktop_index_worker::IndexWorker::start(backend.sessions_handle());
        backend.set_session_refresh_callback(index.refresh_callback());
        if let Some(callback) = &self.repaint {
            backend.set_repaint_callback(callback.clone());
        }
        self.index = Some(index);
        self.entries[0].backend = Some(Box::new(backend));
        self.entries[0].state.connection = ConnectionState::Connecting;
        self.changed = true;
    }

    /// Repaint the window after `delay`, so a poll runs even when nothing else happens.
    fn wake_after(&self, delay: Duration) {
        let repaint = self.repaint.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            if let Some(callback) = repaint {
                callback();
            }
        });
    }

    /// Reconnect a dropped local connection with backoff. A restart owns the connection
    /// while it runs, so no attempt is made then.
    fn reconnect_local(&mut self, now: Instant) {
        let blocked = self.restart.is_some()
            || self.awaiting_frame.is_some()
            || matches!(self.restart_status, HubRestartStatus::Restarting);
        let connection = self.entries[0].state.connection;
        let mut step = self.reconnect.step(connection, blocked, now);
        if step == ReconnectStep::Attempt {
            match Backend::reconnect_local() {
                Ok(backend) => {
                    self.install_local(backend);
                    return;
                }
                // Nothing was started; schedule the next attempt right away.
                Err(_) => step = self.reconnect.step(connection, blocked, now),
            }
        }
        if let ReconnectStep::Schedule(delay) = step {
            self.entries[0].state.notice = Some(format!(
                "Desktop connection lost; reconnecting in {} s",
                delay.as_secs()
            ));
            self.changed = true;
            self.wake_after(delay);
        }
    }

    fn request_profiles(entry: &mut Entry, repaint: Option<Arc<dyn Fn() + Send + Sync>>) {
        entry.profiles_requested = true;
        let target = entry.target.clone();
        let (tx, rx) = mpsc::channel();
        entry.profiles = Some(rx);
        let _ = std::thread::Builder::new()
            .name("crewdesk-hub-profiles".into())
            .spawn(move || {
                let list =
                    |request: crate::api::Request, key: &str| -> anyhow::Result<Vec<String>> {
                        let value = match &target {
                            HubTarget::Local => match crate::client::request(request)
                                .map_err(|e| anyhow::anyhow!(e.message))?
                            {
                                crate::api::Reply::Json(value) => value,
                                _ => anyhow::bail!("invalid {key} list"),
                            },
                            HubTarget::Lan { machine_id } => {
                                let catalog = store::load(&store::path()?)?;
                                let machine = catalog.select(machine_id, true)?;
                                crate::net::client::remote(
                                    machine,
                                    &request,
                                    std::time::Duration::from_secs(5),
                                    None,
                                )?
                            }
                        };
                        #[derive(serde::Deserialize)]
                        struct Named {
                            name: String,
                        }
                        let rows: Vec<Named> = serde_json::from_value(
                            value
                                .get(key)
                                .cloned()
                                .ok_or_else(|| anyhow::anyhow!("missing {key}"))?,
                        )?;
                        if rows.len() > 256 {
                            anyhow::bail!("{key} list exceeds limit");
                        }
                        let mut names = Vec::new();
                        for row in rows {
                            // Profile and account names share one rule.
                            if !crate::profile::valid_name(&row.name) {
                                anyhow::bail!("invalid remote {key} name");
                            }
                            names.push(row.name);
                        }
                        names.sort();
                        names.dedup();
                        Ok(names)
                    };
                let result = (
                    list(crate::api::Request::ProfileList, "profiles").unwrap_or_default(),
                    list(crate::api::Request::AccountList, "accounts").unwrap_or_default(),
                );
                let _ = tx.send(result);
                if let Some(callback) = repaint {
                    callback();
                }
            });
    }
}

impl DesktopBackend for HubSet {
    fn poll(&mut self) -> Option<GuiState> {
        if let Some((epoch, rx)) = &self.restart {
            match rx.try_recv() {
                Ok(restart::Outcome::Started(backend)) => {
                    let epoch = epoch.clone();
                    self.install_local(backend);
                    self.awaiting_frame =
                        Some((epoch, Instant::now() + Duration::from_secs(15), false));
                    self.wake_after(Duration::from_secs(15));
                    self.restart = None;
                }
                Ok(restart::Outcome::Failed { message, uncertain }) => {
                    if uncertain {
                        self.uncertain_epoch = Some(epoch.clone());
                    }
                    self.restart_status = HubRestartStatus::Failed(format!(
                        "{message}. Close and reopen the CrewDesk window to reconnect; if the Hub is still stopping, wait and try again"
                    ));
                    self.restart = None;
                    self.changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.uncertain_epoch = Some(epoch.clone());
                    self.restart_status = HubRestartStatus::Failed(
                        "Restart worker stopped unexpectedly; close and reopen the CrewDesk window to reconnect"
                            .into(),
                    );
                    self.restart = None;
                    self.changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        for entry in &mut self.entries {
            if let Some(state) = entry.backend.as_mut().and_then(|b| b.poll()) {
                entry.state = state;
                self.changed = true;
            }
            entry.info.connection = entry.state.connection;
            if entry.state.connection != ConnectionState::Connected {
                if !entry.info.profiles.is_empty() || !entry.info.accounts.is_empty() {
                    self.changed = true;
                }
                entry.info.profiles.clear();
                entry.info.accounts.clear();
                entry.profiles_requested = false;
                entry.profiles = None;
                continue;
            }
            if !entry.profiles_requested {
                Self::request_profiles(entry, self.repaint.clone());
            }
            if let Some(rx) = &entry.profiles {
                match rx.try_recv() {
                    Ok((profiles, accounts)) => {
                        entry.info.profiles = profiles;
                        entry.info.accounts = accounts;
                        entry.profiles = None;
                        self.changed = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        entry.profiles = None;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        self.reconnect_local(Instant::now());
        if let Some((epoch, deadline, timed_out)) = &mut self.awaiting_frame {
            let local = &self.entries[0].state;
            if local.connection == ConnectionState::Connected
                && local.frame.as_ref().is_some_and(|frame| {
                    !frame.daemon_epoch.is_empty() && frame.daemon_epoch != *epoch
                })
            {
                self.restart_status = HubRestartStatus::Completed;
                self.awaiting_frame = None;
                self.changed = true;
            } else if matches!(
                local.connection,
                ConnectionState::Disconnected | ConnectionState::Unavailable
            ) {
                self.restart_status = HubRestartStatus::Failed("The new Hub connection failed; close and reopen the CrewDesk window to reconnect".into());
                self.awaiting_frame = None;
                self.changed = true;
            } else if !*timed_out && Instant::now() >= *deadline {
                self.restart_status = HubRestartStatus::Failed("The new Hub did not provide a fresh desktop frame in time; close and reopen the CrewDesk window if it remains disconnected".into());
                *timed_out = true;
                self.changed = true;
            }
        }
        if !self.changed {
            return None;
        }
        self.changed = false;
        let entry = self.entries.iter().find(|e| e.info.id == self.active)?;
        let mut state = entry.state.clone();
        state.hubs = self.entries.iter().map(|e| e.info.clone()).collect();
        state.active_hub = self.active.clone();
        state.hub_restart = self.restart_status.clone();
        Some(state)
    }

    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        match action {
            GuiAction::RestartHub { expected_epoch } => {
                if self.active != "local" {
                    return Err("Only the local Hub can be restarted".into());
                }
                if matches!(self.restart_status, HubRestartStatus::Restarting)
                    || self.restart.is_some()
                    || self.awaiting_frame.is_some()
                {
                    return Err("Hub restart is already in progress".into());
                }
                if self.uncertain_epoch.as_deref() == Some(expected_epoch.as_str()) {
                    return Err(
                        "The previous stop outcome is unknown; check the Hub before trying again"
                            .into(),
                    );
                }
                let local = &self.entries[0].state;
                if local.connection != ConnectionState::Connected
                    || expected_epoch.is_empty()
                    || local
                        .frame
                        .as_ref()
                        .is_none_or(|frame| frame.daemon_epoch != expected_epoch)
                {
                    return Err(
                        "The local Hub changed or disconnected; open the confirmation again".into(),
                    );
                }
                self.restart = Some((
                    expected_epoch.clone(),
                    restart::start(expected_epoch, self.repaint.clone())?,
                ));
                self.restart_status = HubRestartStatus::Restarting;
                self.changed = true;
                if let Some(callback) = &self.repaint {
                    callback();
                }
                Ok(())
            }
            GuiAction::SwitchHub { hub } => {
                if !self.entries.iter().any(|e| e.info.id == hub) {
                    return Err("Unknown hub".into());
                }
                self.active = hub;
                self.changed = true;
                if let Some(callback) = &self.repaint {
                    callback();
                }
                Ok(())
            }
            GuiAction::RefreshHubs => self.refresh(),
            action
                if self.active == "local"
                    && (matches!(self.restart_status, HubRestartStatus::Restarting)
                        || self.awaiting_frame.is_some()) =>
            {
                if matches!(action, GuiAction::RefreshSessions) {
                    if let Some(index) = &self.index {
                        (index.refresh_callback())();
                    }
                    Ok(())
                } else {
                    Err("Local Hub restart is in progress".into())
                }
            }
            action => self
                .entries
                .iter_mut()
                .find(|e| e.info.id == self.active)
                .and_then(|e| e.backend.as_mut())
                .ok_or_else(|| "Desktop connection unavailable".to_owned())?
                .send(action),
        }
    }

    fn set_repaint_callback(&mut self, callback: Arc<dyn Fn() + Send + Sync>) {
        self.repaint = Some(callback.clone());
        for entry in &mut self.entries {
            if let Some(backend) = &mut entry.backend {
                backend.set_repaint_callback(callback.clone());
            }
        }
        if self.changed {
            callback();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    struct Fake {
        next: Arc<Mutex<Option<GuiState>>>,
        polls: Arc<AtomicUsize>,
        sent: Arc<AtomicUsize>,
    }
    impl DesktopBackend for Fake {
        fn poll(&mut self) -> Option<GuiState> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            self.next.lock().unwrap().take()
        }
        fn send(&mut self, _: GuiAction) -> Result<(), String> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn polls_all_hubs_preserves_cached_frames_and_routes_only_to_active() {
        let polls = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
        let sent = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
        let next = [
            Arc::new(Mutex::new(Some(GuiState {
                connection: ConnectionState::Connected,
                notice: Some("local state".into()),
                ..Default::default()
            }))),
            Arc::new(Mutex::new(Some(GuiState {
                connection: ConnectionState::Connected,
                notice: Some("remote state".into()),
                ..Default::default()
            }))),
        ];
        let entries = ["local", "m1"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| Entry {
                info: HubInfo {
                    id: id.into(),
                    label: id.into(),
                    lan: i != 0,
                    connection: ConnectionState::Connecting,
                    profiles: Vec::new(),
                    accounts: Vec::new(),
                },
                target: if i == 0 {
                    HubTarget::Local
                } else {
                    HubTarget::Lan {
                        machine_id: id.into(),
                    }
                },
                backend: Some(Box::new(Fake {
                    next: next[i].clone(),
                    polls: polls[i].clone(),
                    sent: sent[i].clone(),
                }) as Box<dyn DesktopBackend>),
                state: GuiState::default(),
                profiles_requested: true,
                profiles: None,
            })
            .collect();
        let mut hubs = HubSet {
            entries,
            active: "local".into(),
            changed: true,
            repaint: None,
            index: None,
            restart: None,
            awaiting_frame: None,
            restart_status: HubRestartStatus::Idle,
            uncertain_epoch: None,
            reconnect: Reconnect::default(),
        };
        let local = hubs.poll().unwrap();
        assert_eq!(local.active_hub, "local");
        assert_eq!(local.hubs.len(), 2);
        assert!(polls.iter().all(|n| n.load(Ordering::SeqCst) == 1));
        assert!(
            hubs.send(GuiAction::SwitchHub {
                hub: "missing".into()
            })
            .is_err()
        );
        hubs.send(GuiAction::SwitchHub { hub: "m1".into() })
            .unwrap();
        let remote = hubs.poll().unwrap();
        assert_eq!(remote.active_hub, "m1");
        assert_eq!(remote.notice.as_deref(), Some("remote state"));
        hubs.send(GuiAction::NewPane).unwrap();
        assert_eq!(sent[0].load(Ordering::SeqCst), 0);
        assert_eq!(sent[1].load(Ordering::SeqCst), 1);
        *next[1].lock().unwrap() = Some(GuiState {
            connection: ConnectionState::Disconnected,
            ..Default::default()
        });
        assert_eq!(
            hubs.poll().unwrap().connection,
            ConnectionState::Disconnected
        );
        hubs.send(GuiAction::SwitchHub {
            hub: "local".into(),
        })
        .unwrap();
        let local = hubs.poll().unwrap();
        assert_eq!(local.connection, ConnectionState::Connected);
        assert_eq!(local.notice.as_deref(), Some("local state"));
    }

    #[test]
    fn restart_rejects_remote_stale_and_duplicate_without_sending() {
        let sent = Arc::new(AtomicUsize::new(0));
        let make_entry = |id: &str, lan: bool| Entry {
            info: HubInfo {
                id: id.into(),
                label: id.into(),
                lan,
                connection: ConnectionState::Connected,
                profiles: Vec::new(),
                accounts: Vec::new(),
            },
            target: if lan {
                HubTarget::Lan {
                    machine_id: id.into(),
                }
            } else {
                HubTarget::Local
            },
            backend: Some(Box::new(Fake {
                next: Arc::new(Mutex::new(None)),
                polls: Arc::new(AtomicUsize::new(0)),
                sent: sent.clone(),
            })),
            state: GuiState {
                connection: ConnectionState::Connected,
                frame: Some(Arc::new(crate::desktop_protocol::GridFrame {
                    daemon_epoch: "current".into(),
                    view_revision: 1,
                    viewport: crate::desktop_protocol::Viewport { cols: 80, rows: 24 },
                    workspaces: vec![],
                    tabs: vec![],
                    pane_metadata: vec![],
                    active_workspace: None,
                    active_tab: None,
                    active_pane: None,
                    focus: Default::default(),
                    layouts: vec![],
                    panes: vec![],
                })),
                ..Default::default()
            },
            profiles_requested: true,
            profiles: None,
        };
        let mut hubs = HubSet {
            entries: vec![make_entry("local", false), make_entry("remote", true)],
            active: "remote".into(),
            changed: false,
            repaint: None,
            index: None,
            restart: None,
            awaiting_frame: None,
            restart_status: HubRestartStatus::Idle,
            uncertain_epoch: None,
            reconnect: Reconnect::default(),
        };
        let action = || GuiAction::RestartHub {
            expected_epoch: "current".into(),
        };
        assert!(hubs.send(action()).is_err());
        hubs.active = "local".into();
        assert!(
            hubs.send(GuiAction::RestartHub {
                expected_epoch: "stale".into()
            })
            .is_err()
        );
        hubs.restart_status = HubRestartStatus::Restarting;
        assert!(hubs.send(action()).is_err());
        assert!(hubs.send(GuiAction::NewPane).is_err());
        hubs.awaiting_frame = Some((
            "current".into(),
            Instant::now() + Duration::from_secs(1),
            false,
        ));
        hubs.changed = true;
        assert_eq!(
            hubs.poll().unwrap().hub_restart,
            HubRestartStatus::Restarting
        );
        Arc::make_mut(hubs.entries[0].state.frame.as_mut().unwrap()).daemon_epoch = "new".into();
        assert_eq!(
            hubs.poll().unwrap().hub_restart,
            HubRestartStatus::Completed
        );
        hubs.awaiting_frame = Some(("new".into(), Instant::now(), false));
        hubs.restart_status = HubRestartStatus::Restarting;
        assert!(matches!(
            hubs.poll().unwrap().hub_restart,
            HubRestartStatus::Failed(_)
        ));
        assert!(hubs.send(GuiAction::NewPane).is_err());
        Arc::make_mut(hubs.entries[0].state.frame.as_mut().unwrap()).daemon_epoch = "later".into();
        hubs.changed = true;
        assert_eq!(
            hubs.poll().unwrap().hub_restart,
            HubRestartStatus::Completed
        );
        hubs.restart_status = HubRestartStatus::Failed("unknown".into());
        hubs.uncertain_epoch = Some("current".into());
        assert!(hubs.send(action()).is_err());
        assert_eq!(sent.load(Ordering::SeqCst), 0);
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Retries are capped and a brief reconnect does not reset the delay
        /// (5e14dfe).
        #[test]
        fn prop_desktop_reconnect_waits_for_a_stable_connection(
            failures in 1u32..12,
            uptime in 0u64..65,
        ) {
            use ConnectionState::{Connected, Disconnected};
            let mut r = Reconnect::default();
            let mut now = Instant::now();
            for failure in 0..failures {
                let delay = Duration::from_secs(2u64.pow(failure).min(15));
                prop_assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Schedule(delay));
                prop_assert_eq!(r.step(Disconnected, false, now + delay - Duration::from_millis(1)), ReconnectStep::Idle);
                now += delay;
                prop_assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Attempt);
            }
            prop_assert_eq!(r.step(Connected, false, now), ReconnectStep::Idle);
            now += Duration::from_secs(uptime);
            let delay = if uptime >= 30 { 1 } else { 2u64.pow(failures).min(15) };
            prop_assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Schedule(Duration::from_secs(delay)));
        }
    }

    #[test]
    fn reconnect_waits_then_attempts_with_doubling_capped_backoff() {
        use ConnectionState::{Connecting, Disconnected, Unavailable};
        let start = Instant::now();
        let mut r = Reconnect::default();
        assert_eq!(
            r.step(Disconnected, false, start),
            ReconnectStep::Schedule(Duration::from_secs(1))
        );
        // Polls before the due time do nothing and schedule no second wake.
        assert_eq!(
            r.step(Disconnected, false, start + Duration::from_millis(500)),
            ReconnectStep::Idle
        );
        let mut now = start + Duration::from_secs(1);
        assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Attempt);
        // The attempt is in flight until its connection settles.
        assert_eq!(r.step(Connecting, false, now), ReconnectStep::Idle);
        let mut waits = Vec::new();
        for _ in 0..6 {
            let ReconnectStep::Schedule(wait) = r.step(Unavailable, false, now) else {
                panic!("a failed attempt schedules the next one");
            };
            waits.push(wait.as_secs());
            now += wait;
            assert_eq!(r.step(Unavailable, false, now), ReconnectStep::Attempt);
        }
        assert_eq!(waits, [2, 4, 8, 15, 15, 15]);
    }

    #[test]
    fn reconnect_resets_backoff_only_after_a_stable_connection() {
        use ConnectionState::{Connected, Disconnected};
        let mut now = Instant::now();
        let mut r = Reconnect::default();
        // Drive the wait up to 4 s.
        for _ in 0..2 {
            let ReconnectStep::Schedule(wait) = r.step(Disconnected, false, now) else {
                panic!("expected a schedule");
            };
            now += wait;
            assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Attempt);
        }
        // A connection that drops right away keeps the longer wait: no hot loop.
        assert_eq!(r.step(Connected, false, now), ReconnectStep::Idle);
        now += Duration::from_secs(5);
        assert_eq!(
            r.step(Disconnected, false, now),
            ReconnectStep::Schedule(Duration::from_secs(4))
        );
        now += Duration::from_secs(4);
        assert_eq!(r.step(Disconnected, false, now), ReconnectStep::Attempt);
        // One that stayed up resets it.
        assert_eq!(r.step(Connected, false, now), ReconnectStep::Idle);
        now += RECONNECT_STABLE;
        assert_eq!(
            r.step(Disconnected, false, now),
            ReconnectStep::Schedule(RECONNECT_BASE)
        );
    }

    #[test]
    fn reconnect_stands_down_while_a_restart_owns_the_connection() {
        let now = Instant::now();
        let mut r = Reconnect::default();
        assert!(matches!(
            r.step(ConnectionState::Disconnected, false, now),
            ReconnectStep::Schedule(_)
        ));
        // A restart cancels the scheduled attempt...
        let later = now + Duration::from_secs(5);
        assert_eq!(
            r.step(ConnectionState::Disconnected, true, later),
            ReconnectStep::Idle
        );
        assert_eq!(r.due, None);
        // ...and once it is over, the loop schedules afresh instead of firing at once.
        assert!(matches!(
            r.step(ConnectionState::Disconnected, false, later),
            ReconnectStep::Schedule(_)
        ));
    }

    #[test]
    fn dropped_local_connection_shows_a_reconnect_notice() {
        let next = Arc::new(Mutex::new(Some(GuiState {
            connection: ConnectionState::Disconnected,
            notice: Some("Private desktop connection unavailable".into()),
            ..Default::default()
        })));
        let mut hubs = HubSet {
            entries: vec![Entry {
                info: HubInfo {
                    id: "local".into(),
                    label: "Local".into(),
                    lan: false,
                    connection: ConnectionState::Connected,
                    profiles: Vec::new(),
                    accounts: Vec::new(),
                },
                target: HubTarget::Local,
                backend: Some(Box::new(Fake {
                    next,
                    polls: Arc::new(AtomicUsize::new(0)),
                    sent: Arc::new(AtomicUsize::new(0)),
                })),
                state: GuiState::default(),
                profiles_requested: true,
                profiles: None,
            }],
            active: "local".into(),
            changed: false,
            repaint: None,
            index: None,
            restart: None,
            awaiting_frame: None,
            restart_status: HubRestartStatus::Idle,
            uncertain_epoch: None,
            reconnect: Reconnect::default(),
        };
        let state = hubs.poll().unwrap();
        assert_eq!(state.connection, ConnectionState::Disconnected);
        assert_eq!(
            state.notice.as_deref(),
            Some("Desktop connection lost; reconnecting in 1 s")
        );
        assert!(hubs.reconnect.due.is_some());
    }
}
