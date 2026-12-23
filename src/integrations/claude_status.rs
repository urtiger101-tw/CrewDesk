//! Hook-driven status of the Claude Code session in a pane.
//!
//! The injected hooks run `integration subagent-hook claude`. The hook process turns one
//! documented payload (<https://code.claude.com/docs/en/hooks>) into a [`HookEvent`]: ids,
//! the tool name and a digest of the tool input, never prompt text or tool input. The hub
//! folds the events into one [`Tracker`] per pane, which is authoritative until `SessionEnd`
//! or until process detection sees that Claude is gone.
use crate::api::{RESTORE_SOURCE, Request as ApiRequest, Status};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

/// `AgentInfo::source` of the record the injected hooks own.
pub(crate) const SOURCE: &str = "crewdesk-claude-hooks";
/// `AgentInfo::agent`, and the kind process detection reports for Claude.
pub(crate) const AGENT: &str = "claude";

/// Unfinished tool calls remembered per pane; a waiting one is dropped last.
const MAX_CALLS: usize = 64;
/// Ended sessions, ended turns and finished calls remembered to reject late events.
const MAX_REMEMBERED: usize = 32;
/// Scans without Claude, after it was seen, before its hook record is dropped.
const MISSES_BEFORE_GONE: u8 = 2;
/// Ids and tool names longer than this are cut; they are only compared.
const MAX_ID_CHARS: usize = 128;
/// Start of Claude's own turn after a compaction: nothing the user typed.
const CONTINUATION: &str = "this session is being continued from a previous conversation";
/// Plugin tool calls can run outside any turn, so they never start one.
const PLUGIN_CALL_PREFIX: &str = "toolu_plugin_";
/// Monitors Claude Code keeps on published artifacts: not work.
const AMBIENT: [&str; 2] = ["live updates for artifact ", "presence on artifact "];

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct HookEvent {
    /// Claude `session_id`.
    pub session: String,
    /// `prompt_id` of the turn, when Claude sent one.
    pub turn: Option<String>,
    /// `agent_id`: set only for a subagent's or teammate's own events.
    pub agent: Option<String>,
    /// Unix microseconds at which the hook process started; orders late deliveries.
    pub at: u64,
    pub kind: Kind,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    SessionStart {
        compact: bool,
    },
    SessionEnd,
    Prompt,
    /// `waits`: the tool itself waits for the user (`AskUserQuestion`).
    ToolStart {
        call: Option<String>,
        tool: String,
        input: u64,
        waits: bool,
    },
    /// `PermissionRequest` carries no call id.
    Permission {
        tool: String,
        input: u64,
    },
    ToolEnd {
        call: Option<String>,
        tool: String,
        input: u64,
    },
    /// Every call of the agent's batch is resolved, denied ones included.
    BatchEnd,
    Stop {
        background: bool,
    },
    /// `StopFailure` or `Interrupt`: the turn is over without a `Stop`.
    Abort,
    /// A manual `/compact` finished; it has no `Stop`.
    Compacted,
    SubagentEnd,
}

/// The injected hooks are CrewDesk's default: a record that another reporter of a Claude
/// holds (the user's own `integration report claude` hooks) is left to it. A restored record
/// and one CrewDesk's MCP tool created are theirs to take over.
pub(crate) fn yields_to(source: &str, agent: &str) -> bool {
    agent == AGENT
        && source != SOURCE
        && source != RESTORE_SOURCE
        && !source.starts_with("crewdesk-mcp:")
}

/// Ordering stamp for a hook event.
pub(crate) fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
        })
}

/// Session ids become a resume argument, so they must be plain words and never a flag.
fn is_session_id(id: &str) -> bool {
    crate::subagent::is_identifier(id) && id.starts_with(|c: char| c.is_ascii_alphanumeric())
}

fn is_continuation(prompt: &str) -> bool {
    prompt
        .trim_start()
        .get(..CONTINUATION.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(CONTINUATION))
}

