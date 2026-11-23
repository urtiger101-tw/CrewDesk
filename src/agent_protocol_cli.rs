//! `crewdesk-hub agent-protocol`: inspect and probe the structured stdio adapters in
//! `crewdesk-agent-protocol` (Claude stream-json, Codex app-server, ACP).
use crate::cli_error::{usage_bail, usage_ensure};
use anyhow::{Context, Result};
use crewdesk_agent_protocol::transport::{Session, Step};
use crewdesk_agent_protocol::{
    AcpFlavor, ApprovalMode, Decision, Event, LaunchOptions, Provider, TurnOutcome,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HELP: &str = "Usage:
  crewdesk-hub agent-protocol capabilities [--json]
  crewdesk-hub agent-protocol probe claude|codex|agy|gemini [--program PATH] [--cwd DIR]
                                   [--model NAME] [--prompt TEXT] [--timeout SECS]
                                   [--record FILE] [--json]

capabilities lists what each adapter's protocol defines and whether its executable is on PATH.
It starts nothing.

probe starts the agent in its structured mode (claude stream-json, codex app-server, agy/gemini
ACP) and runs the handshake only; no model turn is sent. With --prompt it sends one real turn,
which uses the provider account and may cost money. The probe asks for read-only mode (Codex
read-only sandbox, Claude plan mode) and denies every permission request. ACP agents cannot be
forced read-only; the summary's enforces_read_only says which case applies. --record writes
every line in both directions as JSONL ({\"dir\":\"to_agent\"|\"from_agent\",\"line\":...}) for
fixtures; it can contain the prompt, the model's reply and account details (Claude's initialize
answer includes the signed-in email), so review it before sharing or committing it.

The probe skips a PATH directory that holds crewdesk-shim, so CrewDesk's pane hooks are not
injected into the run. --timeout defaults to 60 s, or 300 s with --prompt.
Exit codes: 0 handshake (and turn) completed, 1 probe failed, 2 usage error.";

pub(crate) fn run(args: &[String]) -> Result<i32> {
    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            Ok(0)
        }
        Some("capabilities") => capabilities(&args[1..]),
        Some("probe") => probe(&args[1..]),
        Some(other) => usage_bail!("unknown agent-protocol command {other:?}\n\n{HELP}"),
    }
}

const PROVIDERS: [Provider; 4] = [
    Provider::Claude,
    Provider::Codex,
    Provider::Acp(AcpFlavor::Agy),
    Provider::Acp(AcpFlavor::Gemini),
];

pub(crate) fn parse_provider(name: &str) -> Option<Provider> {
    PROVIDERS.into_iter().find(|p| p.name() == name)
}

fn capabilities(args: &[String]) -> Result<i32> {
    let mut json_out = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_out = true,
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(0);
            }
            other => usage_bail!("unknown argument {other:?} for agent-protocol capabilities"),
        }
    }
    let rows: Vec<Value> = PROVIDERS
        .into_iter()
        .map(|provider| {
            let caps = crewdesk_agent_protocol::codec(provider).capabilities();
            let program = resolve_program(provider.program());
            json!({
                "name": provider.name(),
                "capabilities": caps,
                "program": program.as_ref().map(|p| p.display().to_string()),
            })
        })
        .collect();
    if json_out {
        println!("{}", json!({ "result": rows }));
    } else {
        for row in &rows {
            let caps = &row["capabilities"];
            let flag = |k: &'static str| if caps[k] == true { k } else { "" };
            let flags: Vec<&str> = [
                "streaming_text",
                "permission_requests",
                "steer_mid_turn",
                "interrupt",
                "resume",
            ]
            .into_iter()
            .map(flag)
            .filter(|f| !f.is_empty())
            .collect();
            println!(
                "{:<7} {:<50} {}",
                row["name"].as_str().unwrap_or(""),
                row["program"].as_str().unwrap_or("(not on PATH)"),
                flags.join(" ")
            );
        }
    }
    Ok(0)
}

struct ProbeArgs {
    provider: Provider,
    program: Option<PathBuf>,
    cwd: Option<PathBuf>,
    model: Option<String>,
    prompt: Option<String>,
    timeout: Option<u64>,
    record: Option<PathBuf>,
    json: bool,
}

