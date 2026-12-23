//! `integration subagent` sends explicit lifecycle events. `integration subagent-hook` maps a
//! provider's documented hook JSON to the same events. Neither installs hooks, starts an
//! agent, or infers a lifecycle from terminal text or silence.
use super::claude_status;
use crate::api::Request as ApiRequest;
use crate::subagent::{ChildKey, ChildState, Event, Outcome, Request, is_identifier};
use crate::subagent_launch::{IpcSink, Sink, Spec, child_id};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Hook JSON can carry whole tool inputs; anything longer is refused, not truncated.
const MAX_HOOK_INPUT: u64 = 2 * 1024 * 1024;
/// Bound for Claude's status events, which keep only ids and a digest.
const MAX_STATUS_INPUT: u64 = 16 * 1024 * 1024;
/// Longest a hook process waits for the hub. Claude does not time out a background hook, and
/// plugin `SessionEnd` hooks share a budget of 1.5 seconds.
const DELIVERY_LIMIT: Duration = Duration::from_secs(1);
const MAX_SUMMARY_CHARS: usize = 200;
/// Tool-input fields that describe a step without exposing a raw command line.
const SUMMARY_FIELDS: [&str; 4] = ["description", "file_path", "path", "pattern"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Provider {
    Claude,
    Codex,
    /// Antigravity CLI: no subagent events; `invoke_subagent` tool hooks instead.
    Agy,
}

impl Provider {
    fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }
}

fn options<'a>(args: &'a [String], allowed: &[&str]) -> Result<HashMap<&'a str, &'a str>, String> {
    let mut found = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let (key, inline) = args[i]
            .split_once('=')
            .map_or((args[i].as_str(), None), |(k, v)| (k, Some(v)));
        i += 1;
        if !allowed.contains(&key) {
            return Err(format!("unknown option: {key}"));
        }
        let value = match inline {
            Some(value) => value,
            None => {
                let value = args
                    .get(i)
                    .ok_or_else(|| format!("missing value for {key}"))?;
                i += 1;
                value
            }
        };
        if found.insert(key, value).is_some() {
            return Err(format!("duplicate option: {key}"));
        }
    }
    Ok(found)
}

fn required<'a>(found: &HashMap<&str, &'a str>, key: &str) -> Result<&'a str, String> {
    found
        .get(key)
        .copied()
        .ok_or_else(|| format!("{key} is required"))
}

fn pane(found: &HashMap<&str, &str>, current: Option<usize>) -> Result<usize, String> {
    match found.get("--pane") {
        Some(value) => {
            crate::api::parse_pane_id(value).ok_or("--pane must be a pane ID such as p1".into())
        }
        None => current.ok_or("specify --pane or set CREWDESK_PANE_ID; no pane is guessed".into()),
    }
}

fn identifier<'a>(found: &HashMap<&str, &'a str>, key: &str) -> Result<&'a str, String> {
    let value = required(found, key)?;
    if is_identifier(value) {
        Ok(value)
    } else {
        Err(format!(
            "{key} must use 1..80 ASCII letters, digits, colon, dot, underscore or hyphen"
        ))
    }
}

/// argv after `integration subagent`. Pure: the caller supplies the current pane.
pub(super) fn parse(args: &[String], current: Option<usize>) -> Result<ApiRequest, String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err("usage: integration subagent start|output|state|complete|list ...".into());
    };
    const COMMON: [&str; 3] = ["--pane", "--source", "--child"];
    let with = |extra: &[&'static str]| -> Vec<&'static str> {
        COMMON.iter().chain(extra).copied().collect()
    };
    let request = match verb.as_str() {
        "list" => {
            let found = options(rest, &["--pane"])?;
            let pane = found.contains_key("--pane").then(|| pane(&found, None));
            Request::List {
                pane: pane.transpose()?,
            }
        }
        "start" | "output" | "state" | "stop-reported" | "complete" => {
            let allowed = match verb.as_str() {
                "start" => with(&["--agent", "--label"]),
                "output" => with(&["--event-id", "--text"]),
                "state" => with(&["--state", "--message"]),
                "stop-reported" => with(&[]),
                _ => with(&["--outcome"]),
            };
            let found = options(rest, &allowed)?;
            let key = ChildKey {
                pane: pane(&found, current)?,
                source: identifier(&found, "--source")?.into(),
                child: identifier(&found, "--child")?.into(),
            };
            let event = match verb.as_str() {
                "start" => Event::Start {
                    agent: found
                        .contains_key("--agent")
                        .then(|| identifier(&found, "--agent").map(String::from))
                        .transpose()?,
                    label: found.get("--label").map(|v| (*v).to_owned()),
                },
                "output" => Event::Output {
                    event_id: identifier(&found, "--event-id")?.into(),
                    text: required(&found, "--text")?.into(),
                },
                "state" => Event::State {
                    state: ChildState::parse(required(&found, "--state")?)
                        .ok_or("--state must be running, unknown or error")?,
                    message: found.get("--message").map(|v| (*v).to_owned()),
                },
                "stop-reported" => Event::StopReported,
                _ => Event::Complete {
                    outcome: Outcome::parse(required(&found, "--outcome")?)
                        .ok_or("--outcome must be completed, failed or cancelled")?,
                },
            };
            Request::Event { key, event }
        }
        other => return Err(format!("unknown subagent event: {other}")),
    };
    Ok(ApiRequest::Subagent(request))
}