/// True when `Stop.background_tasks` lists work that has not finished.
fn background_running(tasks: &Value) -> bool {
    tasks.as_array().is_some_and(|tasks| {
        tasks.iter().any(|task| {
            let finished = matches!(
                task["status"].as_str(),
                Some(
                    "idle"
                        | "done"
                        | "success"
                        | "succeeded"
                        | "complete"
                        | "completed"
                        | "finished"
                        | "failed"
                        | "error"
                        | "terminated"
                        | "exited"
                        | "aborted"
                        | "expired"
                        | "skipped"
                        | "crashed"
                        | "killed"
                        | "cancelled"
                        | "canceled"
                        | "timed_out"
                )
            );
            let ambient = task["type"] == "monitor"
                && task["description"]
                    .as_str()
                    .is_some_and(|text| AMBIENT.iter().any(|prefix| text.starts_with(prefix)));
            !finished && !ambient
        })
    })
}

/// Lets `PermissionRequest` find the call it asks about without keeping the input itself.
fn digest(tool_input: &Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    tool_input.to_string().hash(&mut hasher);
    hasher.finish()
}

/// One hook payload to at most one status event. `None` for events that say nothing about
/// status and for payloads without a usable session. Pure, for fixture tests.
pub(crate) fn from_hook(input: &Value, at: u64) -> Option<HookEvent> {
    let field = |name: &str| input[name].as_str().filter(|value| !value.is_empty());
    let short = |value: &str| value.chars().take(MAX_ID_CHARS).collect::<String>();
    let session = field("session_id").filter(|id| is_session_id(id))?;
    let agent = field("agent_id").map(short);
    let tool = || field("tool_name").map(short);
    let call = || field("tool_use_id").map(short);
    let tool_input = || digest(&input["tool_input"]);
    let kind = match field("hook_event_name")? {
        "SessionStart" => Kind::SessionStart {
            compact: field("source") == Some("compact"),
        },
        "SessionEnd" => Kind::SessionEnd,
        "UserPromptSubmit" if !is_continuation(field("prompt").unwrap_or_default()) => Kind::Prompt,
        "PreToolUse" => {
            let tool = tool()?;
            Kind::ToolStart {
                waits: tool == "AskUserQuestion",
                call: call(),
                tool,
                input: tool_input(),
            }
        }
        "PermissionRequest" => Kind::Permission {
            tool: tool()?,
            input: tool_input(),
        },
        "PostToolUse" | "PostToolUseFailure" => Kind::ToolEnd {
            call: call(),
            tool: tool()?,
            input: tool_input(),
        },
        "PostToolBatch" => Kind::BatchEnd,
        "Stop" => Kind::Stop {
            background: background_running(&input["background_tasks"]),
        },
        "StopFailure" | "Interrupt" => Kind::Abort,
        "PostCompact" if field("trigger") == Some("manual") => Kind::Compacted,
        "SubagentStop" if agent.is_some() => Kind::SubagentEnd,
        _ => return None,
    };
    Some(HookEvent {
        session: session.to_owned(),
        turn: field("prompt_id").map(short),
        agent,
        at,
        kind,
    })
}

/// The API request a hook payload maps to. `None` outside a CrewDesk pane.
pub(crate) fn request(input: &Value, pane: Option<usize>, at: u64) -> Option<ApiRequest> {
    Some(ApiRequest::PaneClaudeHook {
        pane: pane?,
        event: from_hook(input, at)?,
    })
}

#[derive(Debug, Clone)]
struct Call {
    id: Option<String>,
    agent: Option<String>,
    tool: String,
    input: u64,
    /// Hook time: when the call opened, or in `finished`, when it ended.
    at: u64,
    /// The user has to answer before this call goes on.
    waiting: bool,
    /// A `PermissionRequest` has been matched to this call.
    asked: bool,
}

impl Call {
    fn is(&self, agent: &Option<String>, tool: &str) -> bool {
        self.agent == *agent && self.tool == tool
    }
}

/// What the hub must do with the pane's agent record after an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Update {
    Report { state: Status, session: String },
    Release,
}

/// Hook state of one pane. Daemon memory only.
#[derive(Debug, Default)]
pub(crate) struct Tracker {
    session: Option<String>,
    /// Hook time of the event that made `session` current, or ended the last one.
    session_at: u64,
    turn: Option<String>,
    /// Hook time of the last turn boundary; the parent's older events are late.
    boundary: u64,
    /// Hook time at which every open call was last dropped.
    cleared_at: u64,
    /// The parent agent's own state; a waiting call overrides it with `Blocked`.
    working: bool,
    calls: Vec<Call>,
    finished: VecDeque<Call>,
    ended_sessions: VecDeque<String>,
    ended_turns: VecDeque<String>,
    seen_process: bool,
    misses: u8,
}

