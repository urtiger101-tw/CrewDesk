//! Event-driven pane divider interaction. Geometry, coordinate conversion, click
//! tracking and the 20 Hz coalescer are independent of the native window host.
//! The daemon paints the result; there is no speculative layout or idle timer.
use super::canvas::{Direction, contains};
#[cfg(test)]
use super::geometry;
use crate::desktop_model::{ConnectionState, GuiAction, GuiState};
use crate::desktop_protocol::{GridFrame, PaneRect};
use crate::layout::Dir;
use std::time::{Duration, Instant};

pub const HIT_RADIUS: f32 = 4.0;
const INTERVAL: Duration = Duration::from_millis(50);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const KEY_STEP: f32 = 2.0;
// Must match the pane header strip painted in terminal.rs; header drags take priority.
const HEADER_HEIGHT: f32 = 26.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Context {
    hub: String,
    epoch: String,
    workspace: Option<u64>,
    tab: Option<u64>,
    viewport: (u16, u16),
}

impl Context {
    fn new(frame: &GridFrame, hub: &str) -> Self {
        Self {
            hub: hub.to_owned(),
            epoch: frame.daemon_epoch.clone(),
            workspace: frame.active_workspace,
            tab: frame.active_tab,
            viewport: (frame.viewport.cols, frame.viewport.rows),
        }
    }

    fn valid(&self, state: &GuiState, blocked: bool) -> bool {
        available(state, blocked)
            && state
                .frame
                .as_deref()
                .is_some_and(|f| *self == Self::new(f, &state.active_hub))
    }
}

// Before a native viewport is installed the daemon may publish TUI content
// rectangles, with a status row, title rows, or sidebars removed. Their cell
// coordinates do not describe the desktop split area. Wait for a complete native
// frame rather than sending a misleading coordinate or stealing its clicks.
fn covers_viewport(frame: &GridFrame) -> bool {
    let mut count = 0;
    let mut min_col = u16::MAX;
    let mut min_row = u16::MAX;
    let mut max_col = 0u32;
    let mut max_row = 0u32;
    for rect in frame
        .layouts
        .iter()
        .filter(|r| Some(r.tab_id) == frame.active_tab)
    {
        if rect.cols == 0 || rect.rows == 0 {
            return false;
        }
        count += 1;
        min_col = min_col.min(rect.col);
        min_row = min_row.min(rect.row);
        max_col = max_col.max(u32::from(rect.col) + u32::from(rect.cols));
        max_row = max_row.max(u32::from(rect.row) + u32::from(rect.rows));
    }
    count > 1
        && min_col == 0
        && min_row == 0
        && max_col == u32::from(frame.viewport.cols)
        && max_row == u32::from(frame.viewport.rows)
}

fn available(state: &GuiState, blocked: bool) -> bool {
    !blocked
        && state.pane_resize
        && state.connection == ConnectionState::Connected
        && state
            .frame
            .as_deref()
            .is_some_and(|f| f.focus.composition_pane.is_none() && covers_viewport(f))
}

#[derive(Clone, Copy, Debug)]
pub struct Boundary {
    tab_id: u64,
    first: u64,
    second: u64,
    pub dir: Dir,
    /// Painted divider coordinate and its perpendicular extent, in window pixels.
    line: f32,
    start: f32,
    end: f32,
    /// Absolute daemon cell coordinate at the start of a gesture.
    position: f32,
    pixels_per_cell: f32,
    limit: f32,
}

impl Boundary {
    pub fn cursor(self) -> acme_platform::CursorIcon {
        match self.dir {
            Dir::H => acme_platform::CursorIcon::ResizeHorizontal,
            Dir::V => acme_platform::CursorIcon::ResizeVertical,
        }
    }

    fn same_split(self, other: Self) -> bool {
        (self.tab_id, self.first, self.second, self.dir)
            == (other.tab_id, other.first, other.second, other.dir)
    }

    fn hit(self, point: (f32, f32)) -> bool {
        let (along, across) = coordinates(self.dir, point);
        (along - self.line).abs() <= HIT_RADIUS && across >= self.start && across < self.end
    }

    fn action(self, position: Option<f32>) -> GuiAction {
        GuiAction::ResizePane {
            tab_id: self.tab_id,
            pane_id: self.first,
            other_pane_id: self.second,
            dir: self.dir,
            position,
        }
    }
}

fn coordinates(dir: Dir, (x, y): (f32, f32)) -> (f32, f32) {
    if dir == Dir::H { (x, y) } else { (y, x) }
}

