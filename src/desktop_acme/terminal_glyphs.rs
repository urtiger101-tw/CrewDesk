//! Procedural terminal glyphs: box drawing (U+2500–257F, except the arcs U+256D–2570 and
//! the diagonals U+2571–2573), block elements and shades (U+2580–259F) and braille
//! (U+2800–28FF) are drawn as filled rects on whole device pixels instead of font glyphs.
//!
//! Font glyphs for these characters are sized by the font's ascent, not by the cell, and are
//! anti-aliased on fractional positions, so frames show gaps, overlaps and soft seams and
//! blocks never fill their cell. Here every cell edge is rounded to a device pixel exactly
//! as the neighbouring cell rounds it, and every stroke is a whole number of device pixels
//! centred the same way horizontally and vertically, so lines and corners meet exactly.
use super::paint;
use acme_core::{Color, Scene};

/// A rect in device pixels, `[x0, x1) × [y0, y1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PxRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl PxRect {
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    const fn width(self) -> i32 {
        self.x1 - self.x0
    }

    const fn height(self) -> i32 {
        self.y1 - self.y0
    }

    fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
}

/// One filled piece of a procedural glyph and its coverage (1 opaque; shades are less).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub rect: PxRect,
    pub alpha: f32,
}

/// Stroke sizes in device pixels, from the nominal cell size (not each cell's rounded size,
/// so every cell of a pane draws the same line weight).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strokes {
    pub light: i32,
    pub heavy: i32,
    /// Braille dot edge.
    pub dot: i32,
}

impl Strokes {
    /// `cell_px` is the nominal cell size in device pixels (logical size times scale).
    pub fn for_cell(cell_px: (f32, f32)) -> Self {
        let (w, h) = (finite(cell_px.0), finite(cell_px.1));
        let light = (w * 0.1).round().max(1.0) as i32;
        let dot = ((w / 2.0).min(h / 4.0) * 0.5).round().max(1.0) as i32;
        Self {
            light,
            heavy: light * 2,
            dot,
        }
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 1.0 }
}

/// True for a character drawn by [`pieces`] instead of a font.
pub fn is_procedural(c: char) -> bool {
    let c = c as u32;
    matches!(c, 0x2500..=0x256C | 0x2574..=0x259F | 0x2800..=0x28FF)
}

/// The text of a cell when it is exactly one procedural character.
pub fn procedural_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && is_procedural(c)).then_some(c)
}

/// Cell rect in device pixels for logical edges at `scale`: each edge is rounded on its
/// own, so a cell's right edge is exactly the next cell's left edge.
pub fn cell_px(left: f32, top: f32, right: f32, bottom: f32, scale: f32) -> PxRect {
    let scale = finite(scale);
    let px = |v: f32| (v * scale).round() as i32;
    PxRect::new(px(left), px(top), px(right), px(bottom))
}

/// Paint `c` filling the logical cell box `[left, top, right, bottom]` in `color`.
/// Returns false (drawing nothing) when `c` is not procedural.
pub fn draw(
    scene: &mut Scene,
    c: char,
    [left, top, right, bottom]: [f32; 4],
    cell: (f32, f32),
    scale: f32,
    color: Color,
) -> bool {
    if !is_procedural(c) {
        return false;
    }
    let scale = finite(scale);
    let strokes = Strokes::for_cell((cell.0 * scale, cell.1 * scale));
    let rect = cell_px(left, top, right, bottom, scale);
    visit_pieces(c, rect, strokes, |piece| {
        let r = piece.rect;
        let logical = [
            r.x0 as f32 / scale,
            r.y0 as f32 / scale,
            r.width() as f32 / scale,
            r.height() as f32 / scale,
        ];
        let color = Color {
            a: color.a * piece.alpha,
            ..color
        };
        paint::quad(scene, logical, color, 0.0);
    });
    true
}

/// The pieces of `c` in `cell`; empty when `c` is not procedural or the cell is empty.
#[cfg(test)]
fn pieces(c: char, cell: PxRect, strokes: Strokes) -> Vec<Piece> {
    let mut pieces = Vec::new();
    visit_pieces(c, cell, strokes, |piece| pieces.push(piece));
    pieces
}

