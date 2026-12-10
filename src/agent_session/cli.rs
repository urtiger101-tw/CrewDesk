//! `crewdesk-hub agent-session` argument parsing. Pure: the caller supplies the directory a
//! relative or missing `--cwd` is taken from (empty = leave it to the caller, see
//! [`localize`]).
use super::{Approval, Request, RespondDecision};
use crate::api::ApiError;
use crewdesk_proto::agent_session::SessionState;
use std::path::Path;

/// `ApiError::code` of a help request (`--help` / `-h` among the arguments).
pub const HELP_CODE: &str = "help";

pub const SUBCOMMANDS: &[&str] = &[
    "start",
    "list",
    "read",
    "prompt",
    "steer",
    "respond",
    "interrupt",
    "stop",
    "wait",
];

/// Default `wait --timeout`, in milliseconds.
pub const DEFAULT_WAIT_MS: u64 = 300_000;

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    value: bool,
    repeat: bool,
}

const fn flag(name: &'static str) -> Spec {
    Spec {
        name,
        value: false,
        repeat: false,
    }
}

const fn val(name: &'static str) -> Spec {
    Spec {
        name,
        value: true,
        repeat: false,
    }
}

const fn many(name: &'static str) -> Spec {
    Spec {
        name,
        value: true,
        repeat: true,
    }
}

const JSON: Spec = flag("json");
const EPOCH: Spec = val("epoch");

#[derive(Default)]
struct Args {
    words: Vec<String>,
    opts: Vec<(&'static str, String)>,
}

impl Args {
    fn get(&self, name: &str) -> Option<&str> {
        self.opts
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| *n == name)
    }

    fn values(&self, name: &str) -> Vec<&str> {
        self.opts
            .iter()
            .filter(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn epoch(&self) -> Option<String> {
        self.get("epoch").map(str::to_owned)
    }
}

fn usage(message: impl Into<String>) -> ApiError {
    ApiError::invalid(message)
}

fn help() -> ApiError {
    ApiError::new(HELP_CODE, super::HELP)
}

/// Options anywhere before a literal `--`; words after it are positional as typed. `--json`
/// is accepted everywhere (replies are always JSON).
fn scan(argv: &[String], specs: &[Spec]) -> Result<Args, ApiError> {
    let mut a = Args::default();
    let mut i = 0;
    while i < argv.len() {
        let tok = argv[i].as_str();
        i += 1;
        if tok == "--" {
            a.words.extend(argv[i..].iter().cloned());
            break;
        }
        if matches!(tok, "--help" | "-h") {
            return Err(help());
        }
        let Some(body) = tok.strip_prefix("--") else {
            if tok.len() > 1 && tok.starts_with('-') {
                return Err(usage(format!("unknown option: {tok}")));
            }
            a.words.push(tok.to_owned());
            continue;
        };
        let (name, inline) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_owned())),
            None => (body, None),
        };
        let spec = specs
            .iter()
            .chain(std::iter::once(&JSON))
            .find(|s| s.name == name)
            .ok_or_else(|| usage(format!("unknown option: --{name}")))?;
        if !spec.repeat && a.has(spec.name) {
            return Err(usage(format!("duplicate option: --{name}")));
        }
        let value = match (spec.value, inline) {
            (false, None) => String::new(),
            (false, Some(_)) => return Err(usage(format!("option --{name} takes no value"))),
            (true, Some(v)) => v,
            (true, None) => match argv.get(i).map(String::as_str) {
                Some(next) if next != "--" && !next.starts_with("--") => {
                    i += 1;
                    next.to_owned()
                }
                _ => return Err(usage(format!("missing value for --{name}"))),
            },
        };
        a.opts.push((spec.name, value));
    }
    Ok(a)
}

fn count(a: &Args, n: usize, line: &str) -> Result<(), ApiError> {
    if a.words.len() == n {
        Ok(())
    } else {
        Err(usage(format!("usage: crewdesk-hub agent-session {line}")))
    }
}

fn session(word: &str) -> Result<String, ApiError> {
    if crewdesk_proto::agent_session::is_session_id(word) {
        Ok(word.to_owned())
    } else {
        Err(usage(format!(
            "invalid agent session id '{word}' (expected s<N>, e.g. s1)"
        )))
    }
}

fn text(word: &str, what: &str) -> Result<String, ApiError> {
    if word.trim().is_empty() {
        return Err(usage(format!("{what} must not be empty")));
    }
    Ok(word.to_owned())
}