pub(super) fn adjacent(a: &PaneRect, b: &PaneRect, dir: Dir) -> bool {
    if a.pane_id == b.pane_id
        || a.tab_id != b.tab_id
        || a.cols == 0
        || a.rows == 0
        || b.cols == 0
        || b.rows == 0
    {
        return false;
    }
    let (far, near, ap, an, bp, bn) = if dir == Dir::H {
        (
            u32::from(a.col) + u32::from(a.cols),
            u32::from(b.col),
            a.row,
            a.rows,
            b.row,
            b.rows,
        )
    } else {
        (
            u32::from(a.row) + u32::from(a.rows),
            u32::from(b.row),
            a.col,
            a.cols,
            b.col,
            b.cols,
        )
    };
    far <= near
        && near - far <= 1
        && u32::from(ap).max(u32::from(bp))
            < (u32::from(ap) + u32::from(an)).min(u32::from(bp) + u32::from(bn))
}

/// Discover adjacent leaf segments from cell topology, not approximate painted
/// proximity (which could mistake a narrow pane for a gap). Nested splits yield
/// several segments identifying the same ancestor through ordered leaf pairs.
pub fn boundaries(
    rects: &[PaneRect],
    frames: &[(u64, [f32; 4])],
    cell: (f32, f32),
    viewport: (u16, u16),
) -> Vec<Boundary> {
    let mut out = Vec::new();
    for a in rects {
        for b in rects
            .iter()
            .filter(|b| b.pane_id != a.pane_id && b.tab_id == a.tab_id)
        {
            let Some(af) = frames.iter().find(|(id, _)| *id == a.pane_id).map(|p| p.1) else {
                continue;
            };
            let Some(bf) = frames.iter().find(|(id, _)| *id == b.pane_id).map(|p| p.1) else {
                continue;
            };
            for dir in [Dir::H, Dir::V] {
                let (ao, an, bo, ai, pi, size, limit) = if dir == Dir::H {
                    (a.col, a.cols, b.col, 0, 1, cell.0, viewport.0)
                } else {
                    (a.row, a.rows, b.row, 1, 0, cell.1, viewport.1)
                };
                let far = u32::from(ao) + u32::from(an);
                let near = u32::from(bo);
                if !adjacent(a, b, dir) || !size.is_finite() || size <= 0.0 {
                    continue;
                }
                let start = af[pi].max(bf[pi]);
                let end = (af[pi] + af[pi + 2]).min(bf[pi] + bf[pi + 2]);
                if end <= start {
                    continue;
                }
                // Both geometry modes move split lines by one measured cell per
                // layout cell. Snap's extra chrome and spare area are fixed
                // offsets, not a scale factor.
                let pixels_per_cell = size;
                out.push(Boundary {
                    tab_id: a.tab_id,
                    first: a.pane_id,
                    second: b.pane_id,
                    dir,
                    line: (af[ai] + af[ai + 2] + bf[ai]) / 2.0,
                    start,
                    end,
                    position: (far as f32 + near as f32) / 2.0,
                    pixels_per_cell,
                    limit: f32::from(limit),
                });
            }
        }
    }
    out
}

/// Header and button exclusions always win; other pane/grid hits are overridden
/// only inside the eight-pixel divider band.
pub fn hit_test(
    boundaries: &[Boundary],
    point: (f32, f32),
    exclusions: &[[f32; 4]],
) -> Option<Boundary> {
    if exclusions.iter().any(|r| contains(*r, point)) {
        return None;
    }
    boundaries
        .iter()
        .copied()
        .filter(|b| b.hit(point))
        .min_by(|a, b| {
            (coordinates(a.dir, point).0 - a.line)
                .abs()
                .total_cmp(&(coordinates(b.dir, point).0 - b.line).abs())
        })
}

#[derive(Default)]
pub struct ResizeState {
    context: Option<Context>,
    boundaries: Vec<Boundary>,
    buttons: Vec<[f32; 4]>,
    clicks: Option<(Context, Boundary, (f32, f32), Instant)>,
    pending: Option<(Context, GuiAction)>,
    last_key: Option<Instant>,
}

impl ResizeState {
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn clear_pending(&mut self) {
        self.pending = None;
    }

    pub fn defer(&mut self, state: &GuiState, action: GuiAction) {
        self.pending = state
            .frame
            .as_deref()
            .map(|frame| (Context::new(frame, &state.active_hub), action));
    }

