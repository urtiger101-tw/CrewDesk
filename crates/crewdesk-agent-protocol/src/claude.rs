//! Claude Code `stream-json` codec.
//!
//! Drives `claude -p --input-format stream-json --output-format stream-json ...` the way the
//! Claude Agent SDK does. There is no published spec for the control protocol
//! (`control_request` / `control_response`); the shapes below follow the SDK's behaviour and
//! are pinned by synthesized fixtures until round 2 records real ones.
//!
//! Design choices:
//! - Sub-agent traffic (any `assistant` / `user` / `stream_event` / `result` message whose
//!   `parent_tool_use_id` is non-null) is skipped entirely, so it can neither start nor end the
//!   session's turn and cannot be confused with the main agent's tool calls. Permission
//!   requests that a sub-agent raises are still surfaced (they block the CLI otherwise).
//! - `Codec::prompt` returns lines only, so the synthesized `TurnStarted` is queued and
//!   delivered at the front of the next `decode` / `on_eof` result.
//! - Inbound request ids are echoed back verbatim in replies (they may be strings or numbers).
use crate::event::*;
use crate::questions::{QuestionFormat, parse_questions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "claude_replay_tests.rs"]
mod replay_tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtlKind {
    Initialize,
    Interrupt,
}

#[derive(Debug)]
struct PendingPermission {
    /// Key shown to the caller (string form of `raw_id`).
    key: String,
    /// The request id exactly as the agent sent it, echoed in the reply.
    raw_id: Value,
    input: Value,
    suggestions: Option<Value>,
    questions: Vec<Question>,
    /// A deny reply was already written (by `interrupt`); it is only waiting to be resolved.
    answered: bool,
    /// Only deny is allowed (plan mode must not be left through ExitPlanMode).
    deny_only: bool,
}

pub struct ClaudeCodec {
    next_id: u64,
    own_requests: HashMap<String, CtlKind>,
    ready: bool,
    turn: bool,
    interrupt_requested: bool,
    session_id: Option<String>,
    /// Message id from the latest `message_start`, used as `item_id` for deltas.
    message_id: Option<String>,
    pending: Vec<PendingPermission>,
    queued: Vec<Event>,
    /// From `start`; read-only until told otherwise.
    approval: ApprovalMode,
}

impl Default for ClaudeCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeCodec {
    pub fn new() -> Self {
        Self {
            next_id: 0,
            own_requests: HashMap::new(),
            ready: false,
            turn: false,
            interrupt_requested: false,
            session_id: None,
            message_id: None,
            pending: Vec::new(),
            queued: Vec::new(),
            approval: ApprovalMode::ReadOnly,
        }
    }

    fn control_request(&mut self, kind: CtlKind, request: Value) -> String {
        self.next_id += 1;
        let id = format!("crewdesk-{}", self.next_id);
        self.own_requests.insert(id.clone(), kind);
        json!({"type": "control_request", "request_id": id, "request": request}).to_string()
    }

    fn learn_session(&mut self, id: &str) {
        if !id.is_empty() {
            self.session_id = Some(id.to_owned());
        }
    }

    fn resolve_all(&mut self, events: &mut Vec<Event>) {
        for p in self.pending.drain(..) {
            events.push(Event::PermissionResolved { request_id: p.key });
        }
    }

