use super::capture;
use super::composer::{claude_composer_row, empty_composer_row};
use crate::api::lock;
use crate::server::{Shared, State};
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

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
