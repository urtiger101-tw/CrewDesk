//! Codex `app-server` codec (codex-cli 0.171.0, JSON-RPC 2.0 over stdio).
//!
//! Field names and enum spellings follow the schema printed by
//! `codex app-server generate-json-schema` for 0.171.0 (v1 `InitializeParams`, v2 thread/turn
//! types, `ServerRequest.json`, `ServerNotification.json`). Wire frames carry no `jsonrpc`
//! member; inbound frames are accepted with or without it.
use crate::event::*;
use crate::questions::{QuestionFormat, parse_questions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// What an outgoing request id was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outgoing {
    Initialize,
    ThreadStart,
    ThreadResume,
    TurnStart,
    TurnSteer,
    TurnInterrupt,
}

impl Outgoing {
    fn method(self) -> &'static str {
        match self {
            Outgoing::Initialize => "initialize",
            Outgoing::ThreadStart => "thread/start",
            Outgoing::ThreadResume => "thread/resume",
            Outgoing::TurnStart => "turn/start",
            Outgoing::TurnSteer => "turn/steer",
            Outgoing::TurnInterrupt => "turn/interrupt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalKind {
    Command,
    FileChange,
    Permissions,
    Questions,
}

#[derive(Debug, Clone)]
struct PendingApproval {
    key: String,
    /// The server's JSON-RPC id, echoed verbatim.
    rpc_id: Value,
    kind: ApprovalKind,
    options: Vec<PermissionOption>,
    questions: Vec<Question>,
    /// Parallel to `options`: the exact `decision` value each option replies with. An object
    /// entry of `availableDecisions` is sent back as the same object.
    wire: Vec<Value>,
    /// `item/permissions/requestApproval`: the requested profile, granted back on accept.
    requested: Value,
    thread_id: Option<String>,
    turn_id: Option<String>,
}

/// Cumulative token counts from `ThreadTokenUsage.total`.
#[derive(Debug, Clone, Default)]
struct Totals {
    input: Option<u64>,
    output: Option<u64>,
}

#[derive(Debug, Clone, Default)]
struct RunningTurn {
    /// Known from the `turn/start` response or `turn/started`.
    id: Option<String>,
}

/// Item types reported as tool calls.
const TOOL_ITEMS: &[&str] = &[
    "commandExecution",
    "fileChange",
    "mcpToolCall",
    "dynamicToolCall",
    "webSearch",
    "collabAgentToolCall",
    "imageGeneration",
];

const SUMMARY_MAX: usize = 200;

pub struct CodexCodec {
    next_id: i64,
    outgoing: HashMap<i64, Outgoing>,
    opts: LaunchOptions,
    thread_id: Option<String>,
    ready: bool,
    turn: Option<RunningTurn>,
    /// Latest cumulative `tokenUsage.total` of our thread.
    total: Option<Totals>,
    /// `total` when the running turn started; usage is reported as the difference.
    turn_base: Option<Totals>,
    /// Our thread reported token usage during the running turn.
    turn_usage_seen: bool,
    /// Tool items of the running turn by `itemId`, for approval summaries and result pairing.
    items: HashMap<String, Value>,
    pending: Vec<PendingApproval>,
    next_key: u64,
}

impl Default for CodexCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexCodec {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            outgoing: HashMap::new(),
            opts: LaunchOptions::default(),
            thread_id: None,
            ready: false,
            turn: None,
            total: None,
            turn_base: None,
            turn_usage_seen: false,
            items: HashMap::new(),
            pending: Vec::new(),
            next_key: 1,
        }
    }

    fn request(&mut self, what: Outgoing, params: Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        self.outgoing.insert(id, what);
        json!({"id": id, "method": what.method(), "params": params}).to_string()
    }

    fn open_thread(&mut self) -> String {
        let mut p = Map::new();
        if !self.opts.cwd.as_os_str().is_empty() {
            p.insert(
                "cwd".into(),
                Value::String(self.opts.cwd.to_string_lossy().into_owned()),
            );
        }
        if let Some(model) = &self.opts.model {
            p.insert("model".into(), Value::String(model.clone()));
        }
        if self.opts.approval == ApprovalMode::ReadOnly {
            p.insert("sandbox".into(), json!("read-only"));
            p.insert("approvalPolicy".into(), json!("untrusted"));
        }
        match self.opts.resume.clone() {
            Some(thread_id) => {
                p.insert("threadId".into(), Value::String(thread_id));
                // The resume response would otherwise carry the whole turn history.
                p.insert("excludeTurns".into(), Value::Bool(true));
                self.request(Outgoing::ThreadResume, Value::Object(p))
            }
            None => self.request(Outgoing::ThreadStart, Value::Object(p)),
        }
    }

    fn is_our_thread(&self, thread_id: Option<&str>) -> bool {
        matches!((self.thread_id.as_deref(), thread_id), (Some(a), Some(b)) if a == b)
    }

    /// Resolve pending requests: all of them, or only those of our thread (or of no stated
    /// thread). Child-thread requests stay pending and answerable.
    fn drain_pending(&mut self, ours_only: bool, events: &mut Vec<Event>) {
        let ours = self.thread_id.clone();
        let (resolved, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| !ours_only || p.thread_id.is_none() || p.thread_id == ours);
        self.pending = kept;
        for p in resolved {
            events.push(Event::PermissionResolved { request_id: p.key });
        }
    }

    fn begin_turn(&mut self, id: Option<String>) {
        self.turn = Some(RunningTurn { id });
        self.turn_base = self.total.clone();
        self.turn_usage_seen = false;
        self.items.clear();
    }

    /// Whole-turn usage: cumulative total now minus the total when the turn started.
    fn turn_usage(&mut self) -> Option<Usage> {
        if !std::mem::take(&mut self.turn_usage_seen) {
            return None;
        }
        let now = self.total.clone().unwrap_or_default();
        let base = self.turn_base.take().unwrap_or_default();
        let diff = |now: Option<u64>, base: Option<u64>| match (now, base) {
            (Some(n), Some(b)) => Some(n.saturating_sub(b)),
            (n, _) => n,
        };
        Some(Usage {
            input_tokens: diff(now.input, base.input),
            output_tokens: diff(now.output, base.output),
            cost_usd: None,
        })
    }

    /// End the running turn: pending requests of our thread first, then `TurnCompleted`.
    fn finish_turn(&mut self, ours_only: bool, outcome: TurnOutcome, events: &mut Vec<Event>) {
        let turn = self.turn.take().unwrap_or_default();
        self.drain_pending(ours_only, events);
        self.items.clear();
        events.push(Event::TurnCompleted {
            turn_id: turn.id,
            outcome,
            usage: self.turn_usage(),
        });
    }

    fn on_response(&mut self, id: &Value, msg: &Map<String, Value>) -> Decoded {
        let Some(what) = rpc_int(id).and_then(|n| self.outgoing.remove(&n)) else {
            return Decoded::event(Event::Unknown {
                raw_type: "response".into(),
            });
        };
        if let Some(err) = msg.get("error") {
            let message = str_at(err, "message").unwrap_or("unknown error");
            let message = format!("codex {} failed: {message}", what.method());
            return match what {
                Outgoing::Initialize | Outgoing::ThreadStart | Outgoing::ThreadResume => {
                    Decoded::event(Event::Error {
                        message,
                        fatal: true,
                    })
                }
                Outgoing::TurnStart => {
                    let mut events = Vec::new();
                    if self.turn.is_some() {
                        self.finish_turn(true, TurnOutcome::Failed { message }, &mut events);
                    }
                    events_only(events)
                }
                Outgoing::TurnSteer | Outgoing::TurnInterrupt => Decoded::event(Event::Error {
                    message,
                    fatal: false,
                }),
            };
        }
        let result = msg.get("result").unwrap_or(&Value::Null);
        match what {
            Outgoing::Initialize => {
                let initialized = json!({"method": "initialized"}).to_string();
                let open = self.open_thread();
                Decoded {
                    events: Vec::new(),
                    replies: vec![initialized, open],
                }
            }
            Outgoing::ThreadStart | Outgoing::ThreadResume => {
                let thread = result.get("thread");
                let Some(thread_id) = thread.and_then(|t| str_at(t, "id")) else {
                    return Decoded::event(Event::Error {
                        message: format!("codex {} response has no thread id", what.method()),
                        fatal: true,
                    });
                };
                let model = str_at(result, "model")
                    .or_else(|| thread.and_then(|t| str_at(t, "model")))
                    .map(str::to_owned);
                self.thread_id = Some(thread_id.to_owned());
                self.ready = true;
                Decoded::event(Event::SessionStarted {
                    session_id: thread_id.to_owned(),
                    model,
                })
            }
            Outgoing::TurnStart => {
                let turn_id = result.get("turn").and_then(|t| str_at(t, "id"));
                if let (Some(turn), Some(id)) = (self.turn.as_mut(), turn_id)
                    && turn.id.is_none()
                {
                    turn.id = Some(id.to_owned());
                }
                Decoded::default()
            }
            Outgoing::TurnSteer | Outgoing::TurnInterrupt => Decoded::default(),
        }
    }

    fn on_server_request(&mut self, id: Value, method: &str, params: &Value) -> Decoded {
        let unknown = vec![Event::Unknown {
            raw_type: method.into(),
        }];
        let kind = match method {
            "item/commandExecution/requestApproval" => ApprovalKind::Command,
            "item/fileChange/requestApproval" => ApprovalKind::FileChange,
            "item/permissions/requestApproval" => ApprovalKind::Permissions,
            "item/tool/requestUserInput" => ApprovalKind::Questions,
            "mcpServer/elicitation/request" => {
                let reply = json!({"id": id, "result": {"action": "decline"}});
                return Decoded {
                    events: unknown,
                    replies: vec![reply.to_string()],
                };
            }
            _ => {
                let reply = json!({
                    "id": id,
                    "error": {
                        "code": -32601,
                        "message": format!("crewdesk does not support {method}"),
                    },
                });
                return Decoded {
                    events: unknown,
                    replies: vec![reply.to_string()],
                };
            }
        };
        let item = str_at(params, "itemId").and_then(|i| self.items.get(i));
        let mut questions = Vec::new();
        let (tool, summary, entries) = match kind {
            ApprovalKind::Questions => {
                let Some(parsed) = parse_questions(params, QuestionFormat::Codex) else {
                    let message = "invalid or oversized requestUserInput questions";
                    return Decoded {
                        events: vec![Event::Error {
                            message: message.into(),
                            fatal: false,
                        }],
                        replies: vec![
                            json!({"id":id,"error":{"code":-32602,"message":message}}).to_string(),
                        ],
                    };
                };
                questions = parsed;
                let summary = if questions.len() == 1 {
                    questions[0].question.clone()
                } else {
                    format!("{} questions", questions.len())
                };
                (
                    "requestUserInput",
                    summary,
                    vec![(
                        option("decline", "Decline", PermissionKind::RejectOnce),
                        Value::Null,
                    )],
                )
            }
            ApprovalKind::Command => {
                let summary = str_at(params, "command")
                    .or_else(|| item.and_then(|i| str_at(i, "command")))
                    .or_else(|| str_at(params, "reason"))
                    .map(|c| one_line(c, SUMMARY_MAX))
                    .unwrap_or_else(|| "run a command".into());
                // `humanCommand` approvals accept only accept / decline / cancel.
                let session = str_at(params, "kind") != Some("humanCommand");
                let entries = from_available(params)
                    .unwrap_or_else(|| with_wire(decision_options(session, true)));
                ("commandExecution", summary, entries)
            }
            ApprovalKind::FileChange => {
                let paths = item.map(change_paths).unwrap_or_default();
                let reason = str_at(params, "reason").or_else(|| str_at(params, "grantRoot"));
                let summary = match (paths.is_empty(), reason) {
                    (false, Some(r)) => format!("{paths} ({})", one_line(r, SUMMARY_MAX)),
                    (false, None) => paths,
                    (true, Some(r)) => r.to_owned(),
                    (true, None) => "change files".into(),
                };
                let summary = one_line(&summary, SUMMARY_MAX);
                let entries = from_available(params)
                    .unwrap_or_else(|| with_wire(decision_options(true, true)));
                ("fileChange", summary, entries)
            }
            ApprovalKind::Permissions => (
                "permissions",
                permissions_summary(params),
                with_wire(decision_options(true, false)),
            ),
        };
        let (options, wire): (Vec<PermissionOption>, Vec<Value>) = entries.into_iter().unzip();
        let key = format!("codex-{}", self.next_key);
        self.next_key += 1;
        self.pending.push(PendingApproval {
            key: key.clone(),
            rpc_id: id,
            kind,
            options: options.clone(),
            questions: questions.clone(),
            wire,
            requested: params.get("permissions").cloned().unwrap_or(json!({})),
            thread_id: str_at(params, "threadId").map(str::to_owned),
            turn_id: str_at(params, "turnId").map(str::to_owned),
        });
        Decoded::event(Event::PermissionRequest(PermissionRequest {
            request_id: key,
            tool: tool.into(),
            summary,
            input: params.clone(),
            questions,
            options,
        }))
    }

    fn on_notification(&mut self, method: &str, params: &Value) -> Decoded {
        let unknown = || {
            Decoded::event(Event::Unknown {
                raw_type: method.into(),
            })
        };
        let malformed = || {
            Decoded::event(Event::Error {
                message: format!("malformed codex {method} notification"),
                fatal: false,
            })
        };
        if method == "serverRequest/resolved" {
            let Some(rid) = params.get("requestId") else {
                return malformed();
            };
            return match self.pending.iter().position(|p| &p.rpc_id == rid) {
                Some(i) => {
                    let p = self.pending.remove(i);
                    Decoded::event(Event::PermissionResolved { request_id: p.key })
                }
                None => Decoded::default(),
            };
        }
        if method == "thread/started" {
            let id = params.get("thread").and_then(|t| str_at(t, "id"));
            // Our own thread was already reported from the thread/start|resume response.
            return if self.is_our_thread(id) {
                Decoded::default()
            } else {
                unknown()
            };
        }
        // Startup, account, rate-limit and status meters: nothing for the caller.
        if matches!(
            method,
            "mcpServer/startupStatus/updated"
                | "account/updated"
                | "account/rateLimits/updated"
                | "remoteControl/status/changed"
                | "thread/status/changed"
        ) {
            return Decoded::default();
        }
        match method {
            "warning" | "configWarning" | "deprecationNotice" => {
                return match str_at(params, "message").or_else(|| str_at(params, "summary")) {
                    Some(message) => Decoded::event(Event::Notice {
                        message: message.to_owned(),
                    }),
                    None => malformed(),
                };
            }
            "thread/name/updated" => {
                return if self.is_our_thread(str_at(params, "threadId")) {
                    Decoded::event(Event::SessionInfo {
                        title: str_at(params, "threadName").map(str::to_owned),
                    })
                } else {
                    unknown()
                };
            }
            // Usage of other threads must not reach our turn total.
            "thread/tokenUsage/updated" if !self.is_our_thread(str_at(params, "threadId")) => {
                return Decoded::default();
            }
            _ => {}
        }
        let per_thread = matches!(
            method,
            "turn/started"
                | "turn/completed"
                | "item/agentMessage/delta"
                | "item/reasoning/summaryTextDelta"
                | "item/reasoning/textDelta"
                | "item/started"
                | "item/completed"
                | "thread/tokenUsage/updated"
                | "error"
        );
        // Other (child / sub-agent) threads never start, feed or end our turn.
        if !per_thread || !self.is_our_thread(str_at(params, "threadId")) {
            return unknown();
        }
        match method {
            "turn/started" => {
                let Some(turn_id) = params.get("turn").and_then(|t| str_at(t, "id")) else {
                    return malformed();
                };
                match self.turn.as_mut() {
                    Some(turn) if turn.id.as_deref().is_some_and(|id| id != turn_id) => {
                        return unknown();
                    }
                    Some(turn) => turn.id = Some(turn_id.to_owned()),
                    // A turn the agent started on our thread by itself: track it so prompt()
                    // reports Busy until the agent completes it.
                    None => self.begin_turn(Some(turn_id.to_owned())),
                }
                Decoded::event(Event::TurnStarted {
                    turn_id: Some(turn_id.to_owned()),
                })
            }
            "turn/completed" => {
                let Some(turn) = params.get("turn") else {
                    return malformed();
                };
                let turn_id = str_at(turn, "id");
                let Some(running) = self.turn.as_mut() else {
                    return unknown();
                };
                if running.id.is_some() && running.id.as_deref() != turn_id {
                    return unknown();
                }
                if let Some(id) = turn_id {
                    running.id = Some(id.to_owned());
                }
                let outcome = match str_at(turn, "status") {
                    Some("completed") => TurnOutcome::Completed,
                    Some("interrupted") => TurnOutcome::Interrupted,
                    Some("failed") => TurnOutcome::Failed {
                        message: turn
                            .get("error")
                            .and_then(|e| str_at(e, "message"))
                            .unwrap_or("turn failed")
                            .to_owned(),
                    },
                    other => TurnOutcome::Failed {
                        message: format!("turn ended with status {}", other.unwrap_or("(none)")),
                    },
                };
                let mut events = Vec::new();
                self.finish_turn(true, outcome, &mut events);
                events_only(events)
            }
            "item/agentMessage/delta" => match str_at(params, "delta") {
                Some(text) => Decoded::event(Event::AssistantText {
                    item_id: str_at(params, "itemId").map(str::to_owned),
                    text: text.to_owned(),
                    delta: true,
                }),
                None => malformed(),
            },
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                match str_at(params, "delta") {
                    Some(text) => Decoded::event(Event::Reasoning {
                        item_id: str_at(params, "itemId").map(str::to_owned),
                        text: text.to_owned(),
                        delta: true,
                    }),
                    None => malformed(),
                }
            }
            "item/started" | "item/completed" => match params.get("item") {
                Some(item) if item.is_object() => self.on_item(method, item),
                _ => malformed(),
            },
            "thread/tokenUsage/updated" => {
                // `last` is only the latest model call; a turn may make several.
                let Some(total) = params.get("tokenUsage").and_then(|u| u.get("total")) else {
                    return malformed();
                };
                self.total = Some(Totals {
                    input: total.get("inputTokens").and_then(Value::as_u64),
                    output: total.get("outputTokens").and_then(Value::as_u64),
                });
                if self.turn.is_some() {
                    self.turn_usage_seen = true;
                }
                Decoded::default()
            }
            "error" => {
                let message = params
                    .get("error")
                    .and_then(|e| str_at(e, "message"))
                    .unwrap_or("codex reported an error");
                let message = if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
                    format!("{message} (codex will retry)")
                } else {
                    message.to_owned()
                };
                Decoded::event(Event::Error {
                    message,
                    fatal: false,
                })
            }
            _ => unknown(),
        }
    }

    fn on_item(&mut self, method: &str, item: &Value) -> Decoded {
        let item_type = str_at(item, "type").unwrap_or("");
        let item_id = str_at(item, "id").map(str::to_owned);
        let started = method == "item/started";
        match item_type {
            // Text arrives as deltas; the completed item carries the full text.
            "agentMessage" | "reasoning" if started => Decoded::default(),
            "agentMessage" => match str_at(item, "text") {
                Some(text) => Decoded::event(Event::AssistantText {
                    item_id,
                    text: text.to_owned(),
                    delta: false,
                }),
                None => Decoded::default(),
            },
            "reasoning" => match joined(item, "summary").or_else(|| joined(item, "content")) {
                Some(text) => Decoded::event(Event::Reasoning {
                    item_id,
                    text,
                    delta: false,
                }),
                None => Decoded::default(),
            },
            t if TOOL_ITEMS.contains(&t) => {
                let Some(call_id) = item_id else {
                    return Decoded::event(Event::Error {
                        message: format!("codex {method} {t} item has no id"),
                        fatal: false,
                    });
                };
                let call = Event::ToolCall {
                    call_id: call_id.clone(),
                    name: t.to_owned(),
                    summary: tool_summary(item),
                    input: item.clone(),
                };
                if started {
                    self.items.insert(call_id, item.clone());
                    return Decoded::event(call);
                }
                let mut events = Vec::new();
                // A completion without a start still reports the call before its result.
                if self.items.remove(&call_id).is_none() {
                    events.push(call);
                }
                events.push(Event::ToolResult {
                    call_id,
                    status: tool_status(item),
                    output: tool_output(item),
                });
                events_only(events)
            }
            // Echo of the user's own input; the prompt is already known to the caller.
            "userMessage" => Decoded::default(),
            other => Decoded::event(Event::Unknown {
                raw_type: format!("{method}:{other}"),
            }),
        }
    }
}

