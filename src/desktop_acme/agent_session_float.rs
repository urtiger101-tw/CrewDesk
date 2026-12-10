//! The agent-session card: one floating card per pane for the newest protocol agent session
//! of that pane (`crewdesk-hub agent-session ...`), painted over the pane like the subagent
//! cards. Painting never sends input to the pane under it.
//!
//! The card shows the transcript tail the hub published and lets the operator answer
//! permission requests, send a prompt, interrupt and stop. The safety rules are deliberate:
//!
//! - Buttons offer one-time permissions or the fully visible choices of one non-secret,
//!   single-select question. All other answers go through the CLI.
//! - No button is a default and no key activates one: answering takes a pointer click.
//! - The buttons are disabled while the prompt field has focus (typing must not end in an
//!   approval) and for [`ARM_DELAY`] after a request first appears (a click aimed at
//!   something else must not land on it).
//! - Each answer carries the daemon epoch and the request id it was shown for; the hub
//!   refuses it when either is stale.
//! - A view of a LAN hub is read-only: actions go only to the local hub's socket.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UiAction};
use super::chrome::pick;
use super::model::RenameField;
use super::paint::{self, TextSpec};
use crate::agent_session::{Request, RespondDecision};
use crate::desktop_model::{ConnectionState, GuiState};
use crewdesk_proto::agent_session::{
    Entry, EntryKind, OptionKind, OptionView, PermissionView, QuestionView, SessionState,
    SessionView, Snapshot,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long after a request first appears its buttons stay disabled.
pub const ARM_DELAY: Duration = Duration::from_millis(300);
/// The only hub whose socket this process can reach; every other hub is read-only.
const LOCAL_HUB: &str = "local";

const CARD_W: f32 = 520.0;
const CARD_H: f32 = 460.0;
/// Below this the card is replaced by a one-line pill.
const MIN_W: f32 = 300.0;
const MIN_H: f32 = 220.0;
const INSET: f32 = 8.0;
/// Below the pane's own header, so its buttons stay reachable.
const TOP: f32 = 34.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
const HEADER_H: f32 = 28.0;
const META_H: f32 = 18.0;
const LINE_H: f32 = 15.0;
const PROMPT_H: f32 = 28.0;
const BUTTON_H: f32 = 24.0;
const PILL_W: f32 = 200.0;
const PILL_H: f32 = 22.0;
const BADGE_W: f32 = 26.0;
/// Pending detail lines shown before "…".
const MAX_DETAIL_ROWS: usize = 6;
/// Lines of one tool call / tool result shown in the transcript.
const MAX_TOOL_LINES: usize = 3;
const MAX_RESULT_LINES: usize = 4;
/// Transcript rows the card keeps for itself before the permission block gives way.
const MIN_TRANSCRIPT_ROWS: usize = 2;

// ── Transcript text ────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Muted,
    User,
    Tool,
    Warning,
    Danger,
}

/// One wrapped row of the transcript, tagged with the entry it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub seq: u64,
    pub tone: Tone,
    pub text: String,
}

/// Control characters never reach the painter; a tab is a space.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Wrap by display cells so paths and CJK text stay readable.
fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(2);
    let mut rows = Vec::new();
    for line in clean(text).split('\n') {
        let mut row = String::new();
        let mut width = 0;
        for ch in line.chars() {
            let cells = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if width + cells > columns && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
                width = 0;
            }
            row.push(ch);
            width += cells;
        }
        rows.push(row);
    }
    rows
}

/// Keep at most `max` rows; the last one ends with an ellipsis when rows were cut.
fn cap(mut rows: Vec<String>, max: usize) -> Vec<String> {
    if rows.len() > max {
        rows.truncate(max);
        if let Some(last) = rows.last_mut() {
            last.push('…');
        }
    }
    rows
}

fn is_bad(status: &str) -> bool {
    matches!(
        status,
        "failed" | "error" | "declined" | "rejected" | "cancelled"
    )
}

/// The rows of one entry. Reasoning is always a single collapsed line.
fn entry_lines(entry: &Entry, columns: usize, zh: bool) -> Vec<(Tone, String)> {
    let stream = if entry.partial { " ▍" } else { "" };
    let status = entry.status.as_deref().filter(|s| !s.is_empty());
    let name = entry.name.as_deref().filter(|n| !n.is_empty());
    let tagged = |prefix: String, tone: Tone, max: usize| -> Vec<(Tone, String)> {
        let text = format!("{prefix}{}", entry.text);
        cap(wrap(&text, columns), max)
            .into_iter()
            .map(|row| (tone, row))
            .collect()
    };
    match entry.kind {
        EntryKind::User => tagged("› ".into(), Tone::User, usize::MAX),
        EntryKind::Assistant => {
            let mut rows = tagged(String::new(), Tone::Normal, usize::MAX);
            if let Some((_, last)) = rows.last_mut() {
                last.push_str(stream);
            }
            rows
        }
        EntryKind::Reasoning => vec![(
            Tone::Muted,
            format!("▸ {}{stream}", pick(zh, "reasoning…", "思考中…")),
        )],
        EntryKind::Tool => {
            let prefix = name.map_or_else(|| "⚙ ".to_owned(), |n| format!("⚙ {n}: "));
            tagged(prefix, Tone::Tool, MAX_TOOL_LINES)
        }
        EntryKind::ToolResult => {
            let tone = if status.is_some_and(is_bad) {
                Tone::Danger
            } else {
                Tone::Muted
            };
            let prefix = status.map_or_else(|| "↳ ".to_owned(), |s| format!("↳ {s}: "));
            tagged(prefix, tone, MAX_RESULT_LINES)
        }
        EntryKind::Permission => {
            let suffix = status.map_or_else(String::new, |s| format!(" [{s}]"));
            let text = format!("? {}{suffix}", entry.text);
            cap(wrap(&text, columns), MAX_TOOL_LINES)
                .into_iter()
                .map(|row| (Tone::Warning, row))
                .collect()
        }
        EntryKind::Notice => tagged("• ".into(), Tone::Warning, usize::MAX),
        EntryKind::Error => tagged("✗ ".into(), Tone::Danger, usize::MAX),
        EntryKind::TurnEnd => {
            let outcome = status.unwrap_or("done");
            let usage = if entry.text.is_empty() {
                String::new()
            } else {
                format!(" · {}", entry.text)
            };
            let text = format!("─ {} {outcome}{usage}", pick(zh, "turn", "回合"));
            cap(wrap(&text, columns), 1)
                .into_iter()
                .map(|row| (Tone::Muted, row))
                .collect()
        }
    }
}

/// All rows of a transcript tail. A truncated tail starts with an "older entries hidden"
/// marker, which carries seq 0.
pub fn transcript_lines(entries: &[Entry], truncated: bool, columns: usize, zh: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    if truncated {
        lines.push(Line {
            seq: 0,
            tone: Tone::Muted,
            text: format!("… {}", pick(zh, "older entries hidden", "較舊的內容已隱藏")),
        });
    }
    for entry in entries {
        for (tone, text) in entry_lines(entry, columns, zh) {
            lines.push(Line {
                seq: entry.seq,
                tone,
                text,
            });
        }
    }
    lines
}

// ── Scroll position ────────────────────────────────────────────────────────────────────

/// The top visible row, as an entry `seq` and a row inside that entry, so new entries and
/// new wrapping never move what the operator is reading. No anchor sticks to the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub seq: u64,
    pub skip: usize,
}