    pub fn take_pending(&mut self, state: &GuiState) -> Option<GuiAction> {
        let (context, action) = self.pending.take()?;
        context.valid(state, false).then_some(action)
    }

    pub fn allow_key(&mut self, repeat: bool, now: Instant) -> bool {
        if repeat
            && self
                .last_key
                .is_some_and(|last| now.saturating_duration_since(last) < INTERVAL)
        {
            return false;
        }
        self.last_key = Some(now);
        true
    }

    pub fn refresh(
        &mut self,
        state: &GuiState,
        frames: &[(u64, [f32; 4])],
        buttons: Vec<[f32; 4]>,
        cell: (f32, f32),
    ) {
        self.context = state
            .frame
            .as_deref()
            .map(|f| Context::new(f, &state.active_hub));
        self.boundaries = state.frame.as_deref().map_or_else(Vec::new, |f| {
            let rects: Vec<_> = f
                .layouts
                .iter()
                .copied()
                .filter(|r| Some(r.tab_id) == f.active_tab)
                .collect();
            boundaries(&rects, frames, cell, (f.viewport.cols, f.viewport.rows))
        });
        self.buttons = buttons;
        self.buttons.extend(
            frames
                .iter()
                .map(|(_, [x, y, width, height])| [*x, *y, *width, height.min(HEADER_HEIGHT)]),
        );
    }

    pub fn hit(&self, state: &GuiState, blocked: bool, point: (f32, f32)) -> Option<Boundary> {
        if !self.context.as_ref()?.valid(state, blocked) {
            return None;
        }
        hit_test(&self.boundaries, point, &self.buttons)
    }

    pub fn begin(&self, boundary: Boundary, point: (f32, f32)) -> Option<ResizeDrag> {
        Some(ResizeDrag {
            context: self.context.clone()?,
            boundary,
            origin: point,
            travelled: false,
            last_sent: None,
        })
    }

    pub fn release(
        &mut self,
        mut drag: ResizeDrag,
        point: (f32, f32),
        now: Instant,
    ) -> Option<GuiAction> {
        drag.track(point);
        if drag.travelled {
            self.clicks = None;
            // Always flush the latest release coordinate, even within 50 ms of
            // the previous update; no pending motion can drop the last position.
            return Some(drag.boundary.action(Some(drag.position(point))));
        }
        let double = self
            .clicks
            .take()
            .is_some_and(|(context, boundary, previous, time)| {
                context == drag.context
                    && boundary.same_split(drag.boundary)
                    && now.saturating_duration_since(time) <= DOUBLE_CLICK
                    && (point.0 - previous.0).hypot(point.1 - previous.1) <= HIT_RADIUS * 2.0
            });
        if double {
            Some(drag.boundary.action(None))
        } else {
            self.clicks = Some((drag.context, drag.boundary, point, now));
            None
        }
    }

    pub fn cancel(&mut self) {
        self.clicks = None;
    }

    /// Arrows move an axis boundary right/down (+) or left/up (-). Prefer the
    /// focused pane's edge in that direction, otherwise its opposite edge.
    pub fn keyboard(
        &self,
        state: &GuiState,
        blocked: bool,
        direction: Direction,
    ) -> Option<GuiAction> {
        if !self.context.as_ref()?.valid(state, blocked) {
            return None;
        }
        let focused = state.frame.as_deref()?.active_pane?;
        let (axis, positive) = match direction {
            Direction::Left => (Dir::H, false),
            Direction::Right => (Dir::H, true),
            Direction::Up => (Dir::V, false),
            Direction::Down => (Dir::V, true),
        };
        let boundary = self
            .boundaries
            .iter()
            .filter(|b| b.dir == axis && (b.first == focused || b.second == focused))
            .min_by_key(|b| {
                u8::from(if positive {
                    b.first != focused
                } else {
                    b.second != focused
                })
            })?;
        let step = if positive { KEY_STEP } else { -KEY_STEP };
        Some(boundary.action(Some((boundary.position + step).clamp(0.0, boundary.limit))))
    }
}

pub struct ResizeDrag {
    context: Context,
    pub boundary: Boundary,
    origin: (f32, f32),
    travelled: bool,
    last_sent: Option<Instant>,
}

impl ResizeDrag {
    pub fn valid(&self, state: &GuiState, blocked: bool) -> bool {
        self.context.valid(state, blocked)
            && state.frame.as_deref().is_some_and(|f| {
                let find = |id| {
                    f.layouts
                        .iter()
                        .find(|r| r.pane_id == id && r.tab_id == self.boundary.tab_id)
                };
                find(self.boundary.first)
                    .zip(find(self.boundary.second))
                    .is_some_and(|(a, b)| adjacent(a, b, self.boundary.dir))
            })
    }

