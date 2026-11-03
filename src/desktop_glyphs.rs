//! Font-independent terminal graphics. Coordinates are constructed in physical pixels.
use eframe::egui::{self, Color32, Rect, Shape, Stroke, pos2};

/// Paint one width-one, single-scalar terminal cell, retaining the caller's clip.
/// Other characters return `false` so the caller can keep its existing font path.
pub(crate) fn paint_terminal_glyph(
    painter: &egui::Painter,
    rect: Rect,
    ch: char,
    color: Color32,
) -> bool {
    let Some(glyph) = glyph_geometry(rect, ch, color, painter.pixels_per_point()) else {
        return false;
    };
    painter
        .with_clip_rect(glyph.cell / glyph.scale)
        .extend(glyph.shapes);
    true
}

struct GlyphGeometry {
    cell: Rect,
    scale: f32,
    color: Color32,
    shapes: Vec<Shape>,
}

impl GlyphGeometry {
    // All rectangular primitives have integer pixel edges, including fraction boundaries.
    // Explicit rounding keeps egui's filled rectangles seamless even if global style changes.
    fn fill(&mut self, rect: Rect) {
        let rect = Rect::from_min_max(rect.min.round(), rect.max.round()).intersect(self.cell);
        if rect.is_positive() {
            self.shapes.push(Shape::Rect(
                egui::epaint::RectShape::filled(rect / self.scale, 0.0, self.color)
                    .with_round_to_pixels(true),
            ));
        }
    }
}

// Left, right, up, down: 0 absent, 1 light/single, 2 heavy, 3 double.
// Scalar order was checked against Unicode's U2500 chart, not font-dependent glyphs.
const LIGHT_HEAVY: [[u8; 4]; 64] = [
    [0, 1, 0, 1], // 250C
    [0, 2, 0, 1],
    [0, 1, 0, 2],
    [0, 2, 0, 2],
    [1, 0, 0, 1], // 2510
    [2, 0, 0, 1],
    [1, 0, 0, 2],
    [2, 0, 0, 2],
    [0, 1, 1, 0], // 2514
    [0, 2, 1, 0],
    [0, 1, 2, 0],
    [0, 2, 2, 0],
    [1, 0, 1, 0], // 2518
    [2, 0, 1, 0],
    [1, 0, 2, 0],
    [2, 0, 2, 0],
    [0, 1, 1, 1], // 251C
    [0, 2, 1, 1],
    [0, 1, 2, 1],
    [0, 1, 1, 2],
    [0, 1, 2, 2], // 2520
    [0, 2, 2, 1],
    [0, 2, 1, 2],
    [0, 2, 2, 2],
    [1, 0, 1, 1], // 2524
    [2, 0, 1, 1],
    [1, 0, 2, 1],
    [1, 0, 1, 2],
    [1, 0, 2, 2], // 2528
    [2, 0, 2, 1],
    [2, 0, 1, 2],
    [2, 0, 2, 2],
    [1, 1, 0, 1], // 252C
    [2, 1, 0, 1],
    [1, 2, 0, 1],
    [2, 2, 0, 1],
    [1, 1, 0, 2], // 2530
    [2, 1, 0, 2],
    [1, 2, 0, 2],
    [2, 2, 0, 2],
    [1, 1, 1, 0], // 2534
    [2, 1, 1, 0],
    [1, 2, 1, 0],
    [2, 2, 1, 0],
    [1, 1, 2, 0], // 2538
    [2, 1, 2, 0],
    [1, 2, 2, 0],
    [2, 2, 2, 0],
    [1, 1, 1, 1], // 253C
    [2, 1, 1, 1],
    [1, 2, 1, 1],
    [2, 2, 1, 1],
    [1, 1, 2, 1], // 2540
    [1, 1, 1, 2],
    [1, 1, 2, 2],
    [2, 1, 2, 1],
    [1, 2, 2, 1], // 2544
    [2, 1, 1, 2],
    [1, 2, 1, 2],
    [2, 2, 2, 1],
    [2, 2, 1, 2], // 2548
    [2, 1, 2, 2],
    [1, 2, 2, 2],
    [2, 2, 2, 2],
];