/// The rows to show: `rows` of them, from the anchor or the bottom.
pub fn window(lines: &[Line], rows: usize, anchor: Option<Anchor>) -> std::ops::Range<usize> {
    let bottom = lines.len().saturating_sub(rows);
    let start = match anchor {
        None => bottom,
        Some(anchor) => {
            let first = lines
                .iter()
                .position(|l| l.seq == anchor.seq)
                .or_else(|| lines.iter().position(|l| l.seq > anchor.seq));
            match first {
                Some(first) => {
                    let same = lines[first..]
                        .iter()
                        .take_while(|l| l.seq == lines[first].seq)
                        .count();
                    (first + anchor.skip.min(same.saturating_sub(1))).min(bottom)
                }
                None => bottom,
            }
        }
    };
    start..(start + rows).min(lines.len())
}

/// The anchor after moving `delta` rows (positive shows older text). `None` is the bottom.
pub fn scrolled(lines: &[Line], rows: usize, anchor: Option<Anchor>, delta: i32) -> Option<Anchor> {
    let bottom = lines.len().saturating_sub(rows);
    let current = window(lines, rows, anchor).start;
    let next = current.saturating_add_signed(-(delta as isize)).min(bottom);
    if next >= bottom {
        return None;
    }
    let seq = lines[next].seq;
    let first = lines.iter().position(|l| l.seq == seq).unwrap_or(next);
    Some(Anchor {
        seq,
        skip: next - first,
    })
}

// ── Which session shows where ──────────────────────────────────────────────────────────

/// `s12` -> 12; ids are never reused within one hub run, so a larger number is newer.
fn session_number(id: &str) -> u64 {
    id.strip_prefix('s')
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// One card per pane: the newest session of that pane. A session without a pane belongs to
/// the focused pane. A pane that is not on screen shows nothing; its card waits.
pub fn newest_per_pane<'a>(
    sessions: &'a [SessionView],
    visible: &[u64],
    focused: Option<u64>,
) -> Vec<(u64, &'a SessionView)> {
    let mut out: Vec<(u64, &SessionView)> = Vec::new();
    for session in sessions {
        let Some(pane) = session.pane_id.or(focused) else {
            continue;
        };
        if !visible.contains(&pane) {
            continue;
        }
        match out.iter_mut().find(|(p, _)| *p == pane) {
            Some(slot) if session_number(&slot.1.id) < session_number(&session.id) => {
                slot.1 = session;
            }
            Some(_) => {}
            None => out.push((pane, session)),
        }
    }
    out
}

fn ended(state: SessionState) -> bool {
    matches!(state, SessionState::Exited | SessionState::Failed)
}

/// The once-options of a request, in the order offered. The "always" options are not shown.
pub fn answer_options(request: &PermissionView) -> Vec<&OptionView> {
    request
        .options
        .iter()
        .filter(|o| {
            o.kind == OptionKind::RejectOnce
                || (request.questions.is_empty() && o.kind == OptionKind::AllowOnce)
        })
        .collect()
}

fn simple_question(request: &PermissionView) -> Option<&QuestionView> {
    match request.questions.as_slice() {
        [q] if !q.secret && !q.multi_select && !q.options.is_empty() => Some(q),
        _ => None,
    }
}

/// The request the card shows: the newest pending one.
pub fn shown_request(session: &SessionView) -> Option<&PermissionView> {
    session.pending.last()
}

fn shown_question_request<'a>(snapshot: &'a Snapshot, session: &str) -> Option<&'a PermissionView> {
    let pending = shown_request(snapshot.sessions.iter().find(|s| s.id == session)?)?;
    (!pending.questions.is_empty()).then_some(pending)
}

/// The buttons of a request can be clicked only when nothing can turn the click into a
/// mistake: the view is the local hub's, the prompt field is not being typed in, the
/// request has been on screen for [`ARM_DELAY`], and no answer to it is in flight.
pub fn buttons_enabled(can_act: bool, prompt_focused: bool, armed: bool, answering: bool) -> bool {
    can_act && !prompt_focused && armed && !answering
}

/// "Stop" on a live session, "Dismiss" once it ended (stop then removes it).
pub fn stop_label(zh: bool, state: SessionState) -> &'static str {
    if ended(state) {
        pick(zh, "Dismiss", "移除")
    } else {
        pick(zh, "Stop", "停止")
    }
}

// ── State ──────────────────────────────────────────────────────────────────────────────

/// What a click on the card asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardAction {
    /// The card body: inert on click; the wheel moves the transcript.
    Body {
        session: String,
        rows: usize,
        columns: usize,
    },
    FocusPrompt(String),
    Respond {
        session: String,
        request_id: String,
        option_id: String,
        /// Pointer-down and pointer-up must belong to the same armed display.
        shown_since: Instant,
    },
    AnswerQuestion {
        session: String,
        request_id: String,
        question_id: String,
        label: String,
        shown_since: Instant,
    },
    CopyAnswerCommand(String),
    Interrupt(String),
    Stop(String),
    /// Back to the newest rows.
    Latest(String),
}

/// What an action sent to the hub was, to settle its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    Respond(Arc<str>),
    Prompt,
    Interrupt,
    Stop,
}

/// A request waiting to be sent to the hub off the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub session: String,
    pub job: Job,
    pub request: Request,
}

#[derive(Debug)]
pub struct Done {
    pub session: String,
    pub job: Job,
    pub result: Result<(), String>,
}

#[derive(Debug, Default)]
struct CardState {
    anchor: Option<Anchor>,
    prompt: RenameField,
    /// A prompt is on its way to the hub.
    prompt_busy: bool,
    /// Shared only with this send job, even if the provider reuses its request id.
    answering: Option<Arc<str>>,
    /// The last action's failure, shown inline.
    error: Option<String>,
}

/// Sends a request to the hub and waits for its answer. Replaceable so tests never touch a
/// real hub.
pub type Transport = fn(Request) -> Result<(), String>;

/// The local hub's socket, like the launch dialog uses.
fn local_hub(request: Request) -> Result<(), String> {
    crate::integrations::query(crate::api::Request::AgentSession(request))
        .map(|_| ())
        .map_err(|e| describe(&e.code, &e.message))
}

/// A failure in words an operator can act on.
pub fn describe(code: &str, message: &str) -> String {
    if code == "stale_epoch" {
        "The hub restarted since this card was drawn; wait for it to refresh. (stale_epoch)"
            .to_owned()
    } else {
        format!("{message} ({code})")
    }
}

/// What a card's buttons stand for. Any change (another request, another pane for a
/// pane-less session, the allow-once button appearing or going, the card moving or resizing)
/// restarts the arming delay, so a button never becomes clickable under a pointer that aimed
/// at something else.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    request_id: String,
    pane: u64,
    /// Whether the request was in the cut set (allow-once withheld) when tracked.
    cut: bool,
    rect: [i32; 4],
    since: Instant,
}

impl Shown {
    fn same_place(&self, other: &Shown) -> bool {
        self.request_id == other.request_id
            && self.pane == other.pane
            && self.cut == other.cut
            && self.rect == other.rect
    }
}

