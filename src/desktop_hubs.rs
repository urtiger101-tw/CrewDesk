//! A window keeps every hub connected and presents only the active hub's state.
use crate::desktop_backend::{Backend, HubTarget};
use crate::desktop_model::{
    ConnectionState, DesktopBackend, GuiAction, GuiState, HubInfo, HubRestartStatus,
};
use crate::remote::store::{self, MachineKind};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

mod restart;

struct Entry {
    info: HubInfo,
    target: HubTarget,
    backend: Option<Box<dyn DesktopBackend>>,
    state: GuiState,
    profiles_requested: bool,
    profiles: Option<mpsc::Receiver<Result<Vec<String>, String>>>,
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

    fn request_profiles(entry: &mut Entry, repaint: Option<Arc<dyn Fn() + Send + Sync>>) {
        entry.profiles_requested = true;
        let target = entry.target.clone();
        let (tx, rx) = mpsc::channel();
        entry.profiles = Some(rx);
        let _ = std::thread::Builder::new()
            .name("crewdesk-hub-profiles".into())
            .spawn(move || {
                let result = (|| -> anyhow::Result<Vec<String>> {
                    let value = match target {
                        HubTarget::Local => {
                            match crate::client::request(crate::api::Request::ProfileList)
                                .map_err(|e| anyhow::anyhow!(e.message))?
                            {
                                crate::api::Reply::Json(value) => value,
                                _ => anyhow::bail!("invalid profile list"),
                            }
                        }
                        HubTarget::Lan { machine_id } => {
                            let catalog = store::load(&store::path()?)?;
                            let machine = catalog.select(&machine_id, true)?;
                            crate::net::client::remote(
                                machine,
                                &crate::api::Request::ProfileList,
                                std::time::Duration::from_secs(5),
                                None,
                            )?
                        }
                    };
                    #[derive(serde::Deserialize)]
                    struct Profile {
                        name: String,
                    }
                    #[derive(serde::Deserialize)]
                    struct Profiles {
                        profiles: Vec<Profile>,
                    }
                    let profiles: Profiles = serde_json::from_value(value)?;
                    if profiles.profiles.len() > 256 {
                        anyhow::bail!("profile list exceeds limit");
                    }
                    let mut names = Vec::new();
                    for profile in profiles.profiles {
                        if !crate::profile::valid_name(&profile.name) {
                            anyhow::bail!("invalid remote profile name");
                        }
                        names.push(profile.name);
                    }
                    names.sort();
                    names.dedup();
                    Ok(names)
                })()
                .map_err(|_| "Profile list unavailable".to_owned());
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
                Ok(restart::Outcome::Started(mut backend)) => {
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
                    let index =
                        crate::desktop_index_worker::IndexWorker::start(backend.sessions_handle());
                    backend.set_session_refresh_callback(index.refresh_callback());
                    if let Some(callback) = &self.repaint {
                        backend.set_repaint_callback(callback.clone());
                    }
                    self.index = Some(index);
                    self.entries[0].backend = Some(Box::new(backend));
                    self.entries[0].state.connection = ConnectionState::Connecting;
                    self.awaiting_frame = Some((
                        epoch.clone(),
                        Instant::now() + Duration::from_secs(15),
                        false,
                    ));
                    let repaint = self.repaint.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(15));
                        if let Some(callback) = repaint {
                            callback();
                        }
                    });
                    self.restart = None;
                    self.changed = true;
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
                if !entry.info.profiles.is_empty() {
                    self.changed = true;
                }
                entry.info.profiles.clear();
                entry.profiles_requested = false;
                entry.profiles = None;
                continue;
            }
            if !entry.profiles_requested {
                Self::request_profiles(entry, self.repaint.clone());
            }
            if let Some(rx) = &entry.profiles {
                match rx.try_recv() {
                    Ok(result) => {
                        entry.info.profiles = result.unwrap_or_default();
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
}
