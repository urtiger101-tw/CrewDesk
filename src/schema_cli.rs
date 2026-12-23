//! `crewdesk-hub schema [NAME] [--list]`: JSON Schema (draft 2020-12) for the `--json` output of
//! `status`, `doctor`, `events list|wait` and `version`. Offline: it never contacts a daemon.
use crate::cli_error::usage_bail;
use anyhow::Result;
use serde_json::{Value, json};

const DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";
pub(crate) const NAMES: [&str; 4] = ["doctor", "events", "status", "version"];

const HELP: &str = "usage: crewdesk-hub schema [NAME] [--list]
Print the JSON Schema (draft 2020-12) of a command's --json output.
  NAME     one of: doctor, events, status, version (events covers list and wait)
  --list   list the names, one per line
  no NAME  print every schema as {\"name\": schema, ...}
Exit codes: 0 ok, 2 usage error (unknown name).";

fn root(title: &str, description: &str, body: Value) -> Value {
    let mut schema = body;
    schema["$schema"] = json!(DRAFT);
    schema["title"] = json!(title);
    schema["description"] = json!(description);
    schema
}

fn nullable_string() -> Value {
    json!({"type": ["string", "null"]})
}

/// The schema of `name`, or None for an unknown name.
pub(crate) fn schema(name: &str) -> Option<Value> {
    let count = json!({"type": "integer", "minimum": 0});
    Some(match name {
        "version" => root(
            "crewdesk-hub version --json",
            "Output of `crewdesk-hub version --json`.",
            json!({
                "type": "object",
                "required": ["version"],
                "properties": {"version": {"type": "string"}}
            }),
        ),
        "status" => root(
            "crewdesk-hub status --json",
            "Output of `crewdesk-hub status --json`: the daemon's agent records plus per-state counts.",
            json!({
                "type": "object",
                "required": ["result"],
                "properties": {"result": {
                    "type": "object",
                    "required": ["agents", "counts"],
                    "properties": {
                        "agents": {"type": "array", "items": {
                            "type": "object",
                            "required": ["pane_id"],
                            "properties": {
                                "pane_id": {"type": "string"},
                                "workspace_id": nullable_string(),
                                "agent": {"type": ["object", "null"]}
                            }
                        }},
                        "counts": {
                            "type": "object",
                            "required": ["idle", "working", "blocked", "done", "unknown"],
                            "properties": {
                                "idle": count, "working": count, "blocked": count,
                                "done": count, "unknown": count
                            }
                        }
                    }
                }}
            }),
        ),
        "doctor" => root(
            "crewdesk-hub doctor --json",
            "Output of `crewdesk-hub doctor --json`. Daemon diagnostics are merged into result when the daemon answers.",
            json!({
                "type": "object",
                "required": ["result"],
                "properties": {"result": {
                    "type": "object",
                    "required": ["ok", "checks", "client_version"],
                    "properties": {
                        "ok": {"type": "boolean"},
                        "client_version": {"type": "string"},
                        "client_socket": {"type": "string"},
                        "client_executable": nullable_string(),
                        "checks": {"type": "array", "items": {
                            "type": "object",
                            "required": ["id", "status", "summary", "details"],
                            "properties": {
                                "id": {"type": "string"},
                                "status": {"enum": ["pass", "warn", "fail", "skip"]},
                                "summary": {"type": "string"},
                                "hint": {"type": "string"},
                                "fix": {"type": "string"},
                                "details": {"type": "array", "items": {"type": "string"}},
                                "records": {"type": "array", "items": {"type": "object"}}
                            }
                        }}
                    }
                }}
            }),
        ),
        "events" => root(
            "crewdesk-hub events list|wait --json",
            "Output of `crewdesk-hub events list` and `events wait`.",
            json!({
                "type": "object",
                "required": ["result"],
                "properties": {"result": {
                    "type": "object",
                    "required": ["epoch", "events", "cursor", "latest_cursor", "events_lost", "filter_applied"],
                    "properties": {
                        "epoch": {"type": "string"},
                        "cursor": count,
                        "latest_cursor": count,
                        "events_lost": {"type": "boolean"},
                        "filter_applied": {"type": "boolean"},
                        "events": {"type": "array", "items": {
                            "type": "object",
                            "required": ["cursor", "timestamp_ms", "kind", "pane_id", "data"],
                            "properties": {
                                "cursor": count,
                                "timestamp_ms": count,
                                "kind": {"type": "string"},
                                "pane_id": nullable_string()
                            }
                        }}
                    }
                }}
            }),
        ),
        _ => return None,
    })
}

/// Exit code: 0 printed, usage errors via `Err` (exit 2).
pub(crate) fn run(args: &[String]) -> Result<i32> {
    let (mut list, mut name) = (false, None::<&str>);
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" | "help" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--list" => list = true,
            other if other.starts_with('-') => {
                usage_bail!("schema: unknown option '{other}'\n{HELP}")
            }
            other if name.is_none() => name = Some(other),
            _ => usage_bail!("schema: expected at most one NAME\n{HELP}"),
        }
    }
    if list {
        if name.is_some() {
            usage_bail!("schema: --list takes no NAME\n{HELP}");
        }
        println!("{}", NAMES.join("\n"));
        return Ok(0);
    }
    match name {
        Some(name) => match schema(name) {
            Some(value) => println!("{}", serde_json::to_string_pretty(&value)?),
            None => {
                let hint = crate::cli_error::suggest(name, NAMES)
                    .map(|n| format!("\nDid you mean `crewdesk-hub schema {n}`?"))
                    .unwrap_or_default();
                usage_bail!(
                    "schema: unknown name '{name}'; expected one of: {}{hint}",
                    NAMES.join(", ")
                )
            }
        },
        None => {
            let all: serde_json::Map<String, Value> = NAMES
                .iter()
                .filter_map(|n| Some((n.to_string(), schema(n)?)))
                .collect();
            println!("{}", serde_json::to_string_pretty(&Value::Object(all))?);
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor;
    use crate::mcp::registered::Detection;
    use crate::mcp::schema::validate;

    fn assert_valid(name: &str, value: &Value) {
        let schema = schema(name).unwrap();
        validate(&schema, value).unwrap_or_else(|e| panic!("{name}: {e}\n{value}"));
    }

    #[test]
    fn every_schema_is_valid_draft_2020_12_json() {
        for name in NAMES {
            let schema = schema(name).unwrap();
            let round: Value = serde_json::from_str(&schema.to_string()).unwrap();
            assert_eq!(round["$schema"], DRAFT, "{name}");
            assert_eq!(round["type"], "object", "{name}");
            assert!(
                round["title"].is_string() && round["required"].is_array(),
                "{name}"
            );
        }
        assert!(schema("nope").is_none());
    }

    #[test]
    fn version_output_validates() {
        assert_valid("version", &json!({"version": env!("CARGO_PKG_VERSION")}));
        assert!(validate(&schema("version").unwrap(), &json!({})).is_err());
    }

    #[test]
    fn doctor_output_validates_and_rejects_a_broken_one() {
        let checks = vec![
            doctor::check_mcp(Err("boom".into())),
            doctor::check_mcp(Ok(("1".into(), 5))),
            doctor::check_environment(&json!([{"name": "TERM", "value": "dumb"}])),
            doctor::check_mcp_registered(&Detection::NoConfig { unreadable: vec![] }),
            doctor::check_mcp_registered(&Detection::Missing {
                claude: true,
                codex: false,
                checked: vec!["x".into()],
                unreadable: vec![],
            }),
        ];
        let value = json!({"result": doctor::result_json(&Err("down".into()), &checks)});
        assert_valid("doctor", &value);
        let mut broken = value.clone();
        broken["result"].as_object_mut().unwrap().remove("ok");
        assert!(validate(&schema("doctor").unwrap(), &broken).is_err());
        let mut bad_status = value;
        bad_status["result"]["checks"][0]["status"] = json!("maybe");
        assert!(validate(&schema("doctor").unwrap(), &bad_status).is_err());
    }

    #[test]
    fn events_output_validates() {
        let events = [
            crate::events::Event {
                cursor: 1,
                timestamp_ms: 10,
                kind: "pane.created".into(),
                pane_id: Some("p1".into()),
                data: json!({}),
            },
            crate::events::Event {
                cursor: 2,
                timestamp_ms: 11,
                kind: "task.created".into(),
                pane_id: None,
                data: json!({"i": 1}),
            },
        ];
        // Same shape as the daemon's reply (Journal::read).
        let reply = |events: &[crate::events::Event]| {
            json!({"result": {
                "epoch": "1-2", "events": events, "cursor": 2, "latest_cursor": 2,
                "events_lost": false, "filter_applied": true
            }})
        };
        assert_valid("events", &reply(&events));
        assert_valid("events", &reply(&[]));
        let mut broken = reply(&events);
        broken["result"]["events"][0]
            .as_object_mut()
            .unwrap()
            .remove("kind");
        assert!(validate(&schema("events").unwrap(), &broken).is_err());
    }

    #[test]
    fn status_output_validates() {
        let value = json!({"result": {
            "agents": [{"pane_id": "p1", "workspace_id": "w1", "agent": {"name": "claude", "state": "blocked"}}],
            "counts": {"idle": 0, "working": 0, "blocked": 1, "done": 0, "unknown": 0}
        }});
        assert_valid("status", &value);
        let mut broken = value;
        broken["result"]["counts"]
            .as_object_mut()
            .unwrap()
            .remove("done");
        assert!(validate(&schema("status").unwrap(), &broken).is_err());
    }

    #[test]
    fn unknown_name_is_a_usage_error_with_a_hint() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let error = run(&a(&["docter"])).unwrap_err();
        assert_eq!(crate::cli_error::exit_code(&error), 2);
        assert!(
            error
                .to_string()
                .contains("Did you mean `crewdesk-hub schema doctor`")
        );
        assert_eq!(run(&a(&["--list"])).unwrap(), 0);
        assert_eq!(run(&a(&["status"])).unwrap(), 0);
        assert!(run(&a(&["status", "doctor"])).is_err());
    }
}
