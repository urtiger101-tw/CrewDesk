//! argv -> collab Request. Pure: the caller pane comes from `CREWDESK_PANE_ID` via `current`.
use super::schema::{Provider, TaskSpec, TaskStatus};
use super::{HumanOp, Request};
use crate::api::Request as ApiRequest;
use std::collections::BTreeMap;

pub(crate) const HELP: &str = "\
crewdesk-hub collab schema | agents
crewdesk-hub collab register --provider codex|claude|generic [--role R] [--cap C ...] [--max-parallel 1..8]
crewdesk-hub collab heartbeat --instance ID
crewdesk-hub task create --title T [--detail D] [--key K] [--cap C ...] [--dep T-N ...] [--scope PATH ...] [--priority 0..100] [--max-attempts 1..10] [--to AGENT] [--parent T-N]
crewdesk-hub task list [--status S] | get ID
crewdesk-hub task claim ID | accept ID
crewdesk-hub task progress ID --lease TOKEN [--blocked] [--note N]
crewdesk-hub task complete ID --lease TOKEN [--review] [--note N] | fail ID --lease TOKEN [--note N]
crewdesk-hub task approve ID | revise ID [--note N]        (human or another agent)
crewdesk-hub task pause|resume|takeover|cancel|done ID | reassign ID [--to AGENT]   (human only)

Agent calls must run inside a pane whose live reported agent name is the agent id.
Task offers arrive as Inbox handoff messages from `crewdesk`; a task is received only after `task accept`.
CREWDESK_COLLAB_STORE overrides the per-socket task store with an absolute file path.
";

const REPEATED: &[&str] = &["cap", "dep", "scope"];
const FLAGS: &[&str] = &["blocked", "review"];

struct Args {
    positional: Vec<String>,
    values: BTreeMap<String, Vec<String>>,
    flags: Vec<String>,
}

impl Args {
    fn one(&self, k: &str) -> Option<String> {
        self.values.get(k).and_then(|v| v.last().cloned())
    }
    fn many(&self, k: &str) -> Vec<String> {
        self.values.get(k).cloned().unwrap_or_default()
    }
    fn flag(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }
    fn id(&self) -> Result<String, String> {
        match self.positional.as_slice() {
            [id] => Ok(id.clone()),
            _ => Err("expected exactly one task id".into()),
        }
    }
    fn need(&self, k: &str) -> Result<String, String> {
        self.one(k).ok_or_else(|| format!("--{k} is required"))
    }
    fn number<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T, String> {
        self.one(k).map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("--{k} must be a number"))
        })
    }
}

fn scan(args: &[String], allowed: &[&str]) -> Result<Args, String> {
    let mut out = Args {
        positional: Vec::new(),
        values: BTreeMap::new(),
        flags: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let Some(name) = arg.strip_prefix("--") else {
            out.positional.push(arg.clone());
            continue;
        };
        if crate::api::cli::is_help_flag(arg) {
            return Err(crate::api::cli::HELP.into());
        }
        if !allowed.contains(&name) {
            return Err(format!("unknown option --{name}"));
        }
        if FLAGS.contains(&name) {
            out.flags.push(name.into());
            continue;
        }
        let value = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
        let slot = out.values.entry(name.into()).or_default();
        if !REPEATED.contains(&name) && !slot.is_empty() {
            return Err(format!("--{name} given twice"));
        }
        slot.push(value.clone());
    }
    Ok(out)
}

pub(crate) fn parse(
    group: &str,
    sub: &str,
    rest: &[String],
    current: Option<usize>,
) -> Result<ApiRequest, String> {
    let caller = current;
    let req = match (group, sub) {
        ("collab", "schema") => {
            scan(rest, &[])?;
            Request::Schema
        }
        ("collab", "agents") => {
            scan(rest, &[])?;
            Request::Agents
        }
        ("collab", "register") => {
            let a = scan(rest, &["provider", "role", "cap", "max-parallel"])?;
            let provider = Provider::parse(&a.need("provider")?)
                .ok_or("--provider must be codex, claude or generic")?;
            Request::Register {
                caller,
                provider,
                role: a.one("role").unwrap_or_else(|| "agent".into()),
                capabilities: a.many("cap"),
                max_parallel: a.number("max-parallel", 1)?,
            }
        }
        ("collab", "heartbeat") => {
            let a = scan(rest, &["instance"])?;
            Request::Heartbeat {
                caller,
                instance_id: a.need("instance")?,
            }
        }
        ("task", "create") => {
            let a = scan(
                rest,
                &[
                    "title",
                    "detail",
                    "key",
                    "cap",
                    "dep",
                    "scope",
                    "priority",
                    "max-attempts",
                    "to",
                    "parent",
                ],
            )?;
            if !a.positional.is_empty() {
                return Err("task create takes no positional arguments".into());
            }
            let spec = TaskSpec {
                key: a.one("key"),
                title: a.need("title")?,
                detail: a.one("detail").unwrap_or_default(),
                required_capabilities: a.many("cap"),
                depends_on: a.many("dep"),
                write_scopes: a.many("scope"),
                priority: a.number("priority", 50)?,
                max_attempts: a.number("max-attempts", 2)?,
                to: a.one("to"),
                parent_id: a.one("parent"),
            };
            Request::Create { caller, spec }
        }
        ("task", "list") => {
            let a = scan(rest, &["status"])?;
            let status = a
                .one("status")
                .map(|s| TaskStatus::parse(&s).ok_or("unknown --status"))
                .transpose()?;
            Request::List { status }
        }
        ("task", "get") => Request::Get {
            task_id: scan(rest, &[])?.id()?,
        },
        ("task", "claim") => Request::Claim {
            caller,
            task_id: scan(rest, &[])?.id()?,
        },
        ("task", "accept") => Request::Accept {
            caller,
            task_id: scan(rest, &[])?.id()?,
        },
        ("task", "progress") => {
            let a = scan(rest, &["lease", "blocked", "note"])?;
            Request::Progress {
                caller,
                task_id: a.id()?,
                lease: a.need("lease")?,
                blocked: a.flag("blocked"),
                note: a.one("note"),
            }
        }
        ("task", "complete" | "fail") => {
            let a = scan(rest, &["lease", "review", "note"])?;
            Request::Finish {
                caller,
                task_id: a.id()?,
                lease: a.need("lease")?,
                ok: sub == "complete",
                review: a.flag("review"),
                note: a.one("note"),
            }
        }
        ("task", "approve" | "revise") => {
            let a = scan(rest, &["note"])?;
            Request::Review {
                caller,
                task_id: a.id()?,
                approve: sub == "approve",
                note: a.one("note"),
            }
        }
        ("task", "pause" | "resume" | "takeover" | "cancel" | "done" | "reassign") => {
            let a = scan(rest, if sub == "reassign" { &["to"] } else { &[] })?;
            let op = match sub {
                "pause" => HumanOp::Pause,
                "resume" => HumanOp::Resume,
                "takeover" => HumanOp::Takeover,
                "cancel" => HumanOp::Cancel,
                "done" => HumanOp::Complete,
                _ => HumanOp::Reassign { to: a.one("to") },
            };
            Request::Human {
                caller,
                task_id: a.id()?,
                op,
            }
        }
        _ => return Err(format!("unknown command: {group} {sub}")),
    };
    Ok(ApiRequest::Collab(req))
}