const SINGLE_DOUBLE: [[u8; 4]; 29] = [
    [3, 3, 0, 0], // 2550
    [0, 0, 3, 3],
    [0, 3, 0, 1],
    [0, 1, 0, 3],
    [0, 3, 0, 3], // 2554
    [3, 0, 0, 1],
    [1, 0, 0, 3],
    [3, 0, 0, 3],
    [0, 3, 1, 0], // 2558
    [0, 1, 3, 0],
    [0, 3, 3, 0],
    [3, 0, 1, 0],
    [1, 0, 3, 0], // 255C
    [3, 0, 3, 0],
    [0, 3, 1, 1],
    [0, 1, 3, 3],
    [0, 3, 3, 3], // 2560
    [3, 0, 1, 1],
    [1, 0, 3, 3],
    [3, 0, 3, 3],
    [3, 3, 0, 1], // 2564
    [1, 1, 0, 3],
    [3, 3, 0, 3],
    [3, 3, 1, 0],
    [1, 1, 3, 0], // 2568
    [3, 3, 3, 0],
    [3, 3, 1, 1],
    [1, 1, 3, 3],
    [3, 3, 3, 3],
];

const HALF_LINES: [[u8; 4]; 12] = [
    [1, 0, 0, 0], // 2574
    [0, 0, 1, 0],
    [0, 1, 0, 0],
    [0, 0, 0, 1],
    [2, 0, 0, 0], // 2578
    [0, 0, 2, 0],
    [0, 2, 0, 0],
    [0, 0, 0, 2],
    [1, 2, 0, 0], // 257C
    [0, 0, 1, 2],
    [2, 1, 0, 0],
    [0, 0, 2, 1],
];

