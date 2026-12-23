//! Provider-neutral subagent lifecycle: explicit start/output/state/complete events keyed by
//! parent pane, reporter source and child id.
//!
//! The store is daemon memory only. A child leaves it on an explicit `complete` or when its
//! parent pane is gone; PTY text and disconnects never close a child. Silence alone never
//! removes one either, with one exception: Codex reports no completion event (only
//! SubagentStop, which is a decision point), so a Codex child with no stop reported that has
//! had no event for `CODEX_IDLE_TTL` is marked stale by `Store::expire_idle`: it is flagged
//! stop-reported (dismissible, folded by the GUI) with a "No activity" message, never
//! removed. Any later event for that child revives it. Claude and agy report real
//! completions, so they are never expired by silence.
//! Child text is display data: nothing here writes to a PTY, runs it, or answers an approval.
use crate::api::{ApiError, ApiResult, Reply, lock, pane_id_str};
use crate::integrations::claude_status::{SETTLE_MICROS, now_micros};
use crate::server::{Shared, State};
pub use crewdesk_proto::subagent::{
    ChildState, ChildView, MAX_CHILDREN, MAX_CONTENT_BYTES, MAX_LABEL_CHARS, MAX_MESSAGE_CHARS,
    Snapshot, is_identifier, running_children,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_CHILDREN_PER_PANE: usize = 16;
/// One output event; a longer one keeps its tail.
pub const MAX_CHUNK_BYTES: usize = 4 * 1024;
/// Output ids remembered per child. An id older than this window could be applied twice.
const RECENT_EVENT_IDS: usize = 64;
/// Completed children remembered, so a late or repeated event cannot reopen a view.
const CLOSED_KEYS: usize = 512;
/// Serialized metadata allowance for a full snapshot, outside the content budget.
const SNAPSHOT_METADATA_BYTES: usize = 96 * 1024;
/// Smallest grid frame that can carry `MAX_CHILDREN` at their longest metadata. Clients
/// negotiating less do not get the `subagents` capability.
pub const MIN_FRAME_BYTES: u32 = 128 * 1024;
/// Shown when a provider reports a stop that another hook may still have overruled.
const STOP_REPORTED_MESSAGE: &str = "Stop reported; completion is not confirmed";
/// How long a Codex child may be silent before it is marked stale.
pub const CODEX_IDLE_TTL: Duration = Duration::from_secs(180);
/// Start of the message of a child marked stale; the GUI labels such cards "stale".
pub const STALE_MESSAGE_PREFIX: &str = "No activity for ";
const PARENT_ENDED_MESSAGE: &str = "parent agent ended before this child reported completion";

/// One child: its parent pane, the reporter's source id and the reporter's child id.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChildKey {
    pub pane: usize,
    pub source: String,
    pub child: String,
}

/// Terminal outcome, stated by something that observed the child finish.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Completed,
    Failed,
    Cancelled,
}

impl Outcome {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Start {
        agent: Option<String>,
        label: Option<String>,
    },
    Output {
        event_id: String,
        text: String,
    },
    State {
        state: ChildState,
        message: Option<String>,
    },
    /// The child tried to stop. Not terminal: another hook can still make it continue.
    StopReported,
    Complete {
        outcome: Outcome,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Event {
        key: ChildKey,
        event: Event,
    },
    /// An event of a hook that can run in the background, ordered by `at`, the Unix
    /// microseconds at which its process started.
    Stamped {
        at: u64,
        key: ChildKey,
        event: Event,
    },
    List {
        pane: Option<usize>,
    },
}

/// What an event did. Only `Changed` and `Closed` alter what a viewer sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Changed,
    Closed,
    Duplicate,
}

#[derive(Debug)]
struct Child {
    key: ChildKey,
    /// False while the child exists only because a non-start event arrived first.
    started: bool,
    stop_reported: bool,
    /// Hook time of the last stop, for reporters that stamp their events.
    stopped_at: Option<u64>,
    /// Set by `expire_idle`; cleared by any later event.
    stale: bool,
    last_activity: Instant,
    agent: Option<String>,
    label: Option<String>,
    state: ChildState,
    message: Option<String>,
    content: String,
    truncated: bool,
    recent: VecDeque<String>,
}

#[derive(Debug, Default)]
pub struct Store {
    children: Vec<Child>,
    closed: VecDeque<ChildKey>,
    revision: u64,
}

impl Store {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The latest event of a child of `pane` that counts as running, as `running_children`
    /// counts them.
    pub(crate) fn running_activity(&self, pane: usize) -> Option<Instant> {
        self.children
            .iter()
            .filter(|c| c.key.pane == pane && c.state == ChildState::Running && !c.stop_reported)
            .map(|c| c.last_activity)
            .max()
    }

    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn position(&self, key: &ChildKey) -> Option<usize> {
        self.children.iter().position(|child| child.key == *key)
    }

