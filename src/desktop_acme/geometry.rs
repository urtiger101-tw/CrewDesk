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

/// Count the frames each pane must clear on both axes using longest-chain offsets.
/// First preserve vertical separation for panes with overlapping columns. Then preserve
/// horizontal separation unless the original rows and their above offsets already guarantee
/// a vertical gap. This also covers diagonal neighbours whose chrome shifts would overlap.
pub fn lanes(rects: &[PaneRect]) -> HashMap<u64, Lanes> {
    let mut above_offsets: HashMap<u64, u32> = HashMap::new();
    let mut by_row = rects.to_vec();
    by_row.sort_by_key(|p| (p.row, p.pane_id));
    for pane in &by_row {
        let cols = (pane.col, pane.cols);
        let max_above = rects
            .iter()
            .filter(|other| {
                other.pane_id != pane.pane_id
                    && other.row.saturating_add(other.rows) <= pane.row
                    && (other.rows > 0 || other.row < pane.row)
                    && overlaps(cols, (other.col, other.cols))
            })
            .map(|other| above_offsets.get(&other.pane_id).copied().unwrap_or(0))
            .max();
        let offset = max_above.map_or(0, |m| m + 1);
        above_offsets.insert(pane.pane_id, offset);
    }

    let mut left_offsets: HashMap<u64, u32> = HashMap::new();
    let mut by_col = rects.to_vec();
    by_col.sort_by_key(|p| (p.col, p.pane_id));
    for pane in &by_col {
        let max_left = rects
            .iter()
            .filter(|other| {
                let vertically_separated = (other.row.saturating_add(other.rows) <= pane.row
                    && above_offsets[&other.pane_id] < above_offsets[&pane.pane_id])
                    || (pane.row.saturating_add(pane.rows) <= other.row
                        && above_offsets[&pane.pane_id] < above_offsets[&other.pane_id]);
                other.pane_id != pane.pane_id
                    && other.col.saturating_add(other.cols) <= pane.col
                    && (other.cols > 0 || other.col < pane.col)
                    && !vertically_separated
            })
            .map(|other| left_offsets.get(&other.pane_id).copied().unwrap_or(0))
            .max();
        let offset = max_left.map_or(0, |m| m + 1);
        left_offsets.insert(pane.pane_id, offset);
    }

    rects
        .iter()
        .map(|pane| {
            (
                pane.pane_id,
                Lanes {
                    left: left_offsets.get(&pane.pane_id).copied().unwrap_or(0),
                    above: above_offsets.get(&pane.pane_id).copied().unwrap_or(0),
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

/// The `(start, length)` of a pane on one axis.
type Span = fn(&PaneRect) -> (u16, u16);

fn row_span(pane: &PaneRect) -> (u16, u16) {
    (pane.row, pane.rows)
}

fn col_span(pane: &PaneRect) -> (u16, u16) {
    (pane.col, pane.cols)
}

/// Split panes into strips along one axis at every full-length cut: a cut is a line that
/// no pane crosses, so every pane lies wholly before or after it. The daemon lays panes
/// out as a binary split tree, so its splits are such cuts whatever the cell rounding.
fn strips(panes: &[PaneRect], span: Span) -> Vec<Vec<PaneRect>> {
    let mut sorted = panes.to_vec();
    sorted.sort_by_key(span);
    let mut out: Vec<Vec<PaneRect>> = Vec::new();
    let mut end = 0u16;
    for pane in sorted {
        let (start, len) = span(&pane);
        match out.last_mut() {
            Some(strip) if start < end => strip.push(pane),
            _ => out.push(vec![pane]),
        }
        end = end.max(start.saturating_add(len));
    }
    out
}

/// One level of the split tree recovered from the cell rectangles.
enum Cut {
    Leaf(PaneRect),
    /// Stacked strips, top to bottom (full-width cuts).
    Rows(Vec<Vec<PaneRect>>),
    /// Side-by-side strips, left to right (full-height cuts).
    Cols(Vec<Vec<PaneRect>>),
    /// No full-length cut: not a split-tree layout. Kept only so nothing panics.
    Tangle,
}

fn cut(panes: &[PaneRect]) -> Cut {
    if let [pane] = panes {
        return Cut::Leaf(*pane);
    }
    // Full-width cuts first. Two adjacent rows whose inner splits happen to line up also
    // have a full-height cut, and taking the row cut keeps those splits independent, so a
    // one-cell rounding difference between the rows never changes the reserve.
    let rows = strips(panes, row_span);
    if rows.len() > 1 {
        return Cut::Rows(rows);
    }
    let cols = strips(panes, col_span);
    if cols.len() > 1 {
        return Cut::Cols(cols);
    }
    Cut::Tangle
}

/// Frames each axis must reserve so `panes` fit as a snapped tile: a leaf needs one frame,
/// strips side by side add up, strips stacked across the axis need their widest.
fn reserve(panes: &[PaneRect]) -> (u32, u32) {
    match cut(panes) {
        Cut::Leaf(_) => (1, 1),
        Cut::Rows(strips) => strips
            .iter()
            .map(|s| reserve(s))
            .fold((1, 0), |a, r| (a.0.max(r.0), a.1 + r.1)),
        Cut::Cols(strips) => strips
            .iter()
            .map(|s| reserve(s))
            .fold((0, 1), |a, r| (a.0 + r.0, a.1.max(r.1))),
        Cut::Tangle => deepest(panes),
    }
}

fn first(panes: &[PaneRect], span: Span) -> u16 {
    panes.iter().map(|p| span(p).0).min().unwrap_or(0)
}

/// Lay `panes` out inside `region` (`[x, y, width, height]`, pixels). Each strip but the
/// last gets its own cells up to the next strip, plus one frame reserve per frame it
/// stacks; the last strip takes the rest, so neighbouring strips share one edge.
fn place(panes: &[PaneRect], region: [f32; 4], cell: (f32, f32), out: &mut HashMap<u64, [f32; 4]>) {
    let [x, y, w, h] = region;
    match cut(panes) {
        Cut::Leaf(pane) => {
            let need_w = f32::from(pane.cols) * cell.0 + PAD_X;
            let need_h = f32::from(pane.rows) * cell.1 + PAD_Y;
            out.insert(pane.pane_id, [x, y, w.max(need_w), h.max(need_h)]);
        }
        Cut::Rows(strips) => {
            let mut top = y;
            for (i, strip) in strips.iter().enumerate() {
                let height = match strips.get(i + 1) {
                    Some(next) => {
                        let cells = first(next, row_span) - first(strip, row_span);
                        f32::from(cells) * cell.1 + reserve(strip).1 as f32 * (PAD_Y + GAP)
                    }
                    None => y + h - top,
                };
                place(strip, [x, top, w, height], cell, out);
                top += height;
            }
        }
        Cut::Cols(strips) => {
            let mut left = x;
            for (i, strip) in strips.iter().enumerate() {
                let width = match strips.get(i + 1) {
                    Some(next) => {
                        let cells = first(next, col_span) - first(strip, col_span);
                        f32::from(cells) * cell.0 + reserve(strip).0 as f32 * (PAD_X + GAP)
                    }
                    None => x + w - left,
                };
                place(strip, [left, y, width, h], cell, out);
                left += width;
            }
        }
        Cut::Tangle => {
            let lanes = lanes(panes);
            let (col0, row0) = (first(panes, col_span), first(panes, row_span));
            for pane in panes {
                let shifted = PaneRect {
                    col: pane.col - col0,
                    row: pane.row - row0,
                    ..*pane
                };
                let (bx, by, bw, bh) = pane_box(&shifted, lanes[&pane.pane_id], cell);
                out.insert(
                    pane.pane_id,
                    [x + bx - GAP / 2.0, y + by - GAP / 2.0, bw, bh],
                );
            }
        }
    }
}

fn drawn(rects: &[PaneRect]) -> Vec<PaneRect> {
    rects
        .iter()
        .filter(|r| r.cols > 0 && r.rows > 0)
        .copied()
        .collect()
}

/// Frames each axis must reserve in snap mode: uses the same `deepest` longest-chain
/// reserve as plain mode so turning snap on never resizes a PTY. Monotonic refitting in
/// `App` guarantees convergence across layouts.
pub fn snap_stack(rects: &[PaneRect]) -> (u32, u32) {
    deepest(rects)
}

/// Plain (unsnapped) layout boxes: each pane body keeps its exact `cols x rows` cell extent,
/// with frame chrome and gaps placed along longest-chain offsets.
pub fn plain_boxes(rects: &[PaneRect], cell: (f32, f32)) -> Vec<[f32; 4]> {
    let lanes = lanes(rects);
    rects
        .iter()
        .map(|pane| {
            let (x, y, w, h) = pane_box(
                pane,
                lanes.get(&pane.pane_id).copied().unwrap_or_default(),
                cell,
            );
            [x, y, w, h]
        })
        .collect()
}

/// Snap ("magnetic") layout: pane frames tile the pane area with no empty strip between
/// them. The area is cut along the daemon's own split lines, recovered from the cell
/// rectangles, so a pane's far edge is exactly where its actual neighbour across the
/// separator begins, and the last panes reach the area edge (inset by half a gap). Every
/// frame keeps room for its whole grid: the cell grids, and so the PTY sizes, are those
/// the daemon laid out.
///
/// If the snapped candidate would overflow the available area on either axis, violate minimum
/// cell extents, or contain overlapping candidate frames, both axes fall back to the plain
/// (unsnapped) layout boxes.
pub fn snap_boxes(rects: &[PaneRect], cell: (f32, f32), area: (f32, f32)) -> Vec<[f32; 4]> {
    let mut boxes = HashMap::new();
    let shown = drawn(rects);
    if !shown.is_empty() {
        let region = [GAP / 2.0, GAP / 2.0, area.0 - GAP, area.1 - GAP];
        place(&shown, region, cell, &mut boxes);
    }
    let plain = plain_boxes(rects, cell);

    let candidate: Vec<[f32; 4]> = rects
        .iter()
        .map(|r| {
            boxes
                .get(&r.pane_id)
                .copied()
                .unwrap_or([GAP / 2.0, GAP / 2.0, 0.0, 0.0])
        })
        .collect();

    // Check if the snapped candidate fits within the area on each axis.
    let fit_x = rects.iter().zip(&candidate).all(|(pane, b)| {
        let need_w = f32::from(pane.cols) * cell.0 + PAD_X;
        b[0] >= GAP / 2.0 - 0.5 && b[0] + b[2] <= area.0 - GAP / 2.0 + 0.5 && b[2] >= need_w - 0.5
    });
    let fit_y = rects.iter().zip(&candidate).all(|(pane, b)| {
        let need_h = f32::from(pane.rows) * cell.1 + PAD_Y;
        b[1] >= GAP / 2.0 - 0.5 && b[1] + b[3] <= area.1 - GAP / 2.0 + 0.5 && b[3] >= need_h - 0.5
    });

    // Check pairwise overlap among candidate boxes (positive-area intersection).
    let no_overlaps = (0..candidate.len()).all(|i| {
        ((i + 1)..candidate.len()).all(|j| {
            let a = candidate[i];
            let b = candidate[j];
            let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
            let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
            overlap_x <= 0.001 || overlap_y <= 0.001
        })
    });

    // In debug/test builds, verify that the plain fallback is pairwise disjoint by construction.
    #[cfg(debug_assertions)]
    {
        for i in 0..plain.len() {
            for j in (i + 1)..plain.len() {
                let a = plain[i];
                let b = plain[j];
                let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
                let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
                debug_assert!(
                    overlap_x <= 0.001 || overlap_y <= 0.001,
                    "plain fallback frames overlap: pane {} {:?} and pane {} {:?} (overlap: {} x {})",
                    rects[i].pane_id,
                    a,
                    rects[j].pane_id,
                    b,
                    overlap_x,
                    overlap_y
                );
            }
        }
    }

    // Never mix axes: if either axis overflows or any candidate frames overlap, fall back
    // to plain boxes for both axes.
    if fit_x && fit_y && no_overlaps {
        candidate
    } else {
        plain
    }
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
        assert_eq!(lanes[&3], Lanes { left: 1, above: 0 });
        assert_eq!(deepest(&layout), (2, 2));
    }

    #[test]
    fn a_tiny_area_still_reports_the_daemon_minimum() {
        assert_eq!(fit((10.0, 10.0), CELL, (1, 1)), (MIN_COLS, MIN_ROWS));
    }

    /// Every point of the area must lie in exactly one snapped frame: no gap, no overlap.
    fn assert_tiles(layout: &[PaneRect], area: (f32, f32)) {
        assert_tiles_with(layout, CELL, area);
    }

    fn assert_tiles_with(layout: &[PaneRect], cell: (f32, f32), area: (f32, f32)) {
        let boxes = snap_boxes(layout, cell, area);
        for (pane, b) in layout.iter().zip(&boxes) {
            assert!(
                b[2] >= f32::from(pane.cols) * cell.0 + PAD_X,
                "grid fits across"
            );
            assert!(
                b[3] >= f32::from(pane.rows) * cell.1 + PAD_Y,
                "grid fits down"
            );
            assert!(
                b[0] + b[2] <= area.0 && b[1] + b[3] <= area.1,
                "inside the area"
            );
        }
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                let a = boxes[i];
                let b = boxes[j];
                let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
                let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
                assert!(
                    overlap_x <= 0.001 || overlap_y <= 0.001,
                    "boxes {i} and {j} overlap: x [{:.1}, {:.1}) vs [{:.1}, {:.1}), y [{:.1}, {:.1}) vs [{:.1}, {:.1})",
                    a[0],
                    a[0] + a[2],
                    b[0],
                    b[0] + b[2],
                    a[1],
                    a[1] + a[3],
                    b[1],
                    b[1] + b[3],
                );
            }
        }
        let lo = GAP / 2.0 + 0.5;
        let mut y = lo;
        while y < area.1 - GAP / 2.0 {
            let mut x = lo;
            while x < area.0 - GAP / 2.0 {
                let covering = boxes
                    .iter()
                    .filter(|b| x >= b[0] && x < b[0] + b[2] && y >= b[1] && y < b[1] + b[3])
                    .count();
                assert_eq!(covering, 1, "point ({x}, {y}) is covered {covering} times");
                x += 3.0;
            }
            y += 3.0;
        }
    }

    /// The pane area a snapped layout of `cols x rows` cells needs, as `fit` reserves it.
    fn snap_area(layout: &[PaneRect], cols: u16, rows: u16) -> (f32, f32) {
        let (sx, sy) = snap_stack(layout);
        (
            f32::from(cols) * CELL.0 + sx as f32 * (PAD_X + GAP) + 0.5,
            f32::from(rows) * CELL.1 + sy as f32 * (PAD_Y + GAP) + 0.5,
        )
    }

    #[test]
    fn snapped_side_by_side_panes_touch_and_fill_the_area() {
        let layout = [rect(1, 0, 0, 30, 60), rect(2, 0, 61, 30, 60)];
        let area = snap_area(&layout, 121, 30);
        let boxes = snap_boxes(&layout, CELL, area);
        assert_eq!(boxes[0][0] + boxes[0][2], boxes[1][0], "left meets right");
        assert_tiles(&layout, area);
    }

    #[test]
    fn snapped_tiles_close_every_inner_gap() {
        // Left column of two panes, one tall pane on the right.
        let layout = [
            rect(1, 0, 0, 14, 60),
            rect(2, 15, 0, 15, 60),
            rect(3, 0, 61, 30, 60),
        ];
        assert_tiles(&layout, snap_area(&layout, 121, 30));
    }

    #[test]
    fn snapped_staggered_splits_leave_no_strip() {
        // The reviewer's case: the two columns split at different rows, so a per-pane
        // "grow to the nearest neighbour" left a strip; shared boundaries do not.
        let layout = [
            rect(1, 0, 0, 14, 60),
            rect(2, 15, 0, 15, 60),
            rect(3, 0, 61, 9, 60),
            rect(4, 10, 61, 20, 60),
        ];
        assert_tiles(&layout, snap_area(&layout, 121, 30));
    }

    #[test]
    fn snap_reserves_frames_match_deepest() {
        let layout = [
            rect(1, 0, 0, 14, 60),
            rect(2, 15, 0, 15, 60),
            rect(3, 0, 61, 9, 60),
            rect(4, 10, 61, 20, 60),
        ];
        // Snap uses the same deepest reserve as plain mode so turning snap on never
        // resizes a PTY.
        assert_eq!(snap_stack(&layout), (2, 2));
        assert_eq!(deepest(&layout), (2, 2));
    }

    #[test]
    fn snapped_one_cell_offset_splits_leave_no_strip() {
        // Review round 4: the rows split at columns 40 and 41. A's right neighbour is B,
        // not D, whose start lies on A's separator cell.
        let cell = (8.0, 18.0);
        let area = (1034.0, 624.0);
        let layout = [
            rect(1, 0, 0, 14, 40),
            rect(2, 0, 41, 14, 80),
            rect(3, 15, 0, 15, 39),
            rect(4, 15, 40, 15, 81),
        ];
        assert_eq!(snap_stack(&layout), (2, 2));
        let boxes = snap_boxes(&layout, cell, area);
        assert_eq!(boxes[0][0] + boxes[0][2], boxes[1][0], "A meets B");
        assert_eq!(boxes[2][0] + boxes[2][2], boxes[3][0], "C meets D");
        assert_eq!(boxes[0][1] + boxes[0][3], boxes[2][1], "A meets C");
        assert_tiles_with(&layout, cell, area);
    }

    #[test]
    fn snapped_aligned_and_offset_splits_both_tile() {
        // The same two rows with their splits on one column, and one cell apart.
        for (top, bottom) in [(40, 40), (40, 41), (41, 40)] {
            let layout = [
                rect(1, 0, 0, 14, top),
                rect(2, 0, top + 1, 14, 120 - top),
                rect(3, 15, 0, 15, bottom),
                rect(4, 15, bottom + 1, 15, 120 - bottom),
            ];
            assert_eq!(snap_stack(&layout), (2, 2), "{top}/{bottom}");
            assert_tiles(&layout, snap_area(&layout, 121, 30));
        }
    }

    /// The daemon's layout for a viewport, as the frame carries it.
    fn daemon_layout(tree: &crate::layout::Node, cols: u16, rows: u16) -> Vec<PaneRect> {
        let mut out = Vec::new();
        let area = crate::layout::Rect {
            x: 0,
            y: 0,
            w: cols,
            h: rows,
        };
        tree.layout(area, &mut out);
        out.into_iter()
            .map(|(id, r)| rect(id as u64, r.y, r.x, r.h, r.w))
            .collect()
    }

    #[test]
    fn snap_refit_converges_for_rows_split_one_cell_apart() {
        use crate::layout::{Dir, Node};
        // Review round 4: two stacked rows, split side by side at 0.50 and 0.49, in a
        // 544px-wide area with 10px cells. Counting rounded boundaries asked for 47 and
        // 50 columns in turn; the reserve from the split structure does not move.
        let row = |ratio, a, b| Node::Split {
            dir: Dir::H,
            ratio,
            a: Box::new(Node::Leaf(a)),
            b: Box::new(Node::Leaf(b)),
        };
        let tree = Node::Split {
            dir: Dir::V,
            ratio: 0.5,
            a: Box::new(row(0.50, 1, 2)),
            b: Box::new(row(0.49, 3, 4)),
        };
        let cell = (10.0, 18.0);
        let area = (544.0, 600.0);
        // Both one-cell-apart (50 columns) and lined-up (47 columns) layouts occur.
        let starts = |layout: &[PaneRect]| {
            let mut cols: Vec<u16> = layout.iter().map(|r| r.col).collect();
            cols.sort_unstable();
            cols.dedup();
            cols.len()
        };
        assert_eq!(starts(&daemon_layout(&tree, 50, 30)), 3);
        assert_eq!(starts(&daemon_layout(&tree, 47, 30)), 2);
        for start in [(50, 30), (47, 30), (80, 24)] {
            let mut size = start;
            let mut seen = vec![size];
            for _ in 0..6 {
                let layout = daemon_layout(&tree, size.0, size.1);
                size = fit(area, cell, snap_stack(&layout));
                seen.push(size);
            }
            let last = *seen.last().unwrap();
            assert_eq!(seen[2..], vec![last; seen.len() - 2][..], "from {start:?}");
            assert_eq!(last, (50, 28), "one stable viewport from {start:?}");
            // That viewport's layout fits and tiles the area.
            let layout = daemon_layout(&tree, last.0, last.1);
            assert_tiles_with(&layout, cell, area);
        }
    }

    #[test]
    fn snap_refit_converges_for_six_pane_tree() {
        use crate::layout::{Dir, Node};
        // Review round 5: H(0.49, V(0.33, p1, V(0.50, p2, p3)), V(0.40, V(0.51, p4, p5), p6))
        // with pane area 1034x624 and cell 10x18.
        let left = Node::Split {
            dir: Dir::V,
            ratio: 0.33,
            a: Box::new(Node::Leaf(1)),
            b: Box::new(Node::Split {
                dir: Dir::V,
                ratio: 0.50,
                a: Box::new(Node::Leaf(2)),
                b: Box::new(Node::Leaf(3)),
            }),
        };
        let right = Node::Split {
            dir: Dir::V,
            ratio: 0.40,
            a: Box::new(Node::Split {
                dir: Dir::V,
                ratio: 0.51,
                a: Box::new(Node::Leaf(4)),
                b: Box::new(Node::Leaf(5)),
            }),
            b: Box::new(Node::Leaf(6)),
        };
        let tree = Node::Split {
            dir: Dir::H,
            ratio: 0.49,
            a: Box::new(left),
            b: Box::new(right),
        };
        let cell = (10.0, 18.0);
        let area = (1034.0, 624.0);

        for start in [(99, 27), (99, 25), (80, 24), (120, 40), (50, 15)] {
            let mut size = start;
            let mut seen = vec![size];
            for _ in 0..6 {
                let layout = daemon_layout(&tree, size.0, size.1);
                size = fit(area, cell, snap_stack(&layout));
                seen.push(size);
            }
            let last = *seen.last().unwrap();
            // Reaches a fixed point within 3 iterations and stays there.
            assert_eq!(seen[3..], vec![last; seen.len() - 3][..], "from {start:?}");
            assert_eq!(last, (99, 27), "one stable viewport from {start:?}");
            let layout = daemon_layout(&tree, last.0, last.1);
            let boxes = snap_boxes(&layout, cell, area);
            for (pane, b) in layout.iter().zip(&boxes) {
                assert!(b[0] + b[2] <= area.0 + 0.5, "inside area width");
                assert!(b[1] + b[3] <= area.1 + 0.5, "inside area height");
                assert!(b[2] >= f32::from(pane.cols) * cell.0 + PAD_X - 0.5);
                assert!(b[3] >= f32::from(pane.rows) * cell.1 + PAD_Y - 0.5);
            }
        }
    }

    #[test]
    fn snap_boxes_fall_back_without_overlap_when_y_overflows() {
        use crate::layout::{Dir, Node};
        // Review round 6: V(0.49, H(0.49,p1,V(0.67,p2,p3)), H(0.51,V(0.51,p4,p5),p6))
        // with area (810, 788) and cell (10, 18).
        let top = Node::Split {
            dir: Dir::H,
            ratio: 0.49,
            a: Box::new(Node::Leaf(1)),
            b: Box::new(Node::Split {
                dir: Dir::V,
                ratio: 0.67,
                a: Box::new(Node::Leaf(2)),
                b: Box::new(Node::Leaf(3)),
            }),
        };
        let bottom = Node::Split {
            dir: Dir::H,
            ratio: 0.51,
            a: Box::new(Node::Split {
                dir: Dir::V,
                ratio: 0.51,
                a: Box::new(Node::Leaf(4)),
                b: Box::new(Node::Leaf(5)),
            }),
            b: Box::new(Node::Leaf(6)),
        };
        let tree = Node::Split {
            dir: Dir::V,
            ratio: 0.49,
            a: Box::new(top),
            b: Box::new(bottom),
        };
        let cell = (10.0, 18.0);
        let area = (810.0, 788.0);
        let layout = daemon_layout(&tree, 74, 36);
        let boxes = snap_boxes(&layout, cell, area);

        // Every grid fits its own frame, and every frame stays inside the area.
        for (pane, b) in layout.iter().zip(&boxes) {
            assert!(
                b[2] >= f32::from(pane.cols) * cell.0 + PAD_X,
                "grid fits across"
            );
            assert!(
                b[3] >= f32::from(pane.rows) * cell.1 + PAD_Y,
                "grid fits down"
            );
            assert!(
                b[0] + b[2] <= area.0 + 0.001 && b[1] + b[3] <= area.1 + 0.001,
                "inside area"
            );
        }

        // No two returned frames intersect (positive-area intersection).
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                let a = boxes[i];
                let b = boxes[j];
                let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
                let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
                assert!(
                    overlap_x <= 0.001 || overlap_y <= 0.001,
                    "boxes {i} and {j} overlap"
                );
            }
        }
    }

    fn settle_viewport(
        tree: &crate::layout::Node,
        area: (f32, f32),
        cell: (f32, f32),
        snap: bool,
    ) -> (u16, u16) {
        let initial_stack = if snap {
            snap_stack(&daemon_layout(tree, 80, 24))
        } else {
            deepest(&daemon_layout(tree, 80, 24))
        };
        let mut current = fit(area, cell, initial_stack);
        for _ in 0..32 {
            let layout = daemon_layout(tree, current.0, current.1);
            let stack = if snap {
                snap_stack(&layout)
            } else {
                deepest(&layout)
            };
            let candidate = fit(area, cell, stack);
            if let Some(next) =
                crate::desktop_acme::app::next_viewport(Some(current), candidate, false)
            {
                current = next;
            } else {
                break;
            }
        }
        current
    }

    fn assert_five_properties(
        boxes: &[[f32; 4]],
        layout: &[PaneRect],
        cell: (f32, f32),
        area: (f32, f32),
        desc: &str,
    ) {
        assert_eq!(
            boxes.len(),
            layout.len(),
            "{desc}: boxes count matches layout"
        );

        for (pane, b) in layout.iter().zip(boxes) {
            let grid_w = f32::from(pane.cols) * cell.0;
            let grid_h = f32::from(pane.rows) * cell.1;

            // 3. Every grid fits its own frame:
            assert!(
                b[2] + 0.001 >= grid_w + PAD_X,
                "{desc} pane {}: frame width {:.1} must fit grid {:.1} + PAD_X",
                pane.pane_id,
                b[2],
                grid_w
            );
            assert!(
                b[3] + 0.001 >= grid_h + PAD_Y,
                "{desc} pane {}: frame height {:.1} must fit grid {:.1} + PAD_Y",
                pane.pane_id,
                b[3],
                grid_h
            );

            // 4. Every frame stays inside the area:
            assert!(
                b[0] >= -0.001
                    && b[1] >= -0.001
                    && b[0] + b[2] <= area.0 + 0.001
                    && b[1] + b[3] <= area.1 + 0.001,
                "{desc} pane {}: frame {:?} must stay inside area {:?}",
                pane.pane_id,
                b,
                area
            );
        }

        // 1. Every pair of frames is disjoint:
        // 2. Every pair of grid rects (frame x+8, y+30, cols*cell, rows*cell) is disjoint:
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                let a = boxes[i];
                let b = boxes[j];
                let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
                let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
                assert!(
                    overlap_x <= 0.001 || overlap_y <= 0.001,
                    "{desc}: frames {i} and {j} overlap by {overlap_x} x {overlap_y}: {a:?} vs {b:?}",
                );

                let pane_a = &layout[i];
                let pane_b = &layout[j];
                let ga = [
                    a[0] + 8.0,
                    a[1] + 30.0,
                    f32::from(pane_a.cols) * cell.0,
                    f32::from(pane_a.rows) * cell.1,
                ];
                let gb = [
                    b[0] + 8.0,
                    b[1] + 30.0,
                    f32::from(pane_b.cols) * cell.0,
                    f32::from(pane_b.rows) * cell.1,
                ];
                let g_overlap_x = (ga[0] + ga[2]).min(gb[0] + gb[2]) - ga[0].max(gb[0]);
                let g_overlap_y = (ga[1] + ga[3]).min(gb[1] + gb[3]) - ga[1].max(gb[1]);
                assert!(
                    g_overlap_x <= 0.001 || g_overlap_y <= 0.001,
                    "{desc}: grids {i} and {j} overlap by {g_overlap_x} x {g_overlap_y}: {ga:?} vs {gb:?}",
                );
            }
        }
    }

    #[test]
    fn review_seven_pane_tree_places_without_overlap() {
        use crate::layout::{Dir, Node};
        // Tree from review-codex-7.md finding 1:
        // H(0.33, H(0.33, V(0.80,p1,H(0.33,p2,p3)), p4), V(0.80,H(0.20,p5,p6),p7))
        let p2_p3 = Node::Split {
            dir: Dir::H,
            ratio: 0.33,
            a: Box::new(Node::Leaf(2)),
            b: Box::new(Node::Leaf(3)),
        };
        let v_p1_p23 = Node::Split {
            dir: Dir::V,
            ratio: 0.80,
            a: Box::new(Node::Leaf(1)),
            b: Box::new(p2_p3),
        };
        let left = Node::Split {
            dir: Dir::H,
            ratio: 0.33,
            a: Box::new(v_p1_p23),
            b: Box::new(Node::Leaf(4)),
        };
        let p5_p6 = Node::Split {
            dir: Dir::H,
            ratio: 0.20,
            a: Box::new(Node::Leaf(5)),
            b: Box::new(Node::Leaf(6)),
        };
        let right = Node::Split {
            dir: Dir::V,
            ratio: 0.80,
            a: Box::new(p5_p6),
            b: Box::new(Node::Leaf(7)),
        };
        let tree = Node::Split {
            dir: Dir::H,
            ratio: 0.33,
            a: Box::new(left),
            b: Box::new(right),
        };

        let cell = (10.0, 18.0);
        let area = (1472.0, 759.0);

        for snap in [false, true] {
            let settled = settle_viewport(&tree, area, cell, snap);
            let layout = daemon_layout(&tree, settled.0, settled.1);
            let boxes = if snap {
                snap_boxes(&layout, cell, area)
            } else {
                plain_boxes(&layout, cell)
            };
            assert_five_properties(
                &boxes,
                &layout,
                cell,
                area,
                &format!("review_seven_pane_tree snap={snap}"),
            );
        }
    }

    #[test]
    fn diagonally_separated_panes_do_not_overlap_after_chrome_offsets() {
        use crate::layout::{Dir, Node};
        let h = |ratio, a, b| Node::Split {
            dir: Dir::H,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        };
        let v = |ratio, a, b| Node::Split {
            dir: Dir::V,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        };
        let p = Node::Leaf;
        // At (74, 34), p3 and p7 occupy disjoint rows and columns, but equal above
        // offsets put their plain frames at [115,297,166,90] and [275,369,506,324].
        let tree = v(
            0.51,
            h(0.33, v(0.8, p(1), h(0.33, p(2), p(3))), p(4)),
            h(0.33, v(0.33, p(5), p(6)), p(7)),
        );
        let area = (810.0, 788.0);
        let cell = (10.0, 18.0);
        for snap in [false, true] {
            let settled = settle_viewport(&tree, area, cell, snap);
            let layout = daemon_layout(&tree, settled.0, settled.1);
            let boxes = if snap {
                snap_boxes(&layout, cell, area)
            } else {
                plain_boxes(&layout, cell)
            };
            assert_five_properties(
                &boxes,
                &layout,
                cell,
                area,
                &format!("diagonal pane offsets snap={snap}"),
            );
        }
    }

    #[test]
    fn property_trees_place_without_overlap_in_plain_and_snap() {
        use crate::layout::{Dir, Node};
        let h = |r, a, b| Node::Split {
            dir: Dir::H,
            ratio: r,
            a: Box::new(a),
            b: Box::new(b),
        };
        let v = |r, a, b| Node::Split {
            dir: Dir::V,
            ratio: r,
            a: Box::new(a),
            b: Box::new(b),
        };
        let l = Node::Leaf;

        let trees = [
            // 2 leaves
            h(0.5, l(1), l(2)),
            v(0.33, l(1), l(2)),
            h(0.20, l(1), l(2)),
            // 3 leaves
            h(0.33, l(1), v(0.5, l(2), l(3))),
            v(0.49, h(0.5, l(1), l(2)), l(3)),
            h(0.5, h(0.5, l(1), l(2)), l(3)),
            // 4 leaves
            h(0.5, v(0.5, l(1), l(2)), v(0.5, l(3), l(4))),
            v(0.5, h(0.49, l(1), l(2)), h(0.51, l(3), l(4))),
            h(0.33, l(1), h(0.33, l(2), h(0.5, l(3), l(4)))),
            v(0.25, l(1), v(0.33, l(2), v(0.5, l(3), l(4)))),
            h(0.20, l(1), v(0.80, h(0.5, l(2), l(3)), l(4))),
            // 5 leaves
            h(0.5, v(0.5, l(1), l(2)), v(0.33, l(3), h(0.5, l(4), l(5)))),
            v(0.49, h(0.33, l(1), v(0.5, l(2), l(3))), h(0.51, l(4), l(5))),
            h(0.20, l(1), h(0.25, l(2), v(0.5, l(3), h(0.5, l(4), l(5))))),
            v(0.80, h(0.5, h(0.5, l(1), l(2)), l(3)), h(0.5, l(4), l(5))),
            // 6 leaves
            h(
                0.49,
                v(0.33, l(1), v(0.50, l(2), l(3))),
                v(0.40, v(0.51, l(4), l(5)), l(6)),
            ),
            v(
                0.49,
                h(0.49, l(1), v(0.67, l(2), l(3))),
                h(0.51, v(0.51, l(4), l(5)), l(6)),
            ),
            h(
                0.33,
                v(0.5, l(1), l(2)),
                h(0.5, v(0.5, l(3), l(4)), v(0.5, l(5), l(6))),
            ),
            v(
                0.33,
                h(0.5, l(1), l(2)),
                v(0.5, h(0.5, l(3), l(4)), h(0.5, l(5), l(6))),
            ),
            // 7 leaves
            h(
                0.49,
                h(
                    0.40,
                    l(1),
                    v(0.20, h(0.33, l(2), l(3)), h(0.25, l(4), l(5))),
                ),
                v(0.25, l(6), l(7)),
            ),
            h(
                0.33,
                h(0.33, v(0.80, l(1), h(0.33, l(2), l(3))), l(4)),
                v(0.80, h(0.20, l(5), l(6)), l(7)),
            ),
            v(
                0.5,
                h(0.33, l(1), h(0.5, l(2), l(3))),
                h(0.25, l(4), h(0.33, l(5), h(0.5, l(6), l(7)))),
            ),
            h(
                0.5,
                v(0.33, l(1), v(0.5, l(2), l(3))),
                v(0.25, l(4), v(0.33, l(5), v(0.5, l(6), l(7)))),
            ),
            h(
                0.2,
                l(1),
                v(
                    0.2,
                    l(2),
                    h(0.33, l(3), v(0.33, l(4), h(0.5, l(5), v(0.5, l(6), l(7))))),
                ),
            ),
        ];

        let areas = [
            (1472.0, 759.0),
            (1034.0, 624.0),
            (810.0, 788.0),
            (1240.0, 700.0),
        ];
        let cells = [(10.0, 18.0), (8.4, 18.0)];

        for (t_idx, tree) in trees.iter().enumerate() {
            for (a_idx, &area) in areas.iter().enumerate() {
                for (c_idx, &cell) in cells.iter().enumerate() {
                    for snap in [false, true] {
                        let settled = settle_viewport(tree, area, cell, snap);
                        let layout = daemon_layout(tree, settled.0, settled.1);
                        let boxes = if snap {
                            snap_boxes(&layout, cell, area)
                        } else {
                            plain_boxes(&layout, cell)
                        };
                        assert_five_properties(
                            &boxes,
                            &layout,
                            cell,
                            area,
                            &format!("tree {t_idx} area {a_idx} cell {c_idx} snap {snap}"),
                        );
                    }
                }
            }
        }
    }
}
