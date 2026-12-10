//! Mouse text selection over a pane's visible cell grid, and the text it copies.
//! Coordinates are viewport cells of the grid as painted, so a selection follows what the
//! user sees, including a scrolled-back history view.
use crate::desktop_protocol::PaneGrid;

/// A cell position: (row, col).
pub type Cell = (u16, u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub pane_id: u64,
    pub anchor: Cell,
    pub head: Cell,
    /// The left button is still down.
    pub dragging: bool,
    /// Made by a double or triple click, so even a single cell counts as selected.
    pub explicit: bool,
}

impl Selection {
    pub fn start(pane_id: u64, at: Cell) -> Self {
        Self {
            pane_id,
            anchor: at,
            head: at,
            dragging: true,
            explicit: false,
        }
    }

    /// Double click: the word under `at`, following soft wraps so a wrapped URL is whole.
    pub fn word(pane: &PaneGrid, pane_id: u64, at: Cell) -> Self {
        let (r0, r1) = logical_line(pane, at.0);
        let cells: Vec<(u16, u16, u16, &str)> = (r0..=r1)
            .flat_map(|row| row_cells(pane, row).map(move |(col, w, t)| (row, col, w, t)))
            .collect();
        let hit = cells
            .iter()
            .rposition(|&(row, col, _, _)| row == at.0 && col <= at.1);
        let Some(i) = hit else {
            return Self::start(pane_id, at);
        };
        let is_word = |k: usize| !is_delimiter(cells[k].3);
        let (mut lo, mut hi) = (i, i);
        if is_word(i) {
            while lo > 0 && is_word(lo - 1) {
                lo -= 1;
            }
            while hi + 1 < cells.len() && is_word(hi + 1) {
                hi += 1;
            }
        }
        let end = cells[hi];
        Self {
            pane_id,
            anchor: (cells[lo].0, cells[lo].1),
            head: (end.0, end.1 + end.2.saturating_sub(1)),
            dragging: false,
            explicit: true,
        }
    }

    /// Triple click: the whole logical line under `row`.
    pub fn line(pane: &PaneGrid, pane_id: u64, row: u16) -> Self {
        let (r0, r1) = logical_line(pane, row);
        Self {
            pane_id,
            anchor: (r0, 0),
            head: (r1, pane.cols.saturating_sub(1)),
            dragging: false,
            explicit: true,
        }
    }

    /// A press without movement selects nothing.
    pub fn is_empty(&self) -> bool {
        !self.explicit && self.anchor == self.head
    }

    fn ordered(&self) -> (Cell, Cell) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Highlight spans `(row, col, cols)`, in reading order, clamped to `cols`.
    pub fn spans(&self, cols: u16) -> Vec<(u16, u16, u16)> {
        if self.is_empty() || cols == 0 {
            return Vec::new();
        }
        let (s, e) = self.ordered();
        (s.0..=e.0)
            .filter_map(|row| {
                let c0 = if row == s.0 { s.1.min(cols - 1) } else { 0 };
                let c1 = if row == e.0 {
                    e.1.min(cols - 1)
                } else {
                    cols - 1
                };
                (c1 >= c0).then_some((row, c0, c1 - c0 + 1))
            })
            .collect()
    }

    /// The selected text. Trailing blanks are trimmed per line, and a row the terminal
    /// soft-wrapped joins the next one without a line break, so a long URL copies whole.
    pub fn text(&self, pane: &PaneGrid) -> String {
        if self.is_empty() {
            return String::new();
        }
        let (s, e) = self.ordered();
        let newline = if cfg!(windows) { "\r\n" } else { "\n" };
        let mut out = String::new();
        for row in s.0..=e.0 {
            let data = pane.row_data.iter().find(|r| r.row == row);
            let c0 = if row == s.0 { s.1 } else { 0 };
            let c1 = if row == e.0 { e.1 } else { u16::MAX };
            let mut line = String::new();
            let mut col: u16 = 0;
            for cell in data.map(|r| r.cells.as_slice()).unwrap_or_default() {
                if cell.width == 0 {
                    continue;
                }
                // A wide cell covers two columns; a selection that starts or ends on either
                // half includes it.
                let last = col.saturating_add(u16::from(cell.width.min(2)).max(1) - 1);
                if last >= c0 && col <= c1 {
                    line.push_str(if cell.text.is_empty() {
                        " "
                    } else {
                        &cell.text
                    });
                }
                col = col.saturating_add(u16::from(cell.width.min(2)));
            }
            let wrapped = data.is_some_and(|r| r.wrapped) && row != e.0;
            if wrapped {
                out.push_str(&line);
            } else {
                out.push_str(line.trim_end());
                if row != e.0 {
                    out.push_str(newline);
                }
            }
        }
        out
    }
}

fn is_wrapped(pane: &PaneGrid, row: u16) -> bool {
    pane.row_data.iter().any(|r| r.row == row && r.wrapped)
}

/// The rows a soft-wrapped line spans around `row`.
fn logical_line(pane: &PaneGrid, row: u16) -> (u16, u16) {
    let mut r0 = row;
    while r0 > 0 && is_wrapped(pane, r0 - 1) {
        r0 -= 1;
    }
    let mut r1 = row;
    while r1 + 1 < pane.rows && is_wrapped(pane, r1) {
        r1 += 1;
    }
    (r0, r1)
}

