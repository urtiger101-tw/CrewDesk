//! Session, client and pane lookups plus client message helpers.

use crate::server::*;

impl State {
    pub(crate) fn sidx(&self, name: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.name == name)
    }

    pub(crate) fn client_si(&self, cid: usize) -> Option<usize> {
        self.clients.get(&cid).and_then(|c| self.sidx(&c.session))
    }

    pub(crate) fn active_pane(&self, si: usize) -> usize {
        let s = &self.sessions[si];
        s.windows[s.active].active
    }

    pub(crate) fn message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), false);
    }

    pub(crate) fn error_message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), true);
    }

    /// Success notice (copied, sourced): shown with the ok glyph.
    pub(crate) fn ok_message(&mut self, cid: usize, msg: impl Into<String>) {
        self.set_message(cid, msg.into(), false);
        if let Some(m) = self.clients.get_mut(&cid).and_then(|c| c.message.as_mut()) {
            m.ok = true;
        }
    }

    pub(super) fn set_message(&mut self, cid: usize, text: String, error: bool) {
        if let Some(c) = self.clients.get_mut(&cid) {
            c.message = Some(Message {
                text,
                at: Instant::now(),
                error,
                ok: false,
            });
        }
        self.mark_dirty();
    }
}
