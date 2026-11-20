//! Paste once, settle without the state lock, send one Enter, and report display evidence.
use super::{ensure_pane, read_text};
use crate::api::{ApiError, ApiResult, ReadSource, Reply, lock};
use crate::server::{Shared, State};
use serde_json::json;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

const DEFAULT_SETTLE_MS: u64 = 2000;
const MAX_SETTLE_MS: u64 = 10_000;
const OBSERVE_MS: u64 = 2000;
/// Rows above the cursor searched for the composer marker of a soft-wrapped paste.
const MAX_WRAP_ROWS: u16 = 40;
/// Leading characters of the pasted text that must be echoed after the marker.
const ECHO_PREFIX_CHARS: usize = 8;
const COMPOSER_MARKERS: [char; 2] = ['›', '❯'];
const BOX_BORDERS: [char; 3] = ['│', '┃', '║'];
const PASTE_PLACEHOLDER: &str = "[Pasted";
const KNOWN_COMPOSER_HINTS: [&str; 2] = [
    "Ask Codex to do anything",
    "Find and fix a bug in @filename",
];

#[derive(Debug)]
struct Composer {
    /// Display column of the first cell after `marker` and its following space.
    input_col: u16,
    /// Full reassembled text or a newly observed placeholder agrees with the
    /// cursor. Legacy display-only recognition leaves this false.
    exact: bool,
}