/// Visible cells of one row as (col, width, text); blanks read as a space.
fn row_cells(pane: &PaneGrid, row: u16) -> impl Iterator<Item = (u16, u16, &str)> {
    let cells = pane
        .row_data
        .iter()
        .find(|r| r.row == row)
        .map(|r| r.cells.as_slice())
        .unwrap_or_default();
    cells.iter().filter(|c| c.width != 0).scan(0u16, |col, c| {
        let w = u16::from(c.width.min(2));
        let at = *col;
        *col = col.saturating_add(w);
        Some((
            at,
            w,
            if c.text.is_empty() {
                " "
            } else {
                c.text.as_str()
            },
        ))
    })
}

/// Word boundaries for double click. Path and URL punctuation stays inside the word.
fn is_delimiter(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_whitespace() || "\"'`()[]{}<>|│,;".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_protocol::{GridCell, GridRow};

    fn row(row: u16, text: &str, wrapped: bool) -> GridRow {
        let mut cells = Vec::new();
        for c in text.chars() {
            let wide = unicode_width::UnicodeWidthChar::width(c).unwrap_or(1) == 2;
            cells.push(GridCell {
                text: c.to_string(),
                width: if wide { 2 } else { 1 },
                ..Default::default()
            });
            if wide {
                cells.push(GridCell {
                    width: 0,
                    ..Default::default()
                });
            }
        }
        GridRow {
            row,
            wrapped,
            cells,
        }
    }

    fn pane(rows: Vec<GridRow>) -> PaneGrid {
        let mut p = super::super::snapshot::sample_frame().panes[0].clone();
        p.row_data = rows;
        p
    }

    fn sel(a: Cell, b: Cell) -> Selection {
        Selection {
            pane_id: 1,
            anchor: a,
            head: b,
            dragging: false,
            explicit: false,
        }
    }

    #[test]
    fn copies_a_partial_line_and_ignores_direction() {
        let p = pane(vec![row(0, "hello world   ", false)]);
        assert_eq!(sel((0, 6), (0, 10)).text(&p), "world");
        assert_eq!(sel((0, 10), (0, 6)).text(&p), "world");
        assert_eq!(sel((0, 3), (0, 3)).text(&p), "", "a click copies nothing");
    }

    #[test]
    fn joins_soft_wrapped_rows_and_breaks_hard_ones() {
        let p = pane(vec![
            row(0, "https://exa", true),
            row(1, "mple.com/x  ", false),
            row(2, "next", false),
        ]);
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(
            sel((0, 0), (2, 3)).text(&p),
            format!("https://example.com/x{nl}next")
        );
    }

    #[test]
    fn wide_cells_keep_column_positions() {
        let p = pane(vec![row(0, "注音ab", false)]);
        // 注 occupies cols 0-1, 音 cols 2-3, a col 4.
        assert_eq!(sel((0, 2), (0, 4)).text(&p), "音a");
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A copy selection intersects a width-two cell even if it starts in
        /// the second column of that cell (fd2afb0).
        #[test]
        fn prop_selection_keeps_a_wide_character_at_either_edge(
            prefix in "[a-z]{0,16}",
            glyph in "[注音中]",
            last in "[A-Z]",
        ) {
            let col = prefix.len() as u16;
            let p = pane(vec![row(0, &format!("{prefix}{glyph}{last}"), false)]);
            let expected = format!("{glyph}{last}");
            prop_assert_eq!(sel((0, col + 1), (0, col + 2)).text(&p), expected.as_str());
            prop_assert_eq!(sel((0, col + 2), (0, col + 1)).text(&p), expected);
        }
    }

    #[test]
    fn selection_starting_inside_a_wide_cell_keeps_the_character() {
        let p = pane(vec![row(0, "注音ab", false)]);
        // Starting on the right half of 注 (col 1) still copies it.
        assert_eq!(sel((0, 1), (0, 3)).text(&p), "注音");
        assert_eq!(sel((0, 3), (0, 4)).text(&p), "音a");
    }

    #[test]
    fn double_click_takes_a_wrapped_url_and_triple_click_a_line() {
        let p = pane(vec![
            row(0, "go https://exa", true),
            row(1, "mple.com/a?b=1 now", false),
        ]);
        let w = Selection::word(&p, 1, (1, 2));
        assert_eq!(w.text(&p), "https://example.com/a?b=1");
        assert_eq!(Selection::word(&p, 1, (0, 0)).text(&p), "go");
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        let line = Selection::line(&p, 1, 1).text(&p);
        assert!(!line.contains(nl));
        assert!(line.starts_with("go https://example.com"));
    }

    #[test]
    fn spans_cover_full_middle_rows() {
        let spans = sel((2, 5), (0, 3)).spans(10);
        assert_eq!(spans, vec![(0, 3, 7), (1, 0, 10), (2, 0, 6)]);
        assert!(sel((1, 1), (1, 1)).spans(10).is_empty());
    }
}
