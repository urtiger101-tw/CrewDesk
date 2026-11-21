//! Toolkit-free view model: what the AcmeUI painter draws for the current frame. Pixel
//! boxes come from the same geometry as [`viewport`], so the grid the PTY was sized to
//! always fits the pane body that is painted.
use super::caret::{Caret, CaretCell, CaretState};
use super::geometry;
use super::grid::Run;
pub use super::grid::RunCache;
use super::selection::Selection;
use crate::desktop_model::ConnectionState;
use crate::desktop_protocol::{GridFrame, PaneGrid, PaneState};

pub fn state_name(state: PaneState) -> &'static str {
    match state {
        PaneState::Idle => "idle",
        PaneState::Working => "working",
        PaneState::Blocked => "blocked",
        PaneState::Done => "done",
        PaneState::Unknown => "unknown",
    }
}

pub fn connection_name(c: ConnectionState) -> &'static str {
    match c {
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Disconnected => "disconnected",
        ConnectionState::Unavailable => "unavailable",
    }
}

/// One visible pane of the active tab.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneView {
    pub pane_id: u64,
    pub title: String,
    pub state: PaneState,
    pub focused: bool,
    pub autofocus: bool,
    pub rows: u16,
    pub cols: u16,
    pub history_rows: u32,
    pub history_offset: u32,
    pub caret: Caret,
    pub caret_cell: CaretCell,
    /// Pixel box of the whole pane frame, relative to the pane area origin.
    pub frame: [f32; 4],
    pub runs: Vec<Run>,
    /// Selected cell spans `(row, col, cols)`.
    pub selection: Vec<(u16, u16, u16)>,
    /// Role of this pane in a header drag-to-move gesture.
    pub drag: PaneDrag,
    /// Snap mode: the frame was grown to touch its neighbours; suppress the outer glow.
    pub snapped: bool,
}

/// Header drag-to-move: the dragged pane and the pane it would swap with on release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaneDrag {
    #[default]
    None,
    /// This pane is being dragged.
    Source,
    /// Releasing now swaps the dragged pane into this pane's slot.
    Target,
}

/// The caret a pane draws this instant, and the cell it sits in. A focused pane blinks;
/// an unfocused one is steady. The cell is clamped to the grid because vt100 allows the
/// cursor one past the last column while a wrap is pending.
pub fn caret(pane: &PaneGrid, focused: bool, on: bool) -> (Caret, CaretCell) {
    let state = CaretState {
        row: pane.cursor.row,
        col: pane.cursor.col,
        visible: pane.cursor.visible,
        focused,
    };
    (state.draw(on), state.cell(pane.rows, pane.cols))
}

fn tab_rects(frame: &GridFrame) -> Vec<crate::desktop_protocol::PaneRect> {
    frame
        .layouts
        .iter()
        .filter(|rect| frame.active_tab.is_none_or(|t| rect.tab_id == t))
        .copied()
        .collect()
}

fn pane_title(frame: &GridFrame, pane_id: u64) -> (String, PaneState, bool) {
    let meta = frame.pane_metadata.iter().find(|m| m.pane_id == pane_id);
    let title = meta.map_or_else(
        || format!("p{pane_id}"),
        |m| match &m.agent {
            Some(agent) if !m.title.contains(agent.as_str()) => format!("{} · {agent}", m.title),
            _ => m.title.clone(),
        },
    );
    let state = meta.map_or(PaneState::Unknown, |m| m.state);
    (title, state, meta.is_some_and(|m| m.autofocus))
}

/// `snap` is the pane area size when snap (magnetic) mode is on: frames then grow to
/// touch each other and the area edges, leaving no empty strip between panes.
#[cfg(test)]
pub fn panes(
    frame: &GridFrame,
    cell: (f32, f32),
    on: bool,
    selection: Option<&Selection>,
    snap: Option<(f32, f32)>,
) -> Vec<PaneView> {
    panes_cached(frame, cell, on, selection, snap, &mut RunCache::default())
}