fn parse_probe(args: &[String]) -> Result<Option<ProbeArgs>> {
    let mut provider = None;
    let mut out = ProbeArgs {
        provider: Provider::Claude,
        program: None,
        cwd: None,
        model: None,
        prompt: None,
        timeout: None,
        record: None,
        json: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| crate::cli_error::usage(format!("{flag} needs a value")))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--json" => out.json = true,
            "--program" => out.program = Some(value(arg)?.into()),
            "--cwd" => out.cwd = Some(value(arg)?.into()),
            "--model" => out.model = Some(value(arg)?),
            "--prompt" => out.prompt = Some(value(arg)?),
            "--record" => out.record = Some(value(arg)?.into()),
            "--timeout" => {
                let raw = value(arg)?;
                let secs: u64 = raw
                    .parse()
                    .ok()
                    .filter(|s| (1..=3600).contains(s))
                    .ok_or_else(|| {
                        crate::cli_error::usage(format!("--timeout must be 1..3600, got {raw:?}"))
                    })?;
                out.timeout = Some(secs);
            }
            flag if flag.starts_with('-') => {
                usage_bail!("unknown argument {flag:?} for agent-protocol probe")
            }
            name => {
                usage_ensure!(
                    provider.is_none(),
                    "probe takes one provider, got {name:?} too"
                );
                provider = Some(parse_provider(name).ok_or_else(|| {
                    crate::cli_error::usage(format!(
                        "unknown provider {name:?}; expected claude, codex, agy or gemini"
                    ))
                })?);
            }
        }
    }
    out.provider = provider
        .ok_or_else(|| crate::cli_error::usage(format!("probe needs a provider\n\n{HELP}")))?;
    if let Some(prompt) = &out.prompt {
        usage_ensure!(!prompt.trim().is_empty(), "--prompt must not be empty");
    }
    Ok(Some(out))
}

#[derive(Default)]
struct Tally {
    counts: BTreeMap<&'static str, u64>,
    unknown: BTreeMap<String, u64>,
    errors: Vec<String>,
    denied: u64,
    session_id: Option<String>,
    outcome: Option<TurnOutcome>,
    full_bytes: usize,
    delta_bytes: usize,
}

fn event_kind(event: &Event) -> &'static str {
    match event {
        Event::SessionStarted { .. } => "session_started",
        Event::TurnStarted { .. } => "turn_started",
        Event::AssistantText { .. } => "assistant_text",
        Event::Reasoning { .. } => "reasoning",
        Event::ToolCall { .. } => "tool_call",
        Event::ToolResult { .. } => "tool_result",
        Event::PermissionRequest(_) => "permission_request",
        Event::PermissionResolved { .. } => "permission_resolved",
        Event::TurnCompleted { .. } => "turn_completed",
        Event::Error { .. } => "error",
        Event::Notice { .. } => "notice",
        Event::SessionInfo { .. } => "session_info",
        Event::Unknown { .. } => "unknown",
    }
}