/// A composer row: optional box border and padding, a marker, one separator, then content.
/// Returns the display column where input starts and the content after the marker.
fn parse_composer_row(line: &str) -> Option<(u16, &str)> {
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
fn composer_before(screen: &str, cursor: (u16, u16), text: &str) -> Option<Composer> {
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

fn composer_had_placeholder(screen: &str, cursor: (u16, u16)) -> bool {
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
fn composer_for_enter(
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
            exact: true,
        });
    }
    if marker_row == cursor_row {
        return (first == text).then_some(Composer {
            input_col,
            exact: true,
        });
    }
    let mut displayed = vec![first];
    for row in &rows[marker_row + 1..=cursor_row] {
        displayed.push(continuation_content(row)?.1);
    }
    rows_spell_text(&displayed, text).then_some(Composer {
        input_col,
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
fn composer_cleared(screen: &str, cursor: (u16, u16), before: &Composer, text: &str) -> bool {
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

/// A right border can also be draft text. Confirm only a visibly empty,
/// unboxed row; boxed/placeholder composers remain unconfirmed.
fn empty_composer_row(line: &str) -> bool {
    let mut chars = line.trim_matches(' ').chars();
    chars
        .next()
        .is_some_and(|marker| COMPOSER_MARKERS.contains(&marker))
        && chars.all(|c| c == ' ')
}

/// Real Claude's single-line composer is bounded by horizontal rules on both sides.
fn claude_composer_row(screen: &str, cursor: (u16, u16)) -> Option<(u16, &str)> {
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
fn known_hint_composer_row(line: &str, cursor_col: u16) -> bool {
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

fn capture(st: &mut State, pane: usize) -> Result<(String, (u16, u16)), ApiError> {
    let text = read_text(st, pane, ReadSource::Visible, None)?;
    let cursor = st.panes[&pane].parser.screen().cursor_position();
    Ok((text, cursor))
}

fn result(status: &str, stage: &str, evidence: &str) -> ApiResult {
    Ok(Reply::Json(
        json!({"status": status, "stage": stage, "evidence": evidence}),
    ))
}

fn finish_compact_attempt(
    st: &mut State,
    pane: usize,
    token: &str,
    attempted: &crate::claude_compact::Sample,
    stage: &'static str,
) -> bool {
    let Some(r) = st
        .claude_compact
        .panes
        .get_mut(&pane)
        .filter(|r| r.token == token)
    else {
        return true;
    };
    r.stage = stage;
    let next = r.sample.as_ref().is_some_and(|s| {
        (s.session_id != attempted.session_id || s.resets_at > attempted.resets_at)
            && s.eligible
            && s.resets_at > crate::claude_compact::now()
    });
    r.worker = next;
    !next
}

/// Returns true when this worker must stop. A false result means that no write was
/// attempted and the latest sample can be checked again after the next screen update.
pub(crate) fn submit_claude_compact(shared: &Shared, pane: usize, token: &str) -> bool {
    let (sample, generation, paste) = {
        let mut st = lock(shared);
        let Some(reg) = st
            .claude_compact
            .panes
            .get_mut(&pane)
            .filter(|r| r.token == token)
        else {
            return true;
        };
        let Some(sample) = reg.sample.clone() else {
            reg.worker = false;
            return true;
        };
        if !sample.eligible
            || sample.resets_at <= crate::claude_compact::now()
            || !st.panes.contains_key(&pane)
        {
            let reg = st.claude_compact.panes.get_mut(&pane).unwrap();
            reg.worker = false;
            reg.stage = "waiting_for_sample";
            return true;
        }
        if st.panes[&pane].writer.last_enter() != sample.input_enter {
            st.claude_compact.panes.get_mut(&pane).unwrap().stage = "waiting_for_fresh_sample";
            return false;
        }
        if st.guard.is_blocked(pane) {
            return false;
        }
        if !crate::claude_compact::ready(&st, pane, token, &sample) {
            return false;
        }
        let Some((generation, last_input)) = st.panes[&pane].writer.idle_activity() else {
            return false;
        };
        if last_input.is_some_and(|last| last.elapsed() < Duration::from_millis(500)) {
            return false;
        }
        let Ok((screen, cursor)) = capture(&mut st, pane) else {
            return false;
        };
        let Some(line) = screen.lines().nth(usize::from(cursor.0)) else {
            return false;
        };
        if !empty_composer_row(line)
            || claude_composer_row(&screen, cursor).is_none_or(|(col, _)| col != cursor.1)
        {
            return false;
        }
        match crate::claude_compact::claim(&st, &sample) {
            Ok(true) => {}
            Ok(false) => {
                let reg = st.claude_compact.panes.get_mut(&pane).unwrap();
                reg.attempted = Some((sample.session_id.clone(), sample.resets_at));
                reg.stage = "already_attempted";
                reg.worker = false;
                return true;
            }
            Err(_) => {
                let reg = st.claude_compact.panes.get_mut(&pane).unwrap();
                reg.stage = "claim_failed";
                reg.worker = false;
                return true;
            }
        }
        let reg = st.claude_compact.panes.get_mut(&pane).unwrap();
        reg.stage = "paste_attempted";
        reg.attempted = Some((sample.session_id.clone(), sample.resets_at));
        // Write-time check under this same lock, immediately before the paste: a hold or pause
        // can never arrive between this check and the write because the lock is held.
        if st.guard.is_blocked(pane) {
            return false;
        }
        (sample, generation, st.paste_checked(pane, "/compact"))
    };
    if paste
        .and_then(|r| r.wait_timeout(Duration::from_secs(2)))
        .is_err()
    {
        let mut st = lock(shared);
        return finish_compact_attempt(&mut st, pane, token, &sample, "paste_unconfirmed");
    }
    std::thread::sleep(Duration::from_millis(500));
    let enter = {
        let mut st = lock(shared);
        if st.guard.is_blocked(pane) {
            return finish_compact_attempt(
                &mut st,
                pane,
                token,
                &sample,
                "guard_blocked_before_enter",
            );
        }
        if !crate::claude_compact::ready(&st, pane, token, &sample) {
            return finish_compact_attempt(
                &mut st,
                pane,
                token,
                &sample,
                "target_changed_before_enter",
            );
        }
        if st.panes[&pane]
            .writer
            .idle_activity()
            .is_none_or(|(current, _)| current != generation.wrapping_add(1))
        {
            return finish_compact_attempt(
                &mut st,
                pane,
                token,
                &sample,
                "input_changed_before_enter",
            );
        }
        let Ok((screen, cursor)) = capture(&mut st, pane) else {
            return finish_compact_attempt(
                &mut st,
                pane,
                token,
                &sample,
                "screen_unavailable_before_enter",
            );
        };
        let exact = claude_composer_row(&screen, cursor).is_some_and(|(col, content)| {
            content == "/compact" && usize::from(cursor.1) == usize::from(col) + "/compact".width()
        });
        if !exact {
            return finish_compact_attempt(
                &mut st,
                pane,
                token,
                &sample,
                "composer_changed_before_enter",
            );
        }
        let result = st.write_pane_checked(pane, b"\r");
        let r = st.claude_compact.panes.get_mut(&pane).unwrap();
        if result.is_ok() {
            r.stage = "enter_attempted";
            r.enter_session = Some(sample.session_id.clone());
            r.post_compact = false;
        } else {
            r.stage = "enter_not_queued";
        }
        result
    };
    let status = if enter
        .and_then(|r| r.wait_timeout(Duration::from_secs(2)))
        .is_ok()
    {
        "enter_delivered"
    } else {
        "enter_unconfirmed"
    };
    let mut st = lock(shared);
    let stage = if st
        .claude_compact
        .panes
        .get(&pane)
        .is_some_and(|r| r.token == token && r.stage == "enter_not_queued")
    {
        "enter_not_queued"
    } else {
        status
    };
    finish_compact_attempt(&mut st, pane, token, &sample, stage)
}

pub(crate) fn submit_checked(
    shared: &Shared,
    pane: usize,
    text: &str,
    settle_ms: Option<u64>,
) -> ApiResult {
    submit_with_settle(shared, pane, text, settle_ms, std::thread::sleep)
}

fn submit_with_settle(
    shared: &Shared,
    pane: usize,
    text: &str,
    settle_ms: Option<u64>,
    settle: impl FnOnce(Duration),
) -> ApiResult {
    let settle_ms = settle_ms.unwrap_or(DEFAULT_SETTLE_MS);
    if settle_ms > MAX_SETTLE_MS {
        return Err(ApiError::invalid("settle_ms must be in 0..=10000"));
    }
    let (agent_instance, detected_agent, had_placeholder, paste) = {
        let mut st = lock(shared);
        ensure_pane(&st, pane)?;
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            || (!st.panes[&pane].parser.screen().bracketed_paste() && text.contains(['\n', '\t']))
        {
            return Err(ApiError::invalid(
                "submit requires plain text; multiline/tab input requires bracketed paste",
            ));
        }
        let instance = st.panes[&pane].agent.as_ref().map(|a| a.instance);
        let detected = st.panes[&pane].detected_agent.clone();
        // Write-time guard check under the same lock as the paste: a hold or pause that
        // arrived after admission must leave the composer untouched.
        st.guard.refuse(pane)?;
        let (screen, cursor) = capture(&mut st, pane)?;
        let had_placeholder = composer_had_placeholder(&screen, cursor);
        let receipt = st.paste_checked(pane, text);
        st.mark_dirty();
        (instance, detected, had_placeholder, receipt)
    };
    if paste
        .and_then(|receipt| receipt.wait_timeout(Duration::from_secs(2)))
        .is_err()
    {
        return result("unconfirmed", "paste_attempted", "paste_write_failed");
    }
    settle(Duration::from_millis(settle_ms));
    let (before, enter) = {
        let mut st = lock(shared);
        if st.guard.is_blocked(pane) {
            return result("unconfirmed", "pasted", "guard_blocked_before_enter");
        }
        let Some(p) = st.panes.get(&pane) else {
            return result("unconfirmed", "pasted", "pane_closed_before_enter");
        };
        if p.agent.as_ref().map(|a| a.instance) != agent_instance
            || p.detected_agent != detected_agent
        {
            return result("unconfirmed", "pasted", "agent_changed_before_enter");
        }
        let (before, composer_row) = match capture(&mut st, pane) {
            Ok((screen, cursor)) => (
                composer_for_enter(&screen, cursor, text, had_placeholder),
                composer_before(&screen, cursor, text).is_some()
                    || screen
                        .lines()
                        .nth(usize::from(cursor.0))
                        .and_then(parse_composer_row)
                        .is_some(),
            ),
            Err(_) => return result("unconfirmed", "pasted", "target_screen_unavailable"),
        };
        let p = &st.panes[&pane];
        if (composer_row
            || before.is_some()
            || p.parser.screen().bracketed_paste()
            || agent_instance.is_some()
            || detected_agent.is_some())
            && !before.as_ref().is_some_and(|composer| composer.exact)
        {
            return result("unconfirmed", "pasted", "composer_target_not_confirmed");
        }
        let receipt = st.write_pane_checked(pane, b"\r");
        st.mark_dirty();
        (before, receipt)
    };
    if enter
        .and_then(|receipt| receipt.wait_timeout(Duration::from_secs(2)))
        .is_err()
    {
        return result("unconfirmed", "enter_attempted", "enter_write_failed");
    }
    let Some(before) = before.filter(|composer| composer.exact) else {
        return result(
            "unconfirmed",
            "enter_attempted",
            "composer_not_recognized_before_enter",
        );
    };
    let deadline = Instant::now() + Duration::from_millis(OBSERVE_MS);
    loop {
        {
            let mut st = lock(shared);
            let Some(p) = st.panes.get(&pane) else {
                return result("unconfirmed", "enter_attempted", "pane_closed_after_enter");
            };
            if p.agent.as_ref().map(|a| a.instance) != agent_instance
                || p.detected_agent != detected_agent
            {
                return result(
                    "unconfirmed",
                    "enter_attempted",
                    "agent_changed_after_enter",
                );
            }
            if let Ok((screen, cursor)) = capture(&mut st, pane)
                && composer_cleared(&screen, cursor, &before, text)
                && screen
                    .lines()
                    .nth(usize::from(cursor.0))
                    .is_some_and(|line| {
                        empty_composer_row(line) || known_hint_composer_row(line, cursor.1)
                    })
            {
                return result(
                    "submitted",
                    "enter_attempted",
                    "composer_cleared_display_heuristic",
                );
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return result(
                "unconfirmed",
                "enter_attempted",
                "composer_clear_not_observed",
            );
        }
        std::thread::sleep(Duration::from_millis(30).min(deadline - now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_composer_accepts_one_observed_separator_without_relaxing_exact_match() {
        for separator in [' ', '\u{a0}'] {
            let screen = format!("──────────\n❯{separator}/compact\n──────────");
            let cursor = (1, 10);
            assert_eq!(claude_composer_row(&screen, cursor), Some((2, "/compact")));
            assert!(composer_for_enter(&screen, cursor, "/compact", false).is_some());
            assert!(composer_for_enter(&screen, (1, 9), "/compact", false).is_none());
            let extra = format!("──────────\n❯{separator} /compact\n──────────");
            assert_ne!(claude_composer_row(&extra, (1, 11)).unwrap().1, "/compact");
        }
    }

    #[cfg(windows)]
    #[test]
    fn claude_compact_guarded_write_preserves_draft_and_rechecks_target() {
        fn screen(content: &str) -> String {
            format!(
                "\x1b[2J\x1b[H──────────\r\n❯ {content}\r\n──────────\x1b[2;{}H",
                content.chars().count() + 3
            )
        }
        let (mut state, _, _) = crate::server::mock_pane_state();
        let directory = std::env::temp_dir().join(format!(
            "crewdesk-compact-submit-{}-{}",
            std::process::id(),
            crate::claude_compact::now()
        ));
        let token = crate::claude_compact::fixture(&mut state, 9, directory.clone());
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.process(screen("human draft").as_bytes());
        pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
            inner: Box::new(std::io::sink()),
            bytes: bytes.clone(),
        }))
        .unwrap();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let reset = {
            let mut st = lock(&shared);
            let r = st.claude_compact.panes.get_mut(&9).unwrap();
            r.worker = false;
            r.sample.as_ref().unwrap().resets_at
        };
        let report = |used_percentage| crate::claude_compact::Request::Report {
            pane: 9,
            token: token.clone(),
            session_id: "session-1".into(),
            used_percentage,
            resets_at: reset,
            observed_at_ms: crate::claude_compact::now_ms(),
        };
        crate::claude_compact::handle(&shared, report(95.0)).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        std::thread::sleep(Duration::from_millis(2));
        crate::claude_compact::handle(&shared, report(94.9)).unwrap();
        assert!(
            lock(&shared).claude_compact.panes[&9]
                .sample
                .as_ref()
                .unwrap()
                .eligible
        );
        assert!(bytes.lock().unwrap().is_empty());
        lock(&shared).panes.get_mut(&9).unwrap().parser.process(
            "\x1b[2J\x1b[H──────────\r\n❯ \r\n  hidden draft\r\n──────────\x1b[2;3H".as_bytes(),
        );
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            bytes.lock().unwrap().is_empty(),
            "blank first line is not an empty multiline composer"
        );
        lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(screen("").as_bytes());
        let deadline = Instant::now() + Duration::from_secs(3);
        while bytes.lock().unwrap().len() < 8 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(&*bytes.lock().unwrap(), b"/compact");
        lock(&shared).panes.get_mut(&9).unwrap().parser.process(
            "\x1b[2J\x1b[H──────────\r\n❯\u{a0}/compact\r\n──────────\x1b[2;11H".as_bytes(),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while lock(&shared).claude_compact.panes[&9].worker && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(&*bytes.lock().unwrap(), b"/compact\r");
        assert_eq!(
            lock(&shared).claude_compact.panes[&9].stage,
            "enter_delivered"
        );
        lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(screen("").as_bytes());
        crate::claude_compact::handle(&shared, report(94.9)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while lock(&shared).claude_compact.panes[&9].worker && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            lock(&shared).claude_compact.panes[&9].stage,
            "enter_delivered"
        );
        assert_eq!(&*bytes.lock().unwrap(), b"/compact\r");

        {
            let mut st = lock(&shared);
            let last_enter = st.panes[&9].writer.last_enter();
            let r = st.claude_compact.panes.get_mut(&9).unwrap();
            r.sample.as_mut().unwrap().resets_at += 1;
            r.sample.as_mut().unwrap().input_enter = last_enter;
            r.worker = true;
            st.panes
                .get_mut(&9)
                .unwrap()
                .parser
                .process(screen("").as_bytes());
        }
        std::thread::sleep(Duration::from_millis(510));
        let worker_shared = shared.clone();
        let worker_token = token.clone();
        let worker =
            std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
        let deadline = Instant::now() + Duration::from_secs(3);
        while bytes.lock().unwrap().len() < 17 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let detected = lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .detected_agent
            .take();
        assert!(worker.join().unwrap());
        assert_eq!(&*bytes.lock().unwrap(), b"/compact\r/compact");
        assert_eq!(
            lock(&shared).claude_compact.panes[&9].stage,
            "target_changed_before_enter"
        );

        let old_reset = {
            let mut st = lock(&shared);
            let last_enter = st.panes[&9].writer.last_enter();
            let r = st.claude_compact.panes.get_mut(&9).unwrap();
            let sample = r.sample.as_mut().unwrap();
            sample.resets_at += 1;
            sample.input_enter = last_enter;
            let reset = sample.resets_at;
            r.worker = true;
            let p = st.panes.get_mut(&9).unwrap();
            p.detected_agent = detected;
            p.parser.process(screen("").as_bytes());
            reset
        };
        std::thread::sleep(Duration::from_millis(510));
        let worker_shared = shared.clone();
        let worker_token = token.clone();
        let worker =
            std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
        let deadline = Instant::now() + Duration::from_secs(3);
        while bytes.lock().unwrap().len() < 25 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let report = |resets_at| crate::claude_compact::Request::Report {
            pane: 9,
            token: token.clone(),
            session_id: "session-1".into(),
            used_percentage: 95.0,
            resets_at,
            observed_at_ms: crate::claude_compact::now_ms(),
        };
        crate::claude_compact::handle(&shared, report(old_reset + 1)).unwrap();
        assert!(!worker.join().unwrap(), "new window keeps the worker alive");
        assert_eq!(&*bytes.lock().unwrap(), b"/compact\r/compact/compact");
        let Reply::Json(stale) = crate::claude_compact::handle(&shared, report(old_reset)).unwrap()
        else {
            panic!("expected JSON")
        };
        assert_eq!(stale["reason"], "stale_window");
        assert_eq!(
            lock(&shared).claude_compact.panes[&9]
                .sample
                .as_ref()
                .unwrap()
                .resets_at,
            old_reset + 1
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn claude_compact_waits_for_pending_human_input_and_cancels_on_new_input() {
        use std::io::{self, Write};
        use std::sync::mpsc;
        struct GateWriter {
            started: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
            bytes: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
            first: bool,
        }
        impl Write for GateWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.first {
                    self.first = false;
                    self.started.send(()).unwrap();
                    self.release.recv().unwrap();
                }
                self.bytes.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (mut state, _, _) = crate::server::mock_pane_state();
        let directory = std::env::temp_dir().join(format!(
            "crewdesk-compact-input-{}-{}",
            std::process::id(),
            crate::claude_compact::now()
        ));
        let token = crate::claude_compact::fixture(&mut state, 9, directory.clone());
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let pane = state.panes.get_mut(&9).unwrap();
        pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(GateWriter {
            started: started_tx,
            release: release_rx,
            bytes: bytes.clone(),
            first: true,
        }))
        .unwrap();
        pane.parser
            .process("\x1b[2J\x1b[H──────────\r\n❯ \r\n──────────\x1b[2;3H".as_bytes());
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let human = lock(&shared).write_pane_checked(9, b"x").unwrap();
        started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(!submit_claude_compact(&shared, 9, &token));
        release_tx.send(()).unwrap();
        human.wait_timeout(Duration::from_secs(3)).unwrap();
        assert!(!submit_claude_compact(&shared, 9, &token));
        std::thread::sleep(Duration::from_millis(510));
        let worker_shared = shared.clone();
        let worker_token = token.clone();
        let worker =
            std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
        let deadline = Instant::now() + Duration::from_secs(3);
        while bytes.lock().unwrap().len() < 9 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(&*bytes.lock().unwrap(), b"x/compact");
        let human = lock(&shared).write_pane_checked(9, b"z").unwrap();
        human.wait_timeout(Duration::from_secs(3)).unwrap();
        lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process("\x1b[2J\x1b[H──────────\r\n❯ /compact\r\n──────────\x1b[2;11H".as_bytes());
        assert!(worker.join().unwrap());
        assert_eq!(&*bytes.lock().unwrap(), b"x/compactz");
        assert_eq!(
            lock(&shared).claude_compact.panes[&9].stage,
            "input_changed_before_enter"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn fix1_submit_wrapped_mock_sends_one_enter_and_observes_known_hint() {
        let (mut state, _, _) = crate::server::mock_pane_state();
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.process("\x1b[?2004h\x1b[2J\x1b[H› ".as_bytes());
        pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
            inner: Box::new(std::io::sink()),
            bytes: bytes.clone(),
        }))
        .unwrap();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let text = format!("{}complete!", "handoff ".repeat(34));
        let paste = format!("\x1b[200~{text}\x1b[201~");
        let worker_shared = shared.clone();
        let prompt = text.clone();
        let worker = std::thread::spawn(move || {
            submit_checked(&worker_shared, 9, &prompt, Some(500)).unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while bytes.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "paste not observed");
            std::thread::sleep(Duration::from_millis(5));
        }
        {
            let mut state = lock(&shared);
            let parser = &mut state.panes.get_mut(&9).unwrap().parser;
            parser.process(format!("\x1b[2J\x1b[H› {text}").as_bytes());
            assert!(parser.screen().cursor_position().0 > 0, "prompt must wrap");
        }
        while bytes.lock().unwrap().len() == paste.len() {
            assert!(Instant::now() < deadline, "Enter not observed");
            std::thread::sleep(Duration::from_millis(5));
        }
        lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process("\x1b[2J\x1b[H› Ask Codex to do anything\x1b[1;3H".as_bytes());
        let Reply::Json(reply) = worker.join().unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(reply["status"], "submitted", "{reply}");
        assert_eq!(reply["stage"], "enter_attempted");
        assert_eq!(*bytes.lock().unwrap(), format!("{paste}\r").as_bytes());
    }

    #[test]
    fn fix1_submit_full_wrapped_multiline_and_boxed_input_authorizes_enter() {
        for (screen, cursor, text) in [
            (
                "history\n› Read docs/design/concepts/\n  brief.md and do exactly\n  what it says\n",
                (3, 14),
                "Read docs/design/concepts/brief.md and do exactly what it says",
            ),
            ("❯ hello\n  next\n", (1, 6), "hello\nnext"),
            (
                "│ › Read docs/design │\n│   /concepts/brief.md │\n",
                (1, 22),
                "Read docs/design/concepts/brief.md",
            ),
            ("› fix 中文\n  then test\n", (1, 11), "fix 中文\nthen test"),
            // A row boundary can hide a dropped space or split a word; the display
            // cannot tell these apart, and both are consistent with the pasted text.
            ("› rm -r\n  f\n", (1, 3), "rm -r f"),
            ("› rm -r\n  f\n", (1, 3), "rm -rf"),
        ] {
            assert!(
                composer_for_enter(screen, cursor, text, false).is_some_and(|c| c.exact),
                "{screen:?}"
            );
        }
    }

    #[test]
    fn fix1_submit_reassembled_mismatch_and_wrong_cursor_stay_refused() {
        for (screen, cursor, text) in [
            ("› rm -rf\n", (0, 8), "rm -r f"),
            // Same characters once whitespace is ignored, but a different command.
            ("› rm\n  -rf\n", (1, 5), "rm -r f"),
            ("› hellonext\n", (0, 11), "hello\nnext"),
            ("› 12345678other\n", (0, 15), "12345678wanted"),
            (
                "› hello\npermission: press Enter to approve\n",
                (1, 34),
                "hello",
            ),
            ("› hello\n  different\n", (1, 11), "hello\nnext"),
            ("› hello\n  next\n", (1, 5), "hello\nnext"),
            ("› hello\n  next\n", (1, 7), "hello\nnext"),
            ("› hello\n❯ approve\n", (1, 9), "hello\napprove"),
            ("› different draft\n", (0, 17), "wanted draft"),
        ] {
            assert!(
                composer_for_enter(screen, cursor, text, false).is_none(),
                "{screen:?}"
            );
        }
    }

    #[test]
    fn fix1_submit_placeholder_requires_pre_paste_transition_and_end_cursor() {
        let placeholder = "› [Pasted Content 1520 chars]\n";
        let end = 2 + "[Pasted Content 1520 chars]".width() as u16;
        assert!(!composer_had_placeholder("history\n› \n", (1, 2)));
        assert!(composer_had_placeholder(placeholder, (0, end)));
        assert!(composer_for_enter(placeholder, (0, end), "a long prompt", false).is_some());
        assert!(composer_for_enter(placeholder, (0, end), "a long prompt", true).is_none());
        assert!(composer_for_enter(placeholder, (0, end - 1), "a long prompt", false).is_none());
        for content in [
            "[Pasted text #1] [Pasted text #2]",
            "prefix [Pasted text #1]",
            "[Pasted text #1] trailing",
        ] {
            let screen = format!("› {content}\n");
            assert!(
                composer_for_enter(
                    &screen,
                    (0, 2 + content.width() as u16),
                    "a long prompt",
                    false
                )
                .is_none()
            );
        }
    }

    #[test]
    fn fix1_submit_known_unboxed_hint_is_distinct_from_empty_input() {
        let before = composer_for_enter("› hello\n", (0, 7), "hello", false).unwrap();
        for hint in KNOWN_COMPOSER_HINTS {
            let line = format!("› {hint}");
            assert!(!empty_composer_row(&line));
            assert!(known_hint_composer_row(&line, 2));
            assert!(composer_cleared(
                &format!("{line}\n"),
                (0, 2),
                &before,
                "hello"
            ));
            assert!(!known_hint_composer_row(&line, 3));
            assert!(!known_hint_composer_row(&format!("│ {line} │"), 4));
        }
        assert!(!known_hint_composer_row("› An unknown rotating hint", 2));
        assert!(!known_hint_composer_row("› │", 2));
    }

    #[test]
    fn guarded_submit_rejects_unbracketed_linebreaks_before_paste() {
        use std::sync::atomic::Ordering;
        let (state, bytes, _) = crate::server::mock_pane_state();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        for text in [
            "first\nsecond",
            "first\rsecond",
            "first\tsecond",
            "hello\x07",
        ] {
            assert!(submit_checked(&shared, 9, text, Some(0)).is_err());
            assert_eq!(bytes.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn guarded_submit_rejects_ambiguous_composer_without_enter() {
        use std::sync::atomic::Ordering;
        let (mut state, bytes, _) = crate::server::mock_pane_state();
        state
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(b"\x1b[?2004h\x1b[2J\x1b[H\xe2\x80\xba 12345678other");
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let Reply::Json(reply) = submit_checked(&shared, 9, "12345678wanted", Some(0)).unwrap()
        else {
            panic!("expected JSON")
        };
        assert_eq!(reply["status"], "unconfirmed");
        assert_eq!(reply["stage"], "pasted");
        assert_eq!(reply["evidence"], "composer_target_not_confirmed");
        assert_eq!(
            bytes.load(Ordering::SeqCst),
            b"\x1b[200~12345678wanted\x1b[201~".len()
        );
    }

    #[test]
    fn guarded_submit_leaves_partial_echo_unconfirmed_without_enter() {
        let (mut state, _, _) = crate::server::mock_pane_state();
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.screen_mut().set_size(10, 80);
        pane.parser
            .process("\x1b[?2004h\x1b[2J\x1b[H› hando".as_bytes());
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
            inner: Box::new(std::io::sink()),
            bytes: bytes.clone(),
        }))
        .unwrap();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let text = format!("{}complete", "handoff ".repeat(34));
        let paste = format!("\x1b[200~{text}\x1b[201~").into_bytes();
        let Reply::Json(reply) = submit_checked(&shared, 9, &text, Some(0)).unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(reply["status"], "unconfirmed");
        assert_eq!(reply["stage"], "pasted");
        assert_eq!(reply["evidence"], "composer_target_not_confirmed");
        assert_eq!(*bytes.lock().unwrap(), paste);
        // A later display update alone does not make another submit API call.
        let mut st = lock(&shared);
        st.panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(format!("\x1b[2J\x1b[H› {text}").as_bytes());
        let (screen, cursor) = capture(&mut st, 9).unwrap();
        assert!(composer_for_enter(&screen, cursor, &text, false).is_some_and(|c| c.exact));
        assert_eq!(*bytes.lock().unwrap(), paste);
    }

    #[test]
    fn guarded_submit_cancels_enter_when_unreported_target_gains_an_agent() {
        use std::sync::atomic::Ordering;
        let (state, bytes, _) = crate::server::mock_pane_state();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let worker_shared = shared.clone();
        let worker = std::thread::spawn(move || {
            submit_checked(&worker_shared, 9, "hello", Some(300)).unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while bytes.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        lock(&shared).panes.get_mut(&9).unwrap().agent = Some(crate::api::AgentInfo {
            instance: 2,
            source: "test".into(),
            agent: "codex".into(),
            state: crate::api::Status::Working,
            message: None,
            seq: None,
            name: None,
            resume: vec![],
        });
        let Reply::Json(reply) = worker.join().unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(reply["evidence"], "agent_changed_before_enter");
        assert_eq!(reply["stage"], "pasted");
        assert_eq!(bytes.load(Ordering::SeqCst), b"hello".len());
    }

    #[test]
    fn submit_evidence_rejects_different_drafts_and_unrelated_prompt_rows() {
        assert!(empty_composer_row("› "));
        assert!(!empty_composer_row("› │"));
        assert!(!empty_composer_row("│ › │"));
        assert!(!empty_composer_row("› Ask Codex to do anything"));
        let before = composer_before("› hello\n", (0, 7), "hello").unwrap();
        assert!(before.exact);
        assert!(!composer_cleared("› goodbye\n", (0, 2), &before, "hello"));
        for (screen, cursor, text) in [
            ("› 12345678other\n", (0, 15), "12345678wanted"),
            ("› [Pasted Content 20 chars]\n", (0, 26), "hello"),
            (
                "› hello\npermission: press Enter to approve\n",
                (1, 7),
                "hello",
            ),
            ("› hello\n  next\n", (1, 6), "hello\nnext"),
        ] {
            assert!(!composer_before(screen, cursor, text).is_some_and(|c| c.exact));
        }
    }

    #[test]
    fn composer_clear_requires_pasted_echo_then_empty_input_start() {
        let before = composer_before("old message\n› hello\n", (1, 7), "hello").unwrap();
        assert!(composer_cleared(
            "old message\n›\n",
            (1, 2),
            &before,
            "hello"
        ));
        assert!(composer_cleared(
            "old message\n› Ask Codex to do anything\n",
            (1, 2),
            &before,
            "hello"
        ));
        // Rotating placeholder hints and a composer that moved down are still cleared.
        assert!(composer_cleared(
            "old\n• Working (1s)\n› Find and fix a bug in @filename\n",
            (2, 2),
            &before,
            "hello"
        ));
        // Swallowed Enter: text remains and the cursor stays after it.
        assert!(!composer_cleared(
            "old message\n› hello\n",
            (1, 7),
            &before,
            "hello"
        ));
        assert!(!composer_cleared(
            "old message\n› hello\n",
            (1, 2),
            &before,
            "hello"
        ));
        // Cursor not at the input start, or not on a composer row.
        assert!(!composer_cleared(
            "old message\n›\n",
            (1, 5),
            &before,
            "hello"
        ));
        assert!(!composer_cleared(
            "old message\n›\n",
            (0, 2),
            &before,
            "hello"
        ));

        assert!(composer_before("› drafthello\n", (0, 12), "hello").is_none());
        assert!(composer_before("historical hello\n›\n", (1, 2), "hello").is_none());
        assert!(composer_before("› hello\n", (0, 2), "hello").is_none());
        assert!(composer_before("› hello\n", (0, 7), "hello\x07").is_none());
        assert!(composer_before("› hello\n", (0, 7), "hello\nnext").is_some());
    }

    #[test]
    fn composer_recognizes_wrapped_boxed_and_placeholder_pastes() {
        let text = "Read docs/design/concepts/brief.md and do exactly what it says";
        let wrapped =
            "history\n› Read docs/design/concepts/\n  brief.md and do exactly\n  what it says\n";
        let codex = composer_before(wrapped, (3, 14), text).unwrap();
        assert!(composer_cleared(
            "history\n• Working (3s)\n\n› Ask Codex to do anything\n",
            (3, 2),
            &codex,
            text
        ));

        let boxed = "╭──────╮\n│ › Read docs/design │\n│   /concepts/brief.md │\n╰──────╯\n";
        let sigma = composer_before(boxed, (2, 22), text).unwrap();
        assert_eq!(sigma.input_col, 4);
        assert!(composer_cleared(
            "╭──╮\n│ ›          │\n╰──╯\n",
            (1, 4),
            &sigma,
            text
        ));
        assert!(!composer_cleared(boxed, (1, 4), &sigma, text));

        let placeholder = "› [Pasted Content 1520 chars]\n";
        assert!(composer_before(placeholder, (0, 29), text).is_some());
        let pasted = composer_before(placeholder, (0, 29), text).unwrap();
        assert!(!composer_cleared(placeholder, (0, 2), &pasted, text));
    }
    fn fixture(swallow: bool, wrapped: bool) {
        use std::io::{Read, Write};
        crossterm::terminal::enable_raw_mode().unwrap();
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Console::{
                ENABLE_VIRTUAL_TERMINAL_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
                SetConsoleMode,
            };
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            assert_ne!(GetConsoleMode(handle, &mut mode), 0);
            assert_ne!(
                SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_INPUT),
                0
            );
        }
        let mut out = std::io::stdout();
        write!(out, "\x1b[?2004h\x1b[2J\x1b[H› ").unwrap();
        out.flush().unwrap();
        let mut input = std::io::stdin().lock();
        let mut pending = Vec::new();
        let mut count = 0;
        let mut buffer = [0; 4096];
        while let Ok(length) = input.read(&mut buffer) {
            if length == 0 {
                break;
            }
            let mut redraw = false;
            for &byte in &buffer[..length] {
                pending.push(byte);
                if cfg!(windows) && byte != b'\r' {
                    // ConPTY delivers this fixture's paste without the framing.
                    // Render once per input batch, not every growing prefix.
                    redraw = true;
                } else if pending.ends_with(b"\x1b[201~") {
                    let payload = &pending[6..pending.len() - 6];
                    write!(out, "\x1b[2J\x1b[H› {}", String::from_utf8_lossy(payload)).unwrap();
                    out.flush().unwrap();
                    pending.clear();
                } else if byte == b'\r' {
                    count += 1;
                    if !swallow {
                        if wrapped {
                            write!(out, "\x1b[2J\x1b[H› ").unwrap();
                        } else {
                            write!(out, "\r\x1b[2K› ").unwrap();
                        }
                    }
                    let cursor = if swallow { 8 } else { 3 };
                    write!(out, "\x1b[2;1HENTERS={count}\x1b[1;{cursor}H").unwrap();
                    out.flush().unwrap();
                    pending.clear();
                    redraw = false;
                }
            }
            if redraw {
                // Anchor the whole redraw; CR alone starts on a continuation row
                // after wrapping and leaves stale composer rows behind.
                write!(out, "\x1b[2J\x1b[H› {}", String::from_utf8_lossy(&pending)).unwrap();
                out.flush().unwrap();
            }
        }
    }

    #[test]
    #[ignore = "subprocess PTY fixture"]
    fn fixture_clear() {
        fixture(false, false);
    }

    #[test]
    #[ignore = "subprocess PTY fixture"]
    fn fixture_swallow() {
        fixture(true, false);
    }

    #[test]
    #[ignore = "subprocess PTY fixture"]
    fn fixture_wrapped() {
        fixture(false, true);
    }

    struct RecordingWriter {
        inner: Box<dyn std::io::Write + Send>,
        bytes: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    }
    impl std::io::Write for RecordingWriter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            let count = self.inner.write(data)?;
            self.bytes.lock().unwrap().extend_from_slice(&data[..count]);
            Ok(count)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.inner.flush()
        }
    }

    struct FixtureGuard {
        shared: Shared,
        pane: usize,
    }

    impl Drop for FixtureGuard {
        fn drop(&mut self) {
            // Remove the private pane as well as its child, including on panic.
            // The reader owns Shared, so killing only the child can retain the PTY.
            lock(&self.shared).kill_pane(self.pane);
        }
    }

    fn spawn_fixture(
        name: &str,
    ) -> (
        Shared,
        usize,
        std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        FixtureGuard,
    ) {
        let mut st = crate::server::test_state();
        let executable = std::env::current_exe().unwrap();
        st.cfg.shell = Some(format!(
            "\"{}\" --ignored --nocapture --exact api::pane::submit::tests::{name}",
            executable.to_string_lossy().replace('\\', "/")
        ));
        let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
        let pane = lock(&shared).spawn_pane(&shared, 10, 80, None).unwrap();
        let guard = FixtureGuard {
            shared: shared.clone(),
            pane,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            {
                let st = lock(&shared);
                let screen = st.panes[&pane].parser.screen();
                if screen.bracketed_paste() && screen.contents().contains('›') {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "fixture did not enable bracketed paste"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut st = lock(&shared);
        let writer = std::mem::replace(
            &mut st.panes.get_mut(&pane).unwrap().writer,
            crate::server::input_writer::QueuedWriter::new(Box::new(std::io::sink())).unwrap(),
        );
        st.panes.get_mut(&pane).unwrap().writer =
            crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
                inner: Box::new(writer),
                bytes: bytes.clone(),
            }))
            .unwrap();
        drop(st);
        (shared, pane, bytes, guard)
    }

    /// Wait until the fixture child has echoed `text` into its composer. The production settle
    /// is a fixed window; under load the echo can arrive after it, so the test waits explicitly.
    fn wait_for_echo(shared: &Shared, pane: usize, text: &str) {
        let expected = format!("› {text}");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let echoed = lock(shared).panes[&pane]
                .parser
                .screen()
                .contents()
                .contains(&expected);
            if echoed {
                return;
            }
            assert!(Instant::now() < deadline, "fixture did not echo {text:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait until the plain shell shows a prompt. Any earlier output is not proof the shell is
    /// reading input, so typing before the prompt can race the shell's startup.
    fn wait_for_prompt(shared: &Shared, pane: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let screen = lock(shared).panes[&pane].parser.screen().contents();
            let prompted = screen
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .is_some_and(|line| line.trim_end().ends_with(['>', '$', '#', '%']));
            if prompted {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "shell prompt not shown: {screen}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn bracketed_composer_clear_and_swallowed_enter() {
        for (fixture_name, expected) in [
            ("fixture_clear", "submitted"),
            ("fixture_swallow", "unconfirmed"),
        ] {
            let (shared, pane, bytes, _fixture) = spawn_fixture(fixture_name);
            let Reply::Json(reply) = submit_with_settle(&shared, pane, "hello", Some(250), |_| {
                wait_for_echo(&shared, pane, "hello")
            })
            .unwrap() else {
                panic!("expected json")
            };
            assert_eq!(reply["status"], expected, "{reply}");
            assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~hello\x1b[201~\r");
            let mut st = lock(&shared);
            let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
            assert!(screen.contains("ENTERS=1"), "{screen}");
            assert!(!screen.contains("ENTERS=2"), "{screen}");
        }
    }

    #[test]
    fn bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted() {
        let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_wrapped");
        let text = format!("{}complete", "handoff ".repeat(34));
        assert_eq!(text.len(), 280);
        let Reply::Json(reply) = submit_with_settle(&shared, pane, &text, Some(250), |_| {
            // This positive case tests one-Enter delivery after the fixture has
            // rendered the draft, not a wall-clock scheduling guarantee. The
            // real API still sleeps; partial/late echoes have a separate test.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                {
                    let mut st = lock(&shared);
                    let (screen, cursor) = capture(&mut st, pane).unwrap();
                    if composer_for_enter(&screen, cursor, &text, false).is_some_and(|c| c.exact) {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "fixture did not render its paste: cursor={cursor:?}, screen={screen:?}"
                    );
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
        .unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(reply["status"], "submitted", "{reply}; snapshot={:?}", {
            let mut st = lock(&shared);
            capture(&mut st, pane)
        });
        assert_eq!(reply["stage"], "enter_attempted");
        assert_eq!(
            *bytes.lock().unwrap(),
            format!("\x1b[200~{text}\x1b[201~\r").as_bytes()
        );
        let mut st = lock(&shared);
        let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
        assert!(screen.contains("ENTERS=1"), "{screen}");
        assert!(!screen.contains("ENTERS=2"), "{screen}");
    }

    struct FailOnWrite {
        inner: Box<dyn std::io::Write + Send>,
        remaining: usize,
    }
    impl std::io::Write for FailOnWrite {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Err(std::io::Error::other("fixture write failed"));
            }
            self.remaining -= 1;
            self.inner.write(data)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.inner.flush()
        }
    }

    #[test]
    fn write_failures_report_ambiguous_delivery_and_never_retry() {
        for (successful_writes, expected, expected_bytes) in [
            (0, "paste_write_failed", b"".as_slice()),
            (
                1,
                "enter_write_failed",
                b"\x1b[200~hello\x1b[201~".as_slice(),
            ),
        ] {
            let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
            {
                let mut st = lock(&shared);
                let p = st.panes.get_mut(&pane).unwrap();
                let writer = std::mem::replace(
                    &mut p.writer,
                    crate::server::input_writer::QueuedWriter::new(Box::new(std::io::sink()))
                        .unwrap(),
                );
                p.writer = crate::server::input_writer::QueuedWriter::new(Box::new(FailOnWrite {
                    inner: Box::new(writer),
                    remaining: successful_writes,
                }))
                .unwrap();
            }
            let Reply::Json(reply) = submit_with_settle(&shared, pane, "hello", Some(250), |_| {
                wait_for_echo(&shared, pane, "hello")
            })
            .unwrap() else {
                panic!("expected json")
            };
            assert_eq!(reply["status"], "unconfirmed");
            assert_eq!(reply["evidence"], expected);
            assert_eq!(*bytes.lock().unwrap(), expected_bytes);
        }
    }

    #[test]
    fn closing_pane_after_paste_cancels_enter_without_holding_lock() {
        let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
        // The settle is gated on an explicit signal, not a timer: the pane is removed inside
        // the settle window however long the runner takes to schedule this thread.
        let (closed_tx, closed_rx) = std::sync::mpsc::channel::<()>();
        let worker_shared = shared.clone();
        let worker = std::thread::spawn(move || {
            submit_with_settle(&worker_shared, pane, "hello", Some(1000), |_| {
                closed_rx
                    .recv_timeout(Duration::from_secs(10))
                    .expect("pane close signal did not arrive; settle may be holding the lock");
            })
            .unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while bytes.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "paste did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut removed = lock(&shared).panes.remove(&pane).unwrap();
        let _ = removed.child.kill();
        let _ = closed_tx.send(());
        let Reply::Json(reply) = worker.join().unwrap() else {
            panic!("expected json")
        };
        assert_eq!(reply["status"], "unconfirmed");
        assert_eq!(reply["evidence"], "pane_closed_before_enter");
        assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~hello\x1b[201~");
    }

    #[test]
    fn daemon_rejects_out_of_range_before_paste() {
        let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
        assert!(submit_checked(&shared, pane, "hello", Some(10001)).is_err());
        assert!(bytes.lock().unwrap().is_empty());
    }

    #[test]
    fn plain_shell_fallback_delivers_without_bracketed_mode() {
        let mut st = crate::server::test_state();
        st.cfg.shell = Some(
            if cfg!(windows) {
                "cmd.exe /Q"
            } else {
                "/bin/sh"
            }
            .into(),
        );
        let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
        let pane = lock(&shared).spawn_pane(&shared, 12, 100, None).unwrap();
        wait_for_prompt(&shared, pane);
        let deadline = Instant::now() + Duration::from_secs(10);
        let Reply::Json(reply) =
            submit_checked(&shared, pane, "echo B1_SHELL_OK", Some(100)).unwrap()
        else {
            panic!("expected json")
        };
        assert_eq!(reply["status"], "unconfirmed");
        loop {
            let mut st = lock(&shared);
            let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
            if screen.lines().any(|line| line.trim() == "B1_SHELL_OK") {
                let _ = st.panes.get_mut(&pane).unwrap().child.kill();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "shell did not echo marker: {screen}"
            );
            drop(st);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
