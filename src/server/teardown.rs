//! Pane exit, host loss and session teardown.

use crate::server::*;

impl State {
    /// Remove a pane (after its process exited or it was killed) and clean up empty windows/sessions.
    pub fn pane_exited(&mut self, pid: usize) {
        self.remove_pane(pid);
        let Some((si, wi)) = self.locate(pid) else {
            return;
        };
        let s = &mut self.sessions[si];
        let w = &mut s.windows[wi];
        if matches!(w.layout, Node::Leaf(_)) {
            let closed = s.windows.remove(wi);
            self.events.record(
                "tab.closed",
                Some(pid),
                serde_json::json!({
                    "workspace_id": crate::workspace::workspace_id_str(s.id),
                    "tab_id": crate::workspace::tab_id_str(closed.id),
                }),
            );
            if (wi < s.active || s.active >= s.windows.len()) && s.active > 0 {
                s.active -= 1;
            }
        } else {
            w.layout.remove(pid);
            w.layout_preset = None;
            if w.active == pid {
                w.active = w.panes()[0];
            }
            w.zoomed = false;
        }
        if self.sessions[si].windows.is_empty() {
            let closed = self.sessions.remove(si);
            self.events.record("workspace.closed", None, serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(closed.id), "name": closed.name,
            }));
            self.drop_clients_of(&closed.name, "exited");
        } else {
            self.relayout(si);
        }
        self.mark_dirty();
    }

    /// Take a pane out of the server and clean up everything it left behind: the
    /// per-pane stores, the `pane.closed` event, surviving processes under its host
    /// (a refused cleanup is recorded as `pane.cleanup_failed`) and the root child.
    /// Layout is untouched. Returns whether the pane existed.
    fn remove_pane(&mut self, pid: usize) -> bool {
        let Some(mut p) = self.panes.remove(&pid) else {
            return false;
        };
        self.subagents.pane_removed(pid);
        self.agent_sessions.pane_removed(pid);
        crate::agent_session::flush(self);
        self.image_previews.pane_removed(pid);
        self.image_links.pane_removed(pid);
        self.desktop.pane_removed(pid);
        self.guard.pane_removed(pid);
        self.events
            .record("pane.closed", Some(pid), serde_json::json!({}));
        if let Err(error) = host::kill_tree(&p) {
            crate::log!("pane {pid}: cleanup refused: {error}");
            self.events.record(
                "pane.cleanup_failed",
                Some(pid),
                serde_json::json!({"error": error}),
            );
        }
        let _ = p.child.kill();
        true
    }

    pub(super) fn drop_clients_of(&mut self, session: &str, reason: &str) {
        // Move clients to another session if one exists (like tmux detach-on-destroy off)
        let other = self
            .sessions
            .iter()
            .max_by_key(|s| (s.last_used, s.id))
            .map(|s| s.name.clone());
        let ids: Vec<usize> = self
            .clients
            .iter()
            .filter(|(_, c)| c.session == session)
            .map(|(i, _)| *i)
            .collect();
        for id in ids {
            let lang = self.client_lang(id);
            if let Some(o) = &other {
                let c = self.clients.get_mut(&id).unwrap();
                c.session = o.clone();
                c.drag = None;
                c.frame.invalidate();
                c.message = Some(Message {
                    text: commands::session_ended_text(
                        &crate::theme::Theme::resolve(&self.cfg.theme, &c.env),
                        lang,
                        session,
                        o,
                    ),
                    at: Instant::now(),
                    error: false,
                    ok: false,
                });
                continue;
            }
            if let Some(mut c) = self.clients.remove(&id) {
                let text = commands::localize(lang, reason);
                let _ = write_msg(&mut c.sender, &ServerMsg::Exit(text));
            }
        }
    }

    pub(crate) fn kill_session(&mut self, si: usize) {
        let s = self.sessions.remove(si);
        for w in &s.windows {
            self.events.record(
                "tab.closed",
                None,
                serde_json::json!({
                    "workspace_id": crate::workspace::workspace_id_str(s.id),
                    "tab_id": crate::workspace::tab_id_str(w.id),
                }),
            );
            for pid in w.panes() {
                self.remove_pane(pid);
            }
        }
        self.events.record(
            "workspace.closed",
            None,
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(s.id), "name": s.name,
            }),
        );
        self.drop_clients_of(&s.name, "session killed");
        self.mark_dirty();
    }
}