/// argv after `integration subagent launch`. Everything after `--` is the exact program.
pub(super) fn parse_launch(args: &[String], current: Option<usize>) -> Result<Spec, String> {
    const USAGE: &str = "usage: integration subagent launch [--pane pN] [--source ID] \
                         [--child ID] [--agent KIND] [--label TEXT] [--cwd DIR] -- PROGRAM [ARG...]";
    let split = args.iter().position(|arg| arg == "--").ok_or(USAGE)?;
    let argv = args[split + 1..].to_vec();
    if argv.first().is_none_or(|program| program.trim().is_empty()) {
        return Err(USAGE.into());
    }
    let found = options(
        &args[..split],
        &[
            "--pane", "--source", "--child", "--agent", "--label", "--cwd",
        ],
    )?;
    let optional = |key: &str| -> Result<Option<String>, String> {
        found
            .contains_key(key)
            .then(|| identifier(&found, key).map(String::from))
            .transpose()
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    Ok(Spec {
        key: ChildKey {
            pane: pane(&found, current)?,
            source: optional("--source")?
                .unwrap_or_else(|| format!("launch:cli-{}", std::process::id())),
            child: optional("--child")?.unwrap_or_else(|| child_id(&argv[0], stamp)),
        },
        agent: optional("--agent")?,
        label: found.get("--label").map(|v| (*v).to_owned()),
        cwd: found.get("--cwd").map(PathBuf::from),
        argv,
    })
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn on_console_event(_event: u32) -> windows_sys::core::BOOL {
    INTERRUPTED.store(true, Ordering::Release);
    1
}

#[cfg(unix)]
extern "C" fn on_interrupt(_signal: libc::c_int) {
    INTERRUPTED.store(true, Ordering::Release);
}

/// Ctrl-C asks the launch to end its child and report the outcome, rather than leaving a
/// view that no event will ever close.
fn watch_interrupt() {
    #[cfg(windows)]
    // SAFETY: the handler only stores to a static atomic and stays valid for the process.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_console_event), 1);
    }
    #[cfg(unix)]
    // SAFETY: the handler only stores to a static atomic, which is async-signal-safe.
    unsafe {
        libc::signal(
            libc::SIGINT,
            on_interrupt as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            on_interrupt as *const () as libc::sighandler_t,
        );
    }
}

/// Also prints child output, so the launching terminal shows what the view shows.
struct EchoSink;

impl Sink for EchoSink {
    fn send(&self, request: Request) -> Result<(), String> {
        if let Request::Event {
            event: Event::Output { text, .. },
            ..
        } = &request
        {
            // A closed stdout must not panic: that would orphan the child.
            let _ = writeln!(std::io::stdout().lock(), "{text}");
        }
        IpcSink.send(request)
    }
}

/// Exits with the child's own status.
pub(super) fn run_launch(spec: &Spec) -> i32 {
    watch_interrupt();
    let prepare = |command: &mut std::process::Command| {
        crate::brand::configure_child(command).map_err(|error| format!("{error:#}"))
    };
    match crate::subagent_launch::run(spec, &EchoSink, &INTERRUPTED, &prepare) {
        Ok(report) => {
            if !report.closed {
                eprintln!("crewdesk-hub integration subagent launch: the view could not be closed");
            }
            report.exit.code()
        }
        Err(reason) => {
            eprintln!("crewdesk-hub integration subagent launch: {reason}");
            1
        }
    }
}

pub(super) fn parse_hook(args: &[String]) -> Result<Provider, String> {
    match args {
        [provider] if provider == "claude" => Ok(Provider::Claude),
        [provider] if provider == "codex" => Ok(Provider::Codex),
        [provider] if provider == "agy" => Ok(Provider::Agy),
        _ => Err("usage: integration subagent-hook claude|codex|agy (hook JSON on stdin)".into()),
    }
}

fn text<'a>(input: &'a Value, field: &str) -> Result<&'a str, String> {
    input[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("hook input has no {field}"))
}

