//! Pure window-frame rules for the custom titlebar: resize hit-testing, the title drag
//! threshold, double-click detection and popup-menu keyboard selection. Nothing here
//! touches a window; `host.rs` feeds it pointer positions and turns the answers into
//! window requests.

use acme_platform::{CursorIcon, ResizeEdge};
use std::time::{Duration, Instant};

/// Width of the resize band along each side of an undecorated window (logical px).
pub const EDGE: f32 = 6.0;
/// Size of the diagonal resize square at each corner (logical px).
pub const CORNER: f32 = 10.0;
/// Pointer travel that turns a press on the titlebar into a drag (logical px).
pub const DRAG_THRESHOLD: f32 = 4.0;
/// Longest gap between two titlebar clicks that still counts as a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Resize direction for a pointer at `p` inside a `w` x `h` client area, or `None` when the
/// pointer is in the interior, outside the window, or the window is maximized.
/// Corner squares win over the straight edges so the diagonal cursor shows at the corners.
pub fn edge_at(w: f32, h: f32, p: (f32, f32), maximized: bool) -> Option<ResizeEdge> {
    if maximized {
        return None;
    }
    let (x, y) = p;
    if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
        return None;
    }
    let near_north = y < CORNER;
    let near_south = y > h - CORNER;
    let near_west = x < CORNER;
    let near_east = x > w - CORNER;
    match (near_west, near_east, near_north, near_south) {
        (true, _, true, _) => return Some(ResizeEdge::NorthWest),
        (_, true, true, _) => return Some(ResizeEdge::NorthEast),
        (true, _, _, true) => return Some(ResizeEdge::SouthWest),
        (_, true, _, true) => return Some(ResizeEdge::SouthEast),
        _ => {}
    }
    if y < EDGE {
        Some(ResizeEdge::North)
    } else if y > h - EDGE {
        Some(ResizeEdge::South)
    } else if x < EDGE {
        Some(ResizeEdge::West)
    } else if x > w - EDGE {
        Some(ResizeEdge::East)
    } else {
        None
    }
}

/// The cursor that shows over a resize band.
pub fn edge_cursor(edge: ResizeEdge) -> CursorIcon {
    match edge {
        ResizeEdge::North | ResizeEdge::South => CursorIcon::ResizeVertical,
        ResizeEdge::East | ResizeEdge::West => CursorIcon::ResizeHorizontal,
        ResizeEdge::NorthWest | ResizeEdge::SouthEast => CursorIcon::ResizeNwSe,
        ResizeEdge::NorthEast | ResizeEdge::SouthWest => CursorIcon::ResizeNeSw,
    }
}

/// A press that landed on the titlebar's drag area. The drag is not started yet: it only
/// begins once the pointer travels past [`DRAG_THRESHOLD`], see [`exceeds_threshold`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitlePress {
    pub origin: (f32, f32),
}

/// True once the pointer has moved strictly more than [`DRAG_THRESHOLD`] from `origin`.
/// Exactly on the threshold does not count, so a steady click never starts a drag.
pub fn exceeds_threshold(origin: (f32, f32), now: (f32, f32)) -> bool {
    let dx = now.0 - origin.0;
    let dy = now.1 - origin.1;
    dx * dx + dy * dy > DRAG_THRESHOLD * DRAG_THRESHOLD
}

/// Remembers the last titlebar click so a second one within the window can be recognised.
#[derive(Debug, Default)]
pub struct TitleClicks {
    last: Option<(Instant, (f32, f32))>,
}

impl TitleClicks {
    /// Records a click at `now` and `p`. Returns true when it completes a double click: the
    /// previous click was within `window` and within [`DRAG_THRESHOLD`] of `p`. A completed
    /// pair is forgotten, so a third click starts a new sequence instead of chaining.
    pub fn click(&mut self, now: Instant, p: (f32, f32), window: Duration) -> bool {
        if let Some((at, origin)) = self.last.take() {
            let in_time = now.saturating_duration_since(at) <= window;
            if in_time && !exceeds_threshold(origin, p) {
                return true;
            }
        }
        self.last = Some((now, p));
        false
    }
}