/// The cards of the active hub.
pub struct Cards {
    /// (hub, epoch, revision) of the snapshot last taken.
    seen: Option<(String, String, u64)>,
    snapshot: Option<Arc<Snapshot>>,
    can_act: bool,
    states: BTreeMap<String, CardState>,
    /// Per session: what its card shows and since when it has looked like that. The arming
    /// delay counts from here, not from when the request arrived.
    shown: BTreeMap<String, Shown>,
    /// Sessions whose card was painted on the previous frame.
    painted: BTreeSet<String>,
    /// Requests whose positive choices are withheld. A question stays here until a
    /// paint confirms that its text and buttons fit.
    cut: Mutex<BTreeSet<(String, String)>>,
    /// Keep the host ticking until it has painted the newly armed question hits.
    question_needs_repaint: Cell<bool>,
    focus: Option<String>,
    outbox: Vec<Outgoing>,
    done: (Sender<Done>, Receiver<Done>),
    pub transport: Transport,
}

impl Default for Cards {
    fn default() -> Self {
        Self {
            seen: None,
            snapshot: None,
            can_act: false,
            states: BTreeMap::new(),
            shown: BTreeMap::new(),
            painted: BTreeSet::new(),
            cut: Mutex::new(BTreeSet::new()),
            question_needs_repaint: Cell::new(false),
            focus: None,
            outbox: Vec::new(),
            done: channel(),
            transport: local_hub,
        }
    }
}

impl Cards {
    /// Take the snapshot of the active hub. A different hub or daemon epoch starts over;
    /// a connection that is down or a hub that is not the local one makes the view read-only.
    pub fn sync(&mut self, state: &GuiState, _now: Instant) {
        self.can_act =
            state.active_hub == LOCAL_HUB && state.connection == ConnectionState::Connected;
        let Some(snapshot) = state.agent_sessions.as_ref() else {
            self.reset();
            return;
        };
        let key = (
            state.active_hub.clone(),
            snapshot.daemon_epoch.clone(),
            snapshot.revision,
        );
        let same_epoch = self
            .seen
            .as_ref()
            .is_some_and(|(hub, epoch, _)| *hub == key.0 && *epoch == key.1);
        if !same_epoch {
            self.reset();
        }
        if self
            .snapshot
            .as_ref()
            .is_none_or(|previous| !Arc::ptr_eq(previous, snapshot))
        {
            // A provider may replace a pending question while reusing its request id.
            // Invalidate old hits even between sync and the next layout/paint.
            self.shown.retain(|id, _| {
                self.snapshot
                    .as_deref()
                    .and_then(|s| shown_question_request(s, id))
                    == shown_question_request(snapshot, id)
            });
            self.seen = Some(key);
            self.snapshot = Some(snapshot.clone());
            self.settle(snapshot);
        }
        if !self.can_act {
            self.focus = None;
        }
    }

    fn reset(&mut self) {
        if self.seen.is_some() {
            // Old hub jobs can finish after the next epoch has reused the same ids.
            self.done = channel();
        }
        self.seen = None;
        self.snapshot = None;
        self.states.clear();
        self.shown.clear();
        self.painted.clear();
        self.cut_set().clear();
        self.question_needs_repaint.set(false);
        self.focus = None;
        self.outbox.clear();
    }