fn checked(value: String, field: &str) -> Result<String, String> {
    if is_identifier(&value) {
        Ok(value)
    } else {
        Err(format!("hook input has an unusable {field}"))
    }
}

fn tool_line(input: &Value) -> Result<String, String> {
    let tool = text(input, "tool_name")?;
    let summary = SUMMARY_FIELDS
        .iter()
        .find_map(|field| input["tool_input"][field].as_str())
        .filter(|value| !value.is_empty());
    Ok(match summary {
        Some(summary) => {
            let short: String = summary.chars().take(MAX_SUMMARY_CHARS).collect();
            format!("{tool}: {short}")
        }
        None => tool.to_owned(),
    })
}

fn child_key(
    provider: Provider,
    input: &Value,
    pane: usize,
    child: &str,
) -> Result<ChildKey, String> {
    let session = text(input, "session_id")?;
    Ok(ChildKey {
        pane,
        source: checked(format!("{}:{session}", provider.id()), "session_id")?,
        child: checked(child.to_owned(), "agent_id")?,
    })
}

/// Terminal evidence for a foreground Claude child: the parent's Agent tool has returned
/// that child's finished result. A background launch returns `async_launched` instead and
/// stays open. Codex exposes no equivalent that this adapter could verify.
fn claude_agent_finished(
    provider: Provider,
    input: &Value,
    pane: Option<usize>,
) -> Result<Option<ApiRequest>, String> {
    if provider != Provider::Claude
        || !matches!(input["tool_name"].as_str(), Some("Agent" | "Task"))
        || input["tool_response"]["status"].as_str() != Some("completed")
    {
        return Ok(None);
    }
    let child = input["tool_response"]["agentId"]
        .as_str()
        .filter(|id| !id.is_empty());
    let (Some(child), Some(pane)) = (child, pane) else {
        return Ok(None);
    };
    let key = child_key(provider, input, pane, child)?;
    let event = Event::Complete {
        outcome: Outcome::Completed,
    };
    Ok(Some(ApiRequest::Subagent(Request::Event { key, event })))
}

/// agy (1.5.9) hook JSON is camelCase and has no subagent events. A child is the
/// `invoke_subagent` tool call: PreToolUse starts it, PostToolUse (the tool returned) ends it.
fn map_agy_hook(input: &Value, pane: Option<usize>) -> Result<Option<ApiRequest>, String> {
    let name = text(input, "hookEventName")?;
    if !matches!(name, "PreToolUse" | "PostToolUse")
        || input["toolCall"]["name"].as_str() != Some("invoke_subagent")
    {
        return Ok(None);
    }
    let Some(pane) = pane else {
        return Ok(None);
    };
    let conversation = text(input, "conversationId")?;
    let child = text(&input["toolCall"], "id")?;
    let key = ChildKey {
        pane,
        source: checked(format!("agy:{conversation}"), "conversationId")?,
        child: checked(child.to_owned(), "toolCall.id")?,
    };
    let event = if name == "PreToolUse" {
        let args = &input["toolCall"]["args"];
        let label = ["Role", "TypeName"]
            .iter()
            .find_map(|field| args[field].as_str())
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(MAX_SUMMARY_CHARS).collect());
        Event::Start {
            agent: Some(Provider::Agy.id().to_owned()),
            label,
        }
    } else {
        let failed = match &input["error"] {
            Value::Null => false,
            Value::String(text) => !text.is_empty(),
            Value::Bool(flag) => *flag,
            Value::Object(map) => !map.is_empty(),
            _ => true,
        };
        Event::Complete {
            outcome: if failed {
                Outcome::Failed
            } else {
                Outcome::Completed
            },
        }
    };
    Ok(Some(ApiRequest::Subagent(Request::Event { key, event })))
}