/// [`panes`] reusing the runs of rows that did not change since the last call on `cache`.
pub fn panes_cached(
    frame: &GridFrame,
    cell: (f32, f32),
    on: bool,
    selection: Option<&Selection>,
    snap: Option<(f32, f32)>,
    cache: &mut RunCache,
) -> Vec<PaneView> {
    let rects = tab_rects(frame);
    let lanes = geometry::lanes(&rects);
    let mut views: Vec<PaneView> = rects
        .iter()
        .filter_map(|rect| {
            let pane = frame.panes.iter().find(|p| p.pane_id == rect.pane_id)?;
            let (title, state, autofocus) = pane_title(frame, rect.pane_id);
            let (px, py, pw, ph) = geometry::pane_box(rect, lanes[&rect.pane_id], cell);
            let focused = frame.active_pane == Some(rect.pane_id);
            let (caret, caret_cell) = caret(pane, focused, on);
            Some(PaneView {
                pane_id: rect.pane_id,
                title,
                state,
                focused,
                autofocus,
                rows: pane.rows,
                cols: pane.cols,
                history_rows: if pane.modes.alternate_screen {
                    0
                } else {
                    pane.history.available_rows
                },
                history_offset: 0,
                caret,
                caret_cell,
                frame: [px, py, pw.max(40.0), ph.max(40.0)],
                runs: cache.runs(pane),
                selection: selection
                    .filter(|s| s.pane_id == rect.pane_id)
                    .map(|s| s.spans(pane.cols))
                    .unwrap_or_default(),
                drag: PaneDrag::None,
                snapped: false,
            })
        })
        .collect();
    cache.retain(|id| views.iter().any(|v| v.pane_id == id));
    if let Some(area) = snap {
        // Only panes that are drawn take part, so the rects and boxes stay aligned.
        let shown: Vec<_> = views
            .iter()
            .filter_map(|v| rects.iter().find(|r| r.pane_id == v.pane_id).copied())
            .collect();
        for (view, frame) in views
            .iter_mut()
            .zip(geometry::snap_boxes(&shown, cell, area))
        {
            view.frame = frame;
            view.snapped = true;
        }
    }
    views
}

/// The cell grid that fits the given pixel area for the current layout.
/// Snap mode uses the same `deepest` viewport reserve as plain mode so turning snap on
/// never resizes a PTY. Monotonic refitting in `App` prevents resize cycles.
pub fn viewport(frame: &GridFrame, area: (f32, f32), cell: (f32, f32), snap: bool) -> (u16, u16) {
    let rects = tab_rects(frame);
    let stack = if snap {
        geometry::snap_stack(&rects)
    } else {
        geometry::deepest(&rects)
    };
    geometry::fit(area, cell, stack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_frame_yields_painted_panes_with_runs() {
        let frame = super::super::snapshot::sample_frame();
        let views = panes(&frame, (8.0, 18.0), true, None, None);
        assert!(!views.is_empty());
        for view in &views {
            assert!(view.frame[2] >= 40.0 && view.frame[3] >= 40.0);
            assert!(!view.title.is_empty());
        }
        assert!(views.iter().any(|v| !v.runs.is_empty()));
        assert_eq!(views.iter().filter(|v| v.focused).count(), 1);
    }

    #[test]
    fn viewport_fits_the_area() {
        let frame = super::super::snapshot::sample_frame();
        let (cols, rows) = viewport(&frame, (1000.0, 600.0), (8.0, 18.0), false);
        assert!(cols > 20 && rows > 5);
        assert!(f32::from(cols) * 8.0 <= 1000.0);
    }

    #[test]
    fn snap_mode_grows_frames_and_marks_them_snapped() {
        let frame = super::super::snapshot::sample_frame();
        let plain = panes(&frame, (8.0, 18.0), true, None, None);
        let snapped = panes(&frame, (8.0, 18.0), true, None, Some((1600.0, 900.0)));
        assert_eq!(plain.len(), snapped.len());
        for (a, b) in plain.iter().zip(&snapped) {
            assert!(!a.snapped && b.snapped);
            assert!(b.frame[2] >= f32::from(b.cols) * 8.0 + geometry::PAD_X);
            assert!(b.frame[3] >= f32::from(b.rows) * 18.0 + geometry::PAD_Y);
            assert_eq!((a.rows, a.cols), (b.rows, b.cols), "the grid is unchanged");
        }
    }
}