    fn remember_closed(&mut self, key: ChildKey) {
        if self.closed.contains(&key) {
            return;
        }
        if self.closed.len() == CLOSED_KEYS {
            self.closed.pop_front();
        }
        self.closed.push_back(key);
    }

    /// Find or create the row for `key`. A row created by a non-start event reads `Unknown`:
    /// its start was never seen, so nothing is claimed about it.
    fn ensure(&mut self, key: &ChildKey) -> Result<(usize, bool), ApiError> {
        if let Some(index) = self.position(key) {
            return Ok((index, false));
        }
        let siblings = self
            .children
            .iter()
            .filter(|child| child.key.pane == key.pane)
            .count();
        let pane_full = siblings >= MAX_CHILDREN_PER_PANE;
        if pane_full || self.children.len() >= MAX_CHILDREN {
            // A child whose stop was never confirmed may never send another event, so it
            // gives way to a new one. It is not remembered as closed: activity restores it.
            let victim = self
                .children
                .iter()
                .position(|c| c.stop_reported && (!pane_full || c.key.pane == key.pane))
                .ok_or_else(|| {
                    ApiError::new(
                        "limit_exceeded",
                        format!("too many live subagents for {}", pane_id_str(key.pane)),
                    )
                })?;
            self.children.remove(victim);
        }
        self.children.push(Child {
            key: key.clone(),
            started: false,
            stop_reported: false,
            stopped_at: None,
            stale: false,
            last_activity: Instant::now(),
            agent: None,
            label: None,
            state: ChildState::Unknown,
            message: None,
            content: String::new(),
            truncated: false,
            recent: VecDeque::new(),
        });
        Ok((self.children.len() - 1, true))
    }

    /// True for output that the child's stop has overtaken: the background hook of an earlier
    /// tool call, which must not mark the child running again. A child that really continues
    /// needs another model request first, which takes longer than [`SETTLE_MICROS`].
    fn overtaken(&self, key: &ChildKey, event: &Event, at: u64) -> bool {
        matches!(event, Event::Output { .. })
            && self.position(key).is_some_and(|index| {
                let child = &self.children[index];
                child.stop_reported
                    && child
                        .stopped_at
                        .is_some_and(|stop| at < stop.saturating_add(SETTLE_MICROS))
            })
    }

    fn stamp_stop(&mut self, key: &ChildKey, at: u64) {
        if let Some(index) = self.position(key) {
            let child = &mut self.children[index];
            child.stopped_at = child.stopped_at.max(Some(at));
        }
    }

    /// Apply one event. Repeats and events for a closed child change nothing.
    pub fn apply(&mut self, key: &ChildKey, event: Event) -> Result<Applied, ApiError> {
        if self.closed.contains(key) {
            return Ok(Applied::Duplicate);
        }
        // Any event proves the child is alive: record it and undo a stale mark.
        let mut revived = false;
        if let Some(index) = self.position(key) {
            let child = &mut self.children[index];
            child.last_activity = Instant::now();
            if child.stale {
                child.stale = false;
                child.stop_reported = false;
                child.state = ChildState::Running;
                child.message = None;
                revived = true;
            }
        }
        // Apply the event first, then combine: a revived child must still take the event.
        let applied = match event {
            Event::Complete { .. } => {
                let index = self.position(key);
                self.remember_closed(key.clone());
                let Some(index) = index else {
                    return Ok(Applied::Duplicate);
                };
                self.children.remove(index);
                self.bump();
                return Ok(Applied::Closed);
            }
            Event::Start { agent, label } => {
                let (index, _) = self.ensure(key)?;
                let child = &mut self.children[index];
                if child.started {
                    false
                } else {
                    child.started = true;
                    child.state = ChildState::Running;
                    child.agent = agent;
                    child.label = label.and_then(|l| crate::api::clean_text(&l, MAX_LABEL_CHARS));
                    true
                }
            }
            Event::Output { event_id, text } => {
                let (index, created) = self.ensure(key)?;
                let child = &mut self.children[index];
                if child.recent.contains(&event_id) {
                    created
                } else {
                    if child.recent.len() == RECENT_EVENT_IDS {
                        child.recent.pop_front();
                    }
                    child.recent.push_back(event_id);
                    append(child, &clean_content(&text));
                    // New activity after a stop attempt proves the child continued.
                    if child.stop_reported {
                        child.stop_reported = false;
                        child.state = ChildState::Running;
                        child.message = None;
                    }
                    true
                }
            }
            Event::StopReported => {
                // A stop for a child that never started or produced output is a provider's
                // internal helper agent (Claude fires SubagentStop for those); no view.
                if self.position(key).is_none() {
                    return Ok(Applied::Duplicate);
                }
                let (index, created) = self.ensure(key)?;
                let child = &mut self.children[index];
                if child.stop_reported {
                    created
                } else {
                    child.stop_reported = true;
                    child.state = ChildState::Unknown;
                    child.message = Some(STOP_REPORTED_MESSAGE.to_owned());
                    true
                }
            }
            Event::State { state, message } => {
                let (index, created) = self.ensure(key)?;
                let child = &mut self.children[index];
                let message = message.and_then(|m| crate::api::clean_text(&m, MAX_MESSAGE_CHARS));
                if child.state == state && child.message == message && !child.stop_reported {
                    created
                } else {
                    child.state = state;
                    child.message = message;
                    child.stop_reported = false;
                    true
                }
            }
        };
        let changed = applied || revived;
        if changed {
            self.bump();
            Ok(Applied::Changed)
        } else {
            Ok(Applied::Duplicate)
        }
    }

