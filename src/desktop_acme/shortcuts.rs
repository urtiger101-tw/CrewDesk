//! App-level keyboard shortcuts. Only chords a terminal program never needs are taken
//! (Ctrl+Shift+…, Alt+Shift+…, Ctrl+=/-/0, Ctrl+Tab, Alt+Arrow), following Windows Terminal
//! defaults, so everything else still reaches the focused pane. Owner: wave-3 worker (see
//! docs/team/acme-shell/TASK-ux-wave3.md).
use super::canvas::{Direction, UiAction};
use acme_platform::PlatformKey;

/// Frames whose near edge is within this many logical pixels of the source edge still
/// count as adjacent (absorbs float rounding in the layout).
const EDGE_EPS: f32 = 0.5;

/// The shell action a key chord triggers, or `None` to send the key to the terminal.
/// `character` is the unshifted key character when the platform knows it; letters are
/// compared case-insensitively so a shift that uppercases them still matches.
pub fn shortcut(
    key: PlatformKey,
    character: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<UiAction> {
    let letter = lower_char(character);
    match (ctrl, alt, shift) {
        (true, false, true) => ctrl_shift(key, letter),
        (true, false, false) => ctrl_plain(key, letter),
        (false, true, true) => alt_shift(letter),
        (false, true, false) => alt_arrow(key),
        // Alt+Shift+Arrow is explicitly reserved for terminal applications below.
        (true, true, true) => match alt_arrow(key) {
            Some(UiAction::FocusDirection(dir)) => Some(UiAction::ResizeDirection(dir)),
            _ => None,
        },
        _ => None,
    }
}

/// The single character of `character`, lowercased; `None` for empty or multi-char text.
fn lower_char(character: Option<&str>) -> Option<char> {
    let mut chars = character?.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    first.to_lowercase().next()
}

/// Ctrl without Shift: Ctrl+Tab and the zoom keys. Ctrl+letter stays with the terminal.
fn ctrl_plain(key: PlatformKey, ch: Option<char>) -> Option<UiAction> {
    match (key, ch) {
        (PlatformKey::Tab, _) => Some(UiAction::CycleTab(true)),
        (_, Some('=' | '+')) => Some(UiAction::FontZoom(1)),
        (_, Some('-')) => Some(UiAction::FontZoom(-1)),
        (_, Some('0')) => Some(UiAction::FontZoom(0)),
        _ => None,
    }
}

/// Ctrl+Shift: tabs, pane close, sidebar, attention, language and zoom-in. On US layouts
/// Ctrl++ is typed as Ctrl+Shift+=, so both spellings zoom in.
fn ctrl_shift(key: PlatformKey, ch: Option<char>) -> Option<UiAction> {
    if key == PlatformKey::Tab {
        return Some(UiAction::CycleTab(false));
    }
    // Windows Terminal's new-tab-menu chord. Plain Ctrl+Space stays with the terminal.
    if key == PlatformKey::Space || ch == Some(' ') {
        return Some(UiAction::ToggleNewTabMenu);
    }
    match ch? {
        // Windows Terminal's command palette chord: here it opens the `⋯` menu.
        'p' => Some(UiAction::ToggleOverflowMenu),
        't' => Some(UiAction::NewTab),
        'w' => Some(UiAction::CloseFocusedPane),
        'b' => Some(UiAction::ToggleSidebar),
        'a' => Some(UiAction::NextAttention),
        'l' => Some(UiAction::ToggleLanguage),
        '=' | '+' => Some(UiAction::FontZoom(1)),
        _ => None,
    }
}

/// Alt+Shift: split a new pane (`D`, or `+`/`=` which share the key on US layouts).
fn alt_shift(ch: Option<char>) -> Option<UiAction> {
    match ch? {
        'd' | '=' | '+' => Some(UiAction::NewPane),
        _ => None,
    }
}

/// Alt+Arrow (no Shift): move keyboard focus to the neighbouring pane.
fn alt_arrow(key: PlatformKey) -> Option<UiAction> {
    let dir = match key {
        PlatformKey::ArrowLeft => Direction::Left,
        PlatformKey::ArrowRight => Direction::Right,
        PlatformKey::ArrowUp => Direction::Up,
        PlatformKey::ArrowDown => Direction::Down,
        _ => return None,
    };
    Some(UiAction::FocusDirection(dir))
}

/// The pane next to `from` in `dir`, from pane frames `(pane_id, [x, y, w, h])`.
///
/// A candidate must lie in `dir`: its near edge is at or beyond `from`'s edge. When any
/// candidate overlaps `from` on the perpendicular axis, only overlapping ones are
/// considered. The nearest by edge distance wins, ties broken by centre distance.
/// Returns `None` when `from` is not among `frames` or nothing lies in that direction.
pub fn neighbor(frames: &[(u64, [f32; 4])], from: u64, dir: Direction) -> Option<u64> {
    let src = frames.iter().find(|(id, _)| *id == from)?.1;
    let scored: Vec<(u64, Score)> = frames
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, frame)| score(src, *frame, dir).map(|s| (*id, s)))
        .collect();
    let any_overlap = scored.iter().any(|(_, s)| s.overlaps);
    scored
        .into_iter()
        .filter(|(_, s)| s.overlaps || !any_overlap)
        .min_by(|(_, a), (_, b)| {
            a.edge
                .total_cmp(&b.edge)
                .then(a.centre.total_cmp(&b.centre))
        })
        .map(|(id, _)| id)
}

