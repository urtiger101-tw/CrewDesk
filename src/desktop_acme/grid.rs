//! Coalesce a daemon cell grid into styled runs for `TerminalView`.
use super::palette::{self, DEFAULT_BG, DEFAULT_FG};
use super::terminal::glyphs::procedural_char;
use crate::desktop_protocol::{GridCell, GridColor, GridRow, PaneGrid};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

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
#[cfg(test)]
pub fn runs(pane: &PaneGrid) -> Vec<Run> {
    let mut out = Vec::new();
    for row in &pane.row_data {
        row_runs(row, &mut out);
    }
    out
}

/// The runs of one row. They depend on the row's cells alone (the palette is fixed), which
/// is what lets [`RunCache`] reuse them while the row is unchanged.
pub fn row_runs(row: &GridRow, out: &mut Vec<Run>) {
    {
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
            // Keep fixed-width cells that need fallback or cluster shaping anchored to
            // their own columns. A terminal cell can contain several Unicode scalars.
            let standalone = width == 2
                || procedural
                || emoji
                || needs_standalone_cell(text, symbol)
                || text.chars().nth(1).is_some();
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
}

/// Per-pane row cache keyed by a hash of a row's cells (not its index), so rows that only
/// moved, as when output scrolls, still hit. The cache never clones a miss: the runs it
/// serves from are the previous frame's own output, handed back by [`RunCache::recycle`]
/// after painting. A 64-bit SipHash collision between two different rows of one pane would
/// show the wrong row for a frame; that is accepted as practically impossible.
#[derive(Default)]
pub struct RunCache {
    panes: HashMap<u64, PaneRuns>,
}

#[derive(Default)]
struct PaneRuns {
    epoch: u64,
    rows: u16,
    cols: u16,
    /// The previous frame's runs and, per row hash, the range of `prev` holding that row.
    prev: Vec<Run>,
    index: HashMap<u64, (usize, usize)>,
    /// Index of the frame being built, valid for an output of `next_len` runs.
    next: HashMap<u64, (usize, usize)>,
    next_len: usize,
}

fn row_hash(row: &GridRow) -> u64 {
    fn color(h: &mut DefaultHasher, c: GridColor) {
        match c {
            GridColor::Default => 0u8.hash(h),
            GridColor::Indexed(i) => (1u8, i).hash(h),
            GridColor::Rgb(r, g, b) => (2u8, r, g, b).hash(h),
        }
    }
    let mut h = DefaultHasher::new();
    row.cells.len().hash(&mut h);
    for cell in &row.cells {
        cell.text.hash(&mut h);
        cell.width.hash(&mut h);
        color(&mut h, cell.fg);
        color(&mut h, cell.bg);
        let a = cell.attrs;
        (a.bold, a.dim, a.italic, a.underline, a.inverse).hash(&mut h);
    }
    h.finish()
}

impl RunCache {
    /// Runs of `pane`, equal to [`runs`]. Hand the result back with [`RunCache::recycle`]
    /// once drawn, or the next frame finds nothing to reuse.
    pub fn runs(&mut self, pane: &PaneGrid) -> Vec<Run> {
        let entry = self.panes.entry(pane.pane_id).or_default();
        if (entry.epoch, entry.rows, entry.cols) != (pane.grid_epoch, pane.rows, pane.cols) {
            *entry = PaneRuns {
                epoch: pane.grid_epoch,
                rows: pane.rows,
                cols: pane.cols,
                ..PaneRuns::default()
            };
        }
        let mut out = Vec::with_capacity(entry.prev.len());
        let mut next = HashMap::with_capacity(pane.row_data.len());
        for row in &pane.row_data {
            let hash = row_hash(row);
            let start = out.len();
            match entry.index.get(&hash) {
                Some(&(from, to)) => {
                    out.extend(entry.prev[from..to].iter().cloned().map(|mut run| {
                        run.row = row.row;
                        run
                    }));
                }
                None => row_runs(row, &mut out),
            }
            next.entry(hash).or_insert((start, out.len()));
        }
        entry.next = next;
        entry.next_len = out.len();
        out
    }

    /// Take back the runs [`RunCache::runs`] returned for `pane_id` after the frame was
    /// drawn; they serve the next frame's hits.
    pub fn recycle(&mut self, pane_id: u64, runs: Vec<Run>) {
        if let Some(entry) = self.panes.get_mut(&pane_id)
            && runs.len() == entry.next_len
        {
            entry.index = std::mem::take(&mut entry.next);
            entry.prev = runs;
        }
    }

    /// Drop the panes that were not drawn this frame, keeping memory bounded.
    pub fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        self.panes.retain(|id, _| keep(*id));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.panes.len()
    }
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
    fn cells_with_multiple_scalars_keep_their_column_spans() {
        let fg = GridColor::Default;
        let p = pane(vec![
            cell("L", 1, fg),
            cell("e\u{301}", 1, fg),
            cell("\u{4f60}\u{fe00}", 2, fg),
            cell("", 0, fg),
            cell("R", 1, fg),
            cell("S", 1, fg),
        ]);
        let runs = runs(&p);
        let spans: Vec<_> = runs
            .iter()
            .map(|run| (run.col, run.cols, run.text.as_str()))
            .collect();
        assert_eq!(
            spans,
            [
                (0, 1, "L"),
                (1, 1, "e\u{301}"),
                (2, 2, "\u{4f60}\u{fe00}"),
                (4, 2, "RS")
            ]
        );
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

    fn text_row(row: u16, text: &str, fg: GridColor) -> GridRow {
        GridRow {
            row,
            wrapped: false,
            cells: text.chars().map(|c| cell(&c.to_string(), 1, fg)).collect(),
        }
    }

    fn grid(id: u64, epoch: u64, rows: u16, row_data: Vec<GridRow>) -> PaneGrid {
        let mut p = pane(Vec::new());
        p.pane_id = id;
        p.grid_epoch = epoch;
        p.rows = rows;
        p.row_data = row_data;
        p
    }

    /// Run `p` through the cache as a drawn frame does: compare, then recycle.
    fn frame(cache: &mut RunCache, p: &PaneGrid) -> Vec<Run> {
        let got = cache.runs(p);
        assert_eq!(got, runs(p));
        cache.recycle(p.pane_id, got.clone());
        got
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A narrow Bopomofo tone mark or a symbol cannot shift the next cell's
        /// logical column or get merged into a mono text run (e8a885d, 3b3d80e).
        #[test]
        fn prop_desktop_proportional_glyphs_have_standalone_cells(
            prefix in "[a-z]{1,14}",
            symbol in prop::sample::select(vec!["ˇ", "ˊ", "ˋ", "˙", "•", "›", "⏺", "✻"]),
        ) {
            let mut cells: Vec<_> = prefix.chars().map(|c| cell(&c.to_string(), 1, GridColor::Default)).collect();
            cells.push(cell(symbol, 1, GridColor::Default));
            cells.push(cell("Z", 1, GridColor::Default));
            let rendered = runs(&pane(cells));
            prop_assert_eq!(rendered.len(), 3);
            prop_assert_eq!((usize::from(rendered[1].col), rendered[1].text.as_str()), (prefix.len(), symbol));
            prop_assert_eq!((usize::from(rendered[2].col), rendered[2].text.as_str()), (prefix.len() + 1, "Z"));
        }
    }

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Scrolling preserves cached runs by row content and rewrites the row
        /// index. A changed row is recomputed (d2f4c29).
        #[test]
        fn prop_desktop_run_cache_reuses_scrolled_rows(
            texts in prop::collection::vec("[a-z]{1,8}", 2..9),
            shift in 0usize..8,
        ) {
            let mut cache = RunCache::default();
            let make_row = |row, data: &str| text_row(row as u16, data, GridColor::Indexed(1));
            let seeded: Vec<_> = texts.iter().enumerate().map(|(index, label)| format!("{index}{label}")).collect();
            let rows = seeded.len() as u16;
            let first = grid(1, 1, rows, seeded.iter().enumerate().map(|(i, t)| make_row(i, t)).collect());
            let mut cached = cache.runs(&first);
            // Mark only the stored runs. A cache miss produces the unmarked original.
            for run in &mut cached {
                run.text.push('!');
            }
            cache.recycle(1, cached);
            let shift = shift % (seeded.len() - 1) + 1;
            let mut next = seeded[shift..].to_vec();
            next.push("new".into());
            let second = grid(1, 1, rows, next.iter().enumerate().map(|(i, t)| make_row(i, t)).collect());
            let mut expected = runs(&second);
            for run in &mut expected {
                if usize::from(run.row) + 1 < next.len() {
                    run.text.push('!');
                }
            }
            prop_assert_eq!(cache.runs(&second), expected);
        }
    }

    #[test]
    fn cached_runs_equal_fresh_runs_across_frames() {
        let red = GridColor::Indexed(1);
        let mut cache = RunCache::default();
        let a = grid(
            1,
            1,
            3,
            vec![text_row(0, "one", red), text_row(1, "two", red)],
        );
        frame(&mut cache, &a);
        frame(&mut cache, &a);
        // One row changes, one is added, one repeats unchanged.
        let b = grid(
            1,
            1,
            3,
            vec![
                text_row(0, "one", red),
                text_row(1, "twO", GridColor::Default),
                text_row(2, "你 x", red),
            ],
        );
        frame(&mut cache, &b);
        let c = grid(1, 1, 3, vec![text_row(0, "twO", GridColor::Default)]);
        frame(&mut cache, &c);
        // A resize and an epoch change reset the pane.
        let mut d = b.clone();
        d.rows = 4;
        d.cols = 40;
        frame(&mut cache, &d);
        let mut e = b.clone();
        e.grid_epoch = 2;
        frame(&mut cache, &e);
        // A second pane; then pane 1 vanishes and its entry is dropped.
        let other = grid(2, 1, 3, vec![text_row(0, "pane2", red)]);
        frame(&mut cache, &other);
        assert_eq!(cache.len(), 2);
        cache.retain(|id| id == 2);
        assert_eq!(cache.len(), 1);
        frame(&mut cache, &a);
        frame(&mut cache, &other);
    }

    #[test]
    fn an_unrecycled_frame_is_still_correct() {
        let red = GridColor::Indexed(1);
        let mut cache = RunCache::default();
        let p = grid(
            1,
            1,
            2,
            vec![text_row(0, "one", red), text_row(1, "two", red)],
        );
        assert_eq!(cache.runs(&p), runs(&p));
        assert_eq!(cache.runs(&p), runs(&p));
    }

    #[test]
    fn a_scrolled_frame_hits_for_the_shifted_rows() {
        let red = GridColor::Indexed(1);
        let mut cache = RunCache::default();
        let a = grid(
            1,
            1,
            3,
            vec![
                text_row(0, "alpha", red),
                text_row(1, "beta", red),
                text_row(2, "gamma", red),
            ],
        );
        frame(&mut cache, &a);
        // Scroll by one: beta and gamma move up a row, delta is new.
        let b = grid(
            1,
            1,
            3,
            vec![
                text_row(0, "beta", red),
                text_row(1, "gamma", red),
                text_row(2, "delta", red),
            ],
        );
        // Poison the stored runs of "beta" and "gamma": a hit serves them, with the row
        // rewritten, while the new row is computed.
        let entry = cache.panes.get_mut(&1).unwrap();
        for run in &mut entry.prev {
            if run.text == "beta" || run.text == "gamma" {
                run.text.make_ascii_uppercase();
            }
        }
        let got = cache.runs(&b);
        let rows: Vec<_> = got.iter().map(|r| (r.row, r.text.as_str())).collect();
        assert_eq!(rows, vec![(0, "BETA"), (1, "GAMMA"), (2, "delta")]);
        // Unpoisoned, the same shift equals the fresh runs.
        let mut cache = RunCache::default();
        frame(&mut cache, &a);
        frame(&mut cache, &b);
    }
}
