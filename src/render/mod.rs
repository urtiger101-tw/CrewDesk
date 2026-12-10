//! Compose a session's visible state into a cell grid and diff it into ANSI output.
//!
//! `render_client` computes the shared [`Ctx`] and the grid, then calls the section
//! drawers in paint order: panes, borders, toolbar, sidebar, status bar, overlays.
pub(crate) mod aurora;
mod overlay;
mod panes;
mod sidebar;
pub use sidebar::{SidebarKind, sidebar_rows_lang, sidebar_text_width};
mod status;
mod toolbar;
pub(crate) use toolbar::toolbar_items;
pub use toolbar::{toolbar_command, toolbar_hit_at};

pub use overlay::{
    Entry, Filter, chooser_entries, kill_target_lang, pack_chooser, unpack_chooser, visible_entries,
};
pub use status::{status_hit_at, status_regions};

pub(crate) fn tab_hit_at(st: &State, c: &Client, s: &Session, col: u16) -> Option<usize> {
    if st.aurora() && s.rows >= 4 {
        aurora::tab_at(st, c, s, col)
    } else {
        status_hit_at(st, c, s, col)
    }
}

use crate::layout::Rect;
use crate::server::{Client, Session, State};
use crossterm::style::{Attribute, Color, Print, SetAttribute};
use crossterm::{cursor, terminal};

/// Always emit ANSI text. crossterm's `queue!` falls back to calling the WinAPI on Windows
/// when the process has no VT-capable console — and the server is a detached process with
/// no console at all — which silently produced frames without any escape sequences.
macro_rules! ansi {
    ($out:expr, $($c:expr),+ $(,)?) => {{
        $( let _ = crossterm::Command::write_ansi(&$c, &mut $out); )+
    }};
}
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub s: String,
    pub fg: Color,
    pub bg: Color,
    pub attrs: u8,
    pub wide: bool,
    pub skip: bool,
}

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const UNDER: u8 = 4;
const INVERSE: u8 = 8;
/// SGR 2: faint text (mono-mode replacement for muted color).
const DIM: u8 = 16;

impl Cell {
    /// Turn this cell into a narrow space, keeping its colors and attributes.
    fn blank(&mut self) {
        self.s = " ".into();
        self.wide = false;
        self.skip = false;
    }
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            s: " ".into(),
            fg: Color::Reset,
            bg: Color::Reset,
            attrs: 0,
            wide: false,
            skip: false,
        }
    }
}

#[derive(Default)]
pub struct Frame {
    cells: Vec<Cell>,
    w: u16,
    h: u16,
}

impl Frame {
    pub fn invalidate(&mut self) {
        self.cells.clear();
    }
}

struct Grid {
    w: u16,
    h: u16,
    cells: Vec<Cell>,
}

impl Grid {
    /// Store one cell, keeping wide pairs whole: overwriting either half of a wide character
    /// blanks the other half (a later layer such as a label, divider or overlay may start on
    /// a continuation cell), and a wide character that does not fit before the right edge
    /// becomes a blank. Without this the terminal is sent half a pair and erases the glyph.
    fn put(&mut self, x: u16, y: u16, mut c: Cell) {
        if x >= self.w || y >= self.h {
            return;
        }
        let row = y as usize * self.w as usize;
        let i = row + x as usize;
        if c.wide && x + 1 >= self.w {
            c = Cell {
                s: " ".into(),
                wide: false,
                ..c
            };
        }
        if !c.skip && self.cells[i].skip && x > 0 && self.cells[i - 1].wide {
            self.cells[i - 1].blank();
        }
        if !c.wide && self.cells[i].wide && x + 1 < self.w && self.cells[i + 1].skip {
            self.cells[i + 1].blank();
        }
        self.cells[i] = c;
    }
    /// Write text truncated to `max` display columns (CJK aware). Returns columns used.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: u16, y: u16, max: u16, s: &str, fg: Color, bg: Color, attrs: u8) -> u16 {
        let mut cx = x;
        let limit = (x as u32 + max as u32).min(self.w as u32) as u16;
        for cluster in display_clusters(s) {
            let cw = cluster.width() as u16;
            if cw == 0 {
                continue;
            }
            if cx + cw > limit {
                break;
            }
            self.put(
                cx,
                y,
                Cell {
                    s: cluster.to_string(),
                    fg,
                    bg,
                    attrs,
                    wide: cw == 2,
                    skip: false,
                },
            );
            if cw == 2 {
                self.put(
                    cx + 1,
                    y,
                    Cell {
                        s: String::new(),
                        fg,
                        bg,
                        attrs,
                        wide: false,
                        skip: true,
                    },
                );
            }
            cx += cw;
        }
        cx - x
    }
}

