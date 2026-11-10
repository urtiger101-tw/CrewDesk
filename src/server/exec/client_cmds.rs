//! `exec` arms for client-facing UI: prompts, choosers, messages, sidebar and key helpers.

use crate::server::*;

impl State {
    pub(super) fn exec_client_cmds(
        &mut self,
        cid: usize,
        si: usize,
        cmd: Cmd,
    ) -> Result<Option<Cmd>, String> {
        match cmd {
            Cmd::ResumePane => {
                let pid = self.active_pane(si);
                let requested =
                    crate::api::pane::resume_pane(self, pid).map_err(|error| error.message)?;
                let key = if requested {
                    "messages.resume_requested"
                } else {
                    "messages.resume_already_requested"
                };
                self.message(cid, crate::i18n::tr(self.client_lang(cid), key));
            }
            Cmd::Detach => {
                let lang = self.client_lang(cid);
                if let Some(mut c) = self.clients.remove(&cid) {
                    let text = crate::i18n::trf(
                        lang,
                        "messages.detached",
                        &[("session", &c.session as &dyn std::fmt::Display)],
                    );
                    let _ = write_msg(&mut c.sender, &ServerMsg::Exit(text));
                }
            }
            Cmd::ChooseTree => {
                let entries = chooser_entries(self);
                let cur = self.sessions[si].active;
                let sel = entries
                    .iter()
                    .position(|e| e.0 == si && e.1 == Some(cur))
                    .unwrap_or(0);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.chooser = Some(sel);
                }
            }
            Cmd::ChooseWindow => {
                let raw = self.window_switcher(si);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.chooser = Some(raw);
                }
            }
            Cmd::ToggleSidebar => {
                let s = &mut self.sessions[si];
                s.sidebar = !s.sidebar;
                self.relayout(si);
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.frame.invalidate();
                }
            }
            Cmd::ToggleTree => {
                self.cfg.workspace_tree = !self.cfg.workspace_tree;
                self.relayout_all();
            }
            Cmd::SourceFile(p) => {
                let lang = self.client_lang(cid);
                let m = self.reload_config(p.as_deref())?;
                self.ok_message(cid, commands::localize(lang, &m));
            }
            Cmd::SwitchClient { next } => {
                let n = self.sessions.len();
                if n > 1 {
                    let ni = if next { (si + 1) % n } else { (si + n - 1) % n };
                    self.switch_session(cid, ni);
                }
            }
            Cmd::SendPrefix => {
                let (c, ctrl) = {
                    let p = self.cfg.prefix_name();
                    match p.strip_prefix("C-") {
                        Some(r) if r.len() == 1 => (r.chars().next().unwrap(), true),
                        _ => (p.chars().next().unwrap_or('b'), false),
                    }
                };
                let k = KeyEvent::new(
                    KeyCode::Char(c),
                    if ctrl {
                        KeyModifiers::CONTROL
                    } else {
                        KeyModifiers::NONE
                    },
                );
                let pid = self.active_pane(si);
                self.write_pane(pid, &keys::encode(&k, false));
            }
            Cmd::DisplayMessage(m) => self.message(cid, m),
            Cmd::ListKeys => {
                let lines = commands::key_lines(self, self.client_lang(cid));
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.popup = Some((lines, 0));
                }
            }
            other => return Ok(Some(other)),
        }
        self.mark_dirty();
        Ok(None)
    }
}
