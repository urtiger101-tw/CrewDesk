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

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// The available rows account for each pane header in a vertical split;
    /// the rendered bottom remains within the window (628ed19, 69e6e7b).
    #[test]
    fn prop_desktop_stacked_panes_fit_the_available_height(
        height in 300u16..1000,
        cell_height in 14u16..26,
        ratio in 30u16..70,
    ) {
        let area = (900.0, f32::from(height));
        let cell = (8.4, f32::from(cell_height));
        let (cols, rows) = fit(area, cell, (1, 2));
        let first = rows * ratio / 100;
        let split = [rect(1, 0, 0, first, cols), rect(2, first, 0, rows - first, cols)];
        prop_assert!(overflow(area, &split, cell) <= 0.0);
    }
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
        if let Some(next) = crate::desktop_acme::app::next_viewport(Some(current), candidate, false)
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
