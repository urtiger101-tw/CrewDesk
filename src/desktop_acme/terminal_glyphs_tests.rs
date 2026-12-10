//! Pixel geometry of the procedural terminal glyphs.
use super::*;

const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 1.75];
/// A 16pt Consolas cell: fractional advance, whole-pixel row height.
const CELL: (f32, f32) = (8.79, 21.0);
const GRID: (f32, f32) = (100.3, 57.6);

fn cell_at(col: u16, row: u16, scale: f32) -> PxRect {
    let left = GRID.0 + f32::from(col) * CELL.0;
    let right = GRID.0 + f32::from(col + 1) * CELL.0;
    let top = GRID.1 + f32::from(row) * CELL.1;
    let bottom = GRID.1 + f32::from(row + 1) * CELL.1;
    cell_px(left, top, right, bottom, scale)
}

fn strokes(scale: f32) -> Strokes {
    Strokes::for_cell((CELL.0 * scale, CELL.1 * scale))
}

fn rects(c: char, cell: PxRect, scale: f32) -> Vec<PxRect> {
    pieces(c, cell, strokes(scale))
        .into_iter()
        .map(|p| p.rect)
        .collect()
}

/// The bounding box of all pieces.
fn bounds(rects: &[PxRect]) -> PxRect {
    rects.iter().fold(
        PxRect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN),
        |a, r| {
            PxRect::new(
                a.x0.min(r.x0),
                a.y0.min(r.y0),
                a.x1.max(r.x1),
                a.y1.max(r.y1),
            )
        },
    )
}

fn covered(rects: &[PxRect], (x, y): (i32, i32)) -> bool {
    rects
        .iter()
        .any(|r| x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1)
}

#[test]
fn procedural_set_leaves_arcs_diagonals_and_powerline_on_the_font() {
    for c in [
        '─', '│', '┼', '═', '╬', '╴', '╿', '▀', '█', '░', '▓', '▟', '⠀', '⠿', '⣿',
    ] {
        assert!(is_procedural(c), "{c:?}");
    }
    for c in [
        '╭', '╮', '╯', '╰', '╱', '╲', '╳', 'a', '你', '\u{E0B0}', '\u{E0B2}', '⏺',
    ] {
        assert!(!is_procedural(c), "{c:?}");
    }
    assert_eq!(procedural_char("─"), Some('─'));
    assert_eq!(procedural_char("──"), None);
    assert_eq!(procedural_char(""), None);
    assert_eq!(procedural_char("a"), None);
}

#[test]
fn box_table_indexes_each_codepoint_with_the_same_arms_as_the_text_table() {
    let weight = |digit| match digit {
        b'0' => Weight::None,
        b'1' => Weight::Light,
        b'2' => Weight::Heavy,
        b'3' => Weight::Double,
        _ => unreachable!(),
    };
    for (table, codes) in [(BOX_2500, 0x2500..=0x256C), (BOX_2574, 0x2574..=0x257F)] {
        assert_eq!(table.split_whitespace().count(), codes.clone().count());
        for (code, entry) in codes.zip(table.split_whitespace()) {
            let lines = box_lines(code).unwrap();
            let digits: [u8; 4] = entry.as_bytes().try_into().unwrap();
            assert_eq!(
                [lines.up, lines.right, lines.down, lines.left],
                digits.map(weight)
            );
        }
    }
}

