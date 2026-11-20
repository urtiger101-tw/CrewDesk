//! Coalesce a daemon cell grid into styled runs for `TerminalView`.
use super::palette::{self, DEFAULT_BG, DEFAULT_FG};
use super::terminal::glyphs::procedural_char;
use crate::desktop_protocol::{GridCell, PaneGrid};

/// Toolkit-free run so the coalescing rules are unit tested without a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub row: u16,
    pub col: u16,
    pub cols: u16,
    pub text: String,
    pub fg: (u8, u8, u8),
    pub bg: Option<(u8, u8, u8)>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Drawn with the symbol family: the mono family has no glyph for it (see
    /// [`needs_symbol_font`]).
    pub symbol: bool,
    /// Drawn with the emoji family (see [`is_emoji`]).
    pub emoji: bool,
    /// One double-width cell (CJK, emoji): drawn with a CJK-capable family.
    pub wide: bool,
}

/// Symbol blocks (arrows, technical, geometric, dingbats, misc symbols/arrows) that
/// Consolas and the other mono families mostly lack. Slint falls back by script, and these
/// codepoints are script "Common", so without an explicit family they render as tofu
/// (e.g. Claude Code's `⏺ ⎿ ✻`). Box drawing and block elements stay mono so frames line up.
const SYMBOL_BLOCKS: (u32, u32) = (0x2190, 0x2BFF);
const MONO_BOX_BLOCKS: (u32, u32) = (0x2500, 0x259F);

/// Emoji: the supplementary symbol planes (U+1F000–1FAFF), text with an emoji variation
/// selector (U+FE0F), and symbols the terminal gave two cells (emoji presentation, such as
/// `✅` or `⭐`). Narrow symbols keep the monochrome symbol family.
pub(crate) fn is_emoji(text: &str, width: u8) -> bool {
    text.chars().any(|c| {
        let c = c as u32;
        matches!(c, 0x1F000..=0x1FAFF | 0xFE0F)
            || (width == 2 && (SYMBOL_BLOCKS.0..=SYMBOL_BLOCKS.1).contains(&c))
    })
}

pub(crate) fn needs_symbol_font(text: &str) -> bool {
    text.chars().any(|c| {
        let c = c as u32;
        (SYMBOL_BLOCKS.0..=SYMBOL_BLOCKS.1).contains(&c)
            && !(MONO_BOX_BLOCKS.0..=MONO_BOX_BLOCKS.1).contains(&c)
    })
}

/// Narrow (`width == 1`) characters whose glyph comes from a proportional fallback font
/// (Zhuyin spacing tone marks, narrow Bopomofo, general punctuation like `•`, `›`, `…`).
/// Giving each its own cell-positioned run prevents its proportional advance from shifting
/// subsequent columns on the same row.
fn needs_standalone_cell(text: &str, symbol: bool) -> bool {
    symbol
        || text.chars().any(|c| {
            matches!(
                c as u32,
                0x02C7
                    | 0x02CA
                    | 0x02CB
                    | 0x02D9
                    | 0x2000..=0x218F
                    | 0x3100..=0x312F
                    | 0x31A0..=0x31BF
            )
        })
}

#[derive(PartialEq)]
struct Style {
    fg: (u8, u8, u8),
    bg: Option<(u8, u8, u8)>,
    bold: bool,
    italic: bool,
    underline: bool,
}

fn style(cell: &GridCell) -> Style {
    let a = cell.attrs;
    let mut fg = palette::rgb(cell.fg).unwrap_or(DEFAULT_FG);
    let mut bg = palette::background(cell.bg);
    if a.inverse {
        let old_bg = bg.unwrap_or(DEFAULT_BG);
        bg = Some(fg);
        fg = old_bg;
    }
    if a.dim {
        fg = palette::dim(fg);
    }
    Style {
        fg,
        bg,
        bold: a.bold,
        italic: a.italic,
        underline: a.underline,
    }
}

