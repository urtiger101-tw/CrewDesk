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
#[path = "geometry_tests.rs"]
mod tests;
