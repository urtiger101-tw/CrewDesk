//! ACP (Agent Client Protocol, from Zed): JSON-RPC 2.0 over stdio, one message per line.
//! Launched as `agy acp` or `gemini --experimental-acp`. Pure state machine: no IO.
//!
//! Known contract gaps (see the adapter owner's report):
//! - [`Codec::prompt`] returns only lines, so the synthesized [`Event::TurnStarted`] is queued and
//!   delivered by the next `decode` or `on_eof` call.
//! - `model` and `approval` in [`LaunchOptions`] are ignored: ACP has no launch flag for them.
use crate::event::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The ACP protocol version this codec speaks.
const PROTOCOL_VERSION: u64 = 1;
/// JSON-RPC "method not found", used for every server-to-client request we do not support.
const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// `start` has not been called.
    Idle,
    /// Waiting for the `initialize` or `session/new` / `session/load` response.
    Handshake,
    /// A prompt may be sent.
    Ready,
    /// A fatal error or stdout EOF ended the session.
    Closed,
}

/// What an outgoing request id was sent for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Initialize,
    SessionNew,
    SessionLoad,
    Prompt,
}

/// A `session/request_permission` that has not ended yet.
struct OpenPermission {
    request_id: String,
    /// The agent's JSON-RPC id, echoed back verbatim in the reply.
    rpc_id: Value,
    options: Vec<PermissionOption>,
    /// Answered with `cancelled` by [`Codec::interrupt`]. It stays listed until the turn ends so
    /// that [`Event::PermissionResolved`] is emitted before [`Event::TurnCompleted`].
    answered: bool,
}

/// What a `session/request_permission` said about a tool call, kept so a later
/// `tool_call_update` for an id never seen as `tool_call` can still be paired.
#[derive(Clone)]
struct ToolHint {
    name: Option<String>,
    title: Option<String>,
    raw_input: Option<Value>,
}

pub struct AcpCodec {
    flavor: AcpFlavor,
    phase: Phase,
    next_id: i64,
    pending: HashMap<i64, Pending>,
    /// Remembered from [`Codec::start`] for `session/new` and `session/load`.
    cwd: String,
    resume: Option<String>,
    session_id: Option<String>,
    /// `agentCapabilities.loadSession` from the initialize response.
    load_supported: bool,
    /// Auth method ids from the initialize response, named in auth-related errors.
    auth_methods: Vec<String>,
    /// Between `session/load` and its response: `session/update` replay is skipped.
    loading: bool,
    turn_active: bool,
    permissions: Vec<OpenPermission>,
    permission_seq: u64,
    /// Set by `interrupt` or a `Cancel` decision; a failed prompt response then ends the turn as
    /// `Interrupted`. Cleared when the turn ends.
    interrupt_requested: bool,
    /// Tool call ids already reported as `ToolCall` in the running turn.
    tool_seen: HashSet<String>,
    tool_hints: HashMap<String, ToolHint>,
    /// Events that `prompt` must synthesize but cannot return; drained by the next `decode`.
    queued: Vec<Event>,
}

impl AcpCodec {
    pub fn new(flavor: AcpFlavor) -> Self {
        Self {
            flavor,
            phase: Phase::Idle,
            next_id: 1,
            pending: HashMap::new(),
            cwd: String::new(),
            resume: None,
            session_id: None,
            load_supported: false,
            auth_methods: Vec::new(),
            loading: false,
            turn_active: false,
            permissions: Vec::new(),
            permission_seq: 0,
            interrupt_requested: false,
            tool_seen: HashSet::new(),
            tool_hints: HashMap::new(),
            queued: Vec::new(),
        }
    }