/// How a candidate frame sits relative to the source frame in one direction.
#[derive(Clone, Copy)]
struct Score {
    /// Overlaps the source on the axis perpendicular to the movement.
    overlaps: bool,
    /// Gap between the source's edge and the candidate's near edge (never negative).
    edge: f32,
    /// Distance between the two frame centres.
    centre: f32,
}

/// `None` when the candidate is not in `dir` from `src`.
fn score(src: [f32; 4], cand: [f32; 4], dir: Direction) -> Option<Score> {
    let (sl, st, sr, sb) = bounds(src);
    let (cl, ct, cr, cb) = bounds(cand);
    let vertical_overlap = ct < sb && cb > st;
    let horizontal_overlap = cl < sr && cr > sl;
    let (edge, overlaps) = match dir {
        Direction::Right => (cl - sr, vertical_overlap),
        Direction::Left => (sl - cr, vertical_overlap),
        Direction::Down => (ct - sb, horizontal_overlap),
        Direction::Up => (st - cb, horizontal_overlap),
    };
    if edge < -EDGE_EPS {
        return None;
    }
    let (sx, sy) = centre(src);
    let (cx, cy) = centre(cand);
    Some(Score {
        overlaps,
        edge: edge.max(0.0),
        centre: (cx - sx).hypot(cy - sy),
    })
}

/// `(left, top, right, bottom)` of a `[x, y, w, h]` frame.
fn bounds([x, y, w, h]: [f32; 4]) -> (f32, f32, f32, f32) {
    (x, y, x + w, y + h)
}

fn centre([x, y, w, h]: [f32; 4]) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

/// One line per shortcut for help surfaces: `(keys, english, chinese)`, ordered so a
/// newcomer meets the most useful chords first.
pub const HELP: &[(&str, &str, &str)] = &[
    ("Alt+Shift+D", "New pane", "新窗格"),
    ("Ctrl+Shift+P", "Open the ⋯ menu", "開啟 ⋯ 選單"),
    ("Ctrl+Shift+T", "New tab", "新分頁"),
    (
        "Ctrl+Shift+Space",
        "Open the new-tab menu",
        "開啟新分頁選單",
    ),
    (
        "Ctrl+Shift+A",
        "Next agent that needs you",
        "下一位需要你的代理",
    ),
    (
        "Alt+Arrow",
        "Focus the pane in that direction",
        "切換到該方向的窗格",
    ),
    (
        "Ctrl+Alt+Shift+Arrow",
        "Resize the focused pane (double-click a divider to reset)",
        "調整目前窗格大小（雙擊分隔線可重設）",
    ),
    ("Ctrl+Shift+W", "Close the focused pane", "關閉目前窗格"),
    ("Ctrl+Tab", "Next tab", "下一個分頁"),
    ("Ctrl+Shift+Tab", "Previous tab", "上一個分頁"),
    ("Ctrl+=", "Zoom terminal text in", "放大終端機文字"),
    ("Ctrl+-", "Zoom terminal text out", "縮小終端機文字"),
    ("Ctrl+0", "Reset terminal text size", "重設終端機文字大小"),
    (
        "Ctrl+Shift+B",
        "Collapse or expand the sidebar",
        "收合或展開側邊欄",
    ),
    ("Ctrl+Shift+L", "Switch language", "切換語言"),
];

