//! Pane geometry shared by the shell and `ui/components/*.slint`. The daemon owns the cell
//! layout; the shell turns cell rectangles into the pixel boxes it paints and derives the
//! viewport the PTYs are sized to. One source of truth means the grid the PTY is told about
//! always fits the box that is drawn.
use crate::desktop_protocol::PaneRect;
use std::collections::HashMap;

/// Horizontal inset of the terminal body inside a pane frame: 4px frame pad plus 4px
/// terminal pad on each side.
pub const PAD_X: f32 = 16.0;
/// Vertical inset of the terminal body: the 26px header strip, its 2px gap and the 2px
/// terminal inset above, mirroring the 4px inset below (26 + 2 + 2 + 2 + 4).
pub const PAD_Y: f32 = 36.0;
/// Space between neighbouring panes.
pub const GAP: f32 = 6.0;
/// The daemon refuses smaller viewports, so the shell must not ask for one.
pub const MIN_COLS: u16 = 20;
pub const MIN_ROWS: u16 = 5;

/// Pane frames that sit to the left of / above one pane. Every stacked pane repeats the
/// header and the gaps, so a split layout needs that much more room for the same grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lanes {
    pub left: u32,
    pub above: u32,
}

fn overlaps(a: (u16, u16), b: (u16, u16)) -> bool {
    a.0 < b.0.saturating_add(b.1) && b.0 < a.0.saturating_add(a.1)
}

/// Count the frames each pane must clear on both axes: a frame left of a pane ends at or
/// before its first column, a frame above ends at or before its first row.
pub fn lanes(rects: &[PaneRect]) -> HashMap<u64, Lanes> {
    rects
        .iter()
        .map(|pane| {
            let rows = (pane.row, pane.rows);
            let cols = (pane.col, pane.cols);
            let left = rects
                .iter()
                .filter(|other| {
                    other.pane_id != pane.pane_id
                        && other.col.saturating_add(other.cols) <= pane.col
                        && overlaps(rows, (other.row, other.rows))
                })
                .count();
            let above = rects
                .iter()
                .filter(|other| {
                    other.pane_id != pane.pane_id
                        && other.row.saturating_add(other.rows) <= pane.row
                        && overlaps(cols, (other.col, other.cols))
                })
                .count();
            (
                pane.pane_id,
                Lanes {
                    left: left as u32,
                    above: above as u32,
                },
            )
        })
        .collect()
}

/// How many frames share one row (columns axis) and one column (rows axis): the reserve the
/// viewport has to leave for headers and gaps.
pub fn deepest(rects: &[PaneRect]) -> (u32, u32) {
    let lanes = lanes(rects);
    let cols = lanes.values().map(|l| l.left + 1).max().unwrap_or(1);
    let rows = lanes.values().map(|l| l.above + 1).max().unwrap_or(1);
    (cols.max(1), rows.max(1))
}

/// The cell grid that fits `area` when `stack` pane frames share each axis.
pub fn fit(area: (f32, f32), cell: (f32, f32), stack: (u32, u32)) -> (u16, u16) {
    let count = |available: f32, cell: f32, reserved: f32| {
        let cells = ((available - reserved) / cell.max(1.0)).floor();
        cells.clamp(0.0, f32::from(u16::MAX)) as u16
    };
    let cols = count(area.0, cell.0, stack.0 as f32 * (PAD_X + GAP));
    let rows = count(area.1, cell.1, stack.1 as f32 * (PAD_Y + GAP));
    (cols.max(MIN_COLS), rows.max(MIN_ROWS))
}