    fn alloc(&mut self, pending: Pending) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, pending);
        id
    }

    fn session_new_line(&mut self) -> String {
        let id = self.alloc(Pending::SessionNew);
        rpc_request(
            id,
            "session/new",
            json!({"cwd": self.cwd, "mcpServers": []}),
        )
    }

    /// Build the error event for a failed handshake or turn request.
    fn fatal(&self, what: &str, err: &Value) -> Event {
        let message = error_message(err, "no message");
        let code = match err.get("code") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        };
        let auth_related = message.to_ascii_lowercase().contains("auth")
            || code.to_ascii_lowercase().contains("auth");
        let mut text = format!("{what}: {message}");
        if !code.is_empty() {
            text = format!("{text} (code {code})");
        }
        if auth_related && !self.auth_methods.is_empty() {
            text = format!("{text}; authMethods: {}", self.auth_methods.join(", "));
        }
        Event::Error {
            message: text,
            fatal: true,
        }
    }

    fn on_response(
        &mut self,
        id: &Value,
        obj: &serde_json::Map<String, Value>,
    ) -> (Vec<Event>, Vec<String>) {
        let Some(n) = id.as_i64() else {
            return (
                vec![event_error(
                    "response id was not sent by this client",
                    false,
                )],
                Vec::new(),
            );
        };
        let Some(kind) = self.pending.remove(&n) else {
            return (
                vec![event_error(
                    format!("response to unknown request id {n}"),
                    false,
                )],
                Vec::new(),
            );
        };
        let err = obj.get("error");
        let result = obj.get("result").cloned().unwrap_or(Value::Null);
        match kind {
            Pending::Initialize => self.on_initialize(err, &result),
            Pending::SessionNew => self.on_session_new(err, &result),
            Pending::SessionLoad => self.on_session_load(err, &result),
            Pending::Prompt => self.on_prompt(err, &result),
        }
    }

    fn on_initialize(&mut self, err: Option<&Value>, result: &Value) -> (Vec<Event>, Vec<String>) {
        if let Some(err) = err {
            self.phase = Phase::Closed;
            return (vec![self.fatal("initialize failed", err)], Vec::new());
        }
        self.load_supported = result
            .pointer("/agentCapabilities/loadSession")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.auth_methods = auth_method_ids(result);
        match self.resume.clone() {
            Some(session) if self.load_supported => {
                self.loading = true;
                self.session_id = Some(session.clone());
                let id = self.alloc(Pending::SessionLoad);
                let params = json!({"sessionId": session, "cwd": self.cwd, "mcpServers": []});
                (Vec::new(), vec![rpc_request(id, "session/load", params)])
            }
            Some(_) => {
                let note = event_error(
                    "resume is not supported: the agent did not advertise agentCapabilities.loadSession; starting a new session",
                    false,
                );
                (vec![note], vec![self.session_new_line()])
            }
            None => (Vec::new(), vec![self.session_new_line()]),
        }
    }

    fn on_session_new(&mut self, err: Option<&Value>, result: &Value) -> (Vec<Event>, Vec<String>) {
        if let Some(err) = err {
            self.phase = Phase::Closed;
            return (vec![self.fatal("session/new failed", err)], Vec::new());
        }
        match result.get("sessionId").and_then(Value::as_str) {
            Some(session) => {
                self.session_id = Some(session.to_string());
                self.phase = Phase::Ready;
                let started = Event::SessionStarted {
                    session_id: session.to_string(),
                    model: model_of(result),
                };
                (vec![started], Vec::new())
            }
            None => {
                self.phase = Phase::Closed;
                (
                    vec![event_error("session/new response has no sessionId", true)],
                    Vec::new(),
                )
            }
        }
    }

    fn on_session_load(
        &mut self,
        err: Option<&Value>,
        result: &Value,
    ) -> (Vec<Event>, Vec<String>) {
        self.loading = false;
        if let Some(err) = err {
            self.phase = Phase::Closed;
            return (vec![self.fatal("session/load failed", err)], Vec::new());
        }
        self.phase = Phase::Ready;
        let session = self.session_id.clone().unwrap_or_default();
        (
            vec![Event::SessionStarted {
                session_id: session,
                model: model_of(result),
            }],
            Vec::new(),
        )
    }

    fn on_prompt(&mut self, err: Option<&Value>, result: &Value) -> (Vec<Event>, Vec<String>) {
        if !self.turn_active {
            return (Vec::new(), Vec::new());
        }
        let outcome = if let Some(err) = err {
            if self.interrupt_requested {
                // The agent failed the prompt after we asked it to stop: that is an interrupt.
                TurnOutcome::Interrupted
            } else {
                TurnOutcome::Failed {
                    message: error_message(err, "session/prompt failed"),
                }
            }
        } else {
            match result.get("stopReason").and_then(Value::as_str) {
                Some("end_turn") => TurnOutcome::Completed,
                Some("cancelled") => TurnOutcome::Interrupted,
                Some(reason) => TurnOutcome::Stopped {
                    reason: reason.to_string(),
                },
                None => TurnOutcome::Failed {
                    message: "session/prompt response has no stopReason".into(),
                },
            }
        };
        // Usage is reported only by a successful prompt response.
        let usage = if err.is_none() {
            prompt_usage(result)
        } else {
            None
        };
        (self.finish_turn(outcome, usage), Vec::new())
    }

    fn on_notification(&mut self, method: &str, params: &Value) -> Vec<Event> {
        match method {
            "session/update" => self.session_update(params),
            other => vec![Event::Unknown {
                raw_type: other.to_string(),
            }],
        }
    }

    fn session_update(&mut self, params: &Value) -> Vec<Event> {
        if self.loading {
            return Vec::new();
        }
        let session = params.get("sessionId").and_then(Value::as_str);
        if session.is_none() || session != self.session_id.as_deref() {
            return Vec::new();
        }
        let Some(update) = params.get("update") else {
            return vec![unknown("session/update")];
        };
        let Some(kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
            return vec![unknown("session/update")];
        };
        match kind {
            "agent_message_chunk" => match content_text(update) {
                Some(text) => vec![Event::AssistantText {
                    item_id: None,
                    text,
                    delta: true,
                }],
                None => vec![unknown(&format!("session/update/{kind}"))],
            },
            "agent_thought_chunk" => match content_text(update) {
                Some(text) => vec![Event::Reasoning {
                    item_id: None,
                    text,
                    delta: true,
                }],
                None => vec![unknown(&format!("session/update/{kind}"))],
            },
            "tool_call" => self.tool_call(update),
            "tool_call_update" => self.tool_call_update(update),
            "session_info_update" => vec![Event::SessionInfo {
                title: update
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }],
            // Context-size meter and command list: nothing for the caller.
            "usage_update" | "available_commands_update" => Vec::new(),
            other => vec![unknown(&format!("session/update/{other}"))],
        }
    }

    fn on_request(
        &mut self,
        id: &Value,
        method: &str,
        params: &Value,
    ) -> (Vec<Event>, Vec<String>) {
        if !matches!(id, Value::String(_) | Value::Number(_) | Value::Null) {
            return (
                vec![event_error(
                    "request id must be a string, number or null",
                    false,
                )],
                Vec::new(),
            );
        }
        match method {
            "session/request_permission" => self.permission_request(id, params),
            other => (
                vec![unknown(other)],
                vec![reply_error(
                    id,
                    METHOD_NOT_FOUND,
                    &format!("method not supported by this client: {other}"),
                )],
            ),
        }
    }

    fn permission_request(&mut self, id: &Value, params: &Value) -> (Vec<Event>, Vec<String>) {
        let session = params.get("sessionId").and_then(Value::as_str);
        if session.is_none() || session != self.session_id.as_deref() {
            return (
                vec![unknown("session/request_permission")],
                vec![reply_result(id, cancelled())],
            );
        }
        let tool_call = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let options: Vec<PermissionOption> = params
            .get("options")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(parse_option).collect())
            .unwrap_or_default();
        if options.is_empty() {
            return (
                vec![event_error(
                    "session/request_permission has no usable options; cancelled",
                    false,
                )],
                vec![reply_result(id, cancelled())],
            );
        }
        self.permission_seq += 1;
        let request_id = format!("acp-perm-{}", self.permission_seq);
        let tool = tool_name(&tool_call).unwrap_or_else(|| "tool".to_string());
        let summary = tool_call
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input = tool_input(&tool_call).unwrap_or_else(|| tool_call.clone());
        // The tool call counts as seen only when a later update reports it; remember what the
        // permission said so a synthesized `ToolCall` can still carry the title and name.
        if let Some(call) = tool_call.get("toolCallId").and_then(Value::as_str) {
            self.tool_hints.insert(
                call.to_string(),
                ToolHint {
                    name: tool_name(&tool_call),
                    title: tool_call
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    raw_input: tool_input(&tool_call),
                },
            );
        }
        self.permissions.push(OpenPermission {
            request_id: request_id.clone(),
            rpc_id: id.clone(),
            options: options.clone(),
            answered: false,
        });
        (
            vec![Event::PermissionRequest(PermissionRequest {
                request_id,
                tool,
                summary,
                input,
                options,
                questions: Vec::new(),
            })],
            Vec::new(),
        )
    }

    /// Emit [`Event::PermissionResolved`] for every listed request, then end the turn.
    fn finish_turn(&mut self, outcome: TurnOutcome, usage: Option<Usage>) -> Vec<Event> {
        let mut events = self.resolve_permissions();
        self.turn_active = false;
        self.interrupt_requested = false;
        self.tool_seen.clear();
        self.tool_hints.clear();
        events.push(Event::TurnCompleted {
            turn_id: None,
            outcome,
            usage,
        });
        events
    }

    fn resolve_permissions(&mut self) -> Vec<Event> {
        self.permissions
            .drain(..)
            .map(|open| Event::PermissionResolved {
                request_id: open.request_id,
            })
            .collect()
    }
}

