//! Paste once, settle without the state lock, send one Enter, and report display evidence.
use super::{ensure_pane, read_text};
use crate::api::{ApiError, ApiResult, ReadSource, Reply, lock};
use crate::server::{Shared, State};
use serde_json::json;
use std::time::{Duration, Instant};

mod compact;
mod composer;
#[cfg(test)]
mod tests;

pub(crate) use compact::submit_claude_compact;
use composer::{
    composer_before, composer_cleared, composer_for_enter, composer_had_placeholder,
    empty_composer_row, known_hint_composer_row, parse_composer_row, sigma_box_cleared,
};

const DEFAULT_SETTLE_MS: u64 = 2000;
const MAX_SETTLE_MS: u64 = 10_000;
const OBSERVE_MS: u64 = 2000;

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
    // A CRLF line ending is one newline; a lone carriage return stays a control character.
    let text = &text.replace("\r\n", "\n");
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
                        empty_composer_row(line)
                            || known_hint_composer_row(line, cursor.1)
                            || sigma_box_cleared(&screen, cursor, &before)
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
