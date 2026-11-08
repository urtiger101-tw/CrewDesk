//! Terminal colours: the xterm 256-colour palette as RGB tuples.
use crate::desktop_protocol::GridColor;

pub const DEFAULT_FG: (u8, u8, u8) = (0xd7, 0xdd, 0xe8);
pub const DEFAULT_BG: (u8, u8, u8) = (0x0d, 0x13, 0x1d);

const ANSI: [(u8, u8, u8); 16] = [
    (0x1b, 0x20, 0x2a),
    (0xe0, 0x6c, 0x75),
    (0x98, 0xc3, 0x79),
    (0xe5, 0xc0, 0x7b),
    (0x61, 0xaf, 0xef),
    (0xc6, 0x78, 0xdd),
    (0x56, 0xb6, 0xc2),
    (0xc8, 0xcd, 0xd6),
    (0x5c, 0x63, 0x70),
    (0xff, 0x7a, 0x85),
    (0xb5, 0xe8, 0x90),
    (0xff, 0xd6, 0x8a),
    (0x8c, 0xc8, 0xff),
    (0xe0, 0x9a, 0xf5),
    (0x7f, 0xdb, 0xe6),
    (0xff, 0xff, 0xff),
];

/// Resolve to RGB, `None` meaning "terminal default".
pub fn rgb(color: GridColor) -> Option<(u8, u8, u8)> {
    match color {
        GridColor::Default => None,
        GridColor::Rgb(r, g, b) => Some((r, g, b)),
        GridColor::Indexed(index) => Some(indexed(index)),
    }
}

/// Resolve a cell *background*. A **blank** cell with ANSI black (index 0) is drawn as the
/// terminal background: ConPTY/PSReadLine paint the empty cell at the cursor with an
/// explicit black background, which otherwise shows as a box over the input cell. Cells
/// with text keep their black background, so meters and status lines still read.
pub fn background(color: GridColor, blank: bool) -> Option<(u8, u8, u8)> {
    match color {
        GridColor::Indexed(0) if blank => None,
        other => rgb(other),
    }
}

fn indexed(index: u8) -> (u8, u8, u8) {
    if index < 16 {
        ANSI[usize::from(index)]
    } else if index < 232 {
        let n = index - 16;
        let v = |x: u8| if x == 0 { 0 } else { 55 + 40 * x };
        (v(n / 36), v((n / 6) % 6), v(n % 6))
    } else {
        let v = 8 + (index - 232) * 10;
        (v, v, v)
    }
}

pub fn dim((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    let f = |c: u8| (u16::from(c) * 3 / 5) as u8;
    (f(r), f(g), f(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xterm_cube_and_greys() {
        assert_eq!(rgb(GridColor::Default), None);
        assert_eq!(rgb(GridColor::Indexed(16)), Some((0, 0, 0)));
        assert_eq!(rgb(GridColor::Indexed(231)), Some((255, 255, 255)));
        assert_eq!(rgb(GridColor::Indexed(232)), Some((8, 8, 8)));
        assert_eq!(rgb(GridColor::Rgb(1, 2, 3)), Some((1, 2, 3)));
        assert_eq!(dim((100, 50, 0)), (60, 30, 0));
        assert_eq!(
            background(GridColor::Indexed(0), true),
            None,
            "blank black cell"
        );
        assert_eq!(
            background(GridColor::Indexed(0), false),
            Some(ANSI[0]),
            "black behind text stays"
        );
        assert_eq!(background(GridColor::Indexed(1), true), Some(ANSI[1]));
        assert_eq!(
            rgb(GridColor::Indexed(0)),
            Some(ANSI[0]),
            "black text stays black"
        );
    }
}