impl Codec for AcpCodec {
    fn provider(&self) -> Provider {
        Provider::Acp(self.flavor)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: self.provider(),
            streaming_text: true,
            permission_requests: true,
            steer_mid_turn: false,
            interrupt: true,
            resume: true,
            enforces_read_only: false,
            notes: vec![
                "resume depends on the agent's agentCapabilities.loadSession; without it a new session starts".into(),
                "model and approval cannot be set by launch flag; the codec ignores them".into(),
                "ACP has no client-enforced read-only mode".into(),
            ],
        }
    }

    fn launch_args(&self, _opts: &LaunchOptions) -> Vec<String> {
        match self.flavor {
            AcpFlavor::Agy => vec!["acp".into()],
            AcpFlavor::Gemini => vec!["--experimental-acp".into()],
        }
    }

    fn start(&mut self, opts: &LaunchOptions) -> Vec<String> {
        self.cwd = opts.cwd.to_string_lossy().into_owned();
        self.resume = opts.resume.clone();
        self.phase = Phase::Handshake;
        let id = self.alloc(Pending::Initialize);
        vec![rpc_request(
            id,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false
                }
            }),
        )]
    }

    fn decode(&mut self, line: &str) -> Decoded {
        let mut events = std::mem::take(&mut self.queued);
        let mut replies = Vec::new();
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                events.push(event_error(format!("line is not JSON: {e}"), false));
                return Decoded { events, replies };
            }
        };
        let Some(obj) = value.as_object() else {
            events.push(event_error("JSON-RPC message is not an object", false));
            return Decoded { events, replies };
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            events.push(event_error("message has no jsonrpc 2.0 field", false));
            return Decoded { events, replies };
        }
        let params = obj.get("params").unwrap_or(&Value::Null);
        let (mut new_events, mut new_replies) = match (obj.get("method"), obj.get("id")) {
            (Some(Value::String(method)), Some(id)) => self.on_request(id, method, params),
            (Some(Value::String(method)), None) => {
                (self.on_notification(method, params), Vec::new())
            }
            (None, Some(id)) if crate::has_reply_payload(obj) => self.on_response(id, obj),
            _ => (
                vec![event_error("invalid JSON-RPC message", false)],
                Vec::new(),
            ),
        };
        events.append(&mut new_events);
        replies.append(&mut new_replies);
        Decoded { events, replies }
    }

    fn on_eof(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.queued);
        events.push(Event::Error {
            message: "agent closed its output".into(),
            fatal: true,
        });
        self.phase = Phase::Closed;
        self.loading = false;
        self.pending.clear();
        if self.turn_active {
            events.extend(self.finish_turn(
                TurnOutcome::Failed {
                    message: "agent exited before the turn finished".into(),
                },
                None,
            ));
        } else {
            events.extend(self.resolve_permissions());
        }
        events
    }

    fn ready(&self) -> bool {
        self.phase == Phase::Ready
    }

    fn turn_running(&self) -> bool {
        self.turn_active
    }

    fn prompt(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        if self.phase != Phase::Ready {
            return Err(CodecError::NotReady);
        }
        if self.turn_active {
            return Err(CodecError::Busy);
        }
        let Some(session) = self.session_id.clone() else {
            return Err(CodecError::NotReady);
        };
        let id = self.alloc(Pending::Prompt);
        self.turn_active = true;
        self.queued.push(Event::TurnStarted { turn_id: None });
        Ok(vec![rpc_request(
            id,
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}),
        )])
    }

    fn steer(&mut self, _text: &str) -> Result<Vec<String>, CodecError> {
        Err(CodecError::Unsupported("steer_mid_turn"))
    }

    fn respond_permission(
        &mut self,
        request_id: &str,
        decision: &Decision,
    ) -> Result<Vec<String>, CodecError> {
        let index = self
            .permissions
            .iter()
            .position(|open| open.request_id == request_id && !open.answered)
            .ok_or_else(|| CodecError::UnknownRequest(request_id.into()))?;
        let open = &self.permissions[index];
        let outcome = match decision {
            Decision::Answer { .. } => {
                return Err(CodecError::InvalidAnswer(
                    "ACP permission requests have no questions".into(),
                ));
            }
            Decision::Select { option_id } => {
                if !open.options.iter().any(|option| option.id == *option_id) {
                    return Err(CodecError::UnknownRequest(option_id.clone()));
                }
                selected(option_id)
            }
            // ACP has no deny message; the turn continues with the reject-once option.
            Decision::Deny { .. } => match first_reject(&open.options) {
                Some(option_id) => selected(&option_id),
                None => cancelled(),
            },
            Decision::Cancel => cancelled(),
        };
        let reply = reply_result(&open.rpc_id, outcome);
        self.permissions.remove(index);
        let mut lines = vec![reply];
        // Cancel ends the turn, like interrupt: the agent must hear session/cancel.
        if *decision == Decision::Cancel {
            lines.extend(self.cancel_turn_lines());
        }
        Ok(lines)
    }

    fn interrupt(&mut self) -> Result<Vec<String>, CodecError> {
        Ok(self.cancel_turn_lines())
    }
}

