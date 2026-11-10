//! `exec`: runs one parsed command for a client, or without one through `exec_global`.

use crate::server::*;

mod client_cmds;
mod pane_cmds;
mod session_cmds;

impl State {
    /// Commands that do not need a client/session.
    pub(super) fn exec_global(&mut self, cmd: Cmd) -> Result<(), String> {
        match cmd {
            Cmd::Set(k, v) => {
                let old_defaults = matches!(k.replace('_', "-").as_str(), "theme" | "theme-preset")
                    .then(|| self.cfg.bindings().0);
                self.cfg.set(&k, &v)?;
                if let Some(old_defaults) = old_defaults {
                    let new_defaults = self.cfg.bindings().0;
                    for key in ["n", "N", "b", "B"] {
                        if self.bindings.get(key) == old_defaults.get(key) {
                            if let Some(value) = new_defaults.get(key) {
                                self.bindings.insert(key.into(), value.clone());
                            } else {
                                self.bindings.remove(key);
                            }
                        }
                    }
                }
                if k == "persist" && !self.cfg.persist {
                    crate::persist::clear();
                }
                if k == "sidebar" {
                    let sb = self.cfg.sidebar;
                    for s in &mut self.sessions {
                        s.sidebar = sb;
                    }
                }
                self.relayout_all();
                self.autofocus_update(Instant::now());
            }
            Cmd::BindKey(k, c) => {
                self.bindings.insert(k, c);
            }
            Cmd::UnbindKey(k) => {
                if k == "*" {
                    self.bindings.clear();
                } else {
                    self.bindings.remove(&k);
                }
            }
            Cmd::SourceFile(p) => {
                self.reload_config(p.as_deref())?;
            }
            Cmd::SendKeys {
                target,
                literal,
                keys,
            } => {
                let si = self.target_session(target.as_deref())?;
                let pid = self.active_pane(si);
                let bytes: Vec<u8> = keys
                    .iter()
                    .flat_map(|k| commands::send_key_bytes(k, literal))
                    .collect();
                self.write_pane(pid, &bytes);
            }
            Cmd::CapturePane { target, .. } => {
                let text = self.capture(target.as_deref())?;
                self.buffer = Some(text);
            }
            Cmd::KillSession { target: Some(t) } => {
                let si = self.session_index_for_kill(&t)?;
                self.kill_session(si);
            }
            Cmd::KillWindow { target: Some(t) } => {
                let (si, wi) = self.window_for(None, Some(t.as_str()))?;
                self.kill_window_at(si, wi);
            }
            Cmd::NextAttention { backward } => {
                commands::headless_attention(self, backward)?;
            }
            Cmd::ToggleAutoFocus => {
                let next = if self.cfg.auto_focus == autofocus::Mode::Off {
                    "on"
                } else {
                    "off"
                };
                self.exec_global(Cmd::Set("auto-focus".into(), next.into()))?;
            }
            Cmd::SelectLayout(_) | Cmd::NextLayout => {
                let si = self.target_session(None)?;
                let wi = self.sessions[si].active;
                let preset = match cmd {
                    Cmd::SelectLayout(preset) => preset,
                    _ => self.sessions[si].windows[wi]
                        .layout_preset
                        .map(crate::layout::Preset::next)
                        .unwrap_or(crate::layout::Preset::EvenHorizontal),
                };
                self.select_layout(si, wi, preset);
            }
            Cmd::ConfirmBefore { command, .. } => {
                // no client to ask: run the command as typed
                self.exec_global(commands::parse(&command)?)?;
            }
            other => return Err(format!("\"{}\" needs an attached client", other.name())),
        }
        Ok(())
    }

    pub fn exec(&mut self, shared: &Shared, cid: usize, cmd: Cmd) -> Result<(), String> {
        let Some(si) = self.client_si(cid) else {
            return self.exec_global(cmd);
        };
        let Some(cmd) = self.exec_session_cmds(shared, cid, si, cmd)? else {
            return Ok(());
        };
        let Some(cmd) = self.exec_pane_cmds(si, cmd)? else {
            return Ok(());
        };
        let Some(cmd) = self.exec_client_cmds(cid, si, cmd)? else {
            return Ok(());
        };
        self.exec_global(cmd)?;
        self.mark_dirty();
        Ok(())
    }
}