    /// Mark Codex children silent for longer than `ttl` as stale: stop-reported with a
    /// "No activity" message, so the GUI can dismiss and fold them. Children that already
    /// reported a stop, and children of providers with a real completion event, are left
    /// alone. Later events revive a stale child. True if any changed.
    pub fn expire_idle(&mut self, now: Instant, ttl: Duration) -> bool {
        let mut changed = false;
        for child in self.children.iter_mut().filter(|child| {
            !child.stop_reported
                && (child.agent.as_deref() == Some("codex")
                    || child.key.source.starts_with("codex:"))
                && now.saturating_duration_since(child.last_activity) > ttl
        }) {
            child.stale = true;
            child.stop_reported = true;
            child.state = ChildState::Unknown;
            child.message = Some(format!(
                "{STALE_MESSAGE_PREFIX}{} min; assumed finished",
                (ttl.as_secs() / 60).max(1)
            ));
            changed = true;
        }
        if changed {
            self.bump();
        }
        changed
    }

    /// The parent agent of `pane` was released or its process ended. Children that never
    /// reported completion stop counting as running: they become stop-reported/unknown and
    /// stay visible. Later activity from a child marks it running again. True if any changed.
    pub fn parent_ended(&mut self, pane: usize) -> bool {
        let mut changed = false;
        for child in self
            .children
            .iter_mut()
            .filter(|child| child.key.pane == pane && !child.stop_reported)
        {
            child.stop_reported = true;
            child.stopped_at = Some(now_micros());
            child.state = ChildState::Unknown;
            child.message = Some(PARENT_ENDED_MESSAGE.to_owned());
            changed = true;
        }
        if changed {
            self.bump();
        }
        changed
    }

    /// The parent terminal is gone, so its children have nowhere to be shown.
    pub fn pane_removed(&mut self, pane: usize) {
        let before = self.children.len();
        self.children.retain(|child| child.key.pane != pane);
        self.closed.retain(|key| key.pane != pane);
        if self.children.len() != before {
            self.bump();
        }
    }

    fn view(child: &Child, content_limit: usize) -> ChildView {
        let (content, cut) = tail(&child.content, content_limit);
        ChildView {
            pane_id: child.key.pane as u64,
            source: child.key.source.clone(),
            child: child.key.child.clone(),
            agent: child.agent.clone(),
            label: child
                .label
                .clone()
                .unwrap_or_else(|| child.key.child.clone()),
            state: child.state,
            message: child.message.clone(),
            content: content.to_owned(),
            truncated: child.truncated || cut,
            stop_reported: child.stop_reported,
        }
    }

    /// A snapshot that fits `frame_bytes`: content shares what remains after metadata, and
    /// escaping can at most double it.
    pub fn snapshot(&self, daemon_epoch: &str, frame_bytes: usize) -> Snapshot {
        let budget = frame_bytes.saturating_sub(SNAPSHOT_METADATA_BYTES) / 2;
        let per_child = (budget / self.children.len().max(1)).min(MAX_CONTENT_BYTES);
        Snapshot {
            daemon_epoch: daemon_epoch.to_owned(),
            revision: self.revision,
            children: self
                .children
                .iter()
                .map(|child| Self::view(child, per_child))
                .collect(),
        }
    }
}

fn append(child: &mut Child, text: &str) {
    if text.is_empty() {
        return;
    }
    if !child.content.is_empty() && !child.content.ends_with('\n') {
        child.content.push('\n');
    }
    child.content.push_str(text);
    let (kept, cut) = tail(&child.content, MAX_CONTENT_BYTES);
    if cut {
        child.content = kept.to_owned();
        child.truncated = true;
    }
}

