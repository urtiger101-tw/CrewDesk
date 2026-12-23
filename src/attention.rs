//! Tier-3 prompt heuristic for quiet detected-agent panes without an explicit report.
//!
//! Explicit agent reports remain authoritative. Plain shell panes (`detected_agent == None`)
//! are never classified, so ordinary shell output never becomes `Blocked` or a focus target.
use crate::api::{lock, pane_id_str};
use crate::config::Config;
use crate::server::{PaneParser, Shared};
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Number of non-empty trailing visible rows inspected by [`classify`].
const TAIL_NON_EMPTY_ROWS: usize = 6;

/// Active prompt heuristic match bound to one output generation of a pane.
///
/// `output_mark` is the pane's `last_output` at detection, so any newer output changes
/// `Pane::last_output` and immediately invalidates the hint without a reader-thread change.
/// Two hints with the same rule but different marks belong to different generations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptHint {
    pub rule: &'static str,
    pub output_mark: Instant,
}

/// Minimum quiet duration before classifying a pane: `attention-quiet-ms`,
/// clamped to at least the pane busy window (`busy-secs`).
pub fn quiet_window(cfg: &Config) -> Duration {
    let quiet = Duration::from_millis(cfg.attention_quiet_ms);
    let busy = if cfg.busy_secs.is_finite() && cfg.busy_secs > 0.0 {
        Duration::from_secs_f32(cfg.busy_secs)
    } else {
        Duration::ZERO
    };
    quiet.max(busy)
}

/// Pure prompt classifier over the last 6 non-empty visible rows, case-insensitive.
///
/// Rule ids:
/// - `yes-no`: `[y/n]`, `(y/n)`, `[yes/no]`, `(yes/no)`
/// - `allow`: `Allow?`, `Do you want to proceed`
/// - `press-enter`: `Press Enter to continue`
/// - `numbered-yes`: `❯ 1. Yes`, `> 1. Yes`
pub fn classify(lines: &[&str]) -> Option<&'static str> {
    for line in lines
        .iter()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(TAIL_NON_EMPTY_ROWS)
    {
        if let Some(rule) = classify_line(line) {
            return Some(rule);
        }
    }
    None
}

fn classify_line(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("[y/n]")
        || lower.contains("(y/n)")
        || lower.contains("[yes/no]")
        || lower.contains("(yes/no)")
    {
        return Some("yes-no");
    }
    if contains_word_start(&lower, "allow?") || lower.contains("do you want to proceed") {
        return Some("allow");
    }
    if lower.contains("press enter to continue") {
        return Some("press-enter");
    }
    if matches_numbered_yes(&lower) {
        return Some("numbered-yes");
    }
    None
}

/// A Copilot selection needs a question or highlighted choice above its key hints.
/// A newer progress banner ends the previous prompt, even if it is still visible.
fn classify_copilot(lines: &[&str]) -> Option<&'static str> {
    let start = lines
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| !row.trim().is_empty())
        .nth(TAIL_NON_EMPTY_ROWS - 1)
        .map_or(0, |(i, _)| i);
    let mut tail = &lines[start..];
    if let Some(i) = tail.iter().rposition(|line| copilot_working(line)) {
        tail = &tail[i + 1..];
    }
    if let Some(rule) = classify(tail) {
        return Some(rule);
    }
    let body = tail.iter().position(|line| {
        let row = copilot_row(line);
        row.ends_with('?')
            || row.eq_ignore_ascii_case("Permission required")
            || row.eq_ignore_ascii_case("Permission request")
            || row
                .strip_prefix(['❯', '›', '>'])
                .is_some_and(|s| s.starts_with(' ') && !s.trim().is_empty())
    })?;
    // A narrow pane can wrap either key name mid-word. Try only contiguous
    // footer rows below the body, keeping unrelated text out of the pair.
    for start in body + 1..tail.len() {
        let mut footer = String::new();
        for row in &tail[start..] {
            let row = copilot_row(row);
            if row.is_empty() {
                break;
            }
            // A bordered footer can resume with a complete key on a fresh row.
            if row.split_whitespace().next().is_some_and(|key| {
                key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("esc")
            }) {
                footer.push('|');
            }
            footer.extend(
                row.chars()
                    .filter(|c| !c.is_whitespace())
                    .map(|c| c.to_ascii_lowercase()),
            );
            if copilot_footer(&footer) {
                return Some("copilot-selection");
            }
        }
    }
    None
}