impl AcpCodec {
    /// `session/cancel` plus a `cancelled` reply for every unanswered permission request. Empty
    /// when no turn runs.
    fn cancel_turn_lines(&mut self) -> Vec<String> {
        if !self.turn_active {
            return Vec::new();
        }
        let Some(session) = self.session_id.clone() else {
            return Vec::new();
        };
        self.interrupt_requested = true;
        let mut lines = vec![rpc_notification(
            "session/cancel",
            json!({"sessionId": session}),
        )];
        for open in self.permissions.iter_mut().filter(|open| !open.answered) {
            open.answered = true;
            lines.push(reply_result(&open.rpc_id, cancelled()));
        }
        lines
    }

    fn tool_call(&mut self, update: &Value) -> Vec<Event> {
        let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return vec![event_error("tool_call has no toolCallId", false)];
        };
        let name = tool_name(update).unwrap_or_else(|| "tool".to_string());
        let summary = update
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input = tool_input(update).unwrap_or_else(|| update.clone());
        self.tool_seen.insert(call_id.to_string());
        let mut events = vec![Event::ToolCall {
            call_id: call_id.to_string(),
            name,
            summary,
            input,
        }];
        // A call that arrives already finished still pairs: ToolCall, then ToolResult.
        if let Some(status) = terminal_status(update) {
            events.push(Event::ToolResult {
                call_id: call_id.to_string(),
                status,
                output: tool_output_text(update.get("content")),
            });
        }
        events
    }

    fn tool_call_update(&mut self, update: &Value) -> Vec<Event> {
        // `in_progress` and `pending` updates are not reported: only the end of a tool call is an
        // event.
        let Some(status) = terminal_status(update) else {
            return Vec::new();
        };
        let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return vec![event_error("tool_call_update has no toolCallId", false)];
        };
        let mut events = Vec::new();
        if !self.tool_seen.contains(call_id) {
            // Never seen as tool_call (e.g. only inside session/request_permission): synthesize
            // the ToolCall so consumers can pair the result.
            let hint = self.tool_hints.get(call_id).cloned();
            let name = tool_name(update)
                .or_else(|| hint.as_ref().and_then(|h| h.name.clone()))
                .unwrap_or_else(|| "tool".to_string());
            let summary = update
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| hint.as_ref().and_then(|h| h.title.clone()))
                .unwrap_or_default();
            let input = tool_input(update)
                .or_else(|| hint.as_ref().and_then(|h| h.raw_input.clone()))
                .unwrap_or_else(|| update.clone());
            self.tool_seen.insert(call_id.to_string());
            events.push(Event::ToolCall {
                call_id: call_id.to_string(),
                name,
                summary,
                input,
            });
        }
        events.push(Event::ToolResult {
            call_id: call_id.to_string(),
            status,
            output: tool_output_text(update.get("content")),
        });
        events
    }
}