fn visit_pieces(c: char, cell: PxRect, strokes: Strokes, mut visit: impl FnMut(Piece)) {
    if cell.is_empty() {
        return;
    }
    let mut emit = |piece: Piece| {
        if !piece.rect.is_empty() {
            visit(piece);
        }
    };
    let code = c as u32;
    match code {
        0x2500..=0x256C | 0x2574..=0x257F => {
            if let Some(lines) = box_lines(code) {
                draw_lines(&mut emit, cell, strokes, lines);
            }
        }
        0x2580..=0x259F => block(&mut emit, cell, code),
        0x2800..=0x28FF => braille(&mut emit, cell, strokes, (code - 0x2800) as u8),
        _ => {}
    }
}

// ── Box drawing ─────────────────────────────────────────────────────────────────────────

/// Line weight of one arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Weight {
    None,
    Light,
    Heavy,
    Double,
}

/// The four arms of a box-drawing character, and its dash count (0 = solid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lines {
    up: Weight,
    right: Weight,
    down: Weight,
    left: Weight,
    dashes: u8,
}

/// Arms of U+2500–256C as "up right down left" digits: 0 none, 1 light, 2 heavy, 3 double.
const BOX_2500: &str = "\
0101 0202 1010 2020 0101 0202 1010 2020 0101 0202 1010 2020 \
0110 0210 0120 0220 0011 0012 0021 0022 1100 1200 2100 2200 1001 1002 2001 2002 \
1110 1210 2110 1120 2120 2210 1220 2220 1011 1012 2011 1021 2021 2012 1022 2022 \
0111 0112 0211 0212 0121 0122 0221 0222 1101 1102 1201 1202 2101 2102 2201 2202 \
1111 1112 1211 1212 2111 1121 2121 2112 2211 1122 1221 2212 1222 2122 2221 2222 \
0101 0202 1010 2020 \
0303 3030 0310 0130 0330 0013 0031 0033 1300 3100 3300 1003 3001 3003 1310 3130 \
3330 1013 3031 3033 0313 0131 0333 1303 3101 3303 1313 3131 3333";
/// Arms of the half lines U+2574–257F.
const BOX_2574: &str = "0001 1000 0100 0010 0002 2000 0200 0020 0201 1020 0102 2010";

fn box_lines(code: u32) -> Option<Lines> {
    let (table, base) = match code {
        0x2500..=0x256C => (BOX_2500, 0x2500),
        0x2574..=0x257F => (BOX_2574, 0x2574),
        _ => return None,
    };
    // Four direction digits and one separator per entry.
    let offset = (code - base) as usize * 5;
    let b = table.as_bytes().get(offset..offset + 4)?;
    let weight = |b: u8| match b {
        b'1' => Weight::Light,
        b'2' => Weight::Heavy,
        b'3' => Weight::Double,
        _ => Weight::None,
    };
    let dashes = match code {
        0x2504..=0x2507 => 3,
        0x2508..=0x250B => 4,
        0x254C..=0x254F => 2,
        _ => 0,
    };
    Some(Lines {
        up: weight(b[0]),
        right: weight(b[1]),
        down: weight(b[2]),
        left: weight(b[3]),
        dashes,
    })
}

/// `[start, start + t)` centred in `[a, a + len)`; the same rounding on both axes.
fn centred(a: i32, len: i32, t: i32) -> (i32, i32) {
    let start = a + (len - t).div_euclid(2);
    (start, start + t)
}

fn thickness(w: Weight, s: Strokes) -> i32 {
    match w {
        Weight::None => 0,
        Weight::Light => s.light,
        Weight::Heavy => s.heavy,
        // Two light strokes with a light gap between them.
        Weight::Double => 3 * s.light,
    }
}

/// Arm directions. Up and Left run from the cell's low edge to the junction; Right and
/// Down from the junction to the high edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Up,
    Right,
    Down,
    Left,
}

impl Dir {
    const fn horizontal(self) -> bool {
        matches!(self, Dir::Left | Dir::Right)
    }

    const fn starts_at_low_edge(self) -> bool {
        matches!(self, Dir::Left | Dir::Up)
    }
}

