//! One session's record and the pure reducer that turns codec events into its state,
//! transcript and pending permission requests. No IO and no locks: the pump and the handlers
//! call these under the hub lock.
use super::Approval;
use super::pump::Queued;
use super::text::{append_capped, cap_bytes, field, line, text};
use crewdesk_agent_protocol::transport::Killer;
use crewdesk_agent_protocol::{
    Decision, Event, PermissionKind, PermissionRequest, Provider, Question, ToolStatus,
    TurnOutcome, Usage,
};
use crewdesk_proto::agent_session::{
    Entry, EntryKind, MAX_DETAIL_BYTES, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_LABEL_CHARS,
    MAX_OPTION_ID_BYTES, MAX_OPTIONS, MAX_PENDING, MAX_SESSION_BYTES, MAX_TITLE_CHARS, OptionKind,
    OptionView, PermissionView, QuestionOptionView, QuestionView, SessionState, SessionView,
    UsageView,
};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// Streams that have not received their complete message yet, per session.
const MAX_PARTIALS: usize = 8;

pub(super) fn is_terminal(state: SessionState) -> bool {
    matches!(state, SessionState::Exited | SessionState::Failed)
}

pub(super) fn state_name(state: SessionState) -> &'static str {
    match state {
        SessionState::Starting => "starting",
        SessionState::Idle => "idle",
        SessionState::Working => "working",
        SessionState::Blocked => "blocked",
        SessionState::Exited => "exited",
        SessionState::Failed => "failed",
    }
}

pub(super) fn session_name(id: u64) -> String {
    format!("s{id}")
}

/// The pump's handles, owned by the record so handlers and teardown can reach the agent.
pub(super) struct Control {
    /// Commands for the pump; `None` once the pump has finished.
    pub(super) commands: Option<Sender<Queued>>,
    /// Set once the agent process exists.
    pub(super) killer: Option<Killer>,
    /// Tells the pump to end the agent and stop.
    pub(super) stop: Arc<AtomicBool>,
}

/// What the codec reports right now; read by the pump outside the lock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Flags {
    pub(super) ready: bool,
    pub(super) running: bool,
    /// A first prompt waits for the handshake: stay `starting` until it is sent, so a
    /// waiter never sees the idle between handshake and first turn.
    pub(super) hold_idle: bool,
}

/// Side effects the pump must perform after a reducer call (outside the lock).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Effects {
    /// Permission requests to deny right away (over `MAX_PENDING`, or unusable ids).
    pub(super) deny: Vec<String>,
}

pub(super) struct PendingPermission {
    pub(super) request_id: String,
    tool: String,
    summary: String,
    detail: String,
    pub(super) options: Vec<OptionView>,
    pub(super) questions: Vec<Question>,
}

