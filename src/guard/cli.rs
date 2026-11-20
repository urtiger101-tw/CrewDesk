//! `guard` CLI parser and human-readable output formatter.
use super::Request;
use crate::api::{Reply, Request as ApiRequest, parse_pane_id};
use serde_json::Value;

pub(crate) const HELP: &str = "\
crewdesk-hub guard hold <pN> [--reason T] [--json]       Hold a pane (Human Takeover; refuses API input)
crewdesk-hub guard release <pN> [--json]                 Release a held pane (human outside agent pane only)
crewdesk-hub guard pause-all [--reason T] [--json]       Pause all API input (Kill Switch)
crewdesk-hub guard resume-all [--json]                   Resume all API input (human outside agent pane only)
crewdesk-hub guard status [--json]                       Show pause-all state, held panes and guard-commands mode
crewdesk-hub guard check <text> [--json]                 Test whether a command matches sensitive-command rules

Hold and pause-all are allowed from anywhere (fail-safe). Release and resume-all refuse callers
with CREWDESK_PANE_ID set (responsibility check, not authentication). Human typing is unaffected.";

const SUBS: &[&str] = &[
    "hold",
    "release",
    "pause-all",
    "resume-all",
    "status",
    "check",
];

struct Scanned {
    pos: Vec<String>,
    tail: Vec<String>,
    reason: Option<String>,
    json: bool,
}

impl Scanned {
    fn words(&self) -> Vec<String> {
        let mut out = self.pos.clone();
        out.extend(self.tail.iter().cloned());
        out
    }
}

fn scan(rest: &[String], allow_reason: bool) -> Result<Scanned, String> {
    let mut out = Scanned {
        pos: Vec::new(),
        tail: Vec::new(),
        reason: None,
        json: false,
    };
    let mut i = 0;
    while i < rest.len() {
        let tok = rest[i].as_str();
        i += 1;
        if tok == "--" {
            out.tail.extend(rest[i..].iter().cloned());
            break;
        }
        if crate::api::cli::is_help_flag(tok) {
            return Err(crate::api::cli::HELP.into());
        }
        let Some(body) = tok.strip_prefix("--") else {
            if tok.len() > 1 && tok.starts_with('-') {
                return Err(format!("unknown option: {tok}"));
            }
            out.pos.push(tok.to_string());
            continue;
        };
        let (name, inline) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (body, None),
        };
        match name {
            "json" => {
                if inline.is_some() {
                    return Err("option --json takes no value".into());
                }
                if out.json {
                    return Err("duplicate option: --json".into());
                }
                out.json = true;
            }
            "reason" if allow_reason => {
                if out.reason.is_some() {
                    return Err("duplicate option: --reason".into());
                }
                let val = match inline {
                    Some(v) => v.to_string(),
                    None => match rest.get(i).map(String::as_str) {
                        Some(next) if next != "--" && !next.starts_with("--") => {
                            i += 1;
                            next.to_string()
                        }
                        _ => return Err("missing value for --reason".into()),
                    },
                };
                out.reason = Some(val);
            }
            _ => return Err(format!("unknown option: --{name}")),
        }
    }
    Ok(out)
}

fn check_count(words: &[String], expected: usize, usage: &str) -> Result<(), String> {
    if words.len() == expected {
        Ok(())
    } else {
        Err(format!("usage: crewdesk-hub {usage}"))
    }
}

fn parse_pane(raw: &str) -> Result<usize, String> {
    parse_pane_id(raw).ok_or_else(|| format!("invalid pane id '{raw}' (expected p<N> or %<N>)"))
}

pub(crate) fn parse(
    sub: &str,
    rest: &[String],
    current: Option<usize>,
) -> Result<ApiRequest, String> {
    let req = match sub {
        "hold" => {
            let a = scan(rest, true)?;
            let words = a.words();
            check_count(&words, 1, "guard hold <pN> [--reason T] [--json]")?;
            Request::Hold {
                pane: parse_pane(&words[0])?,
                reason: a.reason,
                caller: current,
            }
        }
        "release" => {
            let a = scan(rest, false)?;
            let words = a.words();
            check_count(&words, 1, "guard release <pN> [--json]")?;
            Request::Release {
                pane: parse_pane(&words[0])?,
                caller: current,
            }
        }
        "pause-all" => {
            let a = scan(rest, true)?;
            check_count(&a.words(), 0, "guard pause-all [--reason T] [--json]")?;
            Request::PauseAll {
                reason: a.reason,
                caller: current,
            }
        }
        "resume-all" => {
            let a = scan(rest, false)?;
            check_count(&a.words(), 0, "guard resume-all [--json]")?;
            Request::ResumeAll { caller: current }
        }
        "status" => {
            let a = scan(rest, false)?;
            check_count(&a.words(), 0, "guard status [--json]")?;
            Request::Status
        }
        "check" => {
            let a = scan(rest, false)?;
            let words = a.words();
            check_count(&words, 1, "guard check <text> [--json]")?;
            Request::Check {
                text: words[0].clone(),
            }
        }
        _ => {
            return Err(format!(
                "unknown guard subcommand '{sub}'; expected one of: {}",
                SUBS.join(", ")
            ));
        }
    };
    Ok(ApiRequest::Guard(req))
}