/// One hook JSON object to at most one event. `Ok(None)` means it is not a child event or
/// the hook is not running inside a Crew pane. Pure, for fixture tests.
pub(super) fn map_hook(
    provider: Provider,
    input: &Value,
    pane: Option<usize>,
) -> Result<Option<ApiRequest>, String> {
    if provider == Provider::Agy {
        return map_agy_hook(input, pane);
    }
    let name = text(input, "hook_event_name")?;
    if name == "PostToolUse" {
        return claude_agent_finished(provider, input, pane);
    }
    if !matches!(name, "SubagentStart" | "SubagentStop" | "PreToolUse") {
        return Ok(None);
    }
    // A tool call without agent_id belongs to the parent agent, not to a child.
    let Some(child) = input["agent_id"].as_str().filter(|id| !id.is_empty()) else {
        return if name == "PreToolUse" {
            Ok(None)
        } else {
            Err("hook input has no agent_id".into())
        };
    };
    let Some(pane) = pane else {
        return Ok(None);
    };
    let key = child_key(provider, input, pane, child)?;
    let event = match name {
        "SubagentStart" => Event::Start {
            agent: Some(provider.id().to_owned()),
            label: input["agent_type"].as_str().map(str::to_owned),
        },
        // A decision point, not an end: another hook can block this stop and continue.
        "SubagentStop" => Event::StopReported,
        _ => Event::Output {
            event_id: checked(
                format!("pre:{}", text(input, "tool_use_id")?),
                "tool_use_id",
            )?,
            text: tool_line(input)?,
        },
    };
    Ok(Some(ApiRequest::Subagent(Request::Event { key, event })))
}

fn deliver(provider: Provider, current: Option<usize>) -> Result<(), String> {
    // Stamped before any I/O: the hub orders late status events by it.
    let at = claude_status::now_micros();
    // A tool result can be large and still end the call the user was asked about, so status
    // reads further than the subagent view does.
    let limit = match provider {
        Provider::Claude => MAX_STATUS_INPUT,
        _ => MAX_HOOK_INPUT,
    };
    let mut raw = Vec::new();
    std::io::stdin()
        .take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|error| format!("could not read hook input: {error}"))?;
    let length = raw.len() as u64;
    if length > limit {
        return Err("hook input is too large".into());
    }
    let input: Value =
        serde_json::from_slice(&raw).map_err(|_| "hook input is not valid JSON".to_string())?;
    let mut requests = Vec::new();
    if provider == Provider::Claude {
        requests.extend(claude_status::request(&input, current, at));
    }
    let view = map_hook(provider, &input, current).and_then(|request| match request {
        // Only an event the view would show is refused: most tools' ends are not for it.
        Some(_) if length > MAX_HOOK_INPUT => Err("hook input is too large".into()),
        // Claude runs some of its hooks in the background: the hub orders what they send.
        Some(ApiRequest::Subagent(Request::Event { key, event }))
            if provider == Provider::Claude =>
        {
            Ok(Some(ApiRequest::Subagent(Request::Stamped {
                at,
                key,
                event,
            })))
        }
        request => Ok(request),
    });
    let view = view.map(|request| requests.extend(request));
    send_all(requests).and(view)
}

/// Send on a worker thread and give up after [`DELIVERY_LIMIT`]: neither a connect to a busy
/// pipe nor a reply from a stuck hub has a timeout of its own. The process then just exits.
fn send_all(requests: Vec<ApiRequest>) -> Result<(), String> {
    if requests.is_empty() {
        return Ok(());
    }
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // One refused request does not keep the next from being sent.
        let mut first = Ok(());
        for request in requests {
            let sent = super::query(request)
                .map(drop)
                .map_err(|error| error.message);
            first = first.and(sent);
        }
        let _ = done.send(first);
    });
    wait.recv_timeout(DELIVERY_LIMIT)
        .unwrap_or_else(|_| Err("the hub did not answer in time".into()))
}

/// Always exits 0 and prints nothing to stdout: hook status and stdout can steer the
/// calling agent (exit 2 blocks a tool call), and a view must never affect the agent.
pub(super) fn run_hook(provider: Provider, current: Option<usize>) -> i32 {
    if let Err(error) = deliver(provider, current) {
        eprintln!("crewdesk-hub integration subagent-hook: {error}");
    }
    0
}

#[cfg(test)]
#[path = "subagent_tests.rs"]
mod tests;