#[test]
fn every_procedural_char_stays_inside_its_cell_and_draws_something() {
    for scale in SCALES {
        let cell = cell_at(3, 2, scale);
        for code in (0x2500..=0x256C)
            .chain(0x2574..=0x259F)
            .chain(0x2801..=0x28FF)
        {
            let c = char::from_u32(code).unwrap();
            let got = rects(c, cell, scale);
            assert!(!got.is_empty(), "{c:?} draws nothing at x{scale}");
            for r in &got {
                assert!(
                    r.x0 >= cell.x0 && r.x1 <= cell.x1 && r.y0 >= cell.y0 && r.y1 <= cell.y1,
                    "{c:?} {r:?} leaves {cell:?} at x{scale}"
                );
            }
        }
        assert!(rects('⠀', cell, scale).is_empty(), "blank braille");
    }
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Procedural lines share the neighboring cell's device-pixel edge at
    /// fractional scale and at varying logical origins (4f35432, b9f3b94).
    #[test]
    fn prop_terminal_box_glyph_strokes_connect_at_device_pixel_edges(
        scale_quarters in 4u16..13,
        origin in 0u16..160,
        advance in 68u16..160,
        row in 0u16..10,
    ) {
        let scale = f32::from(scale_quarters) / 4.0;
        let x = f32::from(origin) / 16.0;
        let dx = f32::from(advance) / 10.0;
        let y = f32::from(row) * CELL.1 + 0.4;
        let left = cell_px(x, y, x + dx, y + CELL.1, scale);
        let right = cell_px(x + dx, y, x + 2.0 * dx, y + CELL.1, scale);
        let a = bounds(&rects('─', left, scale));
        let b = bounds(&rects('─', right, scale));
        prop_assert_eq!(a.x1, b.x0);
        prop_assert_eq!(a.x0, left.x0);
        prop_assert_eq!(b.x1, right.x1);
        prop_assert_eq!((a.y0, a.y1), (b.y0, b.y1));
    }
}

#[test]
fn adjacent_cells_share_exact_pixel_edges_at_every_scale() {
    for scale in SCALES {
        let s = strokes(scale);
        for col in 0..120_u16 {
            let (a, b) = (cell_at(col, 0, scale), cell_at(col + 1, 0, scale));
            assert_eq!(a.x1, b.x0, "cells {col}/{} at x{scale}", col + 1);

            // ─ ─ : one continuous stroke at one height, as thick as a light stroke.
            let (ha, hb) = (rects('─', a, scale), rects('─', b, scale));
            let (ha, hb) = (bounds(&ha), bounds(&hb));
            assert_eq!((ha.x0, ha.x1), (a.x0, a.x1), "─ spans its cell x{scale}");
            assert_eq!(ha.x1, hb.x0, "── meet at x{scale}");
            assert_eq!((ha.y0, ha.y1), (hb.y0, hb.y1), "── share a row x{scale}");
            assert_eq!(ha.height(), s.light);

            // █ █ : each fills its cell exactly; neighbours tile with no gap or overlap.
            assert_eq!(rects('█', a, scale), vec![a]);
            assert_eq!(rects('█', b, scale), vec![b]);
        }
        for row in 0..60_u16 {
            let (a, b) = (cell_at(5, row, scale), cell_at(5, row + 1, scale));
            assert_eq!(a.y1, b.y0, "rows {row}/{} at x{scale}", row + 1);
            // │ over │ : one continuous stroke in one column.
            let (va, vb) = (bounds(&rects('│', a, scale)), bounds(&rects('│', b, scale)));
            assert_eq!((va.y0, va.y1), (a.y0, a.y1));
            assert_eq!(va.y1, vb.y0, "││ meet at x{scale}");
            assert_eq!((va.x0, va.x1), (vb.x0, vb.x1), "││ share a column x{scale}");
            assert_eq!(va.width(), s.light);
        }
    }
}

#[test]
fn corners_and_junctions_meet_the_straight_lines() {
    for scale in SCALES {
        let cell = cell_at(7, 4, scale);
        let h = bounds(&rects('─', cell, scale));
        let v = bounds(&rects('│', cell, scale));
        // ┼ is exactly ─ plus │.
        let cross = rects('┼', cell, scale);
        for y in cell.y0..cell.y1 {
            for x in cell.x0..cell.x1 {
                let want = covered(&[h, v], (x, y));
                assert_eq!(covered(&cross, (x, y)), want, "┼ at ({x},{y}) x{scale}");
            }
        }
        // ┌ : the horizontal arm keeps ─'s row and starts at │'s left edge; the vertical
        // arm keeps │'s column and starts at ─'s top edge, so the corner is closed.
        let corner = bounds(&rects('┌', cell, scale));
        assert_eq!((corner.x0, corner.y0), (v.x0, h.y0), "┌ x{scale}");
        assert_eq!((corner.x1, corner.y1), (cell.x1, cell.y1), "┌ x{scale}");
        assert!(covered(&rects('┌', cell, scale), (v.x0, h.y0)));
        // ┘ closes at the opposite corner of the junction square.
        let end = bounds(&rects('┘', cell, scale));
        assert_eq!(
            (end.x0, end.y0, end.x1, end.y1),
            (cell.x0, cell.y0, v.x1, h.y1)
        );
        // Heavy strokes are twice as thick and centred on the light ones.
        let heavy = bounds(&rects('━', cell, scale));
        assert_eq!(heavy.height(), 2 * h.height(), "━ x{scale}");
        assert!(
            heavy.y0 <= h.y0 && heavy.y1 >= h.y1,
            "━ centred on ─ x{scale}"
        );
    }
}