impl PendingPermission {
    fn view(&self) -> PermissionView {
        PermissionView {
            request_id: self.request_id.clone(),
            tool: self.tool.clone(),
            summary: self.summary.clone(),
            detail: self.detail.clone(),
            options: self.options.clone(),
            questions: self
                .questions
                .iter()
                .map(|q| QuestionView {
                    id: q.id.clone(),
                    header: q.header.clone(),
                    question: q.question.clone(),
                    multi_select: q.multi_select,
                    allow_other: q.allow_other,
                    secret: q.secret,
                    options: q
                        .options
                        .iter()
                        .map(|o| QuestionOptionView {
                            label: o.label.clone(),
                            description: o.description.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

pub(super) struct Record {
    pub(super) id: u64,
    pub(super) provider: Provider,
    pub(super) pane: Option<usize>,
    pub(super) cwd: String,
    pub(super) approval: Approval,
    pub(super) enforces_read_only: bool,
    steer_supported: bool,
    interrupt_supported: bool,
    pub(super) model: Option<String>,
    title: Option<String>,
    session_id: Option<String>,
    pub(super) state: SessionState,
    entries: VecDeque<Entry>,
    entry_bytes: usize,
    truncated: bool,
    next_seq: u64,
    partials: Vec<(EntryKind, Option<String>, u64)>,
    pub(super) pending: Vec<PendingPermission>,
    usage: Option<UsageView>,
    pub(super) last_error: Option<String>,
    turn_id: Option<String>,
    can_steer: bool,
    can_interrupt: bool,
    ended_journaled: bool,
    /// Journal events not yet written to the hub event log: (kind, data).
    pub(super) journal: Vec<(&'static str, Value)>,
    pub(super) control: Control,
}

pub(super) struct NewRecord {
    pub(super) id: u64,
    pub(super) provider: Provider,
    pub(super) pane: Option<usize>,
    pub(super) cwd: String,
    pub(super) approval: Approval,
    pub(super) model: Option<String>,
    pub(super) enforces_read_only: bool,
    pub(super) steer_supported: bool,
    pub(super) interrupt_supported: bool,
    pub(super) commands: Option<Sender<Queued>>,
    pub(super) stop: Arc<AtomicBool>,
}

impl Record {
    pub(super) fn new(n: NewRecord) -> Self {
        let mut record = Self {
            id: n.id,
            provider: n.provider,
            pane: n.pane,
            cwd: field(&n.cwd),
            approval: n.approval,
            enforces_read_only: n.enforces_read_only,
            steer_supported: n.steer_supported,
            interrupt_supported: n.interrupt_supported,
            model: n.model.map(|m| field(&m)),
            title: None,
            session_id: None,
            state: SessionState::Starting,
            entries: VecDeque::new(),
            entry_bytes: 0,
            truncated: false,
            next_seq: 1,
            partials: Vec::new(),
            pending: Vec::new(),
            usage: None,
            last_error: None,
            turn_id: None,
            can_steer: false,
            can_interrupt: false,
            ended_journaled: false,
            journal: Vec::new(),
            control: Control {
                commands: n.commands,
                killer: None,
                stop: n.stop,
            },
        };
        record.journal.push((
            "agent_session.started",
            json!({
                "session": session_name(n.id),
                "provider": n.provider.name(),
                "pane": n.pane.map(crate::api::pane_id_str),
            }),
        ));
        record
    }

    pub(super) fn name(&self) -> String {
        session_name(self.id)
    }

    pub(super) fn set_state(&mut self, state: SessionState) {
        if self.state == state || is_terminal(self.state) {
            return;
        }
        self.state = state;
        self.journal.push((
            "agent_session.state",
            json!({"session": self.name(), "state": state_name(state)}),
        ));
        if is_terminal(state) {
            self.close_partials();
            for p in &self.pending {
                set_entry_status(&mut self.entries, &p.request_id, "expired");
            }
            self.pending.clear();
            self.turn_id = None;
            self.can_steer = false;
            self.can_interrupt = false;
            if !self.ended_journaled {
                self.ended_journaled = true;
                self.journal.push((
                    "agent_session.ended",
                    json!({"session": self.name(), "state": state_name(state)}),
                ));
            }
        }
    }

    /// Stop from outside the pump (`stop`, a closed pane, hub shutdown): fire the killer and
    /// mark the session. Never blocks.
    pub(super) fn end(&mut self, state: SessionState) {
        self.control.stop.store(true, Ordering::Release);
        if let Some(killer) = &self.control.killer {
            killer.kill();
        }
        self.set_state(state);
    }

    /// Recompute what depends on the codec; true when a viewer would see a change.
    pub(super) fn refresh(&mut self, flags: Flags) -> bool {
        let before = (self.state, self.can_steer, self.can_interrupt);
        if self.state == SessionState::Starting && flags.ready && !flags.hold_idle {
            self.set_state(SessionState::Idle);
        }
        let live = !is_terminal(self.state);
        // Codex needs the running turn's id for both; the others accept them at any time.
        let id_known = self.provider != Provider::Codex || self.turn_id.is_some();
        self.can_steer = live && self.steer_supported && flags.running && id_known;
        self.can_interrupt = live && self.interrupt_supported && flags.running && id_known;
        before != (self.state, self.can_steer, self.can_interrupt)
    }

    /// A prompt (or steer) the pump wrote to the agent.
    pub(super) fn user_prompt(&mut self, raw: &str, steer: bool) {
        self.push(Entry {
            seq: 0,
            kind: EntryKind::User,
            ref_id: None,
            name: None,
            text: text(raw, MAX_ENTRY_BYTES),
            status: steer.then(|| "steer".to_owned()),
            partial: false,
        });
        if !steer {
            self.set_state(if self.pending.is_empty() {
                SessionState::Working
            } else {
                SessionState::Blocked
            });
        }
    }

    /// The pump answered `request_id`; `decision` is the journal label.
    pub(super) fn answered(&mut self, request_id: &str, label: &str, decision: &Decision) {
        let mut data = json!({"session": self.name(), "request_id": request_id, "decision": label});
        set_entry_status(&mut self.entries, request_id, label);
        if let Some(index) = self.pending.iter().position(|p| p.request_id == request_id) {
            let pending = self.pending.remove(index);
            if let Decision::Answer { answers } = decision {
                let lines = pending
                    .questions
                    .iter()
                    .map(|q| {
                        let header = if q.header.is_empty() {
                            &q.id
                        } else {
                            &q.header
                        };
                        let value = if q.secret {
                            "(hidden)".into()
                        } else {
                            answers[&q.id].join(", ")
                        };
                        format!("{header}: {value}")
                    })
                    .collect::<Vec<_>>();
                let body = text(&lines.join("\n"), MAX_ENTRY_BYTES);
                data["text"] = json!(body);
                self.push(Entry {
                    seq: 0,
                    kind: EntryKind::Permission,
                    ref_id: Some(request_id.into()),
                    name: Some(pending.tool),
                    text: body,
                    status: Some(label.into()),
                    partial: false,
                });
            }
        }
        self.journal
            .push(("agent_session.permission_answered", data));
        self.unblock();
    }

    pub(super) fn notice(&mut self, kind: EntryKind, message: &str) {
        self.push(Entry {
            seq: 0,
            kind,
            ref_id: None,
            name: None,
            text: text(message, MAX_ENTRY_BYTES),
            status: None,
            partial: false,
        });
    }

    fn unblock(&mut self) {
        if self.pending.is_empty() && self.state == SessionState::Blocked {
            self.set_state(SessionState::Working);
        }
    }

    /// Apply one codec event. `eof`: the batch came with the end of the agent's output, so a
    /// fatal error there describes the exit rather than failing a live session.
    pub(super) fn apply(&mut self, event: Event, eof: bool, effects: &mut Effects) -> bool {
        if is_terminal(self.state) {
            return false;
        }
        match event {
            Event::SessionStarted { session_id, model } => {
                self.session_id = Some(field(&session_id));
                if let Some(model) = model {
                    self.model = Some(field(&model));
                }
            }
            Event::TurnStarted { turn_id } => {
                self.turn_id = turn_id.map(|t| field(&t));
                self.set_state(if self.pending.is_empty() {
                    SessionState::Working
                } else {
                    SessionState::Blocked
                });
            }
            Event::AssistantText {
                item_id,
                text,
                delta,
            } => self.stream(EntryKind::Assistant, item_id, &text, delta),
            Event::Reasoning {
                item_id,
                text,
                delta,
            } => self.stream(EntryKind::Reasoning, item_id, &text, delta),
            Event::ToolCall {
                call_id,
                name,
                summary,
                input: _,
            } => self.add(Entry {
                seq: 0,
                kind: EntryKind::Tool,
                ref_id: Some(field(&call_id)),
                name: Some(line(&name, MAX_LABEL_CHARS)),
                text: text(&summary, MAX_ENTRY_BYTES),
                status: None,
                partial: false,
            }),
            Event::ToolResult {
                call_id,
                status,
                output,
            } => self.add(Entry {
                seq: 0,
                kind: EntryKind::ToolResult,
                ref_id: Some(field(&call_id)),
                name: None,
                text: output
                    .map(|o| text(&o, MAX_ENTRY_BYTES))
                    .unwrap_or_default(),
                status: Some(tool_status(status).to_owned()),
                partial: false,
            }),
            Event::PermissionRequest(request) => self.permission(request, effects),
            Event::PermissionResolved { request_id } => {
                if self.pending.iter().any(|p| p.request_id == request_id) {
                    self.pending.retain(|p| p.request_id != request_id);
                    set_entry_status(&mut self.entries, &request_id, "withdrawn");
                    self.unblock();
                }
            }
            Event::TurnCompleted {
                turn_id: _,
                outcome,
                usage,
            } => self.turn_completed(outcome, usage, eof),
            Event::Error { message, fatal } => {
                self.notice(EntryKind::Error, &message);
                if fatal {
                    self.last_error = Some(field(&message));
                    if !eof {
                        self.set_state(SessionState::Failed);
                    }
                }
            }
            Event::Notice { message } => self.notice(EntryKind::Notice, &message),
            Event::SessionInfo { title } => {
                self.title = title
                    .map(|t| line(&t, MAX_TITLE_CHARS))
                    .filter(|t| !t.is_empty());
            }
            Event::Unknown { .. } => return false,
        }
        true
    }

    fn turn_completed(&mut self, outcome: TurnOutcome, usage: Option<Usage>, eof: bool) {
        self.close_partials();
        for p in &self.pending {
            set_entry_status(&mut self.entries, &p.request_id, "expired");
        }
        self.pending.clear();
        self.turn_id = None;
        let (status, detail) = match &outcome {
            TurnOutcome::Completed => ("completed", None),
            TurnOutcome::Interrupted => ("interrupted", None),
            TurnOutcome::Stopped { reason } => ("stopped", Some(reason.as_str())),
            TurnOutcome::Failed { message } => ("failed", Some(message.as_str())),
        };
        let usage_line = usage.as_ref().map(usage_text).filter(|u| !u.is_empty());
        let body = [detail.map(str::to_owned), usage_line]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        self.push(Entry {
            seq: 0,
            kind: EntryKind::TurnEnd,
            ref_id: None,
            name: None,
            text: text(&body, MAX_ENTRY_BYTES),
            status: Some(status.to_owned()),
            partial: false,
        });
        if let Some(usage) = usage {
            let total = self.usage.get_or_insert(UsageView {
                input_tokens: None,
                output_tokens: None,
                cost_usd: None,
            });
            let add = |a: Option<u64>, b: Option<u64>| match (a, b) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
            };
            total.input_tokens = add(total.input_tokens, usage.input_tokens);
            total.output_tokens = add(total.output_tokens, usage.output_tokens);
            total.cost_usd = match (total.cost_usd, usage.cost_usd) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
            };
        }
        self.journal.push((
            "agent_session.turn",
            json!({"session": self.name(), "outcome": status}),
        ));
        if !eof {
            self.set_state(SessionState::Idle);
        }
    }

    fn permission(&mut self, mut request: PermissionRequest, effects: &mut Effects) {
        let tool = line(&request.tool, MAX_LABEL_CHARS);
        let summary = line(&request.summary, MAX_LABEL_CHARS);
        let unusable = request.request_id.len() > crewdesk_proto::agent_session::MAX_FIELD_BYTES;
        // IDs and selectable labels round-trip verbatim. Refuse keys we cannot display safely.
        let unsafe_key = request.questions.iter().any(|q| {
            text(&q.id, q.id.len()) != q.id
                || q.id.contains(['\n', '\t'])
                || q.options
                    .iter()
                    .any(|o| text(&o.label, o.label.len()) != o.label)
        });
        if unusable || unsafe_key || self.pending.len() >= MAX_PENDING {
            effects.deny.push(request.request_id);
            let why = if unusable {
                "its request id is too long"
            } else if unsafe_key {
                "a question id or label contains unsupported control characters"
            } else {
                "too many permission requests are pending"
            };
            self.notice(
                EntryKind::Error,
                &format!("Denied {tool} ({summary}): {why}"),
            );
            return;
        }
        let options = request
            .options
            .iter()
            .filter(|o| !o.id.is_empty() && o.id.len() <= MAX_OPTION_ID_BYTES)
            .take(MAX_OPTIONS)
            .map(|o| OptionView {
                id: o.id.clone(),
                label: line(&o.label, MAX_LABEL_CHARS),
                kind: option_kind(o.kind),
            })
            .collect();
        self.pending.retain(|p| p.request_id != request.request_id);
        self.push(Entry {
            seq: 0,
            kind: EntryKind::Permission,
            ref_id: Some(request.request_id.clone()),
            name: Some(tool.clone()),
            text: text(&request.summary, MAX_ENTRY_BYTES),
            status: None,
            partial: false,
        });
        self.journal.push((
            "agent_session.permission",
            json!({"session": self.name(), "request_id": request.request_id, "tool": tool}),
        ));
        for q in &mut request.questions {
            q.header = text(&q.header, q.header.len());
            q.question = text(&q.question, q.question.len());
            for option in &mut q.options {
                option.description = text(&option.description, option.description.len());
            }
        }
        self.pending.push(PendingPermission {
            request_id: request.request_id,
            tool,
            summary,
            detail: detail(&request.input),
            options,
            questions: request.questions,
        });
        self.set_state(SessionState::Blocked);
    }

    /// Merge a streamed fragment into its partial entry, or let the complete message replace
    /// it (keeping its seq).
    fn stream(&mut self, kind: EntryKind, item_id: Option<String>, raw: &str, delta: bool) {
        let item = item_id.map(|i| field(&i));
        let found = self
            .partials
            .iter()
            .rposition(|(k, i, _)| *k == kind && *i == item);
        let clean = text(raw, MAX_ENTRY_BYTES);
        // Claude sends a thinking block whose text is redacted (signature only): an empty
        // reasoning or text block is not worth an entry, and must not blank a streamed one.
        let blank = clean.trim().is_empty();
        if blank && found.is_none() {
            return;
        }
        if let Some(index) = found {
            let seq = self.partials[index].2;
            if let Some(pos) = self.position(seq) {
                let entry = &mut self.entries[pos];
                let before = entry.text.len();
                if delta {
                    append_capped(&mut entry.text, &clean, MAX_ENTRY_BYTES);
                } else {
                    if !blank {
                        entry.text = clean;
                    }
                    entry.partial = false;
                }
                let after = entry.text.len();
                self.entry_bytes = self.entry_bytes - before + after;
                if !delta {
                    self.partials.remove(index);
                }
                self.trim();
                return;
            }
            self.partials.remove(index);
        }
        let seq = self.push(Entry {
            seq: 0,
            kind,
            ref_id: None,
            name: None,
            text: clean,
            status: None,
            partial: delta,
        });
        if delta {
            if self.partials.len() == MAX_PARTIALS {
                let (_, _, oldest) = self.partials.remove(0);
                self.finish_partial(oldest);
            }
            self.partials.push((kind, item, seq));
        }
    }

    fn finish_partial(&mut self, seq: u64) {
        if let Some(pos) = self.position(seq) {
            self.entries[pos].partial = false;
        }
    }

    /// A turn or the session ended: streams without a complete message stay as they are.
    fn close_partials(&mut self) {
        for (_, _, seq) in std::mem::take(&mut self.partials) {
            self.finish_partial(seq);
        }
    }

    fn position(&self, seq: u64) -> Option<usize> {
        // Entries are ordered by seq; streams are near the end.
        self.entries.iter().rposition(|e| e.seq == seq)
    }

    fn add(&mut self, entry: Entry) {
        self.push(entry);
    }

    fn push(&mut self, mut entry: Entry) -> u64 {
        entry.seq = self.next_seq;
        self.next_seq += 1;
        self.entry_bytes += entry.text.len();
        let seq = entry.seq;
        self.entries.push_back(entry);
        self.trim();
        seq
    }

    fn trim(&mut self) {
        while self.entries.len() > MAX_ENTRIES || self.entry_bytes > MAX_SESSION_BYTES {
            let Some(old) = self.entries.pop_front() else {
                break;
            };
            self.entry_bytes -= old.text.len();
            self.truncated = true;
        }
    }

    /// The view with at most `max_entries` of the newest entries.
    pub(super) fn view(&self, max_entries: usize) -> SessionView {
        let skip = self.entries.len().saturating_sub(max_entries);
        SessionView {
            id: self.name(),
            provider: self.provider.name().to_owned(),
            title: self.title.clone(),
            pane_id: self.pane.map(|p| p as u64),
            cwd: self.cwd.clone(),
            state: self.state,
            session_id: self.session_id.clone(),
            model: self.model.clone(),
            enforces_read_only: self.enforces_read_only,
            approval: match self.approval {
                Approval::ReadOnly => "read_only",
                Approval::Ask => "ask",
            }
            .to_owned(),
            can_steer: self.can_steer,
            can_interrupt: self.can_interrupt,
            entries: self.entries.iter().skip(skip).cloned().collect(),
            truncated: self.truncated || skip > 0,
            pending: self.pending.iter().map(PendingPermission::view).collect(),
            usage: self.usage.clone(),
            last_error: self.last_error.clone(),
        }
    }
}

fn set_entry_status(entries: &mut VecDeque<Entry>, request_id: &str, status: &str) {
    if let Some(entry) = entries
        .iter_mut()
        .rev()
        .find(|e| e.kind == EntryKind::Permission && e.ref_id.as_deref() == Some(request_id))
    {
        entry.status = Some(line(status, MAX_LABEL_CHARS));
    }
}

fn tool_status(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Completed => "completed",
        ToolStatus::Failed => "failed",
        ToolStatus::Declined => "declined",
    }
}

pub(super) fn option_kind(kind: PermissionKind) -> OptionKind {
    match kind {
        PermissionKind::AllowOnce => OptionKind::AllowOnce,
        PermissionKind::AllowAlways => OptionKind::AllowAlways,
        PermissionKind::RejectOnce => OptionKind::RejectOnce,
        PermissionKind::RejectAlways => OptionKind::RejectAlways,
    }
}

pub(super) fn option_kind_name(kind: OptionKind) -> &'static str {
    match kind {
        OptionKind::AllowOnce => "allow_once",
        OptionKind::AllowAlways => "allow_always",
        OptionKind::RejectOnce => "reject_once",
        OptionKind::RejectAlways => "reject_always",
    }
}

/// What the tool would do: a string input as is, anything else as pretty JSON.
fn detail(input: &Value) -> String {
    let raw = match input {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    cap_bytes(text(&raw, MAX_DETAIL_BYTES), MAX_DETAIL_BYTES)
}

fn usage_text(usage: &Usage) -> String {
    let mut parts = Vec::new();
    // An interrupted turn reports zero usage; "input 0 tokens, output 0 tokens" says nothing.
    if usage.input_tokens.unwrap_or(0) == 0
        && usage.output_tokens.unwrap_or(0) == 0
        && usage.cost_usd.unwrap_or(0.0) == 0.0
    {
        return String::new();
    }
    if let Some(n) = usage.input_tokens {
        parts.push(format!("input {n} tokens"));
    }
    if let Some(n) = usage.output_tokens {
        parts.push(format!("output {n} tokens"));
    }
    if let Some(cost) = usage.cost_usd {
        parts.push(format!("${cost:.4}"));
    }
    parts.join(", ")
}