impl Lines {
    fn arm(&self, d: Dir) -> Weight {
        match d {
            Dir::Up => self.up,
            Dir::Right => self.right,
            Dir::Down => self.down,
            Dir::Left => self.left,
        }
    }

    fn opposite(&self, d: Dir) -> Weight {
        self.arm(match d {
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
        })
    }

    /// The perpendicular arms on the low side (up / left) and the high side (down / right).
    fn perpendicular(&self, d: Dir) -> (Weight, Weight) {
        if d.horizontal() {
            (self.up, self.down)
        } else {
            (self.left, self.right)
        }
    }
}

fn draw_lines(emit: &mut impl FnMut(Piece), cell: PxRect, s: Strokes, lines: Lines) {
    if lines.dashes > 0 {
        dashed(emit, cell, s, lines);
        return;
    }
    for d in [Dir::Up, Dir::Right, Dir::Down, Dir::Left] {
        let w = lines.arm(d);
        if w == Weight::None {
            continue;
        }
        // Along-axis span of the cell, and the across-axis span (where strokes are centred).
        let (along0, along_len, across0, across_len) = if d.horizontal() {
            (cell.x0, cell.width(), cell.y0, cell.height())
        } else {
            (cell.y0, cell.height(), cell.x0, cell.width())
        };
        let (low, high) = lines.perpendicular(d);
        let mut perp = thickness(low, s).max(thickness(high, s));
        if perp == 0 {
            perp = thickness(w, s);
        }
        // The perpendicular band on the along axis: arms end at its near or far edge.
        let band = centred(along0, along_len, perp);
        let far = if d.starts_at_low_edge() {
            band.1
        } else {
            band.0
        };
        let near = if d.starts_at_low_edge() {
            band.0 + s.light
        } else {
            band.1 - s.light
        };
        let along = |end: i32| {
            if d.starts_at_low_edge() {
                (along0, end)
            } else {
                (end, along0 + along_len)
            }
        };
        let mut push = |(a0, a1): (i32, i32), (c0, c1): (i32, i32)| {
            let rect = if d.horizontal() {
                PxRect::new(a0, c0, a1, c1)
            } else {
                PxRect::new(c0, a0, c1, a1)
            };
            emit(Piece { rect, alpha: 1.0 });
        };
        if w == Weight::Double {
            let (b0, b1) = centred(across0, across_len, 3 * s.light);
            // Each stroke turns into the double perpendicular arm on its own side (a corner
            // at the near stroke); otherwise it runs on through the junction band.
            let low_end = if low == Weight::Double { near } else { far };
            let high_end = if high == Weight::Double { near } else { far };
            push(along(low_end), (b0, b0 + s.light));
            push(along(high_end), (b1 - s.light, b1));
        } else {
            let t = thickness(w, s);
            // A single arm meeting a double line from both sides with nothing opposite it
            // (a T such as ╤) stops at the near stroke; otherwise it crosses the band.
            let tee = low == Weight::Double
                && high == Weight::Double
                && lines.opposite(d) == Weight::None;
            push(
                along(if tee { near } else { far }),
                centred(across0, across_len, t),
            );
        }
    }
}

/// Dashed straight lines (U+2504–250B, U+254C–254F): `dashes` equal slots along the cell,
/// each with a gap split around it so the pattern repeats evenly across cells.
fn dashed(emit: &mut impl FnMut(Piece), cell: PxRect, s: Strokes, lines: Lines) {
    let horizontal = lines.left != Weight::None;
    let weight = if horizontal { lines.left } else { lines.up };
    let t = thickness(weight, s);
    let n = i32::from(lines.dashes);
    let (a0, len, c0, clen) = if horizontal {
        (cell.x0, cell.width(), cell.y0, cell.height())
    } else {
        (cell.y0, cell.height(), cell.x0, cell.width())
    };
    let across = centred(c0, clen, t);
    for i in 0..n {
        let start = a0 + len * i / n;
        let end = a0 + len * (i + 1) / n;
        let gap = ((end - start) / 4).max(1).min(end - start - 1).max(0);
        let (d0, d1) = (start + gap / 2, end - (gap - gap / 2));
        let rect = if horizontal {
            PxRect::new(d0, across.0, d1, across.1)
        } else {
            PxRect::new(across.0, d0, across.1, d1)
        };
        emit(Piece { rect, alpha: 1.0 });
    }
}