    fn decode_inner(&mut self, line: &str) -> Decoded {
        let value: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return error_event(format!("not JSON: {e}")),
        };
        let Some(obj) = value.as_object() else {
            return error_event("JSON line is not an object".into());
        };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return error_event("JSON line has no string `type`".into());
        };
        match kind {
            "control_response" => self.on_control_response(obj),
            "control_request" => self.on_control_request(obj),
            "control_cancel_request" => self.on_cancel(obj),
            "system" => self.on_system(obj),
            "stream_event" => self.on_stream_event(obj),
            "assistant" => self.on_assistant(obj),
            "user" => self.on_user(obj),
            "result" => self.on_result(obj),
            // Heartbeat and rate-limit meter; carry nothing for the caller.
            "keep_alive" | "rate_limit_event" => Decoded::default(),
            other => Decoded::event(Event::Unknown {
                raw_type: other.to_owned(),
            }),
        }
    }

    fn on_control_response(&mut self, obj: &Map<String, Value>) -> Decoded {
        let Some(resp) = obj.get("response").and_then(Value::as_object) else {
            return error_event("control_response without `response`".into());
        };
        let id = resp.get("request_id").and_then(Value::as_str).unwrap_or("");
        let ok = match resp.get("subtype").and_then(Value::as_str) {
            Some("success") => true,
            Some("error") => false,
            _ => return error_event("control_response without a success or error subtype".into()),
        };
        let Some(kind) = self.own_requests.remove(id) else {
            return Decoded::event(Event::Unknown {
                raw_type: "control_response".into(),
            });
        };
        match (kind, ok) {
            (CtlKind::Initialize, true) => {
                self.ready = true;
                Decoded::default()
            }
            (CtlKind::Initialize, false) => Decoded::event(Event::Error {
                message: format!("initialize failed: {}", error_text(resp)),
                fatal: true,
            }),
            (CtlKind::Interrupt, true) => Decoded::default(),
            (CtlKind::Interrupt, false) => Decoded::event(Event::Error {
                message: format!("interrupt failed: {}", error_text(resp)),
                fatal: false,
            }),
        }
    }

    fn on_control_request(&mut self, obj: &Map<String, Value>) -> Decoded {
        let Some(raw_id) = obj.get("request_id").filter(|v| !v.is_null()) else {
            return error_event("control_request without request_id".into());
        };
        let request = obj.get("request").and_then(Value::as_object);
        let subtype = request
            .and_then(|r| r.get("subtype"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let (Some(request), "can_use_tool") = (request, subtype) else {
            let reply = json!({"type": "control_response", "response": {
                "subtype": "error",
                "request_id": raw_id,
                "error": format!("unsupported control request subtype: {subtype:?}"),
            }});
            return Decoded {
                events: vec![Event::Unknown {
                    raw_type: format!("control_request/{subtype}"),
                }],
                replies: vec![reply.to_string()],
            };
        };
        let key = match raw_id {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let tool = request
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let input = request.get("input").cloned().unwrap_or(Value::Null);
        let read_only = self.approval == ApprovalMode::ReadOnly;
        // Suggestions can widen permissions or switch mode; never forward them in read-only.
        let suggestions = request
            .get("permission_suggestions")
            .filter(|v| !v.is_null() && !read_only)
            .cloned();
        let deny_only = read_only && tool == "ExitPlanMode";
        let questions = if tool == "AskUserQuestion" {
            parse_questions(&input, QuestionFormat::Claude).unwrap_or_default()
        } else {
            Vec::new()
        };
        let summary = summarize(&tool, &input);
        // A re-sent id replaces the old entry rather than duplicating it.
        self.pending.retain(|p| p.key != key);
        self.pending.push(PendingPermission {
            key: key.clone(),
            raw_id: raw_id.clone(),
            input: input.clone(),
            suggestions,
            questions: questions.clone(),
            answered: false,
            deny_only,
        });
        let option = |id: &str, label: &str, kind| PermissionOption {
            id: id.into(),
            label: label.into(),
            kind,
        };
        let mut options = vec![
            option("allow_once", "Allow once", PermissionKind::AllowOnce),
            option("allow_always", "Always allow", PermissionKind::AllowAlways),
            option("deny", "Deny", PermissionKind::RejectOnce),
        ];
        if deny_only || !questions.is_empty() {
            options.retain(|o| o.kind == PermissionKind::RejectOnce);
        }
        Decoded::event(Event::PermissionRequest(PermissionRequest {
            request_id: key,
            tool,
            summary,
            input,
            questions,
            options,
        }))
    }

    fn on_cancel(&mut self, obj: &Map<String, Value>) -> Decoded {
        let key = match obj.get("request_id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => return error_event("cancel without request_id".into()),
            Some(other) => other.to_string(),
        };
        if let Some(pos) = self.pending.iter().position(|p| p.key == key) {
            self.pending.remove(pos);
            return Decoded::event(Event::PermissionResolved { request_id: key });
        }
        Decoded::default()
    }

    fn on_system(&mut self, obj: &Map<String, Value>) -> Decoded {
        let subtype = obj.get("subtype").and_then(Value::as_str).unwrap_or("");
        // Seen in live recordings: progress meters and command lists the caller does not show.
        if matches!(subtype, "status" | "thinking_tokens" | "commands_changed") {
            return Decoded::default();
        }
        if subtype != "init" {
            return Decoded::event(Event::Unknown {
                raw_type: format!("system/{subtype}"),
            });
        }
        let Some(id) = obj.get("session_id").and_then(Value::as_str) else {
            return error_event("system/init without session_id".into());
        };
        if self.session_id.as_deref() == Some(id) {
            return Decoded::default();
        }
        self.learn_session(id);
        Decoded::event(Event::SessionStarted {
            session_id: id.to_owned(),
            model: obj.get("model").and_then(Value::as_str).map(str::to_owned),
        })
    }

    fn on_stream_event(&mut self, obj: &Map<String, Value>) -> Decoded {
        if is_subagent(obj) {
            return Decoded::default();
        }
        let Some(event) = obj.get("event").and_then(Value::as_object) else {
            return Decoded::default();
        };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.message_id = event
                    .get("message")
                    .and_then(|m| m.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Decoded::default()
            }
            Some("message_stop") => {
                self.message_id = None;
                Decoded::default()
            }
            Some("content_block_delta") => {
                let Some(delta) = event.get("delta").and_then(Value::as_object) else {
                    return Decoded::default();
                };
                let item_id = self.message_id.clone();
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => match delta.get("text").and_then(Value::as_str) {
                        Some(text) => Decoded::event(Event::AssistantText {
                            item_id,
                            text: text.to_owned(),
                            delta: true,
                        }),
                        None => Decoded::default(),
                    },
                    Some("thinking_delta") => match delta.get("thinking").and_then(Value::as_str) {
                        Some(text) => Decoded::event(Event::Reasoning {
                            item_id,
                            text: text.to_owned(),
                            delta: true,
                        }),
                        None => Decoded::default(),
                    },
                    _ => Decoded::default(),
                }
            }
            _ => Decoded::default(),
        }
    }

    fn on_assistant(&mut self, obj: &Map<String, Value>) -> Decoded {
        if is_subagent(obj) {
            return Decoded::default();
        }
        let Some(message) = obj.get("message").and_then(Value::as_object) else {
            return error_event("assistant message without `message`".into());
        };
        let item_id = message.get("id").and_then(Value::as_str).map(str::to_owned);
        let mut events = Vec::new();
        match message.get("content") {
            Some(Value::String(text)) if !text.is_empty() => events.push(Event::AssistantText {
                item_id,
                text: text.clone(),
                delta: false,
            }),
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                            if !text.is_empty() {
                                events.push(Event::AssistantText {
                                    item_id: item_id.clone(),
                                    text: text.to_owned(),
                                    delta: false,
                                });
                            }
                        }
                        Some("thinking") => {
                            let text = block.get("thinking").and_then(Value::as_str).unwrap_or("");
                            if !text.is_empty() {
                                events.push(Event::Reasoning {
                                    item_id: item_id.clone(),
                                    text: text.to_owned(),
                                    delta: false,
                                });
                            }
                        }
                        Some("tool_use") => {
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown")
                                .to_owned();
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            events.push(Event::ToolCall {
                                call_id: block
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                                summary: summarize(&name, &input),
                                name,
                                input,
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Decoded {
            events,
            replies: Vec::new(),
        }
    }

    fn on_user(&mut self, obj: &Map<String, Value>) -> Decoded {
        if is_subagent(obj) {
            return Decoded::default();
        }
        let blocks = obj
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array);
        let mut events = Vec::new();
        for block in blocks.into_iter().flatten() {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
            events.push(Event::ToolResult {
                call_id: block
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                status: if failed {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Completed
                },
                output: result_text(block.get("content")),
            });
        }
        Decoded {
            events,
            replies: Vec::new(),
        }
    }

    fn on_result(&mut self, obj: &Map<String, Value>) -> Decoded {
        if is_subagent(obj) {
            return Decoded::default();
        }
        if !self.turn {
            return Decoded::event(Event::Unknown {
                raw_type: "result/without_turn".into(),
            });
        }
        let Some(subtype) = obj
            .get("subtype")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return error_event("result without a subtype".into());
        };
        let mut events = Vec::new();
        if self.session_id.is_none()
            && let Some(id) = obj.get("session_id").and_then(Value::as_str)
            && !id.is_empty()
        {
            self.learn_session(id);
            events.push(Event::SessionStarted {
                session_id: id.to_owned(),
                model: None,
            });
        }
        self.resolve_all(&mut events);
        let is_error = obj.get("is_error").and_then(Value::as_bool) == Some(true);
        let detail = || {
            if let Some(text) = obj.get("result").and_then(Value::as_str)
                && !text.is_empty()
            {
                return text.to_owned();
            }
            if let Some(errors) = obj.get("errors").and_then(Value::as_array) {
                let joined: Vec<&str> = errors.iter().filter_map(Value::as_str).collect();
                if !joined.is_empty() {
                    return joined.join("; ");
                }
            }
            subtype.to_owned()
        };
        let mut outcome = match subtype {
            "success" if is_error => TurnOutcome::Failed { message: detail() },
            "success" => TurnOutcome::Completed,
            "error_during_execution" => TurnOutcome::Failed { message: detail() },
            other => TurnOutcome::Stopped {
                reason: other.to_owned(),
            },
        };
        // GUESS: an interrupted turn ends with an error result; report it as Interrupted when
        // this codec asked for the interrupt.
        if self.interrupt_requested && !matches!(outcome, TurnOutcome::Completed) {
            outcome = TurnOutcome::Interrupted;
        }
        let usage = {
            let u = obj.get("usage");
            let token = |key: &str| u.and_then(|u| u.get(key)).and_then(Value::as_u64);
            // Claude reports cached input apart from `input_tokens`; the shared model counts it.
            let fresh = token("input_tokens");
            let cache_write = token("cache_creation_input_tokens");
            let cache_read = token("cache_read_input_tokens");
            let input = [fresh, cache_write, cache_read]
                .iter()
                .any(Option::is_some)
                .then(|| fresh.unwrap_or(0) + cache_write.unwrap_or(0) + cache_read.unwrap_or(0));
            let output = token("output_tokens");
            let cost = obj.get("total_cost_usd").and_then(Value::as_f64);
            (input.is_some() || output.is_some() || cost.is_some()).then_some(Usage {
                input_tokens: input,
                output_tokens: output,
                cost_usd: cost,
            })
        };
        self.turn = false;
        self.interrupt_requested = false;
        self.message_id = None;
        events.push(Event::TurnCompleted {
            turn_id: None,
            outcome,
            usage,
        });
        Decoded {
            events,
            replies: Vec::new(),
        }
    }
}

fn error_event(message: String) -> Decoded {
    Decoded::event(Event::Error {
        message,
        fatal: false,
    })
}

fn is_subagent(obj: &Map<String, Value>) -> bool {
    obj.get("parent_tool_use_id").is_some_and(|v| !v.is_null())
}

fn error_text(resp: &Map<String, Value>) -> String {
    match resp.get("error") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "unspecified error".into(),
        Some(other) => other.to_string(),
    }
}