fn remember<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() >= MAX_REMEMBERED {
        list.pop_front();
    }
    list.push_back(item);
}

impl Tracker {
    /// Fold one event in. `None` when it is late, foreign or changes nothing to report.
    pub(crate) fn apply(&mut self, event: &HookEvent) -> Option<Update> {
        if !is_session_id(&event.session) {
            return None;
        }
        match event.kind {
            Kind::SessionStart { compact } => self.start(event, compact),
            Kind::SessionEnd => self.end(event),
            _ => self.step(event),
        }
    }

    /// One process scan of the pane. True when the Claude holding authority is gone, so its
    /// record must not outlive it (it was killed before `SessionEnd`).
    pub(crate) fn process_gone(&mut self, detected: Option<&str>) -> bool {
        if detected == Some(AGENT) {
            self.seen_process = true;
            self.misses = 0;
            return false;
        }
        if self.session.is_none() || !self.seen_process {
            self.seen_process = false;
            return false;
        }
        self.misses += 1;
        if self.misses < MISSES_BEFORE_GONE {
            return false;
        }
        // Not remembered as ended: if the scan was wrong, the next event takes the pane back.
        self.session = None;
        self.clear(self.boundary);
        self.turn = None;
        self.seen_process = false;
        self.misses = 0;
        true
    }

    fn start(&mut self, event: &HookEvent, compact: bool) -> Option<Update> {
        if event.agent.is_some() || event.at < self.session_at {
            return None;
        }
        // After a compaction the conversation goes on: keep its turn, state and questions.
        let goes_on = compact && self.session.is_some();
        self.switch(&event.session);
        if !goes_on {
            self.reset(event.at);
        }
        self.session_at = event.at;
        self.report()
    }

    fn end(&mut self, event: &HookEvent) -> Option<Update> {
        if event.agent.is_some()
            || self.session.as_deref() != Some(event.session.as_str())
            || event.at < self.session_at
        {
            return None;
        }
        remember(&mut self.ended_sessions, event.session.clone());
        self.session = None;
        self.session_at = event.at;
        self.reset(event.at);
        self.seen_process = false;
        self.misses = 0;
        Some(Update::Release)
    }

    /// Make `session` current, remembering the one it replaces.
    fn switch(&mut self, session: &str) {
        if let Some(old) = self.session.replace(session.to_owned())
            && old != session
        {
            remember(&mut self.ended_sessions, old);
        }
        // `/resume` brings an ended session back.
        self.ended_sessions.retain(|ended| ended != session);
    }

    fn reset(&mut self, at: u64) {
        self.clear(at);
        self.turn = None;
        self.boundary = at;
        self.finished.clear();
        self.ended_turns.clear();
    }

    /// Drop every open call and stop working.
    fn clear(&mut self, at: u64) {
        self.working = false;
        self.calls.clear();
        self.cleared_at = at;
    }