    /// Follow the snapshot: forget what is gone, note when a request first appeared.
    fn settle(&mut self, snapshot: &Snapshot) {
        self.states
            .retain(|id, _| snapshot.sessions.iter().any(|s| s.id == *id));
        if self
            .focus
            .as_ref()
            .is_some_and(|id| !snapshot.sessions.iter().any(|s| s.id == *id))
        {
            self.focus = None;
        }
        for (id, card) in &mut self.states {
            if let Some(answering) = &card.answering
                && !snapshot
                    .sessions
                    .iter()
                    .filter(|s| s.id == *id)
                    .any(|s| s.pending.iter().any(|p| p.request_id == answering.as_ref()))
            {
                card.answering = None;
            }
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_deref()
    }

    pub fn epoch(&self) -> Option<&str> {
        self.snapshot.as_deref().map(|s| s.daemon_epoch.as_str())
    }

    pub fn can_act(&self) -> bool {
        self.can_act
    }

    fn session(&self, id: &str) -> Option<&SessionView> {
        self.snapshot
            .as_deref()?
            .sessions
            .iter()
            .find(|s| s.id == id)
    }

    fn card(&self, id: &str) -> Option<&CardState> {
        self.states.get(id)
    }

    fn card_mut(&mut self, id: &str) -> &mut CardState {
        self.states.entry(id.to_owned()).or_default()
    }

    /// Whether the request has been on screen long enough to answer.
    pub fn armed(&self, session: &str, request_id: &str, now: Instant) -> bool {
        // Painting updates the cut set after `track`; a frame where it changed (allow-once
        // appearing or going) is not armed either.
        let cut_now = self
            .cut_set()
            .contains(&(session.to_owned(), request_id.to_owned()));
        self.shown.get(session).is_some_and(|shown| {
            shown.request_id == request_id
                && shown.cut == cut_now
                && now.saturating_duration_since(shown.since) >= ARM_DELAY
        })
    }

    fn cut_set(&self) -> std::sync::MutexGuard<'_, BTreeSet<(String, String)>> {
        self.cut.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Note which request each painted card shows. The arming delay restarts whenever the
    /// shown request changes (another one took its place under the same buttons), the card
    /// was not painted on the previous frame (a tab switch, a pill becoming a card), or the
    /// card moved, resized, changed pane or gained/lost its allow-once button ([`Shown`]).
    /// Call once per frame before painting, with the same frames.
    pub fn track(&mut self, frames: &[(u64, [f32; 4])], focused: Option<u64>, now: Instant) {
        let visible: Vec<u64> = frames.iter().map(|(id, _)| *id).collect();
        let mut painted = BTreeSet::new();
        let mut shown = BTreeMap::new();
        if let Some(snapshot) = self.snapshot.clone() {
            for (pane, session) in newest_per_pane(&snapshot.sessions, &visible, focused) {
                let Some(rect) = frames
                    .iter()
                    .find(|(id, _)| *id == pane)
                    .and_then(|(_, frame)| card_rect(*frame))
                else {
                    continue;
                };
                painted.insert(session.id.clone());
                let Some(request) = shown_request(session) else {
                    continue;
                };
                let rect = rect.map(|v| v.round() as i32);
                let key = (session.id.clone(), request.request_id.clone());
                let mut cut = self.cut_set();
                if !request.questions.is_empty()
                    && !self.shown.get(&session.id).is_some_and(|s| {
                        s.request_id == request.request_id && s.pane == pane && s.rect == rect
                    })
                {
                    // A question starts withheld until painting measures its actual rows and buttons.
                    cut.insert(key.clone());
                }
                let now_shown = Shown {
                    request_id: request.request_id.clone(),
                    pane,
                    cut: cut.contains(&key),
                    rect,
                    since: now,
                };
                let kept = self
                    .painted
                    .contains(&session.id)
                    .then(|| self.shown.get(&session.id))
                    .flatten()
                    .filter(|before| before.same_place(&now_shown))
                    .cloned();
                shown.insert(session.id.clone(), kept.unwrap_or(now_shown));
            }
        }
        self.shown = shown;
        self.painted = painted;
    }

    /// A shown request is still waiting for its buttons to arm, so the window must tick.
    pub fn arming_pending(&self, now: Instant) -> bool {
        self.question_needs_repaint.get()
            || self
                .shown
                .values()
                .any(|shown| now.saturating_duration_since(shown.since) < ARM_DELAY)
    }

    // ── Prompt field focus ─────────────────────────────────────────────────────────────

    /// Keys go to the prompt field.
    pub fn typing(&self) -> bool {
        self.focus.is_some()
    }

    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Focus the field of a session whose prompt can be typed.
    pub fn focus(&mut self, session: &str) {
        let usable = self.can_act && self.session(session).is_some_and(|s| !ended(s.state));
        if usable {
            self.focus = Some(session.to_owned());
        }
    }

    /// Leave the prompt field; true if it had focus.
    pub fn blur(&mut self) -> bool {
        if let Some(id) = self.focus.take() {
            self.card_mut(&id).prompt.preedit.clear();
            true
        } else {
            false
        }
    }

    pub fn field_mut(&mut self) -> Option<&mut RenameField> {
        let id = self.focus.clone()?;
        Some(&mut self.card_mut(&id).prompt)
    }

    // ── Scrolling ──────────────────────────────────────────────────────────────────────

    /// Move a session's transcript by `delta` rows (positive shows older text).
    pub fn scroll(&mut self, session: &str, rows: usize, columns: usize, delta: i32) -> bool {
        let Some(view) = self.session(session) else {
            return false;
        };
        let lines = transcript_lines(&view.entries, view.truncated, columns, false);
        let before = self.card(session).and_then(|c| c.anchor);
        let after = scrolled(&lines, rows, before, delta);
        self.card_mut(session).anchor = after;
        before != after
    }

    pub fn jump_latest(&mut self, session: &str) {
        self.card_mut(session).anchor = None;
    }

    // ── Actions ────────────────────────────────────────────────────────────────────────

    fn queue(&mut self, session: &str, job: Job, request: Request) {
        self.card_mut(session).error = None;
        self.outbox.push(Outgoing {
            session: session.to_owned(),
            job,
            request,
        });
    }

    /// Answer a permission request with one of its once-options. Refused (false) unless the
    /// request is still pending exactly as shown, the option is a once-option of it, and the
    /// buttons are enabled right now.
    pub fn answer(
        &mut self,
        session: &str,
        request_id: &str,
        option_id: &str,
        now: Instant,
    ) -> bool {
        self.respond(session, request_id, now, |p, cut| {
            answer_options(p)
                .iter()
                .any(|o| o.id == option_id && !(cut && o.kind == OptionKind::AllowOnce))
                .then(|| RespondDecision::Select {
                    option_id: option_id.to_owned(),
                })
        })
    }

    pub fn answer_question(
        &mut self,
        session: &str,
        request_id: &str,
        question_id: &str,
        label: &str,
        now: Instant,
    ) -> bool {
        self.respond(session, request_id, now, |p, cut| {
            let q = simple_question(p)?;
            (!cut && q.id == question_id && q.options.iter().any(|o| o.label == label)).then(|| {
                RespondDecision::Answer {
                    answers: BTreeMap::from([(q.id.clone(), vec![label.to_owned()])]),
                }
            })
        })
    }

    fn respond(
        &mut self,
        session: &str,
        request_id: &str,
        now: Instant,
        decide: impl FnOnce(&PermissionView, bool) -> Option<RespondDecision>,
    ) -> bool {
        let Some(pending) = self.session(session).and_then(shown_request) else {
            return false;
        };
        let answering = self.card(session).is_some_and(|c| c.answering.is_some());
        let enabled = buttons_enabled(
            self.can_act,
            self.focus.is_some(),
            self.armed(session, request_id, now),
            answering,
        );
        if pending.request_id != request_id || !enabled {
            return false;
        }
        let cut = self
            .cut_set()
            .contains(&(session.to_owned(), request_id.to_owned()));
        let Some(decision) = decide(pending, cut) else {
            return false;
        };
        let Some(epoch) = self.epoch().map(str::to_owned) else {
            return false;
        };
        let in_flight: Arc<str> = request_id.into();
        self.card_mut(session).answering = Some(in_flight.clone());
        self.queue(
            session,
            Job::Respond(in_flight),
            Request::Respond {
                session: session.to_owned(),
                request_id: request_id.to_owned(),
                decision,
                epoch: Some(epoch),
            },
        );
        true
    }

    /// Send the focused session's prompt text.
    pub fn submit_prompt(&mut self) -> bool {
        let Some(session) = self.focus.clone() else {
            return false;
        };
        let Some(epoch) = self.epoch().map(str::to_owned) else {
            return false;
        };
        let card = self.card_mut(&session);
        let text = card.prompt.text.trim().to_owned();
        if text.is_empty() || card.prompt_busy || !card.prompt.preedit.is_empty() || !self.can_act {
            return false;
        }
        self.card_mut(&session).prompt_busy = true;
        self.queue(
            &session,
            Job::Prompt,
            Request::Prompt {
                session: session.clone(),
                text,
                epoch: Some(epoch),
            },
        );
        true
    }

    pub fn interrupt(&mut self, session: &str) -> bool {
        let Some(epoch) = self.epoch().map(str::to_owned) else {
            return false;
        };
        let allowed = self.can_act && self.session(session).is_some_and(|s| s.can_interrupt);
        if !allowed {
            return false;
        }
        self.queue(
            session,
            Job::Interrupt,
            Request::Interrupt {
                session: session.to_owned(),
                epoch: Some(epoch),
            },
        );
        true
    }

    /// Stop a live session, or remove an ended one.
    pub fn stop(&mut self, session: &str) -> bool {
        let Some(epoch) = self.epoch().map(str::to_owned) else {
            return false;
        };
        if !self.can_act || self.session(session).is_none() {
            return false;
        }
        self.queue(
            session,
            Job::Stop,
            Request::Stop {
                session: session.to_owned(),
                epoch: Some(epoch),
            },
        );
        true
    }

    pub fn take_outbox(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.outbox)
    }

    pub fn done_sender(&self) -> Sender<Done> {
        self.done.0.clone()
    }

    /// Settle answers that came back. True if anything on screen changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(done) = self.done.1.try_recv() {
            self.finish(done);
            changed = true;
        }
        changed
    }

    fn finish(&mut self, done: Done) {
        let Some(card) = self.states.get_mut(&done.session) else {
            return;
        };
        match &done.job {
            Job::Respond(id)
                if !card
                    .answering
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, id)) =>
            {
                return;
            }
            Job::Respond(_) => card.answering = None,
            Job::Prompt => card.prompt_busy = false,
            Job::Interrupt | Job::Stop => {}
        }
        match done.result {
            Ok(()) => {
                if done.job == Job::Prompt {
                    card.prompt.text.clear();
                    card.prompt.caret = 0;
                    card.anchor = None;
                }
            }
            Err(message) => card.error = Some(message),
        }
    }
}

/// Run queued requests off the UI thread; each answer wakes the window through `wake`.
pub fn dispatch(
    outbox: Vec<Outgoing>,
    transport: Transport,
    done: &Sender<Done>,
    wake: impl Fn() + Send + Clone + 'static,
) {
    for out in outbox {
        let done = done.clone();
        let wake = wake.clone();
        std::thread::spawn(move || {
            let result = transport(out.request);
            let _ = done.send(Done {
                session: out.session,
                job: out.job,
                result,
            });
            wake();
        });
    }
}

// ── Layout ─────────────────────────────────────────────────────────────────────────────

/// The card's rectangle within a pane frame, bottom right; `None` when the pane is too small.
pub fn card_rect([x, y, w, h]: [f32; 4]) -> Option<[f32; 4]> {
    let width = CARD_W.min(w - 2.0 * INSET);
    let height = CARD_H.min(h - TOP - INSET);
    (width >= MIN_W && height >= MIN_H).then_some([
        x + w - INSET - width,
        y + h - INSET - height,
        width,
        height,
    ])
}