fn summarize(tool: &str, input: &Value) -> String {
    let field = match tool {
        "Bash" => "command",
        "Edit" | "Write" | "Read" | "MultiEdit" | "NotebookEdit" => "file_path",
        _ => return tool.to_owned(),
    };
    match input.get(field).and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => one_line(text, 200),
        _ => tool.to_owned(),
    }
}

fn result_text(content: Option<&Value>) -> Option<String> {
    let text = match content? {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

impl Codec for ClaudeCodec {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: Provider::Claude,
            streaming_text: true,
            permission_requests: true,
            steer_mid_turn: false,
            interrupt: true,
            resume: true,
            enforces_read_only: true,
            notes: vec!["control protocol follows the Agent SDK; not a published spec".into()],
        }
    }

    fn launch_args(&self, opts: &LaunchOptions) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        if let Some(model) = &opts.model {
            args.push("--model".into());
            args.push(model.clone());
        }
        if let Some(id) = &opts.resume {
            args.push("--resume".into());
            args.push(id.clone());
        }
        if opts.approval == ApprovalMode::ReadOnly {
            args.push("--permission-mode".into());
            args.push("plan".into());
        }
        args
    }

    fn start(&mut self, opts: &LaunchOptions) -> Vec<String> {
        self.approval = opts.approval;
        vec![self.control_request(CtlKind::Initialize, json!({"subtype": "initialize"}))]
    }

    fn decode(&mut self, line: &str) -> Decoded {
        let mut decoded = self.decode_inner(line);
        if !self.queued.is_empty() {
            let mut events = std::mem::take(&mut self.queued);
            events.append(&mut decoded.events);
            decoded.events = events;
        }
        decoded
    }

    fn on_eof(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.queued);
        events.push(Event::Error {
            message: "claude closed its output".into(),
            fatal: true,
        });
        self.resolve_all(&mut events);
        if self.turn {
            events.push(Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Failed {
                    message: "claude exited before the turn finished".into(),
                },
                usage: None,
            });
        }
        self.turn = false;
        self.ready = false;
        self.interrupt_requested = false;
        events
    }

    fn ready(&self) -> bool {
        self.ready
    }

    fn turn_running(&self) -> bool {
        self.turn
    }

    fn prompt(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        if !self.ready {
            return Err(CodecError::NotReady);
        }
        if self.turn {
            return Err(CodecError::Busy);
        }
        self.turn = true;
        self.interrupt_requested = false;
        self.queued.push(Event::TurnStarted { turn_id: None });
        let line = json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "text", "text": text}]},
            "parent_tool_use_id": null,
            "session_id": self.session_id.as_deref().unwrap_or(""),
        });
        Ok(vec![line.to_string()])
    }

    fn steer(&mut self, _text: &str) -> Result<Vec<String>, CodecError> {
        // A user line written mid-turn is queued for the next turn, not injected.
        Err(CodecError::Unsupported("steer_mid_turn"))
    }

    fn respond_permission(
        &mut self,
        request_id: &str,
        decision: &Decision,
    ) -> Result<Vec<String>, CodecError> {
        let pos = self
            .pending
            .iter()
            .position(|p| p.key == request_id && !p.answered)
            .ok_or_else(|| CodecError::UnknownRequest(request_id.to_owned()))?;
        enum Action {
            Allow { always: bool },
            Deny(Option<String>),
            Cancel,
            Answer(Value),
        }
        decision.validate_questions(&self.pending[pos].questions)?;
        let action = match decision {
            Decision::Answer { answers } => {
                let by_text: Map<_, _> = self.pending[pos]
                    .questions
                    .iter()
                    .map(|q| (q.question.clone(), Value::String(answers[&q.id].join(", "))))
                    .collect();
                Action::Answer(Value::Object(by_text))
            }
            Decision::Select { option_id } => match option_id.as_str() {
                "allow_once" => Action::Allow { always: false },
                "allow_always" => Action::Allow { always: true },
                "deny" => Action::Deny(None),
                other => return Err(CodecError::UnknownRequest(other.to_owned())),
            },
            Decision::Deny { message } => Action::Deny(message.clone()),
            Decision::Cancel => Action::Cancel,
        };
        if self.pending[pos].deny_only
            && let Action::Allow { .. } = action
        {
            let Decision::Select { option_id } = decision else {
                unreachable!()
            };
            return Err(CodecError::UnknownRequest(option_id.clone()));
        }
        let p = self.pending.remove(pos);
        let mut lines = Vec::new();
        let body = match action {
            Action::Answer(answers) => {
                let mut input = p.input;
                input["answers"] = answers;
                json!({"behavior":"allow","updatedInput":input})
            }
            Action::Allow { always } => {
                let mut body = json!({"behavior": "allow", "updatedInput": p.input});
                if always && let Some(s) = p.suggestions {
                    body["updatedPermissions"] = s;
                }
                body
            }
            Action::Deny(message) => json!({
                "behavior": "deny",
                "message": message.unwrap_or_else(|| "denied".into()),
            }),
            Action::Cancel => json!({
                "behavior": "deny",
                "message": "cancelled",
                "interrupt": true,
            }),
        };
        lines.push(permission_reply(&p.raw_id, body));
        if matches!(decision, Decision::Cancel) && self.turn {
            self.interrupt_requested = true;
            lines.push(self.control_request(CtlKind::Interrupt, json!({"subtype": "interrupt"})));
        }
        Ok(lines)
    }

    fn interrupt(&mut self) -> Result<Vec<String>, CodecError> {
        if !self.turn {
            return Ok(Vec::new());
        }
        self.interrupt_requested = true;
        let mut lines = Vec::new();
        for p in self.pending.iter_mut().filter(|p| !p.answered) {
            p.answered = true;
            lines.push(permission_reply(
                &p.raw_id,
                json!({"behavior": "deny", "message": "interrupted", "interrupt": true}),
            ));
        }
        lines.push(self.control_request(CtlKind::Interrupt, json!({"subtype": "interrupt"})));
        Ok(lines)
    }
}

fn permission_reply(raw_id: &Value, body: Value) -> String {
    json!({"type": "control_response", "response": {
        "subtype": "success",
        "request_id": raw_id,
        "response": body,
    }})
    .to_string()
}