/// Next enabled row from `current` in the given direction, wrapping and skipping disabled
/// rows. Returns `current` when no row is enabled.
pub fn step_selection(enabled: &[bool], current: usize, forward: bool) -> usize {
    let n = enabled.len();
    if n == 0 {
        return 0;
    }
    for step in 1..=n {
        let index = if forward {
            (current + step) % n
        } else {
            (current + n - step % n) % n
        };
        if enabled[index] {
            return index;
        }
    }
    current
}

/// First (or last) enabled row, for Home and End. `None` when no row is enabled.
pub fn edge_selection(enabled: &[bool], last: bool) -> Option<usize> {
    if last {
        enabled.iter().rposition(|&on| on)
    } else {
        enabled.iter().position(|&on| on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 800.0;
    const H: f32 = 600.0;

    #[test]
    fn edge_at_reports_all_eight_directions_at_the_band_midpoints() {
        assert_eq!(edge_at(W, H, (400.0, 2.0), false), Some(ResizeEdge::North));
        assert_eq!(
            edge_at(W, H, (400.0, H - 2.0), false),
            Some(ResizeEdge::South)
        );
        assert_eq!(edge_at(W, H, (2.0, 300.0), false), Some(ResizeEdge::West));
        assert_eq!(
            edge_at(W, H, (W - 2.0, 300.0), false),
            Some(ResizeEdge::East)
        );
        assert_eq!(
            edge_at(W, H, (2.0, 2.0), false),
            Some(ResizeEdge::NorthWest)
        );
        assert_eq!(
            edge_at(W, H, (W - 2.0, 2.0), false),
            Some(ResizeEdge::NorthEast)
        );
        assert_eq!(
            edge_at(W, H, (2.0, H - 2.0), false),
            Some(ResizeEdge::SouthWest)
        );
        assert_eq!(
            edge_at(W, H, (W - 2.0, H - 2.0), false),
            Some(ResizeEdge::SouthEast)
        );
    }

    #[test]
    fn edge_at_gives_corner_squares_priority_over_the_straight_edges() {
        // 8px from the top-left corner: inside the 10px corner square, outside the 6px band.
        assert_eq!(
            edge_at(W, H, (8.0, 8.0), false),
            Some(ResizeEdge::NorthWest)
        );
        // 8px from the top, 50px from the left: outside the 6px band, so no edge.
        assert_eq!(edge_at(W, H, (50.0, 8.0), false), None);
        assert_eq!(edge_at(W, H, (50.0, 3.0), false), Some(ResizeEdge::North));
    }

    #[test]
    fn edge_at_is_none_in_the_interior_and_outside_the_window() {
        assert_eq!(edge_at(W, H, (400.0, 300.0), false), None);
        // Exactly on the band boundary is interior: the band is strictly inside it.
        assert_eq!(edge_at(W, H, (EDGE, 300.0), false), None);
        assert_eq!(edge_at(W, H, (-1.0, 300.0), false), None);
        assert_eq!(edge_at(W, H, (W + 1.0, 300.0), false), None);
        assert_eq!(edge_at(W, H, (400.0, H + 1.0), false), None);
    }

    #[test]
    fn edge_at_is_always_none_while_maximized() {
        assert_eq!(edge_at(W, H, (2.0, 2.0), true), None);
        assert_eq!(edge_at(W, H, (2.0, 300.0), true), None);
        assert_eq!(edge_at(W, H, (W - 2.0, H - 2.0), true), None);
    }

    #[test]
    fn edge_at_does_not_panic_on_windows_smaller_than_twice_the_band() {
        for (w, h) in [(0.0, 0.0), (5.0, 5.0), (11.0, 3.0), (12.0, 12.0)] {
            for x in 0..=12 {
                for y in 0..=12 {
                    let p = (x as f32, y as f32);
                    let _ = edge_at(w, h, p, false);
                }
            }
        }
    }

    #[test]
    fn edge_cursor_pairs_each_direction_with_its_cursor() {
        assert_eq!(edge_cursor(ResizeEdge::North), CursorIcon::ResizeVertical);
        assert_eq!(edge_cursor(ResizeEdge::South), CursorIcon::ResizeVertical);
        assert_eq!(edge_cursor(ResizeEdge::East), CursorIcon::ResizeHorizontal);
        assert_eq!(edge_cursor(ResizeEdge::West), CursorIcon::ResizeHorizontal);
        assert_eq!(edge_cursor(ResizeEdge::NorthWest), CursorIcon::ResizeNwSe);
        assert_eq!(edge_cursor(ResizeEdge::SouthEast), CursorIcon::ResizeNwSe);
        assert_eq!(edge_cursor(ResizeEdge::NorthEast), CursorIcon::ResizeNeSw);
        assert_eq!(edge_cursor(ResizeEdge::SouthWest), CursorIcon::ResizeNeSw);
    }

    #[test]
    fn exceeds_threshold_is_strict_at_exactly_four_pixels() {
        let origin = (100.0, 100.0);
        assert!(!exceeds_threshold(origin, (104.0, 100.0)));
        assert!(!exceeds_threshold(origin, (100.0, 96.0)));
        assert!(!exceeds_threshold(origin, origin));
        assert!(exceeds_threshold(origin, (104.5, 100.0)));
        // Diagonal: (3,3) is about 4.24px, past the threshold even though each axis is under 4.
        assert!(exceeds_threshold(origin, (103.0, 103.0)));
    }

    #[test]
    fn title_press_carries_its_origin() {
        let press = TitlePress {
            origin: (12.0, 7.0),
        };
        assert_eq!(press.origin, (12.0, 7.0));
    }

    #[test]
    fn two_quick_clicks_in_place_are_a_double_click() {
        let mut clicks = TitleClicks::default();
        let t0 = Instant::now();
        assert!(!clicks.click(t0, (50.0, 10.0), DOUBLE_CLICK));
        assert!(clicks.click(t0 + Duration::from_millis(200), (52.0, 11.0), DOUBLE_CLICK));
    }

    #[test]
    fn a_second_click_after_the_window_is_not_a_double_click() {
        let mut clicks = TitleClicks::default();
        let t0 = Instant::now();
        assert!(!clicks.click(t0, (50.0, 10.0), DOUBLE_CLICK));
        let late = t0 + DOUBLE_CLICK + Duration::from_millis(1);
        assert!(!clicks.click(late, (50.0, 10.0), DOUBLE_CLICK));
    }

    #[test]
    fn a_second_click_that_moved_too_far_is_not_a_double_click() {
        let mut clicks = TitleClicks::default();
        let t0 = Instant::now();
        assert!(!clicks.click(t0, (50.0, 10.0), DOUBLE_CLICK));
        assert!(!clicks.click(t0 + Duration::from_millis(100), (55.0, 10.0), DOUBLE_CLICK));
    }

    #[test]
    fn a_third_click_does_not_chain_into_another_double_click() {
        let mut clicks = TitleClicks::default();
        let t0 = Instant::now();
        assert!(!clicks.click(t0, (50.0, 10.0), DOUBLE_CLICK));
        assert!(clicks.click(t0 + Duration::from_millis(100), (50.0, 10.0), DOUBLE_CLICK));
        // Third click right after the pair starts a fresh sequence: not a double click.
        assert!(!clicks.click(t0 + Duration::from_millis(200), (50.0, 10.0), DOUBLE_CLICK));
        // A fourth click completes a new pair with the third.
        assert!(clicks.click(t0 + Duration::from_millis(300), (50.0, 10.0), DOUBLE_CLICK));
    }

    #[test]
    fn menu_steps_wrap_and_skip_disabled_rows() {
        let enabled = [true, false, true, false];
        assert_eq!(step_selection(&enabled, 0, true), 2);
        assert_eq!(step_selection(&enabled, 2, true), 0);
        assert_eq!(step_selection(&enabled, 0, false), 2);
        assert_eq!(step_selection(&enabled, 2, false), 0);
    }

    #[test]
    fn menu_step_keeps_the_selection_when_nothing_is_enabled() {
        assert_eq!(step_selection(&[false, false], 1, true), 1);
        assert_eq!(step_selection(&[], 0, false), 0);
    }

    #[test]
    fn menu_edges_pick_the_first_and_last_enabled_row() {
        let enabled = [false, true, true, false];
        assert_eq!(edge_selection(&enabled, false), Some(1));
        assert_eq!(edge_selection(&enabled, true), Some(2));
        assert_eq!(edge_selection(&[false], true), None);
    }
}