/// Per-frame context shared by every section drawer. Built once in `render_client`.
struct Ctx<'a> {
    st: &'a State,
    s: &'a Session,
    c: &'a Client,
    w: u16,
    h: u16,
    rects: Vec<(usize, Rect)>,
    area: Rect,
    /// resolved colors/glyphs for this client (config + NO_COLOR/TERM/ASCII)
    theme: crate::theme::Theme,
    /// UI language for this client (config `lang` + the client's locale)
    lang: crate::i18n::Lang,
}

/// Restored panes are not running until an agent reports live again.
fn restore_label(pane: &crate::server::Pane, lang: crate::i18n::Lang) -> Option<&'static str> {
    let key = match crate::persist::restore_state(pane)? {
        "not-running" => "render.restore.not_running",
        "resume-requested" => "render.restore.requested",
        "restored-shell" => "render.restore.shell",
        _ => return None,
    };
    Some(crate::i18n::tr(lang, key))
}

/// Keep zero-width marks and width-combining emoji sequences in one terminal cell.
fn display_clusters(s: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch.is_control() {
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(next, ch)) = chars.peek() {
            if ch.is_control() {
                break;
            }
            let next_end = next + ch.len_utf8();
            let width = s[start..end].width();
            let char_width = ch.width().unwrap_or(0);
            if char_width != 0 && s[start..next_end].width() >= width + char_width {
                break;
            }
            chars.next();
            end = next_end;
        }
        result.push(&s[start..end]);
    }
    result
}

/// Cut `s` to at most `max` display columns, ending in `ell` when cut (use
/// `theme.g.ellipsis`, so ASCII mode gets `~`). Never splits a wide character.
pub fn cut(s: &str, max: usize, ell: &str) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let ew = ell.width();
    if max < ew {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for cluster in display_clusters(s) {
        let cw = cluster.width();
        if w + cw + ew > max {
            break;
        }
        out.push_str(cluster);
        w += cw;
    }
    out.push_str(ell);
    out
}

pub fn render_client(st: &State, c: &mut Client) -> Option<String> {
    let s = st.sessions.iter().find(|s| s.name == c.session)?;
    let (w, h) = (s.cols, s.rows);
    let mut g = Grid {
        w,
        h,
        cells: vec![Cell::default(); w as usize * h as usize],
    };
    let mut covered = vec![false; w as usize * h as usize];
    let win = &s.windows[s.active];
    let rects = st.visible_rects(s, win);
    let area = st.pane_area(s);
    let cx = Ctx {
        st,
        s,
        c: &*c,
        w,
        h,
        rects,
        area,
        theme: crate::theme::Theme::resolve(&st.cfg.theme, &c.env),
        lang: crate::i18n::Lang::resolve(&st.cfg.lang, c.env.lang),
    };
    let mut cursor_pos = panes::draw_panes(&mut g, &cx, &mut covered);
    panes::draw_borders(&mut g, &cx, &covered);
    toolbar::draw_toolbar(&mut g, &cx);
    if st.aurora() {
        aurora::draw_chrome(&mut g, &cx);
    }
    sidebar::draw_sidebar(&mut g, &cx);
    cursor_pos = status::draw_status(&mut g, &cx).or(cursor_pos);
    if overlay::draw_overlays(&mut g, &cx) {
        cursor_pos = None;
    }
    Some(emit(&mut c.frame, g, cursor_pos))
}

