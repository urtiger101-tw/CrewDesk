//! Pane resize gestures and frame-edge hit testing of the desktop host.
use super::*;

impl Host {
    /// Drop a pane drag (Escape, focus loss, second button); never dispatch a swap/reset.
    pub(super) fn cancel_drag(&mut self) -> bool {
        self.pane_resize.cancel();
        // An image card move/resize/pan has no `press`; its release may never arrive either.
        if self.image_floats.pointer_up() {
            self.pointer.pressed = false;
            self.set_cursor(CursorIcon::Default);
            return true;
        }
        if !matches!(
            self.press,
            Some(
                Press::Header(_)
                    | Press::Resize(_)
                    | Press::Scrollbar { .. }
                    | Press::SubagentMove { .. }
                    | Press::SubagentScroll { .. }
            )
        ) {
            return false;
        }
        self.press = None;
        self.pointer.pressed = false;
        self.set_cursor(CursorIcon::Default);
        true
    }

    pub(super) fn resize_blocked(&self) -> bool {
        self.modal() || self.menu.is_some() || !self.preedit.is_empty()
    }

    pub(super) fn send_final_resize(&mut self, action: GuiAction) {
        self.pane_resize.clear_pending();
        let refused = self.app.deliver(action.clone()).err();
        if refused.as_deref() == Some(crate::desktop_model::RESIZE_QUEUE_FULL) {
            self.pane_resize.defer(&self.app.state, action);
            // Retried by itself, so there is nothing to report.
            self.app.clear_info();
        }
    }

    pub(super) fn retry_resize(&mut self) {
        let Some(action) = self.pane_resize.take_pending(&self.app.state) else {
            return;
        };
        let GuiAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir,
            ..
        } = &action
        else {
            return;
        };
        let Some(frame) = self.app.state.frame.as_deref() else {
            return;
        };
        let find = |id| {
            frame
                .layouts
                .iter()
                .find(|r| r.tab_id == *tab_id && r.pane_id == id)
        };
        if find(*pane_id)
            .zip(find(*other_pane_id))
            .is_some_and(|(a, b)| super::super::pane_resize::adjacent(a, b, *dir))
        {
            self.send_final_resize(action);
        }
    }

    pub(super) fn resize_direction(&mut self, dir: Direction, repeat: bool, now: Instant) -> bool {
        let Some(action) = self
            .pane_resize
            .keyboard(&self.app.state, self.resize_blocked(), dir)
        else {
            return false;
        };
        // A valid but throttled repeat is still handled, not typed into the terminal.
        if self.pane_resize.allow_key(repeat, now) {
            self.send_final_resize(action);
        }
        true
    }
    /// The resize direction under `point`, when CrewDesk owns the window frame.
    pub(super) fn resize_edge(&self, point: (f32, f32)) -> Option<acme_platform::ResizeEdge> {
        if !self.custom_caption() {
            return None;
        }
        frame::edge_at(self.size.0, self.size.1, point, self.maximized)
    }
}
