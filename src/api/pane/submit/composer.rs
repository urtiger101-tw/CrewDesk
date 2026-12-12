use unicode_width::UnicodeWidthStr;

/// Rows above the cursor searched for the composer marker of a soft-wrapped paste.
const MAX_WRAP_ROWS: u16 = 40;
/// Leading characters of the pasted text that must be echoed after the marker.
const ECHO_PREFIX_CHARS: usize = 8;
const COMPOSER_MARKERS: [char; 2] = ['›', '❯'];
const BOX_BORDERS: [char; 3] = ['│', '┃', '║'];
const PASTE_PLACEHOLDER: &str = "[Pasted";
pub(super) const KNOWN_COMPOSER_HINTS: [&str; 2] = [
    "Ask Codex to do anything",
    "Find and fix a bug in @filename",
];

#[derive(Debug)]
pub(super) struct Composer {
    /// Display column of the first cell after `marker` and its following space.
    pub(super) input_col: u16,
    /// Full reassembled text or a newly observed placeholder agrees with the
    /// cursor. Legacy display-only recognition leaves this false.
    pub(super) exact: bool,
    frame: Option<SigmaFrame>,
}

#[derive(Debug, PartialEq, Eq)]
struct SigmaFrame {
    left: usize,
    width: usize,
}

/// A composer row: optional box border and padding, a marker, one separator, then content.
/// Returns the display column where input starts and the content after the marker.
pub(super) fn parse_composer_row(line: &str) -> Option<(u16, &str)> {
    let start = line.trim_start_matches(|c: char| c == ' ' || BOX_BORDERS.contains(&c));
    let marker = start.chars().next()?;
    if !COMPOSER_MARKERS.contains(&marker) {
        return None;
    }
    let after = &start[marker.len_utf8()..];
    let content = after
        .strip_prefix(' ')
        .or_else(|| after.strip_prefix('\u{a0}'))
        .unwrap_or(after);
    let prefix_width = UnicodeWidthStr::width(&line[..line.len() - start.len()]);
    let marker_width = UnicodeWidthStr::width(&start[..marker.len_utf8()]);
    let input_col = prefix_width + marker_width + 1;
    let content = content.trim_end_matches(|c: char| c == ' ' || BOX_BORDERS.contains(&c));
    Some((u16::try_from(input_col).ok()?, content))
}