#[test]
fn double_lines_have_two_strokes_and_open_junctions() {
    for scale in SCALES {
        let cell = cell_at(2, 1, scale);
        let s = strokes(scale);
        let double = rects('═', cell, scale);
        let rows: std::collections::BTreeSet<_> = double.iter().map(|r| (r.y0, r.y1)).collect();
        assert_eq!(rows.len(), 2, "═ has two rows x{scale}");
        let (top, bottom) = (rows.first().unwrap(), rows.last().unwrap());
        assert_eq!(
            bottom.0 - top.1,
            s.light,
            "═ gap is one light stroke x{scale}"
        );
        // ╬: the centre of the junction stays open, the four corners are closed.
        let all = rects('╬', cell, scale);
        let band_x = centred(cell.x0, cell.width(), 3 * s.light);
        let band_y = centred(cell.y0, cell.height(), 3 * s.light);
        let centre = (band_x.0 + s.light, band_y.0 + s.light);
        assert!(!covered(&all, centre), "╬ centre is open x{scale}");
        assert!(covered(&all, (band_x.0, band_y.0)), "╬ upper-left corner");
        assert!(
            covered(&all, (band_x.1 - 1, band_y.1 - 1)),
            "╬ lower-right corner"
        );
        // ╔ joins ═ on its right and ║ below it.
        let next = cell_at(3, 1, scale);
        let corner = rects('╔', cell, scale);
        for (y0, y1) in rows.iter().copied() {
            assert!(
                corner
                    .iter()
                    .any(|r| r.x1 == cell.x1 && (r.y0, r.y1) == (y0, y1))
            );
            assert!(
                rects('═', next, scale)
                    .iter()
                    .any(|r| r.x0 == next.x0 && (r.y0, r.y1) == (y0, y1))
            );
        }
    }
}

#[test]
fn half_blocks_and_quadrants_tile_their_cell() {
    for scale in SCALES {
        for cell in [
            cell_at(0, 0, scale),
            PxRect::new(0, 0, 9, 17),
            PxRect::new(3, 5, 14, 26),
        ] {
            let upper = rects('▀', cell, scale);
            let lower = rects('▄', cell, scale);
            let left = rects('▌', cell, scale);
            let right = rects('▐', cell, scale);
            let quads: Vec<_> = ['▘', '▝', '▖', '▗']
                .iter()
                .flat_map(|&c| rects(c, cell, scale))
                .collect();
            for y in cell.y0..cell.y1 {
                for x in cell.x0..cell.x1 {
                    let p = (x, y);
                    assert!(covered(&upper, p) != covered(&lower, p), "▀▄ at {p:?}");
                    assert!(covered(&left, p) != covered(&right, p), "▌▐ at {p:?}");
                    assert_eq!(quads.iter().filter(|r| covered(&[**r], p)).count(), 1);
                }
            }
            // Eighths grow monotonically from ▁ to █.
            let heights: Vec<i32> = ('▁'..='█')
                .map(|c| bounds(&rects(c, cell, scale)).height())
                .collect();
            assert!(heights.windows(2).all(|w| w[0] <= w[1]), "{heights:?}");
            assert_eq!(*heights.last().unwrap(), cell.height());
        }
    }
}