fn copilot_row(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '║' | '|'))
}

fn copilot_working(line: &str) -> bool {
    let lower = copilot_row(line).to_ascii_lowercase();
    let activity = lower.split('·').find_map(|part| {
        part.trim_start()
            .strip_prefix(|c| matches!(c, '◎' | '◉' | '●' | '○' | '⠁'..='⣿'))
    });
    let footer = lower.trim_end_matches(')');
    let interrupt = [
        "ctrl+c interrupt",
        "esc esc interrupt",
        "esc interrupt",
        "esc again to cancel",
    ];
    let last_hint = footer.rsplit(['·', '(']).next().unwrap_or(footer).trim();
    interrupt.contains(&last_hint)
        || activity.is_some_and(|s| {
            s.trim_start().starts_with("waiting for background agents")
                || footer.ends_with("esc to cancel")
                || footer.ends_with("esc cancel")
                || interrupt.iter().any(|hint| footer.ends_with(hint))
        })
}

fn copilot_footer(compact: &str) -> bool {
    const ACCEPT: [&str; 5] = [
        "enterselect",
        "entertoselect",
        "entertoconfirm",
        "entertosubmit",
        "enteraccept",
    ];
    const CANCEL: [&str; 2] = ["esccancel", "esctocancel"];
    let mut accept = false;
    let mut cancel = false;
    for mut part in compact.split(['·', '•', ',', '|']) {
        let arrow_action = part.trim_start_matches(['↑', '↓', '↕', '/']);
        if (arrow_action != part
            && matches!(arrow_action, "navigate" | "tonavigate" | "move" | "tomove"))
            || matches!(part, "tabnext" | "tabtoswitch" | "shift+tabprevious")
        {
            continue;
        }
        while !part.is_empty() {
            if let Some(rest) = ACCEPT.iter().find_map(|key| part.strip_prefix(key)) {
                accept = true;
                part = rest;
            } else if let Some(rest) = CANCEL.iter().find_map(|key| part.strip_prefix(key)) {
                cancel = true;
                part = rest;
            } else {
                return false;
            }
        }
    }
    accept && cancel
}

/// True when `needle` appears in `haystack` without an ASCII letter immediately before it.
fn contains_word_start(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = haystack[start..].find(needle) {
        let idx = start + offset;
        let prev = haystack[..idx].chars().next_back();
        if !prev.is_some_and(|c| c.is_ascii_alphabetic()) {
            return true;
        }
        start = idx + needle.len();
    }
    false
}