fn echo_prefix(text: &str) -> String {
    text.trim_start()
        .chars()
        .take_while(|c| *c != '\n')
        .take(ECHO_PREFIX_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Codex/Claude/Sigma-style composers holding the pasted text before Enter. The text may be
/// soft-wrapped below the marker row, framed by a box border, or collapsed to a paste
/// placeholder; the cursor must sit after the input start, on or below the marker row.
/// This is a display heuristic; it cannot prove that an agent accepted or executed anything.
pub(super) fn composer_before(screen: &str, cursor: (u16, u16), text: &str) -> Option<Composer> {
    if text.trim().is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return None;
    }
    let prefix = echo_prefix(text);
    let rows: Vec<&str> = screen.lines().collect();
    let lowest = cursor.0.saturating_sub(MAX_WRAP_ROWS);
    for row in (lowest..=cursor.0).rev() {
        let Some((input_col, content)) = rows
            .get(usize::from(row))
            .and_then(|l| parse_composer_row(l))
        else {
            continue;
        };
        let echoed = !prefix.is_empty() && content.starts_with(prefix.as_str());
        if !echoed && !content.starts_with(PASTE_PLACEHOLDER) {
            return None;
        }
        if row == cursor.0 && cursor.1 <= input_col {
            return None;
        }
        return Some(Composer {
            input_col,
            frame: None,
            exact: row == cursor.0
                && content == text
                && usize::from(cursor.1) == usize::from(input_col) + text.width(),
        });
    }
    None
}

/// Strip display indentation/borders while retaining the content's cell origin.
fn continuation_content(line: &str) -> Option<(u16, &str)> {
    let start = line.trim_start_matches(|c: char| c == ' ' || BOX_BORDERS.contains(&c));
    let col = u16::try_from(line[..line.len() - start.len()].width()).ok()?;
    Some((
        col,
        start.trim_end_matches(|c: char| c == ' ' || BOX_BORDERS.contains(&c)),
    ))
}

pub(super) fn composer_had_placeholder(screen: &str, cursor: (u16, u16)) -> bool {
    screen
        .lines()
        .take(usize::from(cursor.0) + 1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .take(usize::from(MAX_WRAP_ROWS) + 1)
        .find_map(parse_composer_row)
        .is_some_and(|(_, content)| content.contains(PASTE_PLACEHOLDER))
}

/// A single collapsed-paste token, with no adjacent text or second token.
fn single_paste_placeholder(content: &str) -> bool {
    content
        .strip_prefix("[Pasted ")
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|rest| !rest.is_empty() && !rest.contains(['[', ']']))
}

/// Authorize Enter from complete visible input, never just the short echo prefix.
pub(super) fn composer_for_enter(
    screen: &str,
    cursor: (u16, u16),
    text: &str,
    had_placeholder: bool,
) -> Option<Composer> {
    if text.trim().is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return None;
    }
    let rows: Vec<&str> = screen.lines().collect();
    let cursor_row = usize::from(cursor.0);
    let current = *rows.get(cursor_row)?;
    let (marker_row, (input_col, first)) = (cursor.0.saturating_sub(MAX_WRAP_ROWS)..=cursor.0)
        .rev()
        .find_map(|row| {
            parse_composer_row(rows[usize::from(row)]).map(|content| (usize::from(row), content))
        })?;
    let (last_col, last) = if marker_row == cursor_row {
        (input_col, first)
    } else {
        continuation_content(current)?
    };
    if usize::from(cursor.1) != usize::from(last_col) + last.width() {
        return None;
    }
    if single_paste_placeholder(first) {
        return (!had_placeholder && marker_row == cursor_row).then_some(Composer {
            input_col,
            frame: sigma_frame(&rows, marker_row, cursor_row),
            exact: true,
        });
    }
    if marker_row == cursor_row {
        return (first == text).then_some(Composer {
            input_col,
            frame: sigma_frame(&rows, marker_row, cursor_row),
            exact: true,
        });
    }
    let mut displayed = vec![first];
    for row in &rows[marker_row + 1..=cursor_row] {
        displayed.push(continuation_content(row)?.1);
    }
    rows_spell_text(&displayed, text).then_some(Composer {
        input_col,
        frame: sigma_frame(&rows, marker_row, cursor_row),
        exact: true,
    })
}

/// Each row must match verbatim and in order. Whitespace may be skipped only between rows,
/// where wrapping can drop it, so `rm` + `-rf` never matches the different text `rm -r f`.
fn rows_spell_text(rows: &[&str], text: &str) -> bool {
    let mut rest = text.trim_start();
    for row in rows {
        let Some(after) = rest.strip_prefix(row) else {
            return false;
        };
        rest = after.trim_start();
    }
    rest.is_empty()
}

/// After Enter the cursor rests at the input start of an empty composer. The composer may have
/// moved rows and may show a placeholder hint after the cursor, but never the pasted prefix.
pub(super) fn composer_cleared(
    screen: &str,
    cursor: (u16, u16),
    before: &Composer,
    text: &str,
) -> bool {
    let Some(line) = screen.lines().nth(usize::from(cursor.0)) else {
        return false;
    };
    let Some((input_col, content)) = parse_composer_row(line) else {
        return false;
    };
    let prefix = echo_prefix(text);
    input_col == before.input_col
        && cursor.1 == input_col
        && !content.starts_with(PASTE_PLACEHOLDER)
        && (prefix.is_empty() || !content.starts_with(prefix.as_str()))
        && (content.is_empty() || KNOWN_COMPOSER_HINTS.contains(&content))
}

