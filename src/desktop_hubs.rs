//! A window keeps every hub connected and presents only the active hub's state.
use crate::desktop_backend::{Backend, HubTarget};
use crate::desktop_model::{ConnectionState, DesktopBackend, GuiAction, GuiState, HubInfo};
use crate::remote::store::{self, MachineKind};
use std::sync::{Arc, mpsc};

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
}

impl HubSet {
    pub fn with_local(backend: Backend) -> Self {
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
        if !self.changed {
            return None;
        }
        self.changed = false;
        let entry = self.entries.iter().find(|e| e.info.id == self.active)?;
        let mut state = entry.state.clone();
        state.hubs = self.entries.iter().map(|e| e.info.clone()).collect();
        state.active_hub = self.active.clone();
        Some(state)
    }

    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        match action {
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
}