/// Wide (width 2) cells get their own run so CJK glyphs stay on the cell grid.
/// Blank default-background stretches are dropped; the pane background shows through.
pub fn runs(pane: &PaneGrid) -> Vec<Run> {
    let mut out = Vec::new();
    for row in &pane.row_data {
        let mut col: u16 = 0;
        let mut current: Option<(Run, Style)> = None;
        for cell in &row.cells {
            if cell.width == 0 {
                continue;
            }
            let width = u16::from(cell.width.min(2));
            let s = style(cell);
            let text = if cell.text.is_empty() {
                " "
            } else {
                cell.text.as_str()
            };
            let blank = text == " " && s.bg.is_none() && !s.underline;
            // Box drawing, blocks and braille are painted as cell-filling shapes, never
            // shaped as text (see `terminal::glyphs`), so each gets its own run.
            let procedural = procedural_char(text).is_some();
            let emoji = !procedural && is_emoji(text, cell.width);
            let symbol = !procedural && !emoji && needs_symbol_font(text);
            let standalone =
                width == 2 || procedural || emoji || needs_standalone_cell(text, symbol);
            // Standalone cells (wide CJK, symbols, tone marks, proportional punctuation) get
            // their own run so fallback font advances never shift subsequent columns.
            let joinable = !blank && !standalone;
            match &mut current {
                Some((run, rs))
                    if joinable
                        && !run.symbol
                        && *rs == s
                        && run.col + run.cols == col
                        && !run.text.is_empty() =>
                {
                    run.text.push_str(text);
                    run.cols += 1;
                }
                _ => {
                    if let Some((run, _)) = current.take() {
                        out.push(run);
                    }
                    if !blank {
                        let run = Run {
                            row: row.row,
                            col,
                            cols: width,
                            text: text.to_string(),
                            fg: s.fg,
                            bg: s.bg,
                            bold: s.bold,
                            italic: s.italic,
                            underline: s.underline,
                            symbol,
                            emoji,
                            wide: width == 2,
                        };
                        if standalone {
                            out.push(run);
                        } else {
                            current = Some((run, s));
                        }
                    }
                }
            }
            col = col.saturating_add(width);
        }
        if let Some((run, _)) = current.take() {
            out.push(run);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_protocol::{GridAttrs, GridColor, GridRow};

    fn cell(text: &str, width: u8, fg: GridColor) -> GridCell {
        GridCell {
            text: text.into(),
            width,
            fg,
            bg: GridColor::Default,
            attrs: GridAttrs::default(),
        }
    }

    fn pane(cells: Vec<GridCell>) -> PaneGrid {
        serde_json::from_value(serde_json::json!({
            "pane_id": 1, "grid_epoch": 1, "revision": 1, "rows": 1, "cols": 10,
            "cursor": {"row": 0, "col": 0, "visible": true, "shape": "block", "blink": false},
            "modes": {"alternate_screen": false, "application_cursor": false, "application_keypad": false,
                      "bracketed_paste": false, "mouse_protocol": "none", "mouse_encoding": "default"},
            "history": {"epoch": 0, "available_rows": 0},
            "row_data": [serde_json::to_value(GridRow { row: 0, wrapped: false, cells }).unwrap()]
        }))
        .unwrap()
    }

    #[test]
    fn coalesces_same_style_and_splits_wide_and_blank() {
        let red = GridColor::Indexed(1);
        let cells = vec![
            cell("a", 1, red),
            cell("b", 1, red),
            cell(" ", 1, GridColor::Default),
            cell("你", 2, GridColor::Default),
            cell("", 0, GridColor::Default),
            cell("c", 1, GridColor::Default),
        ];
        let r = runs(&pane(cells));
        assert_eq!(r.len(), 3, "{r:?}");
        assert_eq!((r[0].col, r[0].cols, r[0].text.as_str()), (0, 2, "ab"));
        assert_eq!((r[1].col, r[1].cols, r[1].text.as_str()), (3, 2, "你"));
        assert_eq!((r[2].col, r[2].text.as_str()), (5, "c"));
    }

    #[test]
    fn symbol_cells_get_their_own_symbol_run() {
        // Claude Code's status line: "⏺ ok" and "  ⎿ done" — Consolas has neither glyph.
        let cells = vec![
            cell("⏺", 1, GridColor::Default),
            cell(" ", 1, GridColor::Default),
            cell("o", 1, GridColor::Default),
            cell("k", 1, GridColor::Default),
            cell("⎿", 1, GridColor::Default),
            cell("✻", 1, GridColor::Default),
        ];
        let r = runs(&pane(cells));
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.col, r.cols, r.text.as_str(), r.symbol))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 1, "⏺", true),
                (2, 2, "ok", false),
                (4, 1, "⎿", true),
                (5, 1, "✻", true),
            ]
        );
    }

    #[test]
    fn box_drawing_and_text_stay_in_the_mono_font() {
        for c in ['─', '│', '█', 'a', '你', '…'] {
            assert!(!needs_symbol_font(&c.to_string()), "{c:?}");
        }
        for c in ['⏺', '⎿', '✻', '✽', '◧', '☰', '↻'] {
            assert!(needs_symbol_font(&c.to_string()), "{c:?}");
        }
    }

    #[test]
    fn box_blocks_and_braille_become_standalone_procedural_cells() {
        let cells = vec![
            cell("─", 1, GridColor::Default),
            cell("─", 1, GridColor::Default),
            cell("┐", 1, GridColor::Default),
            cell("a", 1, GridColor::Default),
            cell("█", 1, GridColor::Default),
            cell("⣿", 1, GridColor::Default),
            cell("╭", 1, GridColor::Default),
            cell("╮", 1, GridColor::Default),
        ];
        let r = runs(&pane(cells));
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.col, r.cols, r.text.as_str(), r.symbol))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 1, "─", false),
                (1, 1, "─", false),
                (2, 1, "┐", false),
                (3, 1, "a", false),
                (4, 1, "█", false),
                (5, 1, "⣿", false),
                (6, 2, "╭╮", false),
            ],
            "arcs stay on the mono font path"
        );
    }

    #[test]
    fn emoji_and_wide_cells_are_flagged() {
        let cells = vec![
            cell("🤖", 2, GridColor::Default),
            cell("", 0, GridColor::Default),
            cell("✅", 2, GridColor::Default),
            cell("", 0, GridColor::Default),
            cell("✻", 1, GridColor::Default),
            cell("한", 2, GridColor::Default),
            cell("", 0, GridColor::Default),
            cell("x", 1, GridColor::Default),
        ];
        let r = runs(&pane(cells));
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.col, r.text.as_str(), r.emoji, r.symbol, r.wide))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, "🤖", true, false, true),
                (2, "✅", true, false, true),
                (4, "✻", false, true, false),
                (5, "한", false, false, true),
                (7, "x", false, false, false),
            ]
        );
        assert!(is_emoji("❤\u{FE0F}", 1));
        assert!(!is_emoji("❤", 1));
    }

    #[test]
    fn inverse_swaps_colours() {
        let mut c = cell("x", 1, GridColor::Default);
        c.attrs.inverse = true;
        let r = runs(&pane(vec![c]));
        assert_eq!(r[0].bg, Some(DEFAULT_FG));
        assert_eq!(r[0].fg, DEFAULT_BG);
    }

    #[test]
    fn tone_marks_and_proportional_punctuation_stay_cell_aligned() {
        let cells = vec![
            cell("•", 1, GridColor::Default),
            cell("o", 1, GridColor::Default),
            cell("k", 1, GridColor::Default),
            cell("ˋ", 1, GridColor::Default),
            cell("a", 1, GridColor::Default),
        ];
        let r = runs(&pane(cells));
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.col, r.cols, r.text.as_str(), r.symbol))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 1, "•", false),
                (1, 2, "ok", false),
                (3, 1, "ˋ", false),
                (4, 1, "a", false),
            ]
        );
    }
}