/// True when `--json` was passed as a guard option (before any `--` separator).
pub(crate) fn wants_json(args: &[String]) -> bool {
    let mut i = 2;
    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--" {
            break;
        }
        if tok == "--json" {
            return true;
        }
        if tok == "--reason" {
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

/// Strip control characters before writing untrusted strings to human stdout.
fn clean_display(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Format a daemon JSON reply for human-readable default output.
pub(crate) fn format_human(req: &Request, v: &Value) -> String {
    match req {
        Request::Hold { .. } => {
            let pane = clean_display(v["pane"].as_str().unwrap_or(""));
            match v["held"]["reason"].as_str().map(clean_display) {
                Some(reason) if !reason.is_empty() => format!("held {pane}: {reason}\n"),
                _ => format!("held {pane}\n"),
            }
        }
        Request::Release { .. } => {
            let pane = clean_display(v["pane"].as_str().unwrap_or(""));
            if v["released"] == true {
                format!("released {pane}\n")
            } else {
                format!("{pane} was not held\n")
            }
        }
        Request::PauseAll { .. } => match v["paused_all"]["reason"].as_str().map(clean_display) {
            Some(reason) if !reason.is_empty() => format!("paused all API input: {reason}\n"),
            _ => "paused all API input\n".into(),
        },
        Request::ResumeAll { .. } => {
            if v["resumed"] == true {
                "resumed all API input\n".into()
            } else {
                "API input was not paused\n".into()
            }
        }
        Request::Status => {
            let mut out = String::new();
            if v["paused_all"].is_object() {
                match v["paused_all"]["reason"].as_str().map(clean_display) {
                    Some(reason) if !reason.is_empty() => {
                        out.push_str(&format!("pause-all: active ({reason})\n"));
                    }
                    _ => out.push_str("pause-all: active\n"),
                }
            } else {
                out.push_str("pause-all: off\n");
            }
            let commands = clean_display(v["commands"].as_str().unwrap_or("block"));
            out.push_str(&format!("commands: {commands}\n"));
            let held = v["held"].as_array();
            match held {
                Some(list) if !list.is_empty() => {
                    out.push_str("held panes:\n");
                    for entry in list {
                        let pane = clean_display(entry["pane"].as_str().unwrap_or(""));
                        match entry["reason"].as_str().map(clean_display) {
                            Some(reason) if !reason.is_empty() => {
                                out.push_str(&format!("  {pane}  {reason}\n"));
                            }
                            _ => out.push_str(&format!("  {pane}\n")),
                        }
                    }
                }
                _ => out.push_str("held panes: none\n"),
            }
            out
        }
        Request::Check { .. } => {
            let rule = v["rule"].as_str().map(clean_display);
            if v["blocked"] == true {
                let rule = rule.unwrap_or_else(|| "unknown".into());
                format!("blocked (rule: {rule})\n")
            } else if let Some(rule) = rule {
                format!("allowed (guard-commands=off; would match rule: {rule})\n")
            } else {
                "allowed\n".into()
            }
        }
    }
}

/// Execute a `Request::Guard` and print human-readable output on stdout (errors remain JSON on
/// stderr with exit 1, matching all API groups).
pub(crate) fn run_human(req: ApiRequest) -> anyhow::Result<i32> {
    let guard_req = match &req {
        ApiRequest::Guard(inner) => inner.clone(),
        _ => return crate::client::api(req),
    };
    match crate::client::request(req) {
        Ok(Reply::Json(v)) => {
            print!("{}", format_human(&guard_req, &v));
            Ok(0)
        }
        Ok(Reply::Text(t)) => {
            print!("{t}");
            if !t.is_empty() && !t.ends_with('\n') {
                println!();
            }
            Ok(0)
        }
        Err(e) => {
            eprintln!("{}", serde_json::json!({ "error": e }));
            Ok(1)
        }
    }
}