// ── Block elements ──────────────────────────────────────────────────────────────────────

/// Edge at `k` eighths of `[a, a + len)` (rounded to the nearest pixel).
fn eighth(a: i32, len: i32, k: i32) -> i32 {
    a + (len * k + 4).div_euclid(8)
}

fn block(emit: &mut impl FnMut(Piece), cell: PxRect, code: u32) {
    let PxRect { x0, y0, x1, y1 } = cell;
    let ex = |k: i32| eighth(x0, cell.width(), k);
    let ey = |k: i32| eighth(y0, cell.height(), k);
    let mut fill = |rect: PxRect, alpha: f32| emit(Piece { rect, alpha });
    match code {
        0x2580 => fill(PxRect::new(x0, y0, x1, ey(4)), 1.0),
        // Lower one eighth (▁) to lower seven eighths (▇), and the full block (█).
        0x2581..=0x2588 => {
            let k = (code - 0x2580) as i32;
            fill(PxRect::new(x0, ey(8 - k), x1, y1), 1.0);
        }
        // Left seven eighths (▉) down to left one eighth (▏).
        0x2589..=0x258F => {
            let k = (0x2590 - code) as i32;
            fill(PxRect::new(x0, y0, ex(k), y1), 1.0);
        }
        0x2590 => fill(PxRect::new(ex(4), y0, x1, y1), 1.0),
        0x2591 => fill(cell, 0.25),
        0x2592 => fill(cell, 0.5),
        0x2593 => fill(cell, 0.75),
        0x2594 => fill(PxRect::new(x0, y0, x1, ey(1)), 1.0),
        0x2595 => fill(PxRect::new(ex(7), y0, x1, y1), 1.0),
        0x2596..=0x259F => {
            // Quadrants as bits: upper left, upper right, lower left, lower right.
            const QUADS: [u8; 10] = [
                0b0010, // ▖
                0b0001, // ▗
                0b1000, // ▘
                0b1011, // ▙
                0b1001, // ▚
                0b1110, // ▛
                0b1101, // ▜
                0b0100, // ▝
                0b0110, // ▞
                0b0111, // ▟
            ];
            let bits = QUADS[(code - 0x2596) as usize];
            let (mx, my) = (ex(4), ey(4));
            for (bit, rect) in [
                (0b1000, PxRect::new(x0, y0, mx, my)),
                (0b0100, PxRect::new(mx, y0, x1, my)),
                (0b0010, PxRect::new(x0, my, mx, y1)),
                (0b0001, PxRect::new(mx, my, x1, y1)),
            ] {
                if bits & bit != 0 {
                    fill(rect, 1.0);
                }
            }
        }
        _ => {}
    }
}

// ── Braille ─────────────────────────────────────────────────────────────────────────────

/// Braille dots: bit 0..=5 are dots 1–6 (two columns of three), bits 6 and 7 dots 7 and 8
/// (the fourth row). Each dot is a square centred in its eighth of the cell.
fn braille(emit: &mut impl FnMut(Piece), cell: PxRect, s: Strokes, bits: u8) {
    const DOTS: [(i32, i32); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    let col = |i: i32| cell.x0 + (cell.width() * i + 1).div_euclid(2);
    let row = |j: i32| cell.y0 + (cell.height() * j + 2).div_euclid(4);
    for (bit, &(c, r)) in DOTS.iter().enumerate() {
        if bits & (1 << bit) == 0 {
            continue;
        }
        let (cx0, cx1) = (col(c), col(c + 1));
        let (ry0, ry1) = (row(r), row(r + 1));
        let d = s.dot.min(cx1 - cx0).min(ry1 - ry0).max(1);
        let (x, _) = centred(cx0, cx1 - cx0, d);
        let (y, _) = centred(ry0, ry1 - ry0, d);
        emit(Piece {
            rect: PxRect::new(x, y, x + d, y + d),
            alpha: 1.0,
        });
    }
}

#[cfg(test)]
#[path = "terminal_glyphs_tests.rs"]
mod tests;