#[cfg(test)]
mod tests {
    use super::*;

    type Chord = (PlatformKey, Option<&'static str>, (bool, bool, bool));

    const NO_MODS: (bool, bool, bool) = (false, false, false);

    fn chord(key: PlatformKey, ch: Option<&str>, mods: (bool, bool, bool)) -> Option<UiAction> {
        shortcut(key, ch, mods.0, mods.1, mods.2)
    }

    #[test]
    fn ctrl_shift_letters_trigger_their_shell_actions() {
        let ctrl_shift = (true, false, true);
        assert_eq!(
            chord(PlatformKey::Other, Some("t"), ctrl_shift),
            Some(UiAction::NewTab)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("w"), ctrl_shift),
            Some(UiAction::CloseFocusedPane)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("b"), ctrl_shift),
            Some(UiAction::ToggleSidebar)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("a"), ctrl_shift),
            Some(UiAction::NextAttention)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("l"), ctrl_shift),
            Some(UiAction::ToggleLanguage)
        );
    }

    #[test]
    fn ctrl_shift_space_toggles_the_new_tab_menu() {
        let ctrl_shift = (true, false, true);
        assert_eq!(
            chord(PlatformKey::Space, Some(" "), ctrl_shift),
            Some(UiAction::ToggleNewTabMenu)
        );
        // The key name alone is enough when the platform reports no character for Space.
        assert_eq!(
            chord(PlatformKey::Space, None, ctrl_shift),
            Some(UiAction::ToggleNewTabMenu)
        );
        // Alt+Ctrl+Shift+Space is a different chord (AltGr territory on Windows).
        assert_eq!(
            chord(PlatformKey::Space, Some(" "), (true, true, true)),
            None
        );
    }

    #[test]
    fn letters_match_case_insensitively_when_shift_uppercases_them() {
        let ctrl_shift = (true, false, true);
        assert_eq!(
            chord(PlatformKey::Other, Some("T"), ctrl_shift),
            Some(UiAction::NewTab)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("W"), ctrl_shift),
            Some(UiAction::CloseFocusedPane)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("A"), ctrl_shift),
            Some(UiAction::NextAttention)
        );
        let alt_shift = (false, true, true);
        assert_eq!(
            chord(PlatformKey::Other, Some("D"), alt_shift),
            Some(UiAction::NewPane)
        );
    }

    #[test]
    fn alt_shift_d_and_plus_or_equals_split_a_pane() {
        let alt_shift = (false, true, true);
        assert_eq!(
            chord(PlatformKey::Other, Some("d"), alt_shift),
            Some(UiAction::NewPane)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("="), alt_shift),
            Some(UiAction::NewPane)
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("+"), alt_shift),
            Some(UiAction::NewPane)
        );
    }

    #[test]
    fn ctrl_tab_and_ctrl_shift_tab_cycle_tabs_both_ways() {
        assert_eq!(
            chord(PlatformKey::Tab, None, (true, false, false)),
            Some(UiAction::CycleTab(true))
        );
        assert_eq!(
            chord(PlatformKey::Tab, None, (true, false, true)),
            Some(UiAction::CycleTab(false))
        );
    }

    #[test]
    fn alt_arrows_move_focus_in_their_direction() {
        let alt = (false, true, false);
        assert_eq!(
            chord(PlatformKey::ArrowLeft, None, alt),
            Some(UiAction::FocusDirection(Direction::Left))
        );
        assert_eq!(
            chord(PlatformKey::ArrowRight, None, alt),
            Some(UiAction::FocusDirection(Direction::Right))
        );
        assert_eq!(
            chord(PlatformKey::ArrowUp, None, alt),
            Some(UiAction::FocusDirection(Direction::Up))
        );
        assert_eq!(
            chord(PlatformKey::ArrowDown, None, alt),
            Some(UiAction::FocusDirection(Direction::Down))
        );
    }

    #[test]
    fn ctrl_equals_minus_and_zero_zoom_the_font() {
        let ctrl = (true, false, false);
        assert_eq!(
            chord(PlatformKey::Other, Some("="), ctrl),
            Some(UiAction::FontZoom(1))
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("+"), ctrl),
            Some(UiAction::FontZoom(1))
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("-"), ctrl),
            Some(UiAction::FontZoom(-1))
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("0"), ctrl),
            Some(UiAction::FontZoom(0))
        );
    }

    #[test]
    fn ctrl_shift_equals_also_zooms_in_for_us_layouts() {
        let ctrl_shift = (true, false, true);
        assert_eq!(
            chord(PlatformKey::Other, Some("="), ctrl_shift),
            Some(UiAction::FontZoom(1))
        );
        assert_eq!(
            chord(PlatformKey::Other, Some("+"), ctrl_shift),
            Some(UiAction::FontZoom(1))
        );
    }

    #[test]
    fn resize_arrows_use_a_distinct_chord_and_preserve_terminal_and_focus_arrows() {
        for (key, dir) in [
            (PlatformKey::ArrowLeft, Direction::Left),
            (PlatformKey::ArrowRight, Direction::Right),
            (PlatformKey::ArrowUp, Direction::Up),
            (PlatformKey::ArrowDown, Direction::Down),
        ] {
            assert_eq!(
                chord(key, None, (true, true, true)),
                Some(UiAction::ResizeDirection(dir))
            );
            assert_eq!(chord(key, None, (false, true, true)), None);
            assert_eq!(
                chord(key, None, (false, true, false)),
                Some(UiAction::FocusDirection(dir))
            );
            assert_eq!(chord(key, None, (true, false, true)), None);
        }
        assert!(
            HELP.iter()
                .any(|(keys, _, _)| *keys == "Ctrl+Alt+Shift+Arrow")
        );
    }

    #[test]
    fn chords_meant_for_the_terminal_stay_unbound() {
        let unbound: &[Chord] = &[
            (PlatformKey::Other, Some("c"), (true, false, false)),
            (PlatformKey::Other, Some("v"), (true, false, false)),
            (PlatformKey::Other, Some("d"), (true, false, false)),
            (PlatformKey::Other, Some("z"), (true, false, false)),
            (PlatformKey::Other, Some("t"), (true, false, false)),
            (PlatformKey::Other, Some("w"), (true, false, false)),
            (PlatformKey::Other, Some("b"), (true, false, false)),
            (PlatformKey::Other, Some("a"), (true, false, false)),
            (PlatformKey::Other, Some("l"), (true, false, false)),
            (PlatformKey::Other, Some("d"), (true, false, true)),
            (PlatformKey::Other, Some("d"), (false, true, false)),
            (PlatformKey::Other, Some("t"), (false, true, false)),
            (PlatformKey::Other, Some("t"), NO_MODS),
            (PlatformKey::Other, Some("+"), NO_MODS),
            (PlatformKey::Tab, None, NO_MODS),
            (PlatformKey::Tab, None, (false, false, true)),
            (PlatformKey::ArrowLeft, None, NO_MODS),
            (PlatformKey::ArrowLeft, None, (true, false, false)),
            (PlatformKey::ArrowLeft, None, (false, false, true)),
            (PlatformKey::ArrowLeft, None, (false, true, true)),
            (PlatformKey::Other, Some("t"), (true, true, true)),
            (PlatformKey::Other, Some("="), (true, true, false)),
            (PlatformKey::Tab, None, (true, true, false)),
            (PlatformKey::Other, None, (true, false, true)),
            (PlatformKey::Space, Some(" "), (true, false, false)),
            (PlatformKey::Space, None, (true, false, false)),
            (PlatformKey::Space, Some(" "), (false, true, true)),
            (PlatformKey::Space, Some(" "), NO_MODS),
        ];
        for &(key, ch, mods) in unbound {
            assert_eq!(
                chord(key, ch, mods),
                None,
                "{key:?} {ch:?} {mods:?} must stay with the terminal"
            );
        }
    }

    fn two_by_two() -> Vec<(u64, [f32; 4])> {
        vec![
            (1, [0.0, 0.0, 100.0, 100.0]),
            (2, [100.0, 0.0, 100.0, 100.0]),
            (3, [0.0, 100.0, 100.0, 100.0]),
            (4, [100.0, 100.0, 100.0, 100.0]),
        ]
    }

    #[test]
    fn neighbour_in_a_two_by_two_grid() {
        let frames = two_by_two();
        assert_eq!(neighbor(&frames, 1, Direction::Right), Some(2));
        assert_eq!(neighbor(&frames, 1, Direction::Down), Some(3));
        assert_eq!(neighbor(&frames, 4, Direction::Left), Some(3));
        assert_eq!(neighbor(&frames, 4, Direction::Up), Some(2));
        assert_eq!(neighbor(&frames, 2, Direction::Down), Some(4));
    }

    #[test]
    fn neighbour_is_none_at_the_outer_edge() {
        let frames = two_by_two();
        assert_eq!(neighbor(&frames, 1, Direction::Left), None);
        assert_eq!(neighbor(&frames, 1, Direction::Up), None);
        assert_eq!(neighbor(&frames, 4, Direction::Right), None);
        assert_eq!(neighbor(&frames, 4, Direction::Down), None);
    }

    #[test]
    fn neighbour_with_gaps_between_panes() {
        let frames = [
            (1, [0.0, 0.0, 100.0, 100.0]),
            (2, [108.0, 0.0, 100.0, 100.0]),
        ];
        assert_eq!(neighbor(&frames, 1, Direction::Right), Some(2));
        assert_eq!(neighbor(&frames, 2, Direction::Left), Some(1));
    }

    /// Left column is tall; the right column is split with uneven heights.
    fn uneven_three() -> Vec<(u64, [f32; 4])> {
        vec![
            (1, [0.0, 0.0, 100.0, 200.0]),
            (2, [120.0, 0.0, 100.0, 60.0]),
            (3, [120.0, 80.0, 100.0, 120.0]),
        ]
    }

    #[test]
    fn neighbour_in_an_uneven_three_pane_layout() {
        let frames = uneven_three();
        assert_eq!(neighbor(&frames, 2, Direction::Down), Some(3));
        assert_eq!(neighbor(&frames, 3, Direction::Up), Some(2));
        assert_eq!(neighbor(&frames, 3, Direction::Left), Some(1));
        assert_eq!(neighbor(&frames, 2, Direction::Left), Some(1));
        assert_eq!(neighbor(&frames, 2, Direction::Right), None);
    }

    #[test]
    fn overlapping_pane_wins_over_a_closer_corner_neighbour() {
        // Pane 2 is nearer (edge gap 20 px) but lies fully below pane 1, so it does not
        // overlap on the vertical axis; the overlapping pane 3 is chosen instead.
        let frames = [
            (1, [0.0, 0.0, 100.0, 100.0]),
            (2, [120.0, 200.0, 100.0, 100.0]),
            (3, [160.0, 0.0, 100.0, 100.0]),
        ];
        assert_eq!(neighbor(&frames, 1, Direction::Right), Some(3));
    }

    #[test]
    fn nearest_pane_wins_when_several_overlap() {
        let frames = [
            (1, [0.0, 0.0, 100.0, 100.0]),
            (2, [120.0, 0.0, 100.0, 100.0]),
            (3, [300.0, 0.0, 100.0, 100.0]),
        ];
        assert_eq!(neighbor(&frames, 1, Direction::Right), Some(2));
    }

    #[test]
    fn neighbour_is_none_for_unknown_or_lone_pane() {
        let frames = two_by_two();
        assert_eq!(neighbor(&frames, 99, Direction::Right), None);
        assert_eq!(neighbor(&[], 1, Direction::Right), None);
        assert_eq!(
            neighbor(&[(7, [0.0, 0.0, 10.0, 10.0])], 7, Direction::Down),
            None
        );
    }

    #[test]
    fn help_lists_every_shortcut_in_both_languages() {
        assert!(!HELP.is_empty());
        for (keys, english, chinese) in HELP {
            assert!(!keys.is_empty() && !english.is_empty() && !chinese.is_empty());
            assert!(
                chinese.chars().any(|c| c as u32 > 0x2E80),
                "no CJK text in {chinese:?}"
            );
        }
    }
}
