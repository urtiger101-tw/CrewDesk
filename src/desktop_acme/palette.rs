//! Terminal colours: the xterm 256-colour palette as RGB tuples.
use crate::desktop_protocol::GridColor;

pub const DEFAULT_FG: (u8, u8, u8) = (0xd7, 0xdd, 0xe8);
pub const DEFAULT_BG: (u8, u8, u8) = (0x0c, 0x0f, 0x14);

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

/// Backgrounds for ANSI red..cyan (indices 1-6): the same hues at 45 % brightness. The
/// foreground entries above are light, made for text on the dark pane; used as a background
/// under default text they leave almost no contrast (blue: 1.7:1). PowerShell 7 paints
/// directory names in `ls` as bold on ANSI blue (`ESC[44;1m`), which then looked like a
/// selection. These keep default text at 5:1 or better, close to Windows Terminal, whose
/// normal colours are dark too.
const ANSI_BG: [(u8, u8, u8); 6] = [
    (0x64, 0x30, 0x34),
    (0x44, 0x57, 0x36),
    (0x67, 0x56, 0x37),
    (0x2b, 0x4e, 0x6b),
    (0x59, 0x36, 0x63),
    (0x26, 0x51, 0x57),
];

/// Resolve to RGB, `None` meaning "terminal default".
pub fn rgb(color: GridColor) -> Option<(u8, u8, u8)> {
    match color {
        GridColor::Default => None,
        GridColor::Rgb(r, g, b) => Some((r, g, b)),
        GridColor::Indexed(index) => Some(indexed(index)),
    }
}

/// Resolve a cell *background*. ANSI black (index 0) is drawn as the terminal background,
/// as in Windows Terminal's default scheme where black and the background are the same
/// colour. ConPTY/PSReadLine paint the cursor cell and freshly typed text with an explicit
/// black background, which otherwise shows as boxes over the input line. ANSI red..cyan
/// use the darker [`ANSI_BG`] so default text stays readable on them.
pub fn background(color: GridColor) -> Option<(u8, u8, u8)> {
    match color {
        GridColor::Indexed(0) => None,
        GridColor::Indexed(index @ 1..=6) => Some(ANSI_BG[usize::from(index - 1)]),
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
            background(GridColor::Indexed(0)),
            None,
            "black is the pane bg"
        );
        assert_eq!(background(GridColor::Indexed(1)), Some(ANSI_BG[0]));
        assert_eq!(background(GridColor::Indexed(7)), Some(ANSI[7]));
        assert_eq!(background(GridColor::Indexed(12)), Some(ANSI[12]));
        assert_eq!(
            rgb(GridColor::Indexed(4)),
            Some(ANSI[4]),
            "blue text stays light"
        );
        assert_eq!(
            rgb(GridColor::Indexed(0)),
            Some(ANSI[0]),
            "black text stays black"
        );
    }

    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let lum = |(r, g, b): (u8, u8, u8)| {
            let lin = |c: u8| {
                let c = f64::from(c) / 255.0;
                if c <= 0.040_45 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn default_text_is_readable_on_every_ansi_background() {
        // `ls` in PowerShell 7 paints directories as ESC[44;1m: default text on ANSI blue.
        for index in 1..=6 {
            let bg = background(GridColor::Indexed(index)).unwrap();
            let ratio = contrast(DEFAULT_FG, bg);
            assert!(ratio >= 4.5, "index {index}: {ratio:.2}");
        }
    }
}