/// What the card has to make room for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    pub notice: bool,
    /// Error lines (last error, action failure): 0..=2.
    pub errors: usize,
    /// Detail rows of the shown permission request, when there is one.
    pub pending: Option<usize>,
    pub prompt: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingLayout {
    pub rect: [f32; 4],
    pub title: [f32; 4],
    pub summary: [f32; 4],
    pub detail: [f32; 4],
    pub detail_rows: usize,
    pub hint: [f32; 4],
    pub buttons: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub header: [f32; 4],
    pub meta: [f32; 4],
    pub notice: Option<[f32; 4]>,
    pub errors: Vec<[f32; 4]>,
    pub transcript: [f32; 4],
    pub rows: usize,
    pub pending: Option<PendingLayout>,
    pub prompt: Option<[f32; 4]>,
}

fn pending_height(detail_rows: usize) -> f32 {
    2.0 * 6.0 + (3 + detail_rows) as f32 * LINE_H + GAP + BUTTON_H
}

/// Pure geometry of the card; every rectangle lies inside `card` and none overlap.
pub fn layout(card: [f32; 4], needs: &Needs) -> Layout {
    let [x, y, w, h] = card;
    let (left, width) = (x + PAD, w - 2.0 * PAD);
    let mut top = y;
    let header = [x, top, w, HEADER_H];
    top += HEADER_H;
    let meta = [left, top, width, META_H];
    top += META_H;
    let notice = needs.notice.then(|| {
        let rect = [left, top, width, LINE_H + 2.0];
        top += LINE_H + 2.0;
        rect
    });
    let errors = (0..needs.errors)
        .map(|_| {
            let rect = [left, top, width, LINE_H];
            top += LINE_H;
            rect
        })
        .collect();
    let mut bottom = y + h - PAD;
    let prompt = needs.prompt.then(|| {
        bottom -= PROMPT_H;
        let rect = [left, bottom, width, PROMPT_H];
        bottom -= GAP;
        rect
    });
    let pending = needs.pending.map(|wanted| {
        let mut detail_rows = wanted;
        while detail_rows > 0
            && bottom - pending_height(detail_rows) - top < MIN_TRANSCRIPT_ROWS as f32 * LINE_H
        {
            detail_rows -= 1;
        }
        let height = pending_height(detail_rows);
        let rect = [left, bottom - height, width, height];
        bottom = rect[1] - GAP;
        let inner = [rect[0] + 6.0, rect[2] - 12.0];
        let mut row = rect[1] + 6.0;
        let mut next = |rows: f32| {
            let r = [inner[0], row, inner[1], rows * LINE_H];
            row += rows * LINE_H;
            r
        };
        let title = next(1.0);
        let summary = next(1.0);
        let detail = next(detail_rows as f32);
        let hint = next(1.0);
        PendingLayout {
            rect,
            title,
            summary,
            detail,
            detail_rows,
            hint,
            buttons: [
                inner[0],
                rect[1] + height - 6.0 - BUTTON_H,
                inner[1],
                BUTTON_H,
            ],
        }
    });
    let room = (bottom - top).max(0.0);
    Layout {
        header,
        meta,
        notice,
        errors,
        transcript: [left, top, width, room],
        rows: (room / LINE_H).floor() as usize,
        pending,
        prompt,
    }
}

// ── Painting ───────────────────────────────────────────────────────────────────────────

fn state_word(zh: bool, state: SessionState) -> &'static str {
    match state {
        SessionState::Starting => pick(zh, "starting", "啟動中"),
        SessionState::Idle => pick(zh, "idle", "閒置"),
        SessionState::Working => pick(zh, "working", "執行中"),
        SessionState::Blocked => pick(zh, "needs approval", "等待許可"),
        SessionState::Exited => pick(zh, "exited", "已結束"),
        SessionState::Failed => pick(zh, "failed", "失敗"),
    }
}

pub fn provider_badge(provider: &str) -> String {
    match provider {
        "claude" => "CL".into(),
        "codex" => "CX".into(),
        "agy" => "AG".into(),
        "gemini" => "GM".into(),
        other => other.chars().take(2).collect::<String>().to_uppercase(),
    }
}

/// Mono text columns that fit `width`.
fn columns_for(canvas: &mut Canvas<'_>, width: f32) -> usize {
    let cell = canvas
        .painter
        .measure("M", TextSpec::mono(TINY_SIZE + 1.0))
        .width
        .max(1.0);
    ((width / cell).floor() as usize).max(2)
}

fn tone_color(canvas: &Canvas<'_>, tone: Tone) -> acme_theme::ThemeColor {
    let c = canvas.theme.colors;
    match tone {
        Tone::Normal => c.foreground,
        Tone::Muted => c.muted_foreground,
        Tone::User => c.primary,
        Tone::Tool => c.muted_foreground,
        Tone::Warning => c.warning,
        Tone::Danger => c.danger,
    }
}

/// A button that does nothing while `action` is `None`: dimmed, and its hit is inert.
fn soft_button(
    canvas: &mut Canvas<'_>,
    rect: [f32; 4],
    text: &str,
    action: Option<UiAction>,
    inert: UiAction,
) {
    match action {
        Some(action) => canvas.button(rect, text, ButtonKind::Metal, action),
        None => {
            let c = canvas.theme.colors;
            canvas.panel(
                rect,
                c.muted,
                c.border.with_alpha(0.4),
                canvas.theme.radii.md.min(rect[3] / 2.0),
            );
            canvas.label_centered(
                rect,
                text,
                TextSpec::ui(super::canvas::UI_SIZE),
                c.muted_foreground.with_alpha(0.55),
            );
            canvas.hit(rect, inert);
        }
    }
}

struct Ctx<'a> {
    cards: &'a Cards,
    can_act: bool,
    now: Instant,
}

/// A question preview is projected solely from the question metadata. The provider's
/// raw tool input and summary can contain answers and never belong in this block.
struct RequestBody<'a> {
    summary: String,
    rows: Vec<String>,
    question_buttons: Option<(&'a QuestionView, Vec<f32>)>,
}

fn question_header(q: &QuestionView, zh: bool) -> String {
    if q.secret {
        format!("{} {}", pick(zh, "(secret)", "（機密）"), q.header)
    } else {
        q.header.clone()
    }
}

fn question_button_widths(
    canvas: &mut Canvas<'_>,
    request: &PermissionView,
    width: f32,
    summary: &str,
    rows: &[String],
) -> Option<Vec<f32>> {
    let q = simple_question(request)?;
    let spec = TextSpec::mono(TINY_SIZE + 1.0);
    if summary != q.header
        || q.question.chars().any(|c| c.is_control() && c != '\n')
        || rows.len() > MAX_DETAIL_ROWS
        || canvas
            .painter
            .fit_index(summary, spec.bold(), width)
            .is_some()
        || rows
            .iter()
            .any(|row| canvas.painter.fit_index(row, spec, width).is_some())
        || q.options
            .iter()
            .any(|o| o.label.chars().any(char::is_control))
    {
        return None;
    }
    let mut widths: Vec<_> = q
        .options
        .iter()
        .map(|o| &o.label)
        .chain(answer_options(request).into_iter().map(|o| &o.label))
        .map(|label| canvas.button_width(label, ButtonKind::Metal))
        .collect();
    let spare = width - GAP * (widths.len() - 1) as f32 - widths.iter().sum::<f32>();
    if spare < 0.0 {
        return None;
    }
    let extra = spare / widths.len() as f32;
    for width in &mut widths {
        *width += extra;
    }
    Some(widths)
}

