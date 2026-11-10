//! Layout recomputation, client language and dirty marking.

use crate::server::*;

impl State {
    pub fn relayout(&mut self, si: usize) {
        let s = &self.sessions[si];
        let mut all = vec![];
        for w in &s.windows {
            all.extend(self.visible_rects(s, w));
        }
        if all
            .iter()
            .any(|(id, r)| self.panes.get(id).is_some_and(|p| p.rect != *r))
        {
            for c in self.clients.values_mut().filter(|c| c.session == s.name) {
                if matches!(c.drag, Some(Drag::Pane { .. } | Drag::Tab { .. })) {
                    c.drag = None;
                }
            }
        }
        let scrollback = self.cfg.scrollback;
        for (id, r) in all {
            if let Some(p) = self.panes.get_mut(&id)
                && p.rect != r
                && r.w > 0
                && r.h > 0
            {
                p.rect = r;
                let reset = p
                    .vt(scrollback, |vt| vt.screen_mut().set_size(r.h, r.w))
                    .is_none();
                let _ = p.master.resize(PtySize {
                    rows: r.h,
                    cols: r.w,
                    pixel_width: 0,
                    pixel_height: 0,
                });
                if let Some(c) = &mut p.copy {
                    c.cx = c.cx.min(r.w - 1);
                    c.cy = c.cy.min(r.h - 1);
                }
                let size = p.parser.screen().size();
                let alternate = p.parser.screen().alternate_screen();
                self.desktop.pane_changed(id, size, alternate, reset);
            }
        }
        self.mark_dirty();
    }

    pub(super) fn relayout_all(&mut self) {
        for si in 0..self.sessions.len() {
            self.relayout(si);
        }
        for c in self.clients.values_mut() {
            c.frame.invalidate();
        }
    }

    /// Recompute the layout of `pid`'s session (titles may appear/disappear after an agent
    /// report or rename, which changes the pane's rect and PTY size). Marks dirty either way.
    pub(crate) fn relayout_pane(&mut self, pid: usize) {
        match self.locate(pid) {
            Some((si, _)) => self.relayout(si),
            None => self.mark_dirty(),
        }
    }

    /// UI language for client `cid` (config `lang` + its locale); English when unknown.
    pub(crate) fn client_lang(&self, cid: usize) -> crate::i18n::Lang {
        let env = self.clients.get(&cid).and_then(|c| c.env.lang);
        crate::i18n::Lang::resolve(&self.cfg.lang, env)
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
        let _ = self.notify.send(());
    }

    pub(crate) fn locate(&self, pid: usize) -> Option<(usize, usize)> {
        for (si, s) in self.sessions.iter().enumerate() {
            for (wi, w) in s.windows.iter().enumerate() {
                if w.layout.contains(pid) {
                    return Some((si, wi));
                }
            }
        }
        None
    }
}