/// A pane's pixel box. The frame chrome and the gap are added on top of the pane's own cell
/// extent, so the painted body is never smaller than `rows × cols` characters.
pub fn pane_box(pane: &PaneRect, lanes: Lanes, cell: (f32, f32)) -> (f32, f32, f32, f32) {
    let x = f32::from(pane.col) * cell.0 + lanes.left as f32 * (PAD_X + GAP) + GAP / 2.0;
    let y = f32::from(pane.row) * cell.1 + lanes.above as f32 * (PAD_Y + GAP) + GAP / 2.0;
    let width = f32::from(pane.cols) * cell.0 + PAD_X;
    let height = f32::from(pane.rows) * cell.1 + PAD_Y;
    (x, y, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: (f32, f32) = (8.4, 18.0);
    const AREA: (f32, f32) = (1240.0, 700.0);

    fn rect(pane_id: u64, row: u16, col: u16, rows: u16, cols: u16) -> PaneRect {
        PaneRect {
            pane_id,
            tab_id: 1,
            row,
            col,
            rows,
            cols,
        }
    }

    /// The pre-fix arithmetic from `workspace-view.slint`, kept as the reproduction: it
    /// reserved a fixed 36px for rows however many frames were stacked.
    fn old_fit(area: (f32, f32), cell: (f32, f32)) -> (u16, u16) {
        (
            ((area.0 - 16.0) / cell.0).floor() as u16,
            ((area.1 - 36.0) / cell.1).floor() as u16,
        )
    }

    /// How far the lowest pane edge sticks out below the window.
    fn overflow(area: (f32, f32), layout: &[PaneRect], cell: (f32, f32)) -> f32 {
        let lanes = lanes(layout);
        layout
            .iter()
            .map(|pane| {
                let (_, y, _, h) = pane_box(pane, lanes[&pane.pane_id], cell);
                y + h - area.1
            })
            .fold(f32::MIN, f32::max)
    }

    #[test]
    fn the_old_formula_cut_the_bottom_off_a_split_layout() {
        // Two panes stacked: each needs its own 26px header plus the gaps.
        let (cols, rows) = old_fit(AREA, CELL);
        let layout = [
            rect(1, 0, 0, rows / 2, cols),
            rect(2, rows / 2, 0, rows - rows / 2, cols),
        ];
        assert!(
            overflow(AREA, &layout, CELL) > 0.0,
            "the pre-fix formula must reproduce the reported clipping"
        );
    }

    #[test]
    fn the_fit_accounts_for_every_stacked_frame() {
        let layout = [rect(1, 0, 0, 1, 1), rect(2, 1, 0, 1, 1)];
        assert_eq!(deepest(&layout), (1, 2), "two panes share one column");
        let (cols, rows) = fit(AREA, CELL, deepest(&layout));
        let split = [
            rect(1, 0, 0, rows / 2, cols),
            rect(2, rows / 2, 0, rows - rows / 2, cols),
        ];
        assert!(
            overflow(AREA, &split, CELL) <= 0.0,
            "the split layout must fit inside the window"
        );
    }

    #[test]
    fn a_single_pane_fills_the_area_without_clipping() {
        let layout = [rect(1, 0, 0, 1, 1)];
        let (cols, rows) = fit(AREA, CELL, deepest(&layout));
        let single = [rect(1, 0, 0, rows, cols)];
        assert!(overflow(AREA, &single, CELL) <= 0.0, "single pane must fit");
        let (_, _, _, h) = pane_box(&single[0], Lanes::default(), CELL);
        assert!(
            AREA.1 - h < CELL.1 + PAD_Y + GAP,
            "the grid must use the available height, got {h} of {}",
            AREA.1
        );
    }

    #[test]
    fn side_by_side_panes_do_not_clip_the_right_column() {
        let layout = [rect(1, 0, 0, 1, 1), rect(2, 0, 1, 1, 1)];
        assert_eq!(deepest(&layout).0, 2, "two panes share one row");
        let (cols, rows) = fit(AREA, CELL, deepest(&layout));
        let split = [
            rect(1, 0, 0, rows, cols / 2),
            rect(2, 0, cols / 2, rows, cols - cols / 2),
        ];
        let lanes = lanes(&split);
        let (x, _, w, _) = pane_box(&split[1], lanes[&2], CELL);
        assert!(
            x + w <= AREA.0,
            "the right pane must stay inside the window: {} > {}",
            x + w,
            AREA.0
        );
    }

    #[test]
    fn every_pane_body_is_at_least_its_cell_grid() {
        let layout = [
            rect(1, 0, 0, 24, 80),
            rect(2, 24, 0, 12, 40),
            rect(3, 24, 40, 12, 40),
        ];
        let lanes = lanes(&layout);
        for pane in &layout {
            let (_, _, w, h) = pane_box(pane, lanes[&pane.pane_id], CELL);
            let (w, h) = (w - PAD_X, h - PAD_Y);
            assert!(
                w + 0.001 >= f32::from(pane.cols) * CELL.0,
                "pane {} body is narrower than its columns",
                pane.pane_id
            );
            assert!(
                h + 0.001 >= f32::from(pane.rows) * CELL.1,
                "pane {} body is shorter than its rows",
                pane.pane_id
            );
        }
    }

    #[test]
    fn lane_offsets_follow_the_layout() {
        let layout = [
            rect(1, 0, 0, 12, 80),
            rect(2, 12, 0, 12, 80),
            rect(3, 0, 80, 24, 80),
        ];
        let lanes = lanes(&layout);
        assert_eq!(lanes[&1], Lanes { left: 0, above: 0 });
        assert_eq!(lanes[&2], Lanes { left: 0, above: 1 });
        assert_eq!(lanes[&3], Lanes { left: 2, above: 0 });
        assert_eq!(deepest(&layout), (3, 2));
    }

    #[test]
    fn a_tiny_area_still_reports_the_daemon_minimum() {
        assert_eq!(fit((10.0, 10.0), CELL, (1, 1)), (MIN_COLS, MIN_ROWS));
    }
}