fn request_body<'a>(
    canvas: &mut Canvas<'_>,
    request: &'a PermissionView,
    width: f32,
) -> RequestBody<'a> {
    let columns = columns_for(canvas, width);
    let Some(first) = request.questions.first() else {
        return RequestBody {
            summary: request.summary.clone(),
            rows: wrap(&request.detail, columns),
            question_buttons: None,
        };
    };
    let summary = clean(&question_header(first, canvas.zh)).replace('\n', " ");
    let mut rows = Vec::new();
    let mut question_buttons = None;
    for (index, q) in request.questions.iter().enumerate() {
        if index != 0 {
            rows.extend(wrap(&question_header(q, canvas.zh), columns));
        }
        rows.extend(wrap(&q.question, columns));
        if index == 0
            && let Some(widths) = question_button_widths(canvas, request, width, &summary, &rows)
        {
            question_buttons = Some((q, widths));
            break;
        }
        if !q.options.is_empty() {
            let labels = q
                .options
                .iter()
                .map(|o| o.label.as_str())
                .collect::<Vec<_>>()
                .join("   • ");
            rows.extend(wrap(&format!("• {labels}"), columns));
        }
        if rows.len() > MAX_DETAIL_ROWS {
            break;
        }
    }
    RequestBody {
        summary,
        rows,
        question_buttons,
    }
}

/// Paints the card and returns the IME rectangle when its prompt field has focus.
fn card(
    canvas: &mut Canvas<'_>,
    rect: [f32; 4],
    session: &SessionView,
    ctx: &Ctx<'_>,
) -> Option<[f32; 4]> {
    let c = canvas.theme.colors;
    let zh = canvas.zh;
    let id = session.id.as_str();
    let state = ctx.cards.card(id);
    let request = shown_request(session);
    let action_error = state.and_then(|s| s.error.as_deref());
    let errors = [
        session
            .last_error
            .as_deref()
            .filter(|_| session.state == SessionState::Failed),
        action_error,
    ];
    let error_rows = errors.iter().flatten().count();
    let body_width = rect[2] - 2.0 * PAD - 12.0;
    let request_body = request.map(|p| request_body(canvas, p, body_width));
    let needs = Needs {
        notice: !session.enforces_read_only,
        errors: error_rows,
        pending: request_body
            .as_ref()
            .map(|body| body.rows.len().clamp(1, MAX_DETAIL_ROWS)),
        prompt: true,
    };
    let lay = layout(rect, &needs);
    let accent = match session.state {
        SessionState::Blocked => c.warning,
        SessionState::Failed => c.danger,
        SessionState::Working => c.primary,
        SessionState::Idle | SessionState::Starting => c.success,
        SessionState::Exited => c.muted_foreground,
    };
    canvas.panel(
        rect,
        c.surface_overlay,
        accent.with_alpha(0.6),
        canvas.theme.radii.md,
    );
    let body = CardAction::Body {
        session: id.to_owned(),
        rows: lay.rows,
        columns: columns_for(canvas, lay.transcript[2]),
    };
    // Covers the card so clicks and the wheel never reach the terminal under it.
    canvas.hit(rect, UiAction::AgentSession(body.clone()));
    let inert = UiAction::AgentSession(body);
    paint::push_clip(canvas.scene, rect);

    // Header: badge, title, state chip, actions.
    let [hx, hy, hw, _] = lay.header;
    let mut right = hx + hw - 6.0;
    if ctx.can_act {
        let label = stop_label(zh, session.state);
        let w = canvas.button_width(label, ButtonKind::Metal).min(86.0);
        right -= w;
        canvas.button(
            [right, hy + 2.0, w, HEADER_H - 4.0],
            label,
            ButtonKind::Metal,
            UiAction::AgentSession(CardAction::Stop(id.to_owned())),
        );
        right -= 4.0;
        if session.can_interrupt {
            let label = pick(zh, "Interrupt", "中斷");
            let w = canvas.button_width(label, ButtonKind::Metal).min(96.0);
            right -= w;
            canvas.button(
                [right, hy + 2.0, w, HEADER_H - 4.0],
                label,
                ButtonKind::Metal,
                UiAction::AgentSession(CardAction::Interrupt(id.to_owned())),
            );
            right -= 4.0;
        }
    }
    let word = if request.is_some_and(|p| !p.questions.is_empty()) {
        pick(zh, "needs answer", "等待回答")
    } else {
        state_word(zh, session.state)
    };
    let chip_w = canvas.chip_width(word);
    right -= chip_w;
    canvas.chip([right, hy + 6.0, chip_w, 16.0], accent, word);
    let badge = [hx + 8.0, hy + 5.0, BADGE_W, 18.0];
    canvas.fill(badge, accent.with_alpha(0.16), canvas.theme.radii.sm);
    canvas.label_centered(
        badge,
        &provider_badge(&session.provider),
        TextSpec::ui(TINY_SIZE).bold(),
        accent,
    );
    let title_x = hx + 8.0 + BADGE_W + 6.0;
    let title = session
        .title
        .as_deref()
        .filter(|t| !t.is_empty())
        .unwrap_or(session.provider.as_str());
    canvas.label(
        [title_x, hy, (right - title_x - 4.0).max(0.0), HEADER_H],
        title,
        TextSpec::ui(SMALL_SIZE).bold(),
        c.foreground,
    );

    // Identity line: provider, model, working directory.
    let model = session.model.as_deref().unwrap_or("-");
    let mut meta = format!("{} · {model} · {}", session.provider, session.cwd);
    if !ctx.can_act {
        meta.push_str(" · ");
        meta.push_str(pick(zh, "read-only view", "唯讀檢視"));
    }
    canvas.label(
        lay.meta,
        &meta,
        TextSpec::mono(TINY_SIZE),
        c.muted_foreground,
    );
    if let Some(rect) = lay.notice {
        canvas.label(
            rect,
            pick(
                zh,
                "Read-only is NOT enforced: this agent may change files without asking.",
                "未強制唯讀：此代理可能不經詢問就修改檔案。",
            ),
            TextSpec::ui(TINY_SIZE + 1.0).bold(),
            c.danger,
        );
    }
    for (rect, text) in lay.errors.iter().zip(errors.iter().flatten()) {
        canvas.label(*rect, text, TextSpec::ui(TINY_SIZE + 1.0), c.danger);
    }

    // Transcript.
    let columns = columns_for(canvas, lay.transcript[2]);
    let lines = transcript_lines(&session.entries, session.truncated, columns, zh);
    let anchor = state.and_then(|s| s.anchor);
    let shown = window(&lines, lay.rows, anchor);
    let spec = TextSpec::mono(TINY_SIZE + 1.0);
    if lines.is_empty() {
        canvas.label(
            [
                lay.transcript[0],
                lay.transcript[1],
                lay.transcript[2],
                LINE_H,
            ],
            pick(zh, "Waiting for output…", "等待輸出…"),
            spec,
            c.muted_foreground,
        );
    }
    for (row, line) in lines[shown.clone()].iter().enumerate() {
        let color = tone_color(canvas, line.tone);
        canvas.label(
            [
                lay.transcript[0],
                lay.transcript[1] + row as f32 * LINE_H,
                lay.transcript[2],
                LINE_H,
            ],
            &line.text,
            spec,
            color,
        );
    }
    if shown.end < lines.len() && lay.rows > 0 {
        let label = pick(zh, "▼ latest", "▼ 最新");
        let w = canvas.button_width(label, ButtonKind::Ghost).min(90.0);
        canvas.button(
            [
                lay.transcript[0] + lay.transcript[2] - w,
                lay.transcript[1] + lay.transcript[3] - 20.0,
                w,
                20.0,
            ],
            label,
            ButtonKind::Metal,
            UiAction::AgentSession(CardAction::Latest(id.to_owned())),
        );
    }

    // The permission request.
    if let (Some(request), Some(body), Some(p)) = (request, request_body, &lay.pending) {
        paint_request(canvas, session, request, body, p, ctx, &inert);
    }

    // Prompt field.
    let mut ime = None;
    if let Some(field) = lay.prompt {
        ime = paint_prompt(canvas, session, field, ctx);
    }
    paint::pop_clip(canvas.scene);
    ime
}

