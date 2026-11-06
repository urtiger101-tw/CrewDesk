//! Coalesce a daemon cell grid into styled runs shared by the Slint and Bevy shells.
use super::palette::{self, DEFAULT_BG, DEFAULT_FG};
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
    let mut bg = palette::rgb(cell.bg);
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
            let joinable = width == 1 && !blank;
            match &mut current {
                Some((run, rs))
                    if joinable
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
                        };
                        if width == 2 {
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
    fn inverse_swaps_colours() {
        let mut c = cell("x", 1, GridColor::Default);
        c.attrs.inverse = true;
        let r = runs(&pane(vec![c]));
        assert_eq!(r[0].bg, Some(DEFAULT_FG));
        assert_eq!(r[0].fg, DEFAULT_BG);
    }
}