#[test]
fn shades_fill_the_cell_with_scaled_alpha() {
    let cell = PxRect::new(10, 20, 19, 41);
    let s = strokes(1.0);
    for (c, alpha) in [('░', 0.25), ('▒', 0.5), ('▓', 0.75)] {
        assert_eq!(
            pieces(c, cell, s),
            vec![Piece { rect: cell, alpha }],
            "{c:?}"
        );
    }
    let mut scene = Scene::new();
    let fg = Color::rgba(0.2, 0.4, 0.6, 1.0);
    assert!(draw(
        &mut scene,
        '▒',
        [10.0, 20.0, 18.8, 41.0],
        CELL,
        1.0,
        fg
    ));
    let Some(acme_core::DrawCommand::Quad(q)) = scene.commands().first() else {
        panic!("a quad");
    };
    assert!((q.color.a - 0.5).abs() < 1e-6);
    assert!((q.color.r - fg.r).abs() < 1e-6);
}

#[test]
fn braille_dots_sit_in_their_grid_positions() {
    for scale in SCALES {
        let cell = cell_at(1, 1, scale);
        let (w, h) = (cell.width() as f32, cell.height() as f32);
        // Dot 1 (U+2801) top left; dot 4 (U+2808) top right; dot 7 (U+2840) bottom left;
        // dot 8 (U+2880) bottom right.
        for (c, right, row) in [
            ('⠁', false, 0),
            ('⠈', true, 0),
            ('⠂', false, 1),
            ('⠄', false, 2),
            ('⡀', false, 3),
            ('⢀', true, 3),
        ] {
            let got = rects(c, cell, scale);
            assert_eq!(got.len(), 1, "{c:?}");
            let dot = got[0];
            let cx = (dot.x0 + dot.x1) as f32 / 2.0 - cell.x0 as f32;
            let cy = (dot.y0 + dot.y1) as f32 / 2.0 - cell.y0 as f32;
            let col = if right { 1.0 } else { 0.0 };
            assert!(
                cx > col * w / 2.0 && cx < (col + 1.0) * w / 2.0,
                "{c:?} column x{scale}: {dot:?}"
            );
            let row = row as f32;
            assert!(
                cy > row * h / 4.0 && cy < (row + 1.0) * h / 4.0,
                "{c:?} row x{scale}: {dot:?}"
            );
            assert_eq!(dot.width(), dot.height(), "square dot");
        }
        let all = rects('⣿', cell, scale);
        assert_eq!(all.len(), 8);
        let xs: std::collections::BTreeSet<_> = all.iter().map(|r| r.x0).collect();
        let ys: std::collections::BTreeSet<_> = all.iter().map(|r| r.y0).collect();
        assert_eq!((xs.len(), ys.len()), (2, 4), "a 2×4 grid at x{scale}");
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let apart = a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0;
                assert!(apart, "dots {a:?} and {b:?} overlap");
            }
        }
    }
}

#[test]
fn draw_emits_quads_on_whole_device_pixels() {
    for scale in SCALES {
        let mut scene = Scene::new();
        let left = GRID.0 + 4.0 * CELL.0;
        let rect = [left, GRID.1, left + CELL.0, GRID.1 + CELL.1];
        let fg = Color::rgba(1.0, 1.0, 1.0, 1.0);
        assert!(draw(&mut scene, '┼', rect, CELL, scale, fg));
        assert!(!draw(&mut scene, 'x', rect, CELL, scale, fg));
        assert_eq!(scene.commands().len(), 4, "four arms");
        for cmd in scene.commands() {
            let acme_core::DrawCommand::Quad(q) = cmd else {
                panic!("quads only");
            };
            let r = q.rect;
            for v in [
                r.origin.x.get(),
                r.origin.y.get(),
                r.size.width.get(),
                r.size.height.get(),
            ] {
                let px = v * scale;
                assert!((px - px.round()).abs() < 1e-3, "{px} not whole at x{scale}");
            }
            assert_eq!(q.radius, 0.0);
        }
        assert!(scene.validate().is_ok());
    }
}
