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

    /// The workspace the hub tracks as followed by native viewers, if it still exists and a
    /// composition-less viewer still shows it. Autofocus, tab/pane selection, last-pane and
    /// switch-client move a viewer without updating the tracked id; a detach leaves it too.
    pub(crate) fn followed_workspace_id(&self) -> Option<usize> {
        self.desktop
            .followed()
            .filter(|&id| self.sessions.iter().any(|s| s.id == id) && self.desktop.has_follower(id))
    }

    /// The most recently used (by `(last_used, id)`) workspace a composition-less native
    /// viewer shows. Switch-client does not bump `last_used`, so global MRU would miss it.
    pub(crate) fn shown_workspace_id(&self) -> Option<usize> {
        self.sessions
            .iter()
            .filter(|s| self.desktop.has_follower(s.id))
            .max_by_key(|s| (s.last_used, s.id))
            .map(|s| s.id)
    }

    /// Id of the workspace following native viewers show: the tracked followed workspace,
    /// else the most recent one a follower shows, else (no followers) the most recently
    /// used one. `last_used` alone is not enough: `new -d` and TUI keystrokes bump it
    /// without moving viewers.
    pub(crate) fn shared_workspace_id(&self) -> Option<usize> {
        self.followed_workspace_id()
            .or_else(|| self.shown_workspace_id())
            .or_else(|| {
                self.target_session(None)
                    .ok()
                    .map(|si| self.sessions[si].id)
            })
    }

    /// A native viewer attached to `workspace`: it becomes the followed workspace unless a
    /// live one is already tracked.
    pub(crate) fn native_viewer_attached(&mut self, workspace: usize) {
        if self.followed_workspace_id().is_none() {
            self.desktop.set_followed(workspace);
        }
    }

    /// After an explicit focus moved the shared workspace from `previous` to `self.sessions[target_si]`,
    /// move the native viewers that were following it and track the target as followed.
    /// Viewers with a composition stay put. `previous` must be read with `shared_workspace_id`
    /// before the focus; `None` (there was no workspace to follow) moves nobody.
    pub(crate) fn follow_workspace(&mut self, previous: Option<usize>, target_si: usize) {
        // Only viewers on `previous` move: one that moved itself elsewhere stays independent
        // while another follower remains on the followed workspace.
        let selected = self.sessions[target_si].id;
        if let Some(previous) = previous.filter(|&previous| previous != selected) {
            self.desktop.shared_workspace_changed(previous, selected);
        }
        self.desktop.set_followed(selected);
    }

    /// `focus_pane` for explicit focus requests: native viewers follow into another workspace.
    pub(crate) fn focus_pane_following(&mut self, pid: usize) -> bool {
        let previous = self.shared_workspace_id();
        if !self.focus_pane(pid) {
            return false;
        }
        if let Some((si, _)) = self.locate(pid) {
            self.follow_workspace(previous, si);
        }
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
        self.image_links.pane_removed(pid);
        self.desktop.pane_removed(pid);
        self.guard.pane_removed(pid);
        self.pane_exited(pid);
        true
    }
}