    fn position(&self, point: (f32, f32)) -> f32 {
        let delta =
            coordinates(self.boundary.dir, point).0 - coordinates(self.boundary.dir, self.origin).0;
        (self.boundary.position + delta / self.boundary.pixels_per_cell)
            .clamp(0.0, self.boundary.limit)
    }

    fn track(&mut self, point: (f32, f32)) {
        let delta =
            coordinates(self.boundary.dir, point).0 - coordinates(self.boundary.dir, self.origin).0;
        self.travelled |= delta.abs() > 1.0;
    }

    pub fn moved(&mut self, point: (f32, f32), now: Instant) -> Option<GuiAction> {
        self.track(point);
        if !self.travelled
            || self
                .last_sent
                .is_some_and(|last| now.saturating_duration_since(last) < INTERVAL)
        {
            return None;
        }
        self.last_sent = Some(now);
        Some(self.boundary.action(Some(self.position(point))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Node, Rect};

    const CELL: (f32, f32) = (8.0, 18.0);

    fn rect(id: u64, col: u16, row: u16, cols: u16, rows: u16) -> PaneRect {
        PaneRect {
            pane_id: id,
            tab_id: 1,
            col,
            row,
            cols,
            rows,
        }
    }

    fn setup(rects: Vec<PaneRect>, snap: bool) -> (ResizeState, GuiState) {
        let boxes = if snap {
            geometry::snap_boxes(&rects, CELL, (1000.0, 1000.0))
        } else {
            geometry::plain_boxes(&rects, CELL)
        };
        let frames: Vec<_> = rects
            .iter()
            .zip(boxes)
            .map(|(r, b)| (r.pane_id, b))
            .collect();
        let mut frame = super::super::snapshot::sample_frame();
        frame.active_tab = Some(1);
        frame.active_pane = Some(rects[0].pane_id);
        frame.viewport = crate::desktop_protocol::Viewport { cols: 81, rows: 41 };
        frame.layouts = rects;
        let state = GuiState {
            pane_resize: true,
            connection: ConnectionState::Connected,
            frame: Some(std::sync::Arc::new(frame)),
            ..Default::default()
        };
        let mut resize = ResizeState::default();
        resize.refresh(&state, &frames, vec![], CELL);
        (resize, state)
    }

    fn position(action: Option<GuiAction>) -> Option<f32> {
        match action {
            Some(GuiAction::ResizePane { position, .. }) => position,
            _ => None,
        }
    }

    #[test]
    fn snap_fixture_really_has_touching_frames() {
        for (rects, axis) in [
            (vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], 0),
            (vec![rect(1, 0, 0, 81, 20), rect(2, 0, 21, 81, 20)], 1),
        ] {
            let snapped = geometry::snap_boxes(&rects, CELL, (1000.0, 1000.0));
            let plain = geometry::plain_boxes(&rects, CELL);
            assert_eq!(snapped[0][axis] + snapped[0][axis + 2], snapped[1][axis]);
            assert!(plain[0][axis] + plain[0][axis + 2] < plain[1][axis]);
        }
    }

    #[test]
    fn side_by_side_stacked_and_nested_boundaries_in_both_modes() {
        for snap in [false, true] {
            for (rects, expected) in [
                (
                    vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)],
                    vec![Dir::H],
                ),
                (
                    vec![rect(1, 0, 0, 81, 20), rect(2, 0, 21, 81, 20)],
                    vec![Dir::V],
                ),
                (
                    vec![
                        rect(1, 0, 0, 40, 41),
                        rect(2, 41, 0, 40, 20),
                        rect(3, 41, 21, 40, 20),
                    ],
                    vec![Dir::H, Dir::H, Dir::V],
                ),
            ] {
                let (resize, state) = setup(rects, snap);
                assert_eq!(
                    resize.boundaries.iter().map(|b| b.dir).collect::<Vec<_>>(),
                    expected
                );
                for b in &resize.boundaries {
                    // In snap mode the lower pane's header begins exactly at a
                    // horizontal divider, so hit just above that header instead.
                    let p = if b.dir == Dir::H {
                        (b.line, (b.start + b.end) / 2.0)
                    } else {
                        ((b.start + b.end) / 2.0, b.line - 1.0)
                    };
                    assert!(resize.hit(&state, false, p).is_some());
                }
            }
        }
    }

    #[test]
    fn band_does_not_steal_headers_grids_or_close_buttons() {
        let (mut resize, state) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], true);
        let b = resize.boundaries[0];
        let header_y = b.start + 10.0;
        assert!(
            resize
                .hit(&state, false, (b.line - 2.0, header_y))
                .is_none()
        );
        assert!(
            resize
                .hit(&state, false, (b.line + 2.0, header_y))
                .is_none()
        );
        let body_y = b.start + HEADER_HEIGHT + 10.0;
        assert!(resize.hit(&state, false, (b.line - 4.0, body_y)).is_some());
        assert!(resize.hit(&state, false, (b.line + 4.1, body_y)).is_none());
        assert!(resize.hit(&state, false, (b.line - 20.0, body_y)).is_none());
        // Explicit close-button exclusions also win even if a theme places the
        // button outside the ordinary header strip.
        resize.buttons.push([b.line - 4.0, body_y - 2.0, 8.0, 4.0]);
        assert!(resize.hit(&state, false, (b.line, body_y)).is_none());
    }

    #[test]
    fn incomplete_or_tui_viewport_disables_resize_until_native_layout_arrives() {
        let native = vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)];
        let (resize, mut state) = setup(native.clone(), false);
        let boundary = resize.boundaries[0];
        let point = (boundary.line, boundary.start + 100.0);
        let drag = resize.begin(boundary, point).unwrap();
        assert!(resize.hit(&state, false, point).is_some());
        assert!(drag.valid(&state, false));
        for fallback in [
            vec![rect(1, 0, 0, 40, 40), rect(2, 41, 0, 40, 40)],
            vec![rect(1, 4, 0, 36, 40), rect(2, 41, 0, 40, 40)],
            vec![rect(1, 0, 1, 40, 40), rect(2, 41, 1, 40, 40)],
            vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 41, 41)],
        ] {
            std::sync::Arc::make_mut(state.frame.as_mut().unwrap()).layouts = fallback;
            assert!(resize.hit(&state, false, point).is_none());
            assert!(resize.keyboard(&state, false, Direction::Right).is_none());
            assert!(!drag.valid(&state, false));
        }
        std::sync::Arc::make_mut(state.frame.as_mut().unwrap()).layouts = native;
        assert!(resize.hit(&state, false, point).is_some());
        assert!(drag.valid(&state, false));
    }

    #[test]
    fn absent_capability_modal_menu_zoom_and_changed_hub_are_inert() {
        let (resize, mut state) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], false);
        let b = resize.boundaries[0];
        let p = (b.line, b.start + 100.0);
        assert!(resize.hit(&state, false, p).is_some());
        assert!(resize.keyboard(&state, false, Direction::Right).is_some());
        assert!(resize.hit(&state, true, p).is_none());
        assert!(resize.keyboard(&state, true, Direction::Right).is_none());
        state.pane_resize = false;
        assert!(resize.hit(&state, false, p).is_none());
        assert!(resize.keyboard(&state, false, Direction::Right).is_none());
        state.pane_resize = true;
        state.active_hub = "other".into();
        assert!(resize.hit(&state, false, p).is_none());
        state.active_hub = "local".into();
        std::sync::Arc::make_mut(state.frame.as_mut().unwrap())
            .layouts
            .truncate(1);
        assert!(resize.hit(&state, false, p).is_none());
    }

    #[test]
    fn snap_and_plain_drag_use_cell_size_not_pane_chrome_or_spare_pixels() {
        for snap in [false, true] {
            let (mut resize, _) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], snap);
            let b = resize.boundaries[0];
            let p = (b.line, (b.start + b.end) / 2.0);
            let drag = resize.begin(b, p).unwrap();
            assert_eq!(
                position(resize.release(drag, (p.0 + 16.0, p.1), Instant::now())),
                Some(42.5)
            );

            let (mut resize, _) = setup(vec![rect(1, 0, 0, 81, 20), rect(2, 0, 21, 81, 20)], snap);
            let b = resize.boundaries[0];
            let p = ((b.start + b.end) / 2.0, b.line);
            let drag = resize.begin(b, p).unwrap();
            assert_eq!(
                position(resize.release(drag, (p.0, p.1 + 36.0), Instant::now())),
                Some(22.5)
            );
        }
    }

    #[test]
    fn changing_topology_during_drag_invalidates_nonadjacent_panes() {
        let (resize, mut state) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], false);
        let b = resize.boundaries[0];
        let drag = resize.begin(b, (b.line, b.start + 10.0)).unwrap();
        assert!(drag.valid(&state, false));
        let frame = std::sync::Arc::make_mut(state.frame.as_mut().unwrap());
        frame.layouts = vec![
            rect(1, 0, 0, 19, 41),
            rect(3, 20, 0, 20, 41),
            rect(2, 41, 0, 40, 41),
        ];
        assert!(!drag.valid(&state, false));
    }

    #[test]
    fn absolute_drag_coalesces_at_twenty_hz_and_flushes_latest_release() {
        let (mut resize, state) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], false);
        let b = resize.boundaries[0];
        let p = (b.line, b.start + 100.0);
        let mut drag = resize.begin(b, p).unwrap();
        assert!(drag.valid(&state, false));
        let now = Instant::now();
        assert_eq!(position(drag.moved((p.0 + 8.0, p.1), now)), Some(41.5));
        for ms in 1..50 {
            assert!(
                drag.moved((p.0 + ms as f32, p.1), now + Duration::from_millis(ms))
                    .is_none()
            );
        }
        assert_eq!(
            position(drag.moved((p.0 + 16.0, p.1), now + INTERVAL)),
            Some(42.5)
        );
        assert_eq!(
            position(resize.release(
                drag,
                (p.0 + 24.0, p.1),
                now + INTERVAL + Duration::from_millis(1)
            )),
            Some(43.5)
        );
    }

    #[test]
    fn release_without_motion_event_and_clamping_use_final_coordinate() {
        let (mut resize, _) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], false);
        let b = resize.boundaries[0];
        let p = (b.line, b.start + 100.0);
        let drag = resize.begin(b, p).unwrap();
        assert_eq!(
            position(resize.release(drag, (p.0 - 10000.0, p.1), Instant::now())),
            Some(0.0)
        );
        let mut tree = Node::Leaf(1);
        tree.split_with(1, 2, Dir::H, 0.5);
        let area = Rect {
            x: 0,
            y: 0,
            w: 81,
            h: 41,
        };
        assert!(tree.set_boundary(1, 2, Dir::H, Some(0.0), area));
        let mut rects = Vec::new();
        tree.layout(area, &mut rects);
        assert_eq!(rects[0].1.w, 4); // existing five-percent ratio clamp
        assert!(tree.set_boundary(1, 2, Dir::H, Some(8.5), area));
        rects.clear();
        tree.layout(area, &mut rects);
        assert_eq!(rects[0].1.w, 8);
    }

    #[test]
    fn double_click_resets_only_the_same_boundary_and_drag_is_not_a_click() {
        let (mut resize, _) = setup(vec![rect(1, 0, 0, 40, 41), rect(2, 41, 0, 40, 41)], false);
        let b = resize.boundaries[0];
        let p = (b.line, b.start + 100.0);
        let now = Instant::now();
        let first = resize.begin(b, p).unwrap();
        assert!(resize.release(first, p, now).is_none());
        let second = resize.begin(b, p).unwrap();
        assert!(matches!(
            resize.release(second, p, now + Duration::from_millis(100)),
            Some(GuiAction::ResizePane { position: None, .. })
        ));
        let drag = resize.begin(b, p).unwrap();
        assert!(position(resize.release(drag, (p.0 + 16.0, p.1), now)).is_some());
        let click = resize.begin(b, p).unwrap();
        assert!(resize.release(click, p, now).is_none());
        resize.cancel();
        let click = resize.begin(b, p).unwrap();
        assert!(resize.release(click, p, now).is_none());
    }

    #[test]
    fn keyboard_moves_boundaries_in_small_steps_on_both_axes() {
        let (resize, state) = setup(
            vec![
                rect(1, 0, 0, 40, 41),
                rect(2, 41, 0, 40, 20),
                rect(3, 41, 21, 40, 20),
            ],
            false,
        );
        assert_eq!(
            position(resize.keyboard(&state, false, Direction::Right)),
            Some(42.5)
        );
        assert_eq!(
            position(resize.keyboard(&state, false, Direction::Left)),
            Some(38.5)
        );
        assert!(resize.keyboard(&state, false, Direction::Up).is_none());
        let mut state = state;
        std::sync::Arc::make_mut(state.frame.as_mut().unwrap()).active_pane = Some(2);
        assert_eq!(
            position(resize.keyboard(&state, false, Direction::Down)),
            Some(22.5)
        );
        assert_eq!(
            position(resize.keyboard(&state, false, Direction::Up)),
            Some(18.5)
        );
    }
}