/// Identify a complete Sigma frame around the checked marker and all input rows.
/// Edge labels may change while processing, but corners, width and side walls must align.
fn sigma_frame(rows: &[&str], marker_row: usize, last_row: usize) -> Option<SigmaFrame> {
    let marker = *rows.get(marker_row)?;
    let left = marker.len() - marker.trim_start_matches(' ').len();
    let indent = " ".repeat(left);
    let top = rows
        .get(marker_row.checked_sub(1)?)?
        .strip_prefix(&indent)?;
    let bottom = rows.get(last_row + 1)?.strip_prefix(&indent)?;
    let edge = |line: &str, open: char, close: char| {
        let line = line.trim_end_matches(' ');
        let inside = line.strip_prefix(open)?.strip_suffix(close)?;
        let rail = inside.ends_with('─')
            || (open == '╭'
                && inside.contains('─')
                && inside.ends_with(" Enter 送出 · Alt-Enter 換行 · @ 檔案 · ! 指令 "));
        (rail && !inside.contains(['│', '┃', '║', '╭', '╮', '╰', '╯'])).then_some(line.width())
    };
    let width = edge(top, '╭', '╮')?;
    if width < 5 || edge(bottom, '╰', '╯') != Some(width) {
        return None;
    }
    for row in rows.get(marker_row..=last_row)? {
        let row = row.strip_prefix(&indent)?.trim_end_matches(' ');
        if row.width() != width || !row.starts_with('│') || !row.ends_with('│') {
            return None;
        }
    }
    if !marker.strip_prefix(&indent)?.starts_with("│ › ") {
        return None;
    }
    Some(SigmaFrame { left, width })
}

/// Only a matching complete pre-Enter frame can make a boxed empty row evidence.
pub(super) fn sigma_box_cleared(screen: &str, cursor: (u16, u16), before: &Composer) -> bool {
    let Some(frame) = before.frame.as_ref() else {
        return false;
    };
    let rows: Vec<_> = screen.lines().collect();
    let row = usize::from(cursor.0);
    if sigma_frame(&rows, row, row).as_ref() != Some(frame)
        || usize::from(cursor.1) != frame.left + 4
    {
        return false;
    }
    let content = rows[row]
        .strip_prefix(&format!("{}│ › ", " ".repeat(frame.left)))
        .and_then(|line| line.trim_end_matches(' ').strip_suffix('│'));
    content.is_some_and(|content| content.chars().all(|c| c == ' '))
}

/// Recognize a visibly empty unboxed row; boxed rows require separate frame evidence.
pub(super) fn empty_composer_row(line: &str) -> bool {
    let mut chars = line.trim_matches(' ').chars();
    chars
        .next()
        .is_some_and(|marker| COMPOSER_MARKERS.contains(&marker))
        && chars.all(|c| c == ' ')
}

/// Real Claude's single-line composer is bounded by horizontal rules on both sides.
pub(super) fn claude_composer_row(screen: &str, cursor: (u16, u16)) -> Option<(u16, &str)> {
    let rows: Vec<_> = screen.lines().collect();
    let row = usize::from(cursor.0);
    let divider = |line: &str| {
        let line = line.trim();
        line.chars().count() >= 3 && line.chars().all(|c| c == '─')
    };
    if row == 0 || !divider(rows.get(row - 1)?) || !divider(rows.get(row + 1)?) {
        return None;
    }
    let line = *rows.get(row)?;
    if !line.trim_start_matches(' ').starts_with('❯') || line.contains(BOX_BORDERS) {
        return None;
    }
    parse_composer_row(line)
}

/// Known Codex hint literals are separate from an empty row; unknown hints do
/// not confirm delivery, and boxed borders cannot be mistaken for empty input.
pub(super) fn known_hint_composer_row(line: &str, cursor_col: u16) -> bool {
    let start = line.trim_start_matches(' ');
    if !start
        .chars()
        .next()
        .is_some_and(|marker| COMPOSER_MARKERS.contains(&marker))
    {
        return false;
    }
    parse_composer_row(line).is_some_and(|(col, _)| {
        let content = start
            .chars()
            .next()
            .and_then(|marker| start[marker.len_utf8()..].strip_prefix(' '));
        cursor_col == col
            && content
                .is_some_and(|value| KNOWN_COMPOSER_HINTS.contains(&value.trim_end_matches(' ')))
    })
}