/// The last `limit` bytes on a char boundary, and whether anything was cut.
fn tail(text: &str, limit: usize) -> (&str, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let mut start = text.len() - limit;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    (&text[start..], true)
}

/// Terminal escapes, control characters and text-direction overrides removed, so that
/// child output can only ever be painted as plain lines.
pub fn clean_content(raw: &str) -> String {
    let (raw, _) = tail(raw, MAX_CHUNK_BYTES);
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_escape(&mut chars),
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim_end().to_owned()
}

fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.peek() {
        Some('[') => {
            chars.next();
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']') => {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '\u{7}' {
                    break;
                }
                if c == '\u{1b}' {
                    chars.next();
                    break;
                }
            }
        }
        Some(_) => {
            chars.next();
        }
        None => {}
    }
}

fn validate(key: &ChildKey, event: &Event) -> Result<(), ApiError> {
    if !is_identifier(&key.source) || !is_identifier(&key.child) {
        return Err(ApiError::invalid(
            "source and child must be 1..80 ASCII letters, digits, colon, dot, underscore or hyphen",
        ));
    }
    match event {
        Event::Start { agent, .. } if agent.as_deref().is_some_and(|a| !is_identifier(a)) => {
            Err(ApiError::invalid("agent must be an identifier"))
        }
        Event::Output { event_id, .. } if !is_identifier(event_id) => {
            Err(ApiError::invalid("event id must be an identifier"))
        }
        _ => Ok(()),
    }
}

fn applied_name(applied: Applied) -> &'static str {
    match applied {
        Applied::Changed => "changed",
        Applied::Closed => "closed",
        Applied::Duplicate => "duplicate",
    }
}

pub fn handle(shared: &Shared, request: Request) -> ApiResult {
    let mut state = lock(shared);
    match request {
        Request::List { pane } => {
            let epoch = state.events.epoch().to_owned();
            let mut snapshot = state
                .subagents
                .snapshot(&epoch, crate::desktop_protocol::MAX_FRAME_BYTES as usize);
            if let Some(pane) = pane {
                snapshot.children.retain(|c| c.pane_id == pane as u64);
            }
            Ok(Reply::Json(json!(snapshot)))
        }
        Request::Event { key, event } => {
            validate(&key, &event)?;
            if !state.panes.contains_key(&key.pane) {
                return Err(ApiError::pane_not_found(key.pane));
            }
            apply_event(&mut state, &key, event)
        }
        Request::Stamped { at, key, event } => {
            validate(&key, &event)?;
            if !state.panes.contains_key(&key.pane) {
                return Err(ApiError::pane_not_found(key.pane));
            }
            apply_stamped(&mut state, &key, event, at)
        }
    }
}

/// Apply a hook's event unless the child's stop has overtaken it.
fn apply_stamped(state: &mut State, key: &ChildKey, event: Event, at: u64) -> ApiResult {
    if state.subagents.overtaken(key, &event, at) {
        return Ok(Reply::Json(json!({
            "pane_id": pane_id_str(key.pane),
            "source": key.source,
            "child": key.child,
            "applied": applied_name(Applied::Duplicate),
        })));
    }
    let stop = event == Event::StopReported;
    let reply = apply_event(state, key, event)?;
    if stop {
        state.subagents.stamp_stop(key, at);
    }
    Ok(reply)
}

/// Apply a validated event for a live pane. The journal gets identity and outcome only,
/// never child text.
fn apply_event(state: &mut State, key: &ChildKey, event: Event) -> ApiResult {
    let journal = match &event {
        Event::Start { .. } => Some(("subagent.started", None)),
        Event::StopReported => Some(("subagent.stop_reported", None)),
        Event::Complete { outcome } => Some(("subagent.closed", Some(outcome.as_str()))),
        _ => None,
    };
    let applied = state.subagents.apply(key, event)?;
    // A repeat also proves the child is alive, so refresh on every event.
    state.sync_subagent_hold(key.pane);
    if applied != Applied::Duplicate {
        if let Some((kind, outcome)) = journal {
            state.events.record(
                kind,
                Some(key.pane),
                json!({"source": key.source, "child": key.child, "outcome": outcome}),
            );
        }
        state.desktop.invalidate();
    }
    Ok(Reply::Json(json!({
        "pane_id": pane_id_str(key.pane),
        "source": key.source,
        "child": key.child,
        "applied": applied_name(applied),
    })))
}

#[cfg(test)]
#[path = "subagent_tests.rs"]
mod tests;
