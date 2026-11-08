//! Pane header drag-to-move. A press on a pane frame arms a drag; once the pointer has
//! travelled past a small threshold the drag is live and the pane under the pointer
//! becomes the drop target. Releasing over a target swaps the two panes.
use super::view::PaneDrag;

/// Logical pixels the pointer must travel before a press becomes a drag, so a plain
/// click on a header still only focuses the pane.
pub const THRESHOLD: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaderDrag {
    pub pane_id: u64,
    start: (f32, f32),
    live: bool,
    target: Option<u64>,
}

impl HeaderDrag {
    pub fn new(pane_id: u64, start: (f32, f32)) -> Self {
        Self {
            pane_id,
            start,
            live: false,
            target: None,
        }
    }

    pub fn live(&self) -> bool {
        self.live
    }

    #[cfg(test)]
    pub fn target(&self) -> Option<u64> {
        self.target
    }

    /// Track the pointer. `over` is the pane under it, if any. Returns true when what
    /// the shell should draw changed.
    pub fn moved(&mut self, point: (f32, f32), over: Option<u64>) -> bool {
        let before = (self.live, self.target);
        if !self.live {
            let (dx, dy) = (point.0 - self.start.0, point.1 - self.start.1);
            self.live = dx.hypot(dy) >= THRESHOLD;
        }
        if self.live {
            self.target = over.filter(|id| *id != self.pane_id);
        }
        before != (self.live, self.target)
    }

    /// The `(pane, other)` pair to swap on release, if the drag ended over another pane.
    pub fn release(self) -> Option<(u64, u64)> {
        self.live
            .then_some(self.target)
            .flatten()
            .map(|other| (self.pane_id, other))
    }

    /// How a pane draws while this drag is in progress.
    pub fn role(&self, pane_id: u64) -> PaneDrag {
        if !self.live {
            PaneDrag::None
        } else if pane_id == self.pane_id {
            PaneDrag::Source
        } else if self.target == Some(pane_id) {
            PaneDrag::Target
        } else {
            PaneDrag::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_moves_stay_a_click() {
        let mut d = HeaderDrag::new(1, (10.0, 10.0));
        assert!(!d.moved((13.0, 12.0), Some(2)));
        assert!(!d.live());
        assert_eq!(d.role(1), PaneDrag::None);
        assert_eq!(d.release(), None);
    }

    #[test]
    fn a_drag_over_another_pane_swaps_on_release() {
        let mut d = HeaderDrag::new(1, (10.0, 10.0));
        assert!(d.moved((40.0, 10.0), Some(1)));
        assert!(d.live());
        assert_eq!(d.target(), None, "own pane is not a target");
        assert!(d.moved((200.0, 10.0), Some(2)));
        assert_eq!(d.role(1), PaneDrag::Source);
        assert_eq!(d.role(2), PaneDrag::Target);
        assert_eq!(d.role(3), PaneDrag::None);
        assert_eq!(d.release(), Some((1, 2)));
    }

    #[test]
    fn leaving_every_pane_cancels_the_drop() {
        let mut d = HeaderDrag::new(1, (10.0, 10.0));
        d.moved((200.0, 10.0), Some(2));
        assert!(d.moved((5.0, 900.0), None));
        assert_eq!(d.release(), None);
    }
}