/// SGR for a colour, written by hand so NO_COLOR or platform quirks never drop it.
fn sgr_color(c: Color, fg: bool) -> String {
    let base = |n: u8| format!("\x1b[{}m", if fg { n } else { n + 10 });
    match c {
        Color::Reset => base(39),
        Color::Black => base(30),
        Color::DarkRed => base(31),
        Color::DarkGreen => base(32),
        Color::DarkYellow => base(33),
        Color::DarkBlue => base(34),
        Color::DarkMagenta => base(35),
        Color::DarkCyan => base(36),
        Color::Grey => base(37),
        Color::DarkGrey => base(90),
        Color::Red => base(91),
        Color::Green => base(92),
        Color::Yellow => base(93),
        Color::Blue => base(94),
        Color::Magenta => base(95),
        Color::Cyan => base(96),
        Color::White => base(97),
        // ui-spec §2: indices 0-7 and 8-15 use the classic 3x/4x and 9x/10x codes.
        Color::AnsiValue(i) if i < 8 => base(30 + i),
        Color::AnsiValue(i) if i < 16 => base(90 + i - 8),
        Color::AnsiValue(i) => format!("\x1b[{};5;{}m", if fg { 38 } else { 48 }, i),
        Color::Rgb { r, g, b } => format!("\x1b[{};2;{};{};{}m", if fg { 38 } else { 48 }, r, g, b),
    }
}

/// Write the attribute SGRs for `attrs` (after a reset).
fn push_attrs(out: &mut String, attrs: u8) {
    let flags = [
        (BOLD, Attribute::Bold),
        (DIM, Attribute::Dim),
        (ITALIC, Attribute::Italic),
        (UNDER, Attribute::Underlined),
        (INVERSE, Attribute::Reverse),
    ];
    for (bit, attr) in flags {
        if attrs & bit != 0 {
            let _ = crossterm::Command::write_ansi(&SetAttribute(attr), out);
        }
    }
}