fn glyph_geometry(rect: Rect, ch: char, color: Color32, scale: f32) -> Option<GlyphGeometry> {
    let code = ch as u32;
    if !(0x2500..=0x259f).contains(&code) {
        return None;
    }
    let cell = Rect::from_min_max((rect.min * scale).round(), (rect.max * scale).round());
    let mut glyph = GlyphGeometry {
        cell,
        scale,
        color,
        shapes: Vec::new(),
    };
    if !cell.is_positive() {
        return Some(glyph);
    }
    let thin = scale.round().max(1.0).min(cell.width().min(cell.height()));
    let heavy = (2.0 * scale)
        .round()
        .max(thin + 1.0)
        .min(cell.width().min(cell.height()));
    let center = pos2(
        ((cell.left() + cell.right() - thin) / 2.0).floor() + thin / 2.0,
        ((cell.top() + cell.bottom() - thin) / 2.0).floor() + thin / 2.0,
    );

    if code >= 0x2580 {
        match code {
            0x2580 => glyph.fill(Rect::from_min_max(
                cell.min,
                pos2(cell.right(), cell.center().y),
            )),
            0x2581..=0x2588 => glyph.fill(Rect::from_min_max(
                pos2(
                    cell.left(),
                    cell.bottom() - cell.height() * (code - 0x2580) as f32 / 8.0,
                ),
                cell.max,
            )),
            0x2589..=0x258f => glyph.fill(Rect::from_min_max(
                cell.min,
                pos2(
                    cell.left() + cell.width() * (0x2590 - code) as f32 / 8.0,
                    cell.bottom(),
                ),
            )),
            0x2590 => glyph.fill(Rect::from_min_max(
                pos2(cell.center().x, cell.top()),
                cell.max,
            )),
            0x2591..=0x2593 => {
                // A global 2x2 pixel pattern keeps shade phase stable across cell seams.
                // It also preserves the requested foreground color instead of fading alpha.
                let mut mesh = egui::epaint::Mesh::default();
                for y in cell.top() as i32..cell.bottom() as i32 {
                    for x in cell.left() as i32..cell.right() as i32 {
                        let phase = (x & 1) + 2 * (y & 1);
                        let filled = match code {
                            0x2591 => phase == 0,
                            0x2592 => phase == 0 || phase == 3,
                            _ => phase != 0,
                        };
                        if filled {
                            mesh.add_colored_rect(
                                Rect::from_min_max(
                                    pos2(x as f32, y as f32),
                                    pos2((x + 1) as f32, (y + 1) as f32),
                                ) / scale,
                                color,
                            );
                        }
                    }
                }
                glyph.shapes.push(Shape::mesh(mesh));
            }
            0x2594 => glyph.fill(Rect::from_min_max(
                cell.min,
                pos2(cell.right(), cell.top() + cell.height() / 8.0),
            )),
            0x2595 => glyph.fill(Rect::from_min_max(
                pos2(cell.right() - cell.width() / 8.0, cell.top()),
                cell.max,
            )),
            _ => {
                // Bits: upper left, upper right, lower left, lower right.
                let mask = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(code - 0x2596) as usize];
                let xs = [cell.left(), cell.center().x.round(), cell.right()];
                let ys = [cell.top(), cell.center().y.round(), cell.bottom()];
                for quadrant in 0..4 {
                    if mask & (1 << quadrant) != 0 {
                        let x = quadrant % 2;
                        let y = quadrant / 2;
                        glyph.fill(Rect::from_min_max(
                            pos2(xs[x], ys[y]),
                            pos2(xs[x + 1], ys[y + 1]),
                        ));
                    }
                }
            }
        }
        return Some(glyph);
    }

    if matches!(code, 0x2504..=0x250b | 0x254c..=0x254f) {
        let (base, count) = if code < 0x2508 {
            (0x2504, 3)
        } else if code < 0x254c {
            (0x2508, 4)
        } else {
            (0x254c, 2)
        };
        let vertical = code - base >= 2;
        let width = if code & 1 == 0 { thin } else { heavy };
        let length = if vertical {
            cell.height()
        } else {
            cell.width()
        };
        for dash in 0..count {
            let start = (length * dash as f32 / count as f32).round();
            let end = ((length * (dash + 1) as f32 / count as f32).round() - thin)
                .max(start + 1.0)
                .min(length);
            let band = if vertical {
                (center.x - width / 2.0).floor()
            } else {
                (center.y - width / 2.0).floor()
            };
            glyph.fill(if vertical {
                Rect::from_min_max(
                    pos2(band, cell.top() + start),
                    pos2(band + width, cell.top() + end),
                )
            } else {
                Rect::from_min_max(
                    pos2(cell.left() + start, band),
                    pos2(cell.left() + end, band + width),
                )
            });
        }
        return Some(glyph);
    }

    if (0x256d..=0x2570).contains(&code) {
        let right = matches!(code, 0x256d | 0x2570);
        let down = matches!(code, 0x256d | 0x256e);
        let sx = if right { 1.0 } else { -1.0 };
        let sy = if down { 1.0 } else { -1.0 };
        let radius = (cell.width().min(cell.height()) / 4.0).round().max(thin);
        let bend = pos2(center.x + sx * radius, center.y + sy * radius);
        let mut points = vec![pos2(
            if right { cell.right() } else { cell.left() },
            center.y,
        )];
        // Twelve short segments approximate the quarter circle; straight endpoints retain
        // the exact pixel-centered band used by adjacent light lines.
        for step in 0..=12 {
            let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 12.0;
            points.push(pos2(
                bend.x - sx * radius * angle.sin(),
                bend.y - sy * radius * angle.cos(),
            ));
        }
        points.push(pos2(
            center.x,
            if down { cell.bottom() } else { cell.top() },
        ));
        glyph.shapes.push(Shape::line(
            points.into_iter().map(|point| point / scale).collect(),
            Stroke::new(thin / scale, color),
        ));
        return Some(glyph);
    }

    if (0x2571..=0x2573).contains(&code) {
        if code != 0x2572 {
            glyph.shapes.push(Shape::line_segment(
                [cell.right_top() / scale, cell.left_bottom() / scale],
                Stroke::new(thin / scale, color),
            ));
        }
        if code != 0x2571 {
            glyph.shapes.push(Shape::line_segment(
                [cell.left_top() / scale, cell.right_bottom() / scale],
                Stroke::new(thin / scale, color),
            ));
        }
        return Some(glyph);
    }

    let arms = match code {
        0x2500 => [1, 1, 0, 0],
        0x2501 => [2, 2, 0, 0],
        0x2502 => [0, 0, 1, 1],
        0x2503 => [0, 0, 2, 2],
        0x250c..=0x254b => LIGHT_HEAVY[(code - 0x250c) as usize],
        0x2550..=0x256c => SINGLE_DOUBLE[(code - 0x2550) as usize],
        0x2574..=0x257f => HALF_LINES[(code - 0x2574) as usize],
        _ => unreachable!("all other supported scalars are handled above"),
    };
    for direction in 0..4 {
        let style = arms[direction];
        if style == 0 {
            continue;
        }
        let vertical = direction >= 2;
        let positive = direction & 1 == 1;
        let sign = if positive { 1.0 } else { -1.0 };
        let axis_center = if vertical { center.y } else { center.x };
        let cross_center = if vertical { center.x } else { center.y };
        let (perp_negative, perp_positive) = if vertical {
            (arms[0], arms[1])
        } else {
            (arms[2], arms[3])
        };
        let perpendicular = perp_negative.max(perp_positive);
        let width = if style == 2 { heavy } else { thin };
        let lanes = [if style == 3 { -thin } else { 0.0 }, thin];
        let lane_count = if style == 3 { 2 } else { 1 };
        for &lane in &lanes[..lane_count] {
            let mut join = axis_center;
            if perpendicular == 3 && arms[direction ^ 1] == 0 {
                // A T ends at the near double rail. A double elbow joins corresponding
                // rails; a single elbow reaches the far rail to close both line ends.
                let rail = if perp_negative != 0 && perp_positive != 0 {
                    axis_center + sign * thin
                } else if style == 3 {
                    let perp_sign = if perp_positive != 0 { 1.0 } else { -1.0 };
                    axis_center + sign * perp_sign * lane
                } else {
                    axis_center - sign * thin
                };
                join = (rail - thin / 2.0).floor() + if positive { 0.0 } else { thin };
            } else if perpendicular != 0 && perpendicular != 3 {
                let perp_width = if perpendicular == 2 { heavy } else { thin };
                join = (axis_center - perp_width / 2.0).floor()
                    + if positive { 0.0 } else { perp_width };
            }
            let band = (cross_center + lane - width / 2.0).floor();
            let (start, end) = if positive {
                (
                    join,
                    if vertical {
                        cell.bottom()
                    } else {
                        cell.right()
                    },
                )
            } else {
                (if vertical { cell.top() } else { cell.left() }, join)
            };
            glyph.fill(if vertical {
                Rect::from_min_max(pos2(band, start), pos2(band + width, end))
            } else {
                Rect::from_min_max(pos2(start, band), pos2(end, band + width))
            });
        }
    }
    Some(glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: f32 = 1.25;

    fn geometry(ch: char, column: f32, row: f32) -> GlyphGeometry {
        glyph_geometry(
            Rect::from_min_size(
                pos2(0.24 + column * 8.0, 0.24 + row * 16.0),
                egui::vec2(8.0, 16.0),
            ),
            ch,
            Color32::WHITE,
            SCALE,
        )
        .unwrap()
    }

    fn covers(glyph: &GlyphGeometry, x: f32, y: f32) -> bool {
        let point = pos2(x, y) / SCALE;
        glyph.shapes.iter().any(|shape| match shape {
            Shape::Rect(shape) => shape.rect.contains(point),
            Shape::Mesh(mesh) => mesh.indices.chunks_exact(3).any(|triangle| {
                let a = mesh.vertices[triangle[0] as usize].pos;
                let b = mesh.vertices[triangle[1] as usize].pos;
                let c = mesh.vertices[triangle[2] as usize].pos;
                let side = |a: egui::Pos2, b: egui::Pos2| {
                    (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x)
                };
                let sides = [side(a, b), side(b, c), side(c, a)];
                sides.iter().all(|side| *side >= 0.0) || sides.iter().all(|side| *side <= 0.0)
            }),
            _ => false,
        })
    }

    #[test]
    fn adjacent_light_heavy_double_frames_join_on_physical_pixels_at_125_percent() {
        for (corner, horizontal, vertical, rail_y) in [
            ('┌', '─', '│', vec![9.5]),
            ('┏', '━', '┃', vec![8.5, 9.5, 10.5]),
            ('╔', '═', '║', vec![8.5, 10.5]),
        ] {
            let corner = geometry(corner, 0.0, 0.0);
            let right = geometry(horizontal, 1.0, 0.0);
            let below = geometry(vertical, 0.0, 1.0);
            assert_eq!(corner.cell.right(), right.cell.left());
            assert_eq!(corner.cell.bottom(), below.cell.top());
            for y in rail_y {
                assert!(covers(&corner, 9.5, y));
                assert!(covers(&right, 10.5, y));
            }
            for shape in corner
                .shapes
                .iter()
                .chain(&right.shapes)
                .chain(&below.shapes)
            {
                let Shape::Rect(shape) = shape else {
                    panic!("rectangular frame")
                };
                for value in [
                    shape.rect.min.x,
                    shape.rect.min.y,
                    shape.rect.max.x,
                    shape.rect.max.y,
                ] {
                    assert!((value * SCALE - (value * SCALE).round()).abs() < 0.0001);
                }
                assert_eq!(shape.round_to_pixels, Some(true));
            }
            for x in if horizontal == '═' {
                vec![3.5, 5.5]
            } else if horizontal == '━' {
                vec![3.5, 4.5, 5.5]
            } else {
                vec![4.5]
            } {
                assert!(covers(&corner, x, 19.5));
                assert!(covers(&below, x, 20.5));
            }
        }
        let double = geometry('╔', 0.0, 0.0);
        assert!(
            !covers(&double, 4.5, 9.5),
            "double elbow retains its inner gap"
        );
        assert!(covers(&double, 3.5, 8.5), "outer rails meet");
        assert!(covers(&double, 5.5, 10.5), "inner rails meet");
    }

    #[test]
    fn unicode_mixed_weights_and_single_double_junctions_keep_their_named_sides() {
        let mixed = geometry('┡', 0.0, 0.0); // Down light; right and up heavy.
        assert!(covers(&mixed, 3.5, 0.5));
        assert!(!covers(&mixed, 3.5, 19.5));
        assert!(covers(&mixed, 4.5, 19.5));
        assert!(covers(&mixed, 9.5, 8.5));
        let tee = geometry('╥', 0.0, 0.0); // Down double, horizontal single.
        assert!(covers(&tee, 0.5, 9.5));
        assert!(covers(&tee, 9.5, 9.5));
        assert!(covers(&tee, 3.5, 19.5));
        assert!(covers(&tee, 5.5, 19.5));
        assert!(!covers(&tee, 4.5, 19.5));
        let half = geometry('╼', 0.0, 0.0); // Left light, right heavy.
        assert!(!covers(&half, 0.5, 8.5));
        assert!(covers(&half, 9.5, 8.5));
    }

    #[test]
    fn fraction_complements_and_quadrants_tile_without_gaps() {
        for (first, second) in [('▀', '▄'), ('▌', '▐'), ('▚', '▞')] {
            let first = geometry(first, 0.0, 0.0);
            let second = geometry(second, 0.0, 0.0);
            for y in 0..20 {
                for x in 0..10 {
                    assert_ne!(
                        covers(&first, x as f32 + 0.5, y as f32 + 0.5),
                        covers(&second, x as f32 + 0.5, y as f32 + 0.5)
                    );
                }
            }
        }
        assert!(covers(&geometry('▖', 0.0, 0.0), 0.5, 19.5));
        assert!(!covers(&geometry('▖', 0.0, 0.0), 9.5, 19.5));
        for (ch, pixels) in [('░', 50), ('▒', 100), ('▓', 150)] {
            let shade = geometry(ch, 0.0, 0.0);
            assert_eq!(shade.shapes.len(), 1, "one mesh batches all shade pixels");
            let mut count = 0;
            for y in 0..20 {
                for x in 0..10 {
                    count += usize::from(covers(&shade, x as f32 + 0.5, y as f32 + 0.5));
                }
            }
            assert_eq!(count, pixels);
        }
    }

    #[test]
    fn full_repertoire_is_bounded_and_dashes_arcs_diagonals_are_distinct() {
        for code in 0x2500..=0x259f {
            let glyph = geometry(char::from_u32(code).unwrap(), 0.0, 0.0);
            assert!(!glyph.shapes.is_empty(), "U+{code:04X}");
            for shape in &glyph.shapes {
                if let Shape::Rect(shape) = shape {
                    assert!(glyph.cell.contains_rect(shape.rect * SCALE), "U+{code:04X}");
                } else if let Shape::Mesh(mesh) = shape {
                    assert!(
                        mesh.vertices
                            .iter()
                            .all(|vertex| glyph.cell.contains(vertex.pos * SCALE))
                    );
                }
            }
        }
        for (ch, count) in [('╌', 2), ('┄', 3), ('┈', 4)] {
            assert_eq!(geometry(ch, 0.0, 0.0).shapes.len(), count);
        }
        let arc = geometry('╭', 0.0, 0.0);
        let Shape::Path(path) = &arc.shapes[0] else {
            panic!("rounded path")
        };
        assert_eq!(path.points[0] * SCALE, pos2(10.0, 9.5));
        assert_eq!(*path.points.last().unwrap() * SCALE, pos2(4.5, 20.0));
        assert!(
            path.points
                .iter()
                .all(|point| arc.cell.contains(*point * SCALE))
        );
        let diagonal = geometry('╱', 0.0, 0.0);
        let Shape::LineSegment { points, .. } = &diagonal.shapes[0] else {
            panic!("diagonal")
        };
        assert_eq!(
            points.map(|point| point * SCALE),
            [pos2(10.0, 0.0), pos2(0.0, 20.0)]
        );
        assert_eq!(geometry('╳', 0.0, 0.0).shapes.len(), 2);
        for ch in ['A', '中', '\u{0301}', '\u{24ff}', '\u{25a0}'] {
            assert!(glyph_geometry(Rect::EVERYTHING, ch, Color32::WHITE, SCALE).is_none());
        }
    }

    #[test]
    fn painter_intersects_cell_and_parent_clip_at_125_percent() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(SCALE);
        let parent_clip = Rect::from_min_max(pos2(2.0, 3.0), pos2(10.0, 20.0));
        let expected_clip = Rect::from_min_max(pos2(2.0, 3.0), pos2(8.0, 16.0));
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx
                .layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("glyph"),
                ))
                .with_clip_rect(parent_clip);
            assert!(!paint_terminal_glyph(
                &painter,
                Rect::EVERYTHING,
                'A',
                Color32::WHITE
            ));
            assert!(paint_terminal_glyph(
                &painter,
                Rect::from_min_max(pos2(0.24, 0.24), pos2(8.24, 16.24)),
                '╳',
                Color32::WHITE
            ));
        });
        assert_eq!(output.shapes.len(), 2);
        for shape in output.shapes {
            assert_eq!(shape.clip_rect, expected_clip);
        }
    }
}