impl Codec for CodexCodec {
    fn provider(&self) -> Provider {
        Provider::Codex
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: self.provider(),
            streaming_text: true,
            permission_requests: true,
            steer_mid_turn: true,
            interrupt: true,
            resume: true,
            enforces_read_only: true,
            notes: vec!["codex app-server is experimental in 0.171".into()],
        }
    }

    fn launch_args(&self, _opts: &LaunchOptions) -> Vec<String> {
        vec!["app-server".into()]
    }

    fn start(&mut self, opts: &LaunchOptions) -> Vec<String> {
        self.opts = opts.clone();
        let params = json!({
            "clientInfo": {"name": "crewdesk", "version": env!("CARGO_PKG_VERSION")},
        });
        vec![self.request(Outgoing::Initialize, params)]
    }

    fn decode(&mut self, line: &str) -> Decoded {
        let value: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Decoded::event(Event::Error {
                    message: format!("codex sent a line that is not JSON: {e}"),
                    fatal: false,
                });
            }
        };
        let Some(msg) = value.as_object() else {
            return Decoded::event(Event::Error {
                message: "codex sent a JSON value that is not an object".into(),
                fatal: false,
            });
        };
        let id = msg.get("id");
        let valid_id = id.is_some_and(|id| id.is_string() || id.is_i64());
        let params = msg.get("params").unwrap_or(&Value::Null);
        match (id, msg.get("method")) {
            (Some(id), Some(Value::String(method))) if valid_id => {
                self.on_server_request(id.clone(), method, params)
            }
            (None, Some(Value::String(method))) => self.on_notification(method, params),
            (Some(id), None) if valid_id && crate::has_reply_payload(msg) => {
                self.on_response(id, msg)
            }
            _ => Decoded::event(Event::Error {
                message: "codex sent an object that is not a JSON-RPC message".into(),
                fatal: false,
            }),
        }
    }

    fn on_eof(&mut self) -> Vec<Event> {
        let mut events = vec![Event::Error {
            message: "codex app-server closed its output".into(),
            fatal: true,
        }];
        self.ready = false;
        if self.turn.is_some() {
            let outcome = TurnOutcome::Failed {
                message: "codex app-server exited during the turn".into(),
            };
            self.finish_turn(false, outcome, &mut events);
        } else {
            self.drain_pending(false, &mut events);
        }
        events
    }

    fn ready(&self) -> bool {
        self.ready
    }

    fn turn_running(&self) -> bool {
        self.turn.is_some()
    }

    fn prompt(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        let Some(thread_id) = self.thread_id.clone().filter(|_| self.ready) else {
            return Err(CodecError::NotReady);
        };
        if self.turn.is_some() {
            return Err(CodecError::Busy);
        }
        self.begin_turn(None);
        let params = json!({"threadId": thread_id, "input": text_input(text)});
        Ok(vec![self.request(Outgoing::TurnStart, params)])
    }

    fn steer(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        let Some(thread_id) = self.thread_id.clone().filter(|_| self.ready) else {
            return Err(CodecError::NotReady);
        };
        let Some(turn) = &self.turn else {
            return Err(CodecError::NotReady);
        };
        let Some(turn_id) = turn.id.clone() else {
            return Err(CodecError::Busy);
        };
        let params = json!({
            "threadId": thread_id,
            "expectedTurnId": turn_id,
            "input": text_input(text),
        });
        Ok(vec![self.request(Outgoing::TurnSteer, params)])
    }

    fn respond_permission(
        &mut self,
        request_id: &str,
        decision: &Decision,
    ) -> Result<Vec<String>, CodecError> {
        let Some(index) = self.pending.iter().position(|p| p.key == request_id) else {
            return Err(CodecError::UnknownRequest(request_id.into()));
        };
        let pending = &self.pending[index];
        decision.validate_questions(&pending.questions)?;
        let position = |id: &str| pending.options.iter().position(|o| o.id == id);
        // The option id (for permissions, the choice name) and the exact wire value to send.
        let (choice, wire) = match decision {
            Decision::Answer { answers } => {
                let answers: Map<_, _> = answers
                    .iter()
                    .map(|(id, values)| (id.clone(), json!({"answers": values})))
                    .collect();
                let reply = json!({"id": pending.rpc_id, "result": {"answers": answers}});
                self.pending.remove(index);
                return Ok(vec![reply.to_string()]);
            }
            Decision::Select { option_id } => match position(option_id) {
                Some(i) => (option_id.clone(), pending.wire[i].clone()),
                None => return Err(CodecError::UnknownRequest(option_id.clone())),
            },
            // Refuse and keep the turn running: always `decline`. Codex 0.171 takes it even
            // when `availableDecisions` lists only `cancel` (live recording, round 2); `cancel`
            // would stop the turn, which is `Decision::Cancel`.
            Decision::Deny { .. } => match position("decline") {
                Some(i) => (pending.options[i].id.clone(), pending.wire[i].clone()),
                None => ("decline".into(), json!("decline")),
            },
            Decision::Cancel => match position("cancel") {
                Some(i) => (pending.options[i].id.clone(), pending.wire[i].clone()),
                None => ("cancel".into(), json!("cancel")),
            },
        };
        let p = self.pending.remove(index);
        let reply = match p.kind {
            ApprovalKind::Questions => {
                json!({"id":p.rpc_id, "error":{"code":-32000,"message":"user declined to answer"}})
            }
            ApprovalKind::Command | ApprovalKind::FileChange => {
                json!({"id":p.rpc_id,"result":{"decision": wire}})
            }
            ApprovalKind::Permissions => {
                let result = match choice.as_str() {
                    "accept" => json!({"permissions": p.requested, "scope": "turn"}),
                    "acceptForSession" => json!({"permissions": p.requested, "scope": "session"}),
                    // Grant nothing. The schema has no cancel; Cancel also interrupts below.
                    _ => json!({"permissions": {}}),
                };
                json!({"id":p.rpc_id,"result":result})
            }
        };
        let mut lines = vec![reply.to_string()];
        if matches!(p.kind, ApprovalKind::Permissions | ApprovalKind::Questions)
            && choice == "cancel"
            && let (Some(thread_id), Some(turn_id)) = (p.thread_id, p.turn_id)
        {
            let params = json!({"threadId": thread_id, "turnId": turn_id});
            lines.push(self.request(Outgoing::TurnInterrupt, params));
        }
        Ok(lines)
    }

    fn interrupt(&mut self) -> Result<Vec<String>, CodecError> {
        let Some(turn) = &self.turn else {
            return Ok(Vec::new());
        };
        let Some(turn_id) = turn.id.clone() else {
            return Err(CodecError::Busy);
        };
        let Some(thread_id) = self.thread_id.clone() else {
            return Err(CodecError::NotReady);
        };
        let params = json!({"threadId": thread_id, "turnId": turn_id});
        Ok(vec![self.request(Outgoing::TurnInterrupt, params)])
    }
}

