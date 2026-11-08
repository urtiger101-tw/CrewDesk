//! Toolkit-free view model: what the AcmeUI painter draws for the current frame. Pixel
//! boxes come from the same geometry as [`viewport`], so the grid the PTY was sized to
//! always fits the pane body that is painted.
use super::caret::{Caret, CaretCell, CaretState};
use super::geometry;
use super::grid::{self, Run};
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
    pub caret: Caret,
    pub caret_cell: CaretCell,
    /// Pixel box of the whole pane frame, relative to the pane area origin.
    pub frame: [f32; 4],
    pub runs: Vec<Run>,
    /// Selected cell spans `(row, col, cols)`.
    pub selection: Vec<(u16, u16, u16)>,
    /// Role of this pane in a header drag-to-move gesture.
    pub drag: PaneDrag,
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

pub fn panes(
    frame: &GridFrame,
    cell: (f32, f32),
    on: bool,
    selection: Option<&Selection>,
) -> Vec<PaneView> {
    let rects = tab_rects(frame);
    let lanes = geometry::lanes(&rects);
    rects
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
                caret,
                caret_cell,
                frame: [px, py, pw.max(40.0), ph.max(40.0)],
                runs: grid::runs(pane),
                selection: selection
                    .filter(|s| s.pane_id == rect.pane_id)
                    .map(|s| s.spans(pane.cols))
                    .unwrap_or_default(),
                drag: PaneDrag::None,
            })
        })
        .collect()
}

/// The cell grid that fits the given pixel area for the current layout.
pub fn viewport(frame: &GridFrame, area: (f32, f32), cell: (f32, f32)) -> (u16, u16) {
    geometry::fit(area, cell, geometry::deepest(&tab_rects(frame)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_frame_yields_painted_panes_with_runs() {
        let frame = super::super::snapshot::sample_frame();
        let views = panes(&frame, (8.0, 18.0), true, None);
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
        let (cols, rows) = viewport(&frame, (1000.0, 600.0), (8.0, 18.0));
        assert!(cols > 20 && rows > 5);
        assert!(f32::from(cols) * 8.0 <= 1000.0);
    }
}
