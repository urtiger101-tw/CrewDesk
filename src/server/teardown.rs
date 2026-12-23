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
        // Closing a pseudo console waits until its output is read, and the pane's reader
        // needs the state lock the caller holds to do that: closed here, a pane that is
        // still printing would freeze the whole hub.
        std::thread::spawn(move || drop(p));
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
            if let Some(c) = self.clients.remove(&id) {
                let text = commands::localize(lang, reason);
                self.exit_ansi_client(c, text);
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

#[cfg(test)]
mod tests {
    use portable_pty::{MasterPty, PtySize};
    use std::io::{Read, Write};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    /// A console that, like ConPTY, closes only once somebody else has made progress.
    struct SlowClose {
        released: Receiver<()>,
        closed: Sender<bool>,
    }

    impl Drop for SlowClose {
        fn drop(&mut self) {
            let released = self.released.recv_timeout(Duration::from_secs(10)).is_ok();
            let _ = self.closed.send(released);
        }
    }

    impl MasterPty for SlowClose {
        fn resize(&self, _: PtySize) -> anyhow::Result<()> {
            Ok(())
        }
        fn get_size(&self) -> anyhow::Result<PtySize> {
            Ok(PtySize::default())
        }
        fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
            Ok(Box::new(std::io::empty()))
        }
        fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>> {
            Ok(Box::new(std::io::sink()))
        }
        #[cfg(unix)]
        fn process_group_leader(&self) -> Option<libc::pid_t> {
            None
        }
        #[cfg(unix)]
        fn as_raw_fd(&self) -> Option<std::os::fd::RawFd> {
            None
        }
        #[cfg(unix)]
        fn tty_name(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    #[test]
    fn a_console_that_is_slow_to_close_does_not_hold_the_state() {
        let (mut st, _, _) = crate::server::arrangements::tests::mock_pane_state();
        let (release, released) = channel();
        let (closed, done) = channel();
        st.panes.get_mut(&3).unwrap().master = Box::new(SlowClose { released, closed });
        st.pane_exited(3);
        assert!(!st.panes.contains_key(&3));
        // Only now, with the state free again, can the console finish closing.
        release.send(()).unwrap();
        assert_eq!(done.recv_timeout(Duration::from_secs(20)), Ok(true));
    }
}