fn paint_request(
    canvas: &mut Canvas<'_>,
    session: &SessionView,
    request: &PermissionView,
    body: RequestBody<'_>,
    p: &PendingLayout,
    ctx: &Ctx<'_>,
    inert: &UiAction,
) {
    let c = canvas.theme.colors;
    let zh = canvas.zh;
    let id = session.id.as_str();
    canvas.panel(
        p.rect,
        c.muted,
        c.warning.with_alpha(0.7),
        canvas.theme.radii.sm,
    );
    let queue = session.pending.len().saturating_sub(1);
    let mut title = match request.questions.len() {
        0 => format!("{} {}", pick(zh, "Permission:", "許可請求："), request.tool),
        1 => pick(zh, "Question:", "問題：").to_owned(),
        n if zh => format!("{n} 個問題："),
        n => format!("{n} questions:"),
    };
    if queue > 0 {
        title.push_str(&if zh {
            format!(" · 另有 {queue} 個等待")
        } else {
            format!(" · {queue} more waiting")
        });
    }
    canvas.label(
        p.summary,
        &body.summary,
        TextSpec::mono(TINY_SIZE + 1.0).bold(),
        c.foreground,
    );
    let rows = body.rows;
    let questions = !request.questions.is_empty();
    let question_buttons = body
        .question_buttons
        .filter(|_| rows.len() <= p.detail_rows);
    // Approving what cannot be read is refused: the user decides from the detail.
    let fits = if questions {
        question_buttons.is_some()
    } else {
        request.detail.trim().is_empty() || rows.len() <= p.detail_rows
    };
    let mut title_rect = p.title;
    if questions && !fits {
        let copy = pick(zh, "Copy command", "複製指令");
        let spec = TextSpec::ui(TINY_SIZE);
        let w = canvas.painter.measure(copy, spec).width.ceil();
        title_rect[2] -= w + GAP;
        let copy_rect = [p.title[0] + p.title[2] - w, p.title[1], w, p.title[3]];
        let command = answer_command(id, &request.request_id);
        canvas.label(copy_rect, copy, spec, c.info);
        canvas.hit(
            copy_rect,
            UiAction::AgentSession(CardAction::CopyAnswerCommand(command.clone())),
        );
        paint_terminal_hint(canvas, p.hint, command, ctx.can_act);
    }
    canvas.label(
        title_rect,
        &title,
        TextSpec::ui(SMALL_SIZE).bold(),
        c.warning,
    );
    {
        let mut cut = ctx.cards.cut_set();
        cut.retain(|(s, _)| s != id);
        if !fits {
            cut.insert((id.to_owned(), request.request_id.clone()));
        }
    }
    let rows = if questions {
        cap(rows, p.detail_rows)
    } else {
        rows
    };
    for (i, row) in rows.iter().take(p.detail_rows).enumerate() {
        canvas.label(
            [
                p.detail[0],
                p.detail[1] + i as f32 * LINE_H,
                p.detail[2],
                LINE_H,
            ],
            row,
            TextSpec::mono(TINY_SIZE + 1.0),
            c.muted_foreground,
        );
    }
    let armed = ctx.cards.armed(id, &request.request_id, ctx.now);
    if questions && ctx.can_act && !armed {
        ctx.cards.question_needs_repaint.set(true);
    }
    let focused = ctx.cards.focused().is_some();
    let answering = ctx.cards.card(id).is_some_and(|s| s.answering.is_some());
    let enabled = buttons_enabled(ctx.can_act, focused, armed, answering);
    let hint = if questions && !fits {
        ""
    } else if !ctx.can_act {
        pick(
            zh,
            "Read-only view: answer on the local hub.",
            "唯讀檢視：請在本機 hub 回應。",
        )
    } else if !fits {
        pick(
            zh,
            "Detail too long to show here: review with `crewdesk-hub agent-session read`, answer with `agent-session respond`.",
            "內容太長無法在此顯示：請用 `crewdesk-hub agent-session read` 檢視，並以 `agent-session respond` 回應。",
        )
    } else if focused {
        pick(
            zh,
            "Click outside the prompt field to answer.",
            "請先點選輸入框外側再回應。",
        )
    } else if answering {
        pick(zh, "Sending the answer…", "正在送出回應…")
    } else if !armed {
        pick(zh, "Buttons unlock in a moment…", "按鈕稍後啟用…")
    } else {
        ""
    };
    if !hint.is_empty() {
        canvas.label(p.hint, hint, TextSpec::ui(TINY_SIZE), c.muted_foreground);
    }
    let options: Vec<_> = answer_options(request)
        .into_iter()
        .filter(|o| fits || o.kind != OptionKind::AllowOnce)
        .collect();
    if options.is_empty() && question_buttons.is_none() {
        canvas.label(
            p.buttons,
            pick(
                zh,
                "No button is offered here; use `crewdesk-hub agent-session respond`.",
                "此處沒有可用按鈕；請用 `crewdesk-hub agent-session respond`。",
            ),
            TextSpec::ui(TINY_SIZE + 1.0),
            c.muted_foreground,
        );
        return;
    }
    let shown_since = ctx.cards.shown.get(id).map_or(ctx.now, |s| s.since);
    let mut x = p.buttons[0];
    let mut draw = |width: f32, label: &str, action: CardAction| {
        let rect = [x, p.buttons[1], width, p.buttons[3]];
        soft_button(
            canvas,
            rect,
            label,
            enabled.then_some(UiAction::AgentSession(action)),
            inert.clone(),
        );
        x += width + GAP;
    };
    let mut widths = if let Some((q, widths)) = question_buttons {
        let mut widths = widths.into_iter();
        for (option, w) in q.options.iter().zip(&mut widths) {
            draw(
                w,
                &option.label,
                CardAction::AnswerQuestion {
                    session: id.to_owned(),
                    request_id: request.request_id.clone(),
                    question_id: q.id.clone(),
                    label: option.label.clone(),
                    shown_since,
                },
            );
        }
        widths
    } else {
        let each =
            ((p.buttons[2] - GAP * (options.len() - 1) as f32) / options.len() as f32).max(0.0);
        vec![each; options.len()].into_iter()
    };
    for (option, w) in options.iter().zip(&mut widths) {
        draw(
            w,
            &option.label,
            CardAction::Respond {
                session: id.to_owned(),
                request_id: request.request_id.clone(),
                option_id: option.id.clone(),
                shown_since,
            },
        );
    }
}