/// True when `❯ 1. yes` or `> 1. yes` appears with a word boundary after `yes`
/// (and not preceded by an ASCII alphanumeric for `>`).
fn matches_numbered_yes(lower: &str) -> bool {
    for prefix in ["❯ 1. yes", "> 1. yes"] {
        let mut start = 0;
        while let Some(offset) = lower[start..].find(prefix) {
            let idx = start + offset;
            let prev_ok = prefix.starts_with('❯')
                || !lower[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            let after = idx + prefix.len();
            let next_ok = !lower[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_ok && next_ok {
                return true;
            }
            start = after;
        }
    }
    false
}

/// What identifies a screen already classified: the output it ends with, the parser and
/// resize revision, its size, and which classifier read it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Judged {
    mark: Instant,
    revision: Option<u64>,
    size: (u16, u16),
    copilot: bool,
}

thread_local! {
    /// Verdicts by pane, kept by the thread that runs [`refresh`] (the housekeeping loop),
    /// so a screen with nothing new is not copied and classified again on every tick.
    static JUDGED: RefCell<HashMap<usize, (Judged, Option<&'static str>)>> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    /// Screens copied on this thread.
    static SCREEN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Copy the live visible rows of a pane without disturbing an active scrollback offset.
fn visible_rows(vt: &mut PaneParser) -> Vec<String> {
    #[cfg(test)]
    SCREEN_READS.with(|reads| reads.set(reads.get() + 1));
    let screen = vt.screen_mut();
    let saved = screen.scrollback();
    if saved != 0 {
        screen.set_scrollback(0);
    }
    let width = screen.size().1;
    let rows = screen.rows(0, width).collect();
    if saved != 0 {
        screen.set_scrollback(saved);
    }
    rows
}

/// Sample quiet detected-agent panes under the state lock, classify outside the lock,
/// then write hints and edge-triggered `pane.attention` events back under the lock.
pub fn refresh(shared: &Shared) {
    let is_copilot = |pane: &crate::server::Pane| {
        pane.detected_agent
            .as_ref()
            .is_some_and(|d| d.agent == "copilot")
    };
    // Verdicts still valid, then the screens to judge.
    let mut classified = HashMap::new();
    let samples = {
        let mut st = lock(shared);
        JUDGED.with_borrow_mut(|judged| judged.retain(|id, _| st.panes.contains_key(id)));
        if !st.cfg.attention_heuristic {
            Vec::new()
        } else {
            let now = Instant::now();
            let quiet = quiet_window(&st.cfg);
            let scrollback = st.cfg.scrollback;
            let ids: Vec<usize> = st.panes.keys().copied().collect();
            let mut out = Vec::new();
            for id in ids {
                let revision = st.desktop.pane_revision(id);
                let Some(p) = st.panes.get_mut(&id) else {
                    continue;
                };
                if p.agent.is_some()
                    || p.detected_agent.is_none()
                    || now.saturating_duration_since(p.last_output) < quiet
                {
                    continue;
                }
                let seen = Judged {
                    mark: p.last_output,
                    revision,
                    size: p.parser.screen().size(),
                    copilot: is_copilot(p),
                };
                let verdict = JUDGED.with_borrow(|judged| {
                    judged
                        .get(&id)
                        .filter(|(key, _)| *key == seen)
                        .map(|&(_, rule)| rule)
                });
                if let Some(rule) = verdict {
                    classified.insert(id, (seen.mark, seen.copilot, rule));
                } else if let Some(rows) = p.vt(scrollback, visible_rows) {
                    out.push((id, seen, rows));
                }
            }
            out
        }
    };

    for (id, seen, rows) in samples {
        let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        let rule = if seen.copilot {
            classify_copilot(&refs)
        } else {
            classify(&refs)
        };
        JUDGED.with_borrow_mut(|judged| judged.insert(id, (seen, rule)));
        classified.insert(id, (seen.mark, seen.copilot, rule));
    }

    let mut st = lock(shared);
    let enabled = st.cfg.attention_heuristic;
    let now = Instant::now();
    let quiet = quiet_window(&st.cfg);
    let mut ids: Vec<usize> = st.panes.keys().copied().collect();
    ids.sort_unstable();
    let mut edges: Vec<(usize, &'static str, bool)> = Vec::new();
    let mut changed_panes: Vec<usize> = Vec::new();

    for id in ids {
        let Some(p) = st.panes.get_mut(&id) else {
            continue;
        };
        let desired = if !enabled
            || p.agent.is_some()
            || p.detected_agent.is_none()
            || now.saturating_duration_since(p.last_output) < quiet
        {
            None
        } else if let Some(&(mark, copilot, rule)) = classified.get(&id) {
            if mark == p.last_output && copilot == is_copilot(p) {
                rule.map(|rule| PromptHint {
                    rule,
                    output_mark: mark,
                })
            } else {
                None
            }
        } else {
            p.prompt_hint.filter(|h| h.output_mark == p.last_output)
        };

        // A stored hint is valid for one output generation (`output_mark`). `stored` is what
        // subscribers have seen so far, so comparing it against `desired` compares both the rule
        // and the generation: a mark invalidated by newer output ends the old generation
        // (`active:false`) before a newly detected hint starts (`active:true`), even when the rule
        // is unchanged. Repeated refreshes on the same mark keep `stored == desired` and emit
        // nothing.
        let stored = p.prompt_hint;
        if stored != desired {
            p.prompt_hint = desired;
            changed_panes.push(id);
            if let Some(old) = stored {
                edges.push((id, old.rule, false));
            }
            if let Some(new) = desired {
                edges.push((id, new.rule, true));
            }
        }
    }

    for (pid, rule, active) in edges {
        st.events.record(
            "pane.attention",
            Some(pid),
            json!({
                "pane": pane_id_str(pid),
                "rule": rule,
                "active": active,
            }),
        );
    }
    if !changed_panes.is_empty() {
        for pid in changed_panes {
            st.relayout_pane(pid);
        }
        st.autofocus_update(now);
    }
}

#[cfg(test)]
mod tests;
