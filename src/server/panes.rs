//! Focusing, closing and orphan removal of individual panes.

use crate::server::*;

impl State {
    /// Make `pid` the focused pane of its window/session and mark it seen.
    pub(crate) fn focus_pane(&mut self, pid: usize) -> bool {
        let Some((si, wi)) = self.locate(pid) else {
            return false;
        };
        let s = &mut self.sessions[si];
        s.active = wi;
        s.last_used = Instant::now();
        let w = &mut s.windows[wi];
        if w.active != pid {
            w.zoomed = false;
        }
        w.active = pid;
        if let Some(p) = self.panes.get_mut(&pid) {
            p.attention = false;
            p.done_since = None;
        }
        self.relayout(si);
        true
    }

    /// Close one pane (kills its process) and clean up its window/session.
    pub(crate) fn kill_pane(&mut self, pid: usize) -> bool {
        if !self.panes.contains_key(&pid) {
            return false;
        }
        self.pane_exited(pid);
        true
    }

    /// Remove an orphan: a layout leaf whose pane is no longer in `panes`. There is no
    /// process left to close, so `kill_pane` refuses it, yet the leaf still has to leave
    /// its tab. Returns false for a live pane or for a pid that is in no layout.
    pub(crate) fn remove_orphan_leaf(&mut self, pid: usize) -> bool {
        if self.panes.contains_key(&pid) || self.locate(pid).is_none() {
            return false;
        }
        self.subagents.pane_removed(pid);
        self.image_previews.pane_removed(pid);
        self.desktop.pane_removed(pid);
        self.pane_exited(pid);
        true
    }
}