fn events_only(events: Vec<Event>) -> Decoded {
    Decoded {
        events,
        replies: Vec::new(),
    }
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// v2 `UserInput` text item.
fn text_input(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

/// Our outgoing ids are integers; accept a numeric string echo too.
fn rpc_int(id: &Value) -> Option<i64> {
    id.as_i64()
        .or_else(|| id.as_str().and_then(|s| s.parse().ok()))
}

fn joined(item: &Value, key: &str) -> Option<String> {
    let parts: Vec<&str> = item
        .get(key)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let text = parts.join("\n");
    (!text.is_empty()).then_some(text)
}

fn option(id: &str, label: &str, kind: PermissionKind) -> PermissionOption {
    PermissionOption {
        id: id.into(),
        label: label.into(),
        kind,
    }
}

/// Fixed options whose wire value is their id (the schema's decision spelling).
fn with_wire(options: Vec<PermissionOption>) -> Vec<(PermissionOption, Value)> {
    options
        .into_iter()
        .map(|o| {
            let wire = json!(o.id);
            (o, wire)
        })
        .collect()
}

/// Options built only from `availableDecisions`, when the request carries a usable list. A
/// string names a decision; a one-key object is an amendment, sent back as that object.
fn from_available(params: &Value) -> Option<Vec<(PermissionOption, Value)>> {
    let list = params.get("availableDecisions")?.as_array()?;
    let entries: Vec<(PermissionOption, Value)> = list
        .iter()
        .filter_map(|entry| {
            let built = match entry {
                Value::String(name) => match name.as_str() {
                    "accept" => option("accept", "Allow once", PermissionKind::AllowOnce),
                    "acceptForSession" => option(
                        "acceptForSession",
                        "Allow for this session",
                        PermissionKind::AllowAlways,
                    ),
                    "decline" => option("decline", "Decline", PermissionKind::RejectOnce),
                    "cancel" => option(
                        "cancel",
                        "Decline and stop the turn",
                        PermissionKind::RejectOnce,
                    ),
                    _ => return None,
                },
                Value::Object(map) if map.len() == 1 => {
                    let key = map.keys().next()?;
                    let kind = if key.starts_with("accept") {
                        PermissionKind::AllowAlways
                    } else {
                        PermissionKind::RejectOnce
                    };
                    option(key, key, kind)
                }
                _ => return None,
            };
            Some((built, entry.clone()))
        })
        .collect();
    // Keep the fixed fallback when nothing usable was offered.
    (!entries.is_empty()).then_some(entries)
}

/// Option ids are the schema's decision spellings, so `Select` maps 1:1 to the reply.
fn decision_options(for_session: bool, cancel: bool) -> Vec<PermissionOption> {
    let mut options = vec![option("accept", "Allow once", PermissionKind::AllowOnce)];
    if for_session {
        options.push(option(
            "acceptForSession",
            "Allow for this session",
            PermissionKind::AllowAlways,
        ));
    }
    options.push(option("decline", "Decline", PermissionKind::RejectOnce));
    if cancel {
        options.push(option(
            "cancel",
            "Decline and stop the turn",
            PermissionKind::RejectOnce,
        ));
    }
    options
}

fn change_paths(item: &Value) -> String {
    item.get("changes")
        .and_then(Value::as_array)
        .map(|changes| {
            changes
                .iter()
                .filter_map(|c| str_at(c, "path"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn permissions_summary(params: &Value) -> String {
    let mut parts = Vec::new();
    let perms = params.get("permissions").unwrap_or(&Value::Null);
    if let Some(fs) = perms.get("fileSystem") {
        for access in ["read", "write"] {
            let paths: Vec<&str> = fs
                .get(access)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !paths.is_empty() {
                parts.push(format!("{access} {}", paths.join(", ")));
            }
        }
        if fs
            .get("entries")
            .and_then(Value::as_array)
            .is_some_and(|e| !e.is_empty())
        {
            parts.push("file system entries".into());
        }
    }
    let network = perms.get("network").and_then(|n| n.get("enabled"));
    if network.and_then(Value::as_bool) == Some(true) {
        parts.push("network access".into());
    }
    let mut summary = if parts.is_empty() {
        "additional permissions".to_owned()
    } else {
        parts.join("; ")
    };
    if let Some(reason) = str_at(params, "reason") {
        summary = format!("{summary} ({})", one_line(reason, SUMMARY_MAX));
    }
    one_line(&summary, SUMMARY_MAX)
}

fn tool_summary(item: &Value) -> String {
    let text = match str_at(item, "type").unwrap_or("") {
        "commandExecution" => str_at(item, "command").unwrap_or("").to_owned(),
        "fileChange" => change_paths(item),
        "mcpToolCall" => format!(
            "{}/{}",
            str_at(item, "server").unwrap_or("?"),
            str_at(item, "tool").unwrap_or("?")
        ),
        "dynamicToolCall" => str_at(item, "tool").unwrap_or("").to_owned(),
        "webSearch" => str_at(item, "query").unwrap_or("").to_owned(),
        "collabAgentToolCall" => {
            let tool = str_at(item, "tool").unwrap_or("agent");
            match str_at(item, "prompt") {
                Some(p) => format!("{tool}: {p}"),
                None => tool.to_owned(),
            }
        }
        "imageGeneration" => str_at(item, "revisedPrompt")
            .unwrap_or("image generation")
            .to_owned(),
        other => other.to_owned(),
    };
    one_line(&text, SUMMARY_MAX)
}

fn tool_status(item: &Value) -> ToolStatus {
    if item.get("success").and_then(Value::as_bool) == Some(false) {
        return ToolStatus::Failed;
    }
    match str_at(item, "status") {
        // webSearch items carry no status.
        None | Some("completed") => ToolStatus::Completed,
        Some("declined") => ToolStatus::Declined,
        Some(_) => ToolStatus::Failed,
    }
}

fn tool_output(item: &Value) -> Option<String> {
    if let Some(out) = str_at(item, "aggregatedOutput") {
        return Some(out.to_owned());
    }
    if let Some(msg) = item.get("error").and_then(|e| str_at(e, "message")) {
        return Some(msg.to_owned());
    }
    match item.get("result") {
        Some(r) if !r.is_null() => Some(r.to_string()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "codex_replay_tests.rs"]
mod replay_tests;