fn state(word: &str) -> Result<SessionState, ApiError> {
    Ok(match word {
        "starting" => SessionState::Starting,
        "idle" => SessionState::Idle,
        "working" => SessionState::Working,
        "blocked" => SessionState::Blocked,
        "exited" => SessionState::Exited,
        "failed" => SessionState::Failed,
        other => {
            return Err(usage(format!(
                "unknown --state '{other}'; expected idle, blocked, exited, failed, working or starting"
            )));
        }
    })
}

/// Parse `agent-session SUB ARGS...` (`sub` is the word after `agent-session`). `cwd` is the
/// base for a relative or missing `start --cwd`.
pub fn parse(sub: &str, rest: &[String], cwd: &str) -> Result<Request, ApiError> {
    match sub {
        "--help" | "-h" | "help" => Err(help()),
        "start" => start(rest, cwd),
        "list" => {
            let a = scan(rest, &[])?;
            count(&a, 0, "list")?;
            Ok(Request::List)
        }
        "read" => {
            let a = scan(rest, &[])?;
            count(&a, 1, "read sN")?;
            Ok(Request::Read {
                session: session(&a.words[0])?,
            })
        }
        "prompt" | "steer" => {
            let a = scan(rest, &[EPOCH])?;
            count(&a, 2, &format!("{sub} sN TEXT [--epoch E]"))?;
            let session = session(&a.words[0])?;
            let text = text(&a.words[1], "the text")?;
            let epoch = a.epoch();
            Ok(if sub == "prompt" {
                Request::Prompt {
                    session,
                    text,
                    epoch,
                }
            } else {
                Request::Steer {
                    session,
                    text,
                    epoch,
                }
            })
        }
        "respond" => respond(rest),
        "interrupt" | "stop" => {
            let a = scan(rest, &[EPOCH])?;
            count(&a, 1, &format!("{sub} sN [--epoch E]"))?;
            let session = session(&a.words[0])?;
            let epoch = a.epoch();
            Ok(if sub == "interrupt" {
                Request::Interrupt { session, epoch }
            } else {
                Request::Stop { session, epoch }
            })
        }
        "wait" => {
            let a = scan(rest, &[many("state"), val("timeout")])?;
            count(&a, 1, "wait sN [--state S ...] [--timeout MS]")?;
            let mut states = Vec::new();
            for word in a.values("state") {
                let parsed = state(word)?;
                if !states.contains(&parsed) {
                    states.push(parsed);
                }
            }
            let timeout_ms = match a.get("timeout") {
                None => DEFAULT_WAIT_MS,
                Some(raw) => raw
                    .parse::<u64>()
                    .ok()
                    .filter(|ms| *ms <= super::handlers::MAX_WAIT_MS)
                    .ok_or_else(|| {
                        usage(format!(
                            "--timeout must be 0..{} milliseconds, got '{raw}'",
                            super::handlers::MAX_WAIT_MS
                        ))
                    })?,
            };
            Ok(Request::Wait {
                session: session(&a.words[0])?,
                states,
                timeout_ms,
            })
        }
        other => Err(usage(format!(
            "unknown agent-session subcommand '{other}'; expected one of: {}",
            SUBCOMMANDS.join(", ")
        ))),
    }
}

fn start(rest: &[String], base: &str) -> Result<Request, ApiError> {
    const LINE: &str = "start claude|codex|agy|gemini [--cwd DIR] [--model NAME] \
                        [--approval read-only|ask] [--allow-unenforced] [--pane pN] [--prompt TEXT]";
    let a = scan(
        rest,
        &[
            val("cwd"),
            val("model"),
            val("approval"),
            flag("allow-unenforced"),
            val("pane"),
            val("prompt"),
        ],
    )?;
    count(&a, 1, LINE)?;
    let provider = a.words[0].clone();
    if crate::agent_protocol_cli::parse_provider(&provider).is_none() {
        return Err(usage(format!(
            "unknown provider '{provider}'; expected claude, codex, agy or gemini"
        )));
    }
    let approval = match a.get("approval") {
        None | Some("read-only" | "read_only") => Approval::ReadOnly,
        Some("ask") => Approval::Ask,
        Some(other) => {
            return Err(usage(format!(
                "--approval must be read-only or ask, got '{other}'"
            )));
        }
    };
    let pane = a
        .get("pane")
        .map(|p| {
            crate::api::parse_pane_id(p)
                .ok_or_else(|| usage(format!("invalid pane id '{p}' (expected p<N> or %<N>)")))
        })
        .transpose()?;
    let model = a.get("model").map(|m| text(m, "--model")).transpose()?;
    let prompt = a.get("prompt").map(|p| text(p, "--prompt")).transpose()?;
    let cwd = match a.get("cwd") {
        Some(dir) if dir.trim().is_empty() => return Err(usage("--cwd must not be empty")),
        Some(dir) => join(base, dir),
        None => base.to_owned(),
    };
    Ok(Request::Start {
        provider,
        cwd,
        model,
        approval,
        pane,
        prompt,
        accept_unenforced: a.has("allow-unenforced"),
    })
}