    fn step(&mut self, event: &HookEvent) -> Option<Update> {
        let main = event.agent.is_none();
        if self.session.as_deref() != Some(event.session.as_str()) {
            // Without its `SessionStart`, a new session takes over only an empty pane, or
            // with a prompt.
            if (self.session.is_some() && event.kind != Kind::Prompt)
                || self.ended_sessions.contains(&event.session)
                || event.at < self.session_at
            {
                return None;
            }
            self.switch(&event.session);
            self.reset(event.at);
            self.session_at = event.at;
        }
        if main {
            if event.at < self.boundary {
                return None;
            }
            if let Some(turn) = &event.turn
                && self.turn.as_ref() != Some(turn)
            {
                if event.kind != Kind::Prompt && self.ended_turns.contains(turn) {
                    return None;
                }
                if let Some(old) = self.turn.replace(turn.clone()) {
                    remember(&mut self.ended_turns, old);
                }
            }
        } else if event.at < self.cleared_at {
            return None;
        }
        // Only the parent's own events (`main`) move its working state.
        match &event.kind {
            Kind::Prompt if main => {
                self.calls.retain(|call| call.agent.is_some());
                self.working = true;
                self.boundary = event.at;
            }
            Kind::ToolStart {
                call,
                tool,
                input,
                waits,
            } => {
                let plugin = call
                    .as_deref()
                    .is_some_and(|id| id.starts_with(PLUGIN_CALL_PREFIX));
                if main && !plugin {
                    self.working = true;
                }
                let known = call.is_some()
                    && self
                        .calls
                        .iter()
                        .any(|open| open.id == *call && open.agent == event.agent);
                if !known {
                    self.open(Call {
                        id: call.clone(),
                        agent: event.agent.clone(),
                        tool: tool.clone(),
                        input: *input,
                        at: event.at,
                        waiting: *waits,
                        asked: false,
                    });
                }
            }
            Kind::Permission { tool, input } => {
                let answered = self.finished.iter().any(|call| {
                    call.is(&event.agent, tool) && call.input == *input && call.at >= event.at
                });
                if answered {
                    return None;
                }
                if main {
                    self.working = true;
                }
                self.ask(event, tool, *input);
            }
            Kind::ToolEnd { call, tool, input } => {
                self.finish(event, call.as_deref(), tool, *input);
            }
            Kind::BatchEnd => self
                .calls
                .retain(|call| call.agent != event.agent || call.at > event.at),
            Kind::SubagentEnd if !main => self.calls.retain(|call| call.agent != event.agent),
            Kind::Stop { background } if main => {
                if *background {
                    // Background subagents may still be asking.
                    self.calls.retain(|call| call.agent.is_some());
                } else {
                    self.clear(event.at);
                }
                self.working = *background;
                self.boundary = event.at;
            }
            Kind::Abort if main => {
                self.clear(event.at);
                self.boundary = event.at;
            }
            Kind::Compacted if main => {
                self.calls.retain(|call| call.agent.is_some());
                self.working = false;
                self.boundary = event.at;
            }
            _ => return None,
        }
        self.report()
    }

    fn report(&self) -> Option<Update> {
        let state = if self.calls.iter().any(|call| call.waiting) {
            Status::Blocked
        } else if self.working {
            Status::Working
        } else {
            Status::Idle
        };
        Some(Update::Report {
            state,
            session: self.session.clone()?,
        })
    }

    fn open(&mut self, call: Call) {
        if self.calls.len() >= MAX_CALLS {
            let oldest = self
                .calls
                .iter()
                .position(|open| !open.waiting)
                .unwrap_or(0);
            self.calls.remove(oldest);
        }
        self.calls.push(call);
    }

    /// A permission request names no call id: attach it to the only call it can mean, or
    /// else keep it on its own, so that no other call's end can answer it.
    fn ask(&mut self, event: &HookEvent, tool: &str, input: u64) {
        let free = |call: &Call| !call.asked && call.is(&event.agent, tool);
        let found = self
            .calls
            .iter()
            .position(|call| free(call) && call.input == input)
            .or_else(|| {
                let mut same = self.calls.iter().enumerate().filter(|(_, call)| free(call));
                match (same.next(), same.next()) {
                    (Some((index, _)), None) => Some(index),
                    _ => None,
                }
            });
        match found {
            Some(index) => {
                self.calls[index].waiting = true;
                self.calls[index].asked = true;
            }
            None => self.open(Call {
                id: None,
                agent: event.agent.clone(),
                tool: tool.to_owned(),
                input,
                at: event.at,
                waiting: true,
                asked: true,
            }),
        }
    }

    /// Only the finished call stops waiting; its parallel siblings keep theirs.
    fn finish(&mut self, event: &HookEvent, id: Option<&str>, tool: &str, input: u64) {
        let agent = &event.agent;
        let found = id
            .and_then(|id| {
                self.calls
                    .iter()
                    .position(|call| call.id.as_deref() == Some(id) && call.agent == *agent)
            })
            .or_else(|| {
                self.calls.iter().position(|call| {
                    call.id.is_none() && call.is(agent, tool) && call.input == input
                })
            });
        if let Some(index) = found {
            self.calls.remove(index);
        }
        // A request that matched no call ends with the last call of its tool.
        if !self
            .calls
            .iter()
            .any(|call| call.id.is_some() && call.is(agent, tool))
        {
            self.calls
                .retain(|call| call.id.is_some() || !call.is(agent, tool));
        }
        remember(
            &mut self.finished,
            Call {
                id: id.map(str::to_owned),
                agent: agent.clone(),
                tool: tool.to_owned(),
                input,
                at: event.at,
                waiting: false,
                asked: false,
            },
        );
    }
}

#[cfg(test)]
#[path = "claude_status_tests.rs"]
mod tests;