fn probe(args: &[String]) -> Result<i32> {
    let Some(args) = parse_probe(args)? else {
        println!("{HELP}");
        return Ok(0);
    };
    let program = match &args.program {
        Some(p) => p.clone(),
        None => resolve_program(args.provider.program()).ok_or_else(|| {
            crate::cli_error::usage(format!(
                "{} is not on PATH (outside crewdesk-shim directories); pass --program",
                args.provider.program()
            ))
        })?,
    };
    let cwd = match &args.cwd {
        Some(c) => c.clone(),
        None => std::env::current_dir().context("current directory")?,
    };
    let opts = LaunchOptions {
        cwd,
        model: args.model.clone(),
        resume: None,
        approval: ApprovalMode::ReadOnly,
    };
    let timeout =
        Duration::from_secs(
            args.timeout
                .unwrap_or(if args.prompt.is_some() { 300 } else { 60 }),
        );
    let codec = crewdesk_agent_protocol::codec(args.provider);
    let caps_read_only = codec.capabilities().enforces_read_only;
    let started = Instant::now();
    let mut session = Session::start(codec, &program, &opts, args.record.is_some())
        .with_context(|| format!("start {}", program.display()))?;
    let deadline = started + timeout;
    let mut tally = Tally::default();
    let mut ready_ms = None;
    let mut prompt_sent = false;
    let mut exited = false;
    let mut timed_out = false;
    let mut fatal = false;
    // A failure while talking to the agent ends the probe but still reaches the summary and
    // the recording, so the evidence of what happened is kept.
    let fail = |tally: &mut Tally, message: String| {
        tally.errors.push(message);
        true
    };
    loop {
        if session.codec.ready() && ready_ms.is_none() {
            ready_ms = Some(started.elapsed().as_millis() as u64);
        }
        if ready_ms.is_some() {
            match &args.prompt {
                None => break,
                Some(text) if !prompt_sent => {
                    let sent = session
                        .codec
                        .prompt(text)
                        .map_err(|e| format!("prompt: {e}"))
                        .and_then(|lines| {
                            session.send(lines).map_err(|e| format!("send prompt: {e}"))
                        });
                    if let Err(message) = sent {
                        fatal = fail(&mut tally, message);
                        break;
                    }
                    prompt_sent = true;
                }
                Some(_) if tally.outcome.is_some() => break,
                Some(_) => {}
            }
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        let (events, eof) = match session.step((deadline - now).min(Duration::from_millis(250))) {
            Step::Timeout => continue,
            Step::Exited(events) => (events, true),
            Step::Events(events) => (events, false),
        };
        for event in events {
            if args.json {
                println!("{}", json!({ "event": event }));
            } else {
                print_event(&event);
            }
            *tally.counts.entry(event_kind(&event)).or_default() += 1;
            match event {
                Event::SessionStarted { session_id, .. } => tally.session_id = Some(session_id),
                Event::AssistantText { text, delta, .. } => {
                    if delta {
                        tally.delta_bytes += text.len();
                    } else {
                        tally.full_bytes += text.len();
                    }
                }
                Event::Unknown { raw_type } => *tally.unknown.entry(raw_type).or_default() += 1,
                Event::Error { message, fatal: f } => {
                    tally.errors.push(message);
                    fatal |= f;
                }
                Event::PermissionRequest(request) => {
                    let deny = Decision::Deny {
                        message: Some("denied by crewdesk agent-protocol probe".into()),
                    };
                    let sent = session
                        .codec
                        .respond_permission(&request.request_id, &deny)
                        .map_err(|e| format!("deny permission {}: {e}", request.request_id))
                        .and_then(|lines| {
                            session.send(lines).map_err(|e| format!("send denial: {e}"))
                        });
                    match sent {
                        Ok(()) => tally.denied += 1,
                        Err(message) => fatal = fail(&mut tally, message),
                    }
                }
                Event::TurnCompleted { outcome, .. } => tally.outcome = Some(outcome),
                _ => {}
            }
        }
        if fatal {
            break;
        }
        if eof {
            exited = true;
            break;
        }
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let stderr = session.transport.stderr_tail();
    let exit = session.transport.shutdown(Duration::from_secs(3));
    if let (Some(path), Some(lines)) = (&args.record, &session.record) {
        let mut body = String::new();
        for (direction, line) in lines {
            let raw: Value = serde_json::from_str(line).unwrap_or_else(|_| json!(line));
            body.push_str(&json!({ "dir": direction, "line": raw }).to_string());
            body.push('\n');
        }
        std::fs::write(path, body).with_context(|| format!("write {}", path.display()))?;
    }
    // Only a normally completed turn passes; an interrupted, stopped (refusal, max tokens) or
    // failed turn is reported in turn_outcome and fails the probe.
    let turn_ok = match (&args.prompt, &tally.outcome) {
        (None, _) => true,
        (Some(_), Some(outcome)) => matches!(outcome, TurnOutcome::Completed),
        (Some(_), None) => false,
    };
    let passed = ready_ms.is_some() && turn_ok && !fatal;
    let stderr_tail: String = {
        let chars: Vec<char> = stderr.chars().collect();
        chars[chars.len().saturating_sub(2000)..].iter().collect()
    };
    let summary = json!({
        "provider": args.provider.name(),
        "program": program.display().to_string(),
        "passed": passed,
        "ready_ms": ready_ms,
        "elapsed_ms": elapsed_ms,
        "session_id": tally.session_id,
        "prompt_sent": prompt_sent,
        "turn_outcome": tally.outcome,
        // Complete messages replace their deltas; deltas count only when no complete text came.
        "assistant_text_bytes": if tally.full_bytes > 0 { tally.full_bytes } else { tally.delta_bytes },
        "permission_requests_denied": tally.denied,
        "enforces_read_only": caps_read_only,
        "event_counts": tally.counts,
        "unknown_types": tally.unknown,
        "errors": tally.errors,
        "timed_out": timed_out,
        "agent_exited_early": exited,
        "exit_code": exit.and_then(|s| s.code()),
        "stderr_tail": stderr_tail,
        "recorded": args.record.as_ref().map(|p| p.display().to_string()),
    });
    if args.json {
        println!("{}", json!({ "result": summary }));
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).unwrap_or_default()
        );
    }
    Ok(if passed { 0 } else { 1 })
}