fn respond(rest: &[String]) -> Result<Request, ApiError> {
    const LINE: &str = "respond sN REQUEST_ID (--option ID | --answer [ID=]VALUE ... | --deny [--message TEXT] | --cancel) [--epoch E]";
    let a = scan(
        rest,
        &[
            val("option"),
            many("answer"),
            flag("deny"),
            val("message"),
            flag("cancel"),
            EPOCH,
        ],
    )?;
    count(&a, 2, LINE)?;
    let chosen = ["option", "answer", "deny", "cancel"]
        .iter()
        .filter(|n| a.has(n))
        .count();
    if chosen != 1 {
        return Err(usage(format!(
            "respond needs exactly one of --option, --answer, --deny or --cancel\n\
             usage: crewdesk-hub agent-session {LINE}"
        )));
    }
    if a.has("message") && !a.has("deny") {
        return Err(usage("--message goes with --deny"));
    }
    let request_id = a.words[1].clone();
    if request_id.is_empty() {
        return Err(usage("REQUEST_ID must not be empty"));
    }
    let session = session(&a.words[0])?;
    let epoch = a.epoch();
    if a.has("answer") {
        return Ok(Request::RespondAnswers {
            session,
            request_id,
            epoch,
            values: a.values("answer").into_iter().map(str::to_owned).collect(),
        });
    }
    let decision = if let Some(option_id) = a.get("option") {
        if option_id.is_empty() {
            return Err(usage("--option must not be empty"));
        }
        RespondDecision::Select {
            option_id: option_id.to_owned(),
        }
    } else if a.has("deny") {
        RespondDecision::Deny {
            message: a.get("message").map(str::to_owned),
        }
    } else {
        RespondDecision::Cancel
    };
    Ok(Request::Respond {
        session,
        request_id,
        decision,
        epoch,
    })
}

/// Only a known id consumes a prefix. A single free-text answer can itself contain '='.
pub(super) fn resolve_answers(
    session: &str,
    request_id: &str,
    questions: &[crewdesk_agent_protocol::Question],
    values: Vec<String>,
) -> Result<RespondDecision, ApiError> {
    let mut answers = std::collections::BTreeMap::<String, Vec<String>>::new();
    if questions.is_empty() {
        return Err(usage(format!(
            "{session} {request_id} has no questions; expected question ids: []"
        )));
    }
    for raw in values {
        if let Some((id, value)) = raw.split_once('=')
            && questions.iter().any(|q| q.id == id)
        {
            answers.entry(id.into()).or_default().push(value.into());
        } else if let [q] = questions {
            answers.entry(q.id.clone()).or_default().push(raw);
        } else {
            let ids = questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>();
            return Err(usage(format!(
                "{session} {request_id} is waiting on {} questions ({}); give --answer ID=VALUE for each",
                ids.len(),
                ids.join(", ")
            )));
        }
    }
    Ok(RespondDecision::Answer { answers })
}

/// `dir` against `base`, unless `dir` is absolute or there is no base.
fn join(base: &str, dir: &str) -> String {
    if base.is_empty() || Path::new(dir).is_absolute() {
        dir.to_owned()
    } else {
        Path::new(base).join(dir).display().to_string()
    }
}

/// The local CLI's final touch: a `start` without an absolute `--cwd` runs in `here` (the
/// caller's working directory); a relative one is taken from it. Remote callers send the
/// request unchanged, so the hub rejects a missing directory there instead of guessing.
pub fn localize(request: crate::api::Request, here: &Path) -> crate::api::Request {
    match request {
        crate::api::Request::AgentSession(Request::Start {
            provider,
            cwd,
            model,
            approval,
            pane,
            prompt,
            accept_unenforced,
        }) => {
            let base = here.display().to_string();
            let cwd = if cwd.is_empty() {
                base
            } else {
                join(&base, &cwd)
            };
            crate::api::Request::AgentSession(Request::Start {
                provider,
                cwd,
                model,
                approval,
                pane,
                prompt,
                accept_unenforced,
            })
        }
        other => other,
    }
}