/// The hub assigns the session id. Claude's request id, however, is provider-supplied.
fn answer_command(session: &str, request_id: &str) -> String {
    let id = if !request_id.is_empty()
        && request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        request_id.to_owned()
    } else {
        #[cfg(windows)]
        let escaped = {
            let mut escaped = String::new();
            for c in request_id.chars() {
                if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
                    escaped.push('\'');
                }
                escaped.push(c);
            }
            escaped
        };
        #[cfg(not(windows))]
        let escaped = request_id.replace('\'', "'\\''");
        format!("'{escaped}'")
    };
    if request_id.starts_with('-') {
        format!("crewdesk-hub agent-session respond --answer ID=VALUE -- {session} {id}")
    } else {
        format!("crewdesk-hub agent-session respond {session} {id} --answer ID=VALUE")
    }
}

fn paint_terminal_hint(canvas: &mut Canvas<'_>, rect: [f32; 4], command: String, local: bool) {
    let prefix = if local {
        pick(canvas.zh, "Answer in a terminal: ", "請在終端機回答：")
    } else {
        pick(
            canvas.zh,
            "On the session's hub: ",
            "請在此工作階段的 hub 回答：",
        )
    };
    let hint = format!("{prefix}{command}");
    let spec = TextSpec::ui(TINY_SIZE + 1.0);
    let (text, spec) = if canvas.painter.fit_index(&hint, spec, rect[2]).is_none() {
        (&hint, spec)
    } else {
        let size = [TINY_SIZE + 1.0, TINY_SIZE, TINY_SIZE - 1.0]
            .into_iter()
            .find(|size| {
                canvas
                    .painter
                    .fit_index(&command, TextSpec::ui(*size), rect[2])
                    .is_none()
            })
            .unwrap_or(TINY_SIZE);
        (&command, TextSpec::ui(size))
    };
    canvas.label(rect, text, spec, canvas.theme.colors.foreground);
    canvas.hit(
        rect,
        UiAction::AgentSession(CardAction::CopyAnswerCommand(command)),
    );
}

fn paint_prompt(
    canvas: &mut Canvas<'_>,
    session: &SessionView,
    field: [f32; 4],
    ctx: &Ctx<'_>,
) -> Option<[f32; 4]> {
    let c = canvas.theme.colors;
    let zh = canvas.zh;
    let id = session.id.as_str();
    if !ctx.can_act || ended(session.state) {
        let text = if ended(session.state) {
            pick(
                zh,
                "Session ended. Dismiss removes it.",
                "工作階段已結束，按「移除」清除。",
            )
        } else {
            pick(
                zh,
                "Read-only: prompts go through the local hub.",
                "唯讀：提示需透過本機 hub 送出。",
            )
        };
        canvas.label(
            field,
            text,
            TextSpec::ui(TINY_SIZE + 1.0),
            c.muted_foreground,
        );
        return None;
    }
    let focused = ctx.cards.focused() == Some(id);
    let state = ctx.cards.card(id);
    let edit = state.map(|s| s.prompt.clone()).unwrap_or_default();
    canvas.panel(
        field,
        c.input,
        if focused { c.ring } else { c.border },
        canvas.theme.radii.sm,
    );
    canvas.hit(
        field,
        UiAction::AgentSession(CardAction::FocusPrompt(id.to_owned())),
    );
    let inner = [
        field[0] + 8.0,
        field[1],
        (field[2] - 16.0).max(0.0),
        field[3],
    ];
    let spec = TextSpec::ui(super::canvas::UI_SIZE);
    if edit.text.is_empty() && edit.preedit.is_empty() && !focused {
        let hint = if state.is_some_and(|s| s.prompt_busy) {
            pick(zh, "Sending…", "送出中…")
        } else {
            pick(
                zh,
                "Message the agent… (Enter sends)",
                "傳訊息給代理…（Enter 送出）",
            )
        };
        canvas.label(inner, hint, spec, c.muted_foreground);
        return None;
    }
    let chars = edit.text.chars().count();
    let caret = edit.caret.min(chars);
    let before: String = edit.text.chars().take(caret).collect();
    let after: String = edit.text.chars().skip(caret).collect();
    let before_w = canvas.painter.measure(&before, spec).width;
    let preedit_w = canvas.painter.measure(&edit.preedit, spec).width;
    let caret_rel = before_w + preedit_w;
    let origin = inner[0] - (caret_rel - inner[2]).max(0.0);
    let line_h = canvas.painter.measure("Ag", spec).height;
    let text_y = field[1] + (field[3] - line_h) / 2.0;
    paint::push_clip(canvas.scene, inner);
    let ink = super::theme::to_color(c.foreground);
    let mut x = origin;
    x += canvas
        .painter
        .text(canvas.scene, &before, spec, (x, text_y), ink);
    if !edit.preedit.is_empty() {
        canvas
            .painter
            .text(canvas.scene, &edit.preedit, spec, (x, text_y), ink);
        canvas.fill(
            [x, text_y + line_h - 1.0, preedit_w, 1.0],
            c.foreground,
            0.0,
        );
    }
    x += preedit_w;
    canvas
        .painter
        .text(canvas.scene, &after, spec, (x, text_y), ink);
    paint::pop_clip(canvas.scene);
    focused.then(|| {
        let bar = [origin + caret_rel, field[1] + 6.0, 1.5, field[3] - 12.0];
        canvas.fill(bar, c.foreground, 0.0);
        bar
    })
}

/// Paints every visible pane's card. Returns the IME rectangle of a focused prompt field.
pub fn paint(
    canvas: &mut Canvas<'_>,
    cards: &Cards,
    state: &GuiState,
    frames: &[(u64, [f32; 4])],
    focused_pane: Option<u64>,
    now: Instant,
) -> Option<[f32; 4]> {
    cards.question_needs_repaint.set(false);
    let snapshot = cards.snapshot()?;
    if cards
        .seen
        .as_ref()
        .is_none_or(|(hub, _, _)| *hub != state.active_hub)
    {
        return None;
    }
    let visible: Vec<u64> = frames.iter().map(|(id, _)| *id).collect();
    let ctx = Ctx {
        cards,
        can_act: cards.can_act(),
        now,
    };
    let mut ime = None;
    for (pane, session) in newest_per_pane(&snapshot.sessions, &visible, focused_pane) {
        let Some((_, frame)) = frames.iter().find(|(id, _)| *id == pane) else {
            continue;
        };
        match card_rect(*frame) {
            Some(rect) => ime = card(canvas, rect, session, &ctx).or(ime),
            None => pill(canvas, *frame, session),
        }
    }
    ime
}

/// A pane too small for a card shows what the agent is doing, nothing more.
fn pill(canvas: &mut Canvas<'_>, [x, y, w, h]: [f32; 4], session: &SessionView) {
    let c = canvas.theme.colors;
    let rect = [
        x + (w - PILL_W - INSET).max(0.0),
        y + (h - PILL_H - INSET).max(0.0),
        PILL_W.min(w),
        PILL_H,
    ];
    let color = match session.state {
        SessionState::Blocked => c.warning,
        SessionState::Failed => c.danger,
        _ => c.primary,
    };
    let text = format!(
        "{} · {}",
        provider_badge(&session.provider),
        state_word(canvas.zh, session.state)
    );
    canvas.chip(rect, color, &text);
    canvas.hit(
        rect,
        UiAction::AgentSession(CardAction::Body {
            session: session.id.clone(),
            rows: 0,
            columns: 2,
        }),
    );
}

#[cfg(test)]
#[path = "agent_session_float_tests.rs"]
mod tests;