fn rpc_request(id: i64, method: &str, params: Value) -> String {
    to_line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

fn rpc_notification(method: &str, params: Value) -> String {
    to_line(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
}

fn reply_result(id: &Value, result: Value) -> String {
    to_line(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn reply_error(id: &Value, code: i64, message: &str) -> String {
    to_line(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
}

fn to_line(value: &Value) -> String {
    // Serializing a `Value` cannot fail; the empty fallback only avoids a panic path.
    serde_json::to_string(value).unwrap_or_default()
}

fn event_error(message: impl Into<String>, fatal: bool) -> Event {
    Event::Error {
        message: message.into(),
        fatal,
    }
}

fn unknown(raw_type: &str) -> Event {
    Event::Unknown {
        raw_type: raw_type.to_string(),
    }
}

fn error_message(err: &Value, fallback: &str) -> String {
    err.get("message")
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_string()
}

fn auth_method_ids(result: &Value) -> Vec<String> {
    result
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("id").and_then(Value::as_str))
                })
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The tool name of a tool call or permission update: `name` (agy sends `write_file`), else
/// `kind` (`edit`, `read`, `execute`).
fn tool_name(update: &Value) -> Option<String> {
    update
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| update.get("kind").and_then(Value::as_str))
        .map(str::to_string)
}

/// The tool input: `rawInput`, else `args` (agy), else the caller falls back to the whole update.
fn tool_input(update: &Value) -> Option<Value> {
    update
        .get("rawInput")
        .or_else(|| update.get("args"))
        .cloned()
}

/// Usage from a `session/prompt` result. Cached reads and writes are input tokens too, so
/// `input_tokens` is comparable with the other providers.
fn prompt_usage(result: &Value) -> Option<Usage> {
    let usage = result.get("usage")?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    let fresh = count("inputTokens");
    let cached_read = count("cachedReadTokens");
    let cached_write = count("cachedWriteTokens");
    let input = [fresh, cached_read, cached_write]
        .iter()
        .any(Option::is_some)
        .then(|| fresh.unwrap_or(0) + cached_read.unwrap_or(0) + cached_write.unwrap_or(0));
    let output = count("outputTokens");
    (input.is_some() || output.is_some()).then_some(Usage {
        input_tokens: input,
        output_tokens: output,
        cost_usd: None,
    })
}

/// `content.text` of an `agent_message_chunk` / `agent_thought_chunk`.
fn content_text(update: &Value) -> Option<String> {
    update
        .pointer("/content/text")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// `Completed` or `Failed` when the update carries a terminal status; `None` otherwise.
fn terminal_status(update: &Value) -> Option<ToolStatus> {
    match update.get("status").and_then(Value::as_str) {
        Some("completed") => Some(ToolStatus::Completed),
        Some("failed") => Some(ToolStatus::Failed),
        _ => None,
    }
}

/// The model from a session result: the `configOptions` entry with id "model" and its
/// `currentValue`.
fn model_of(result: &Value) -> Option<String> {
    result
        .get("configOptions")?
        .as_array()?
        .iter()
        .find(|option| option.get("id").and_then(Value::as_str) == Some("model"))?
        .get("currentValue")?
        .as_str()
        .map(str::to_string)
}

/// The text of a tool call's content blocks (`{type: "content", content: {type: "text"}}`).
fn tool_output_text(content: Option<&Value>) -> Option<String> {
    let items = content?.as_array()?;
    let texts: Vec<&str> = items
        .iter()
        .filter_map(|item| item.pointer("/content/text").and_then(Value::as_str))
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

fn parse_option(item: &Value) -> Option<PermissionOption> {
    let id = item.get("optionId").and_then(Value::as_str)?;
    let label = item.get("name").and_then(Value::as_str).unwrap_or(id);
    let kind = match item.get("kind").and_then(Value::as_str)? {
        "allow_once" => PermissionKind::AllowOnce,
        "allow_always" => PermissionKind::AllowAlways,
        "reject_once" => PermissionKind::RejectOnce,
        "reject_always" => PermissionKind::RejectAlways,
        _ => return None,
    };
    Some(PermissionOption {
        id: id.to_string(),
        label: label.to_string(),
        kind,
    })
}

fn first_reject(options: &[PermissionOption]) -> Option<String> {
    options
        .iter()
        .find(|option| option.kind == PermissionKind::RejectOnce)
        .or_else(|| {
            options
                .iter()
                .find(|option| option.kind == PermissionKind::RejectAlways)
        })
        .map(|option| option.id.clone())
}

fn selected(option_id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option_id}})
}

fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "acp_replay_tests.rs"]
mod replay_tests;