fn print_event(event: &Event) {
    let line = match event {
        Event::SessionStarted { session_id, model } => {
            format!("session  {session_id} {}", model.as_deref().unwrap_or(""))
        }
        Event::TurnStarted { turn_id } => {
            format!("turn     started {}", turn_id.as_deref().unwrap_or(""))
        }
        Event::AssistantText { text, delta, .. } => {
            format!(
                "text{}    {}",
                if *delta { "+" } else { " " },
                crewdesk_agent_protocol::one_line(text, 100)
            )
        }
        Event::Reasoning { text, .. } => {
            format!("think    {}", crewdesk_agent_protocol::one_line(text, 100))
        }
        Event::ToolCall { name, summary, .. } => format!("tool     {name}: {summary}"),
        Event::ToolResult {
            call_id, status, ..
        } => format!("result   {call_id} {status:?}"),
        Event::PermissionResolved { request_id } => format!("resolved {request_id}"),
        Event::PermissionRequest(r) => format!("ask      {}: {} (denying)", r.tool, r.summary),
        Event::TurnCompleted { outcome, .. } => format!(
            "done     {}",
            serde_json::to_string(outcome).unwrap_or_default()
        ),
        Event::Error { message, fatal } => {
            format!("error    {}{message}", if *fatal { "FATAL " } else { "" })
        }
        Event::Notice { message } => {
            format!(
                "notice   {}",
                crewdesk_agent_protocol::one_line(message, 100)
            )
        }
        Event::SessionInfo { title } => format!("title    {}", title.as_deref().unwrap_or("")),
        Event::Unknown { raw_type } => format!("unknown  {raw_type}"),
    };
    println!("{line}");
}

/// Find `name` on PATH, skipping directories that hold the CrewDesk pane shim.
pub(crate) fn resolve_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| !is_shim_dir(dir))
        .find_map(|dir| candidates(&dir, name).into_iter().find(|p| p.is_file()))
}

fn is_shim_dir(dir: &Path) -> bool {
    dir.join("crewdesk-shim.exe").is_file() || dir.join("crewdesk-shim").is_file()
}

fn candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| dir.join(format!("{name}.{ext}")))
            .collect()
    } else {
        vec![dir.join(name)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn probe_parses_provider_and_flags() {
        let p = parse_probe(&args(&[
            "codex",
            "--timeout",
            "5",
            "--json",
            "--prompt",
            "hi",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(p.provider, Provider::Codex);
        assert_eq!(p.timeout, Some(5));
        assert!(p.json);
        assert_eq!(p.prompt.as_deref(), Some("hi"));
        assert_eq!(
            parse_probe(&args(&["agy"])).unwrap().unwrap().provider,
            Provider::Acp(AcpFlavor::Agy)
        );
    }

    #[test]
    fn probe_rejects_bad_usage() {
        for bad in [
            &[][..],
            &["nope"],
            &["claude", "codex"],
            &["claude", "--timeout", "0"],
            &["claude", "--prompt", " "],
            &["claude", "--bogus"],
            &["claude", "--model"],
        ] {
            let err = parse_probe(&args(bad)).err().expect("usage error");
            assert!(
                err.downcast_ref::<crate::cli_error::UsageError>().is_some(),
                "{bad:?}: {err}"
            );
        }
        assert!(parse_probe(&args(&["--help"])).unwrap().is_none());
    }

    #[test]
    fn shim_directories_are_skipped() {
        let dir = std::env::temp_dir().join(format!("crewdesk-ap-shim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_shim_dir(&dir));
        std::fs::write(
            dir.join(if cfg!(windows) {
                "crewdesk-shim.exe"
            } else {
                "crewdesk-shim"
            }),
            b"",
        )
        .unwrap();
        assert!(is_shim_dir(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