fn emit(frame: &mut Frame, g: Grid, cursor_pos: Option<(u16, u16)>) -> String {
    let mut out = String::new();
    let full = frame.w != g.w || frame.h != g.h || frame.cells.len() != g.cells.len();
    ansi!(out, terminal::BeginSynchronizedUpdate, cursor::Hide);
    if full {
        ansi!(
            out,
            SetAttribute(Attribute::Reset),
            terminal::Clear(terminal::ClearType::All)
        );
    }
    let mut cur_fg = None;
    let mut cur_bg = None;
    let mut cur_attrs: Option<u8> = None;
    let mut pos: Option<(u16, u16)> = None;
    let mut changed = false;
    for y in 0..g.h {
        for x in 0..g.w {
            let i = y as usize * g.w as usize + x as usize;
            let c = &g.cells[i];
            if !full && frame.cells[i] == *c {
                continue;
            }
            if c.skip {
                continue;
            }
            changed = true;
            let moved = pos != Some((x, y));
            if moved {
                ansi!(out, cursor::MoveTo(x, y));
            }
            let needs_reset = cur_attrs != Some(c.attrs)
                || (c.fg == Color::Reset && cur_fg != Some(Color::Reset))
                || (c.bg == Color::Reset && cur_bg != Some(Color::Reset));
            if needs_reset {
                // A full SGR reset also returns both colors to default, so a Reset color
                // never needs an SGR of its own (chrome in mono emits no 3x/4x codes).
                ansi!(out, SetAttribute(Attribute::Reset));
                push_attrs(&mut out, c.attrs);
                cur_attrs = Some(c.attrs);
                cur_fg = Some(Color::Reset);
                cur_bg = Some(Color::Reset);
            }
            // Colors are restated after every cursor move, so each run of a colored chrome
            // cell (for example the focused border) begins with its SGR.
            if c.fg != Color::Reset && (moved || cur_fg != Some(c.fg)) {
                out.push_str(&sgr_color(c.fg, true));
                cur_fg = Some(c.fg);
            }
            if c.bg != Color::Reset && (moved || cur_bg != Some(c.bg)) {
                out.push_str(&sgr_color(c.bg, false));
                cur_bg = Some(c.bg);
            }
            if c.wide {
                // Clear both columns first: a terminal that draws this glyph one column wide
                // then leaves a blank instead of a stale character in the second column.
                ansi!(out, Print("  "), cursor::MoveTo(x, y));
            }
            ansi!(out, Print(&c.s));
            // The terminal's width table may disagree with ours for anything outside ASCII
            // (East Asian ambiguous glyphs, emoji, a CJK-codepage console). Never trust its
            // advance after such a cell: the next cell gets an absolute move, so a mismatch
            // stays inside one cell instead of shifting the rest of the row.
            let adv = if c.wide { 2 } else { 1 };
            pos = if c.s.is_ascii() && x + adv < g.w {
                Some((x + adv, y))
            } else {
                None
            };
        }
    }
    ansi!(out, SetAttribute(Attribute::Reset));
    if let Some((x, y)) = cursor_pos {
        ansi!(out, cursor::MoveTo(x, y), cursor::Show);
    }
    ansi!(out, terminal::EndSynchronizedUpdate);
    let _ = changed;
    frame.w = g.w;
    frame.h = g.h;
    frame.cells = g.cells;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Replacing either half of a wide glyph clears the other half (9f9b74b).
        #[test]
        fn prop_render_overlays_keep_wide_pairs_whole(
            pairs in 1u16..20,
            overwritten in 0u16..20,
            second_half in any::<bool>(),
            glyph in "[中字寬]",
        ) {
            let mut g = grid(pairs * 2);
            g.text(0, 0, pairs * 2, &glyph.repeat(usize::from(pairs)), Color::Reset, Color::Reset, 0);
            let lead = (overwritten % pairs) * 2;
            let column = lead + u16::from(second_half);
            g.text(column, 0, 1, "x", Color::Reset, Color::Reset, 0);
            let other = lead + u16::from(!second_half);
            prop_assert_eq!(&g.cells[usize::from(other)].s, " ");
            prop_assert_eq!(&g.cells[usize::from(column)].s, "x");
            for cell in g.cells.chunks_exact(2) {
                prop_assert_eq!(cell[0].wide, cell[1].skip);
            }
        }

        /// Detached Windows clients must get an ANSI cursor position. A non-ASCII
        /// glyph's actual advance cannot move the next cell (70b9a6f, 9f9b74b).
        #[test]
        fn prop_render_repositions_after_wide_output(column in 0u16..30, glyph in "[中字寬]") {
            let mut g = grid(column + 4);
            g.text(column, 0, 3, &format!("{glyph}Z"), Color::Reset, Color::Reset, 0);
            let out = emit(&mut Frame::default(), g, None);
            let sequence = format!("  \x1b[1;{}H{glyph}\x1b[1;{}HZ", column + 1, column + 3);
            prop_assert!(out.contains(&sequence), "{out:?}");
        }

        /// Status and overlay cuts fit even when each source and ellipsis use wide
        /// characters (e8adc48, e3a15a0).
        #[test]
        fn prop_render_cut_respects_display_budget(
            text in "[az界字é]{0,48}",
            max in 0usize..42,
            ellipsis in prop::sample::select(vec!["...", "…", "界"]),
        ) {
            let result = cut(&text, max, ellipsis);
            prop_assert!(result.width() <= max);
            if text.width() <= max {
                prop_assert_eq!(result, text);
            }
        }
    }

    #[test]
    fn emit_is_ansi_on_every_platform() {
        let mut g = Grid {
            w: 6,
            h: 2,
            cells: vec![Cell::default(); 12],
        };
        g.text(0, 1, 6, "ab", Color::Black, Color::Green, BOLD);
        g.text(3, 0, 3, "中", Color::Reset, Color::Reset, 0);
        let mut f = Frame::default();
        let out = emit(&mut f, g, Some((1, 0)));
        assert!(out.contains("\x1b[2;1H"), "{out:?}"); // MoveTo(0,1)
        assert!(out.contains("\x1b[102m"), "{out:?}");
        assert!(out.contains("中"));
        assert!(out.ends_with("\x1b[?2026l"), "{out:?}");
        assert_eq!(cut("中文名稱很長", 7, "…"), "中文名…");
    }

    fn grid(w: u16) -> Grid {
        Grid {
            w,
            h: 1,
            cells: vec![Cell::default(); w as usize],
        }
    }

    fn row(g: &Grid) -> String {
        g.cells
            .iter()
            .map(|c| if c.skip { "_".into() } else { c.s.clone() })
            .collect()
    }

    #[test]
    fn overwriting_a_continuation_cell_blanks_the_wide_lead() {
        let mut g = grid(6);
        g.text(0, 0, 6, "中文字", Color::Reset, Color::Reset, 0);
        g.text(3, 0, 1, "x", Color::Reset, Color::Reset, 0);
        assert_eq!(row(&g), "中_ x字_");
        assert!(!g.cells[2].wide && !g.cells[2].skip);
    }

    #[test]
    fn overwriting_a_wide_lead_blanks_its_continuation() {
        let mut g = grid(6);
        g.text(0, 0, 6, "中文字", Color::Reset, Color::Reset, 0);
        g.text(2, 0, 1, "x", Color::Reset, Color::Reset, 0);
        assert_eq!(row(&g), "中_x 字_");
        assert!(!g.cells[3].skip);
    }

    #[test]
    fn wide_cell_in_the_last_column_becomes_a_blank() {
        let mut g = grid(3);
        g.put(
            2,
            0,
            Cell {
                s: "中".into(),
                wide: true,
                ..Cell::default()
            },
        );
        assert_eq!(row(&g), "   ");
    }

    #[test]
    fn emit_moves_absolutely_after_non_ascii_and_clears_wide_columns() {
        let mut g = grid(8);
        g.text(0, 0, 8, "•a中b", Color::Reset, Color::Reset, 0);
        let mut f = Frame::default();
        let out = emit(&mut f, g, None);
        // after "•" the next cell is positioned absolutely, not by the terminal's advance
        assert!(out.contains("•\x1b[1;2Ha"), "{out:?}");
        // the wide cell clears both columns, returns, prints, and "b" is placed absolutely
        assert!(out.contains("  \x1b[1;3H中\x1b[1;5Hb"), "{out:?}");
    }

    #[test]
    fn chrome_text_never_emits_pasted_terminal_controls() {
        let mut g = grid(40);
        g.text(
            0,
            0,
            40,
            "A\x1b[2J\x07B\u{009b}e\u{301}👩‍💻",
            Color::Reset,
            Color::Reset,
            0,
        );
        assert!(
            g.cells
                .iter()
                .all(|cell| !cell.s.chars().any(char::is_control))
        );
        let out = emit(&mut Frame::default(), g, None);
        assert!(!out.contains("A\x1b[2J"));
        assert!(out.contains("e\u{301}"));
        assert!(out.contains("👩‍💻"));
    }

    #[test]
    fn cjk_and_emoji_zwj_do_not_emit_continuation_cells() {
        let mut g = grid(12);
        g.text(0, 0, 12, "說明👩‍💻A", Color::Reset, Color::Reset, 0);
        assert_eq!(g.cells[0].s, "說");
        assert!(g.cells[1].skip);
        assert_eq!(g.cells[2].s, "明");
        assert!(g.cells[3].skip);
        assert_eq!(g.cells[4].s, "👩‍💻");
        assert!(g.cells[5].skip);
        assert_eq!(g.cells[6].s, "A");
        let out = emit(&mut Frame::default(), g, None);
        assert!(out.contains("👩‍💻"), "{out:?}");
        assert!(out.contains("明\x1b[1;5H"), "{out:?}");
    }

    #[test]
    fn cjk_columns_are_preserved_with_ascii_chrome() {
        let t = crate::theme::Theme::resolve(
            &crate::theme::ThemeCfg::default(),
            &crate::theme::ClientEnv {
                ascii: true,
                ..Default::default()
            },
        );
        let mut g = grid(6);
        g.text(0, 0, 6, "中文A", Color::Reset, Color::Reset, 0);
        assert_eq!(t.g.vline, "|");
        assert_eq!(row(&g), "中_文_A ");
        let out = emit(&mut Frame::default(), g, None);
        assert!(out.contains("中\x1b[1;3H"), "{out:?}");
        assert!(out.contains("文\x1b[1;5HA"), "{out:?}");
    }

    #[test]
    fn truncation_keeps_combining_emoji_intact() {
        assert_eq!(cut("👩‍💻A", 2, "…"), "…");
        assert_eq!(cut("👩‍💻ABC", 3, "…"), "👩‍💻…");
    }

    #[test]
    fn incremental_composer_cjk_edits_replay_to_expected_cells() {
        let mut frame = Frame::default();
        let mut terminal = vt100::Parser::new(1, 28, 0);
        for (text, cursor) in [
            ("❯ 中文測試甲乙丙丁", 18),
            ("❯ 中文測試甲乙丙丁", 14),
            ("❯ 中文測試甲丙丁", 12),
            ("❯ 中文測試甲新丙丁", 14),
        ] {
            let mut g = grid(28);
            g.text(0, 0, 28, text, Color::Reset, Color::Reset, 0);
            let ansi = emit(&mut frame, g, Some((cursor, 0)));
            terminal.process(ansi.as_bytes());
            let row = terminal.screen().contents();
            assert_eq!(
                row.trim_end(),
                text,
                "replay failed after {text:?}: {ansi:?}"
            );
            assert_eq!(terminal.screen().cursor_position(), (0, cursor));
        }
    }

    #[test]
    fn ascii_runs_still_use_the_terminal_advance() {
        let mut g = grid(4);
        g.text(0, 0, 4, "abcd", Color::Reset, Color::Reset, 0);
        let mut f = Frame::default();
        let out = emit(&mut f, g, None);
        assert!(out.contains("abcd"), "{out:?}");
    }

    /// Any SGR that sets a classic or bright 8/16-color foreground or background.
    fn has_classic_color_sgr(out: &str) -> bool {
        let bytes = out.as_bytes();
        let mut i = 0;
        while i + 2 < bytes.len() {
            if bytes[i] == 0x1b && bytes[i + 1] == b'[' {
                let body: String = out[i + 2..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == ';')
                    .collect();
                let end = i + 2 + body.len();
                if out[end..].starts_with('m') && body.split(';').any(|p| {
                    matches!(p.parse::<u32>(), Ok(n) if (30..=37).contains(&n) || (40..=47).contains(&n)
                        || (90..=97).contains(&n) || (100..=107).contains(&n))
                }) {
                    return true;
                }
            }
            i += 1;
        }
        false
    }

    fn chrome_grid(fg: Color, bg: Color, attrs: u8) -> Grid {
        let mut g = Grid {
            w: 8,
            h: 2,
            cells: vec![Cell::default(); 16],
        };
        g.text(0, 0, 8, "chrome", fg, bg, attrs);
        g
    }

    #[test]
    fn mono_chrome_emits_no_classic_color_sgr() {
        // Reset colors (what Theme::c returns in mono) must not produce 3x/4x codes.
        let mut f = Frame::default();
        let out = emit(
            &mut f,
            chrome_grid(Color::Reset, Color::Reset, BOLD | INVERSE),
            None,
        );
        assert!(!has_classic_color_sgr(&out), "{out:?}");
        assert!(
            out.contains("\x1b[1m") && out.contains("\x1b[7m"),
            "{out:?}"
        );
    }

    #[test]
    fn mono_switch_from_pane_color_to_chrome_resets_without_color_sgr() {
        // A colored pane cell followed by a chrome cell: the chrome side needs a full reset,
        // not a 39m/49m, and the pane color itself stays allowed.
        let mut g = Grid {
            w: 2,
            h: 1,
            cells: vec![Cell::default(); 2],
        };
        g.put(
            0,
            0,
            Cell {
                s: "a".into(),
                fg: Color::Red,
                ..Cell::default()
            },
        );
        g.put(
            1,
            0,
            Cell {
                s: "b".into(),
                fg: Color::Reset,
                bg: Color::Reset,
                ..Cell::default()
            },
        );
        let mut f = Frame::default();
        let out = emit(&mut f, g, None);
        assert!(
            out.contains("\x1b[91m"),
            "pane color passes through: {out:?}"
        );
        assert!(
            !out.contains("\x1b[39m") && !out.contains("\x1b[49m"),
            "{out:?}"
        );
    }

    #[test]
    fn dim_attribute_and_indexed_palette_sgr() {
        let mut f = Frame::default();
        let out = emit(
            &mut f,
            chrome_grid(Color::AnsiValue(8), Color::Reset, DIM),
            None,
        );
        assert!(out.contains("\x1b[2m"), "{out:?}");
        assert!(
            out.contains("\x1b[90m"),
            "ANSI 8 is the bright-black code: {out:?}"
        );
        assert_eq!(sgr_color(Color::AnsiValue(6), true), "\x1b[36m");
        assert_eq!(sgr_color(Color::AnsiValue(14), false), "\x1b[106m");
        assert_eq!(sgr_color(Color::AnsiValue(74), true), "\x1b[38;5;74m");
    }

    #[test]
    fn colored_cell_after_move_restates_its_sgr() {
        let mut g = Grid {
            w: 3,
            h: 2,
            cells: vec![Cell::default(); 6],
        };
        for y in 0..2 {
            g.put(
                0,
                y,
                Cell {
                    s: "┃".into(),
                    fg: Color::AnsiValue(6),
                    ..Cell::default()
                },
            );
        }
        let mut f = Frame::default();
        let out = emit(&mut f, g, None);
        assert_eq!(out.matches("\x1b[36m┃").count(), 2, "{out:?}");
    }
}
