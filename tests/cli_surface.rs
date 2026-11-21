//! CLI surface added for humans and agents: completions, schema, mcp usage errors, the doctor
//! mcp_registered check, `help <group> <sub>` and `ls --json`. No daemon is ever started.
mod common;

#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Fixture {
    root: PathBuf,
    socket: String,
}

impl Fixture {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-cli-surface");
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        Self {
            socket: format!("{name}.sock"),
            root,
        }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .env("CLAUDE_CONFIG_DIR", self.root.join("no-claude"))
            .env("CODEX_HOME", self.root.join("no-codex"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn describe(output: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_usage(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "{}", describe(output));
    assert!(output.stdout.is_empty(), "{}", describe(output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("crewdesk-hub: "), "{}", describe(output));
}

/// A tiny structural checker: type, enum, required, properties and items.
fn check(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    if let Some(ty) = schema.get("type") {
        let names: Vec<&str> = match ty {
            Value::String(s) => vec![s],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let ok = names.iter().any(|n| match *n {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_u64() || value.is_i64(),
            "null" => value.is_null(),
            _ => true,
        });
        if !ok {
            return Err(format!("{path}: expected {names:?}, got {value}"));
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return Err(format!("{path}: {value} not in enum"));
    }
    if let Some(object) = value.as_object() {
        for key in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(key) {
                return Err(format!("{path}: missing {key}"));
            }
        }
        for (key, child) in schema["properties"].as_object().into_iter().flatten() {
            if let Some(v) = object.get(key) {
                check(child, v, &format!("{path}.{key}"))?;
            }
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), value.as_array()) {
        for (i, v) in array.iter().enumerate() {
            check(items, v, &format!("{path}[{i}]"))?;
        }
    }
    Ok(())
}

fn schema_of(fixture: &Fixture, name: &str) -> Value {
    let output = fixture.run(&["schema", name]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn completions_print_for_every_shell_and_reject_the_rest() {
    let fixture = Fixture::new();
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let output = fixture.run(&["completions", shell]);
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        assert!(output.stderr.is_empty(), "{}", describe(&output));
        let text = stdout(&output);
        for word in [
            "doctor",
            "status",
            "pane",
            "completions",
            "schema",
            "wait-output",
        ] {
            assert!(text.contains(word), "{shell}: {word}");
        }
    }
    assert_usage(&fixture.run(&["completions"]));
    assert_usage(&fixture.run(&["completions", "nushell"]));
    assert_usage(&fixture.run(&["completions", "bash", "zsh"]));
    for args in [
        &["completions", "bash", "--help"][..],
        &["help", "completions", "bash"],
    ] {
        let output = fixture.run(args);
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        assert!(stdout(&output).contains("powershell"), "{args:?}");
    }
    let output = fixture.run(&["completions", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert!(stdout(&output).contains("powershell"));
}

#[test]
fn schema_lists_prints_and_validates_real_json_outputs() {
    let fixture = Fixture::new();
    let output = fixture.run(&["schema", "--list"]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let names: Vec<String> = stdout(&output).lines().map(String::from).collect();
    assert_eq!(names, ["doctor", "events", "status", "version"]);
    for name in &names {
        let schema = schema_of(&fixture, name);
        assert_eq!(
            schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
    }
    let all: Value = serde_json::from_slice(&fixture.run(&["schema"]).stdout).unwrap();
    assert_eq!(all.as_object().unwrap().len(), 4);
    assert_usage(&fixture.run(&["schema", "bogus"]));
    assert_usage(&fixture.run(&["schema", "--bogus"]));

    let version: Value =
        serde_json::from_slice(&fixture.run(&["version", "--json"]).stdout).unwrap();
    check(&schema_of(&fixture, "version"), &version, "version").unwrap();
    // doctor without a daemon fails checks (exit 1) but its JSON still follows the schema.
    let output = fixture.run(&["doctor", "--json"]);
    let doctor: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&output)));
    check(&schema_of(&fixture, "doctor"), &doctor, "doctor").unwrap();
    // A broken document is rejected by the same checker.
    assert!(
        check(
            &schema_of(&fixture, "doctor"),
            &json!({"result": {}}),
            "doctor"
        )
        .is_err()
    );
}

#[test]
fn mcp_usage_and_config_errors() {
    let fixture = Fixture::new();
    for args in [
        &["mcp"][..],
        &["mcp", "--help"],
        &["mcp", "config", "--help"],
        &["mcp", "serve", "--help"],
    ] {
        let output = fixture.run(args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            describe(&output)
        );
        assert!(stdout(&output).contains("crewdesk-hub mcp"), "{args:?}");
    }
    let output = fixture.run(&["mcp", "confg"]);
    assert_usage(&output);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Did you mean `crewdesk-hub mcp config`?")
    );
    assert_usage(&fixture.run(&["mcp", "foo"]));
    assert_usage(&fixture.run(&["mcp", "serve", "--bogus"]));
    // --client takes a value, even a help-looking one.
    let output = fixture.run(&["mcp", "config", "--client", "--help"]);
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    let output = fixture.run(&["mcp", "config", "--json", "--client", "vim"]);
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr)
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&output)));
    assert_eq!(error["error"]["code"], "invalid_argument");
    let output = fixture.run(&["mcp", "config", "--client", "claude-desktop", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        v["claude_desktop"]["config_file"]
            .as_str()
            .unwrap()
            .contains("claude_desktop_config.json")
    );
}

#[test]
fn doctor_reports_mcp_registration_without_writing_anything() {
    let fixture = Fixture::new();
    let home = fixture.root.join("home");
    let claude = fixture.root.join("claude");
    let codex = fixture.root.join("codex");
    for dir in [&home, &claude, &codex] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let status = |fixture: &Fixture| -> Value {
        let mut command = fixture.command();
        command
            .env("CLAUDE_CONFIG_DIR", &claude)
            .env("CODEX_HOME", &codex)
            .args(["doctor", "--json"]);
        let output = command.output().unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        value["result"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "mcp_registered")
            .cloned()
            .unwrap_or_else(|| panic!("no mcp_registered check: {value}"))
    };
    assert_eq!(status(&fixture)["status"], "skip");
    let claude_json = claude.join(".claude.json");
    std::fs::write(
        &claude_json,
        r#"{"mcpServers":{"other":{"command":"node"}}}"#,
    )
    .unwrap();
    let warn = status(&fixture);
    assert_eq!(warn["status"], "skip", "{warn}");
    assert!(
        warn["summary"]
            .as_str()
            .unwrap()
            .contains("outside CrewDesk"),
        "{warn}"
    );
    assert!(
        warn["hint"]
            .as_str()
            .unwrap()
            .contains("claude mcp add crewdesk --"),
        "{warn}"
    );
    let before = std::fs::read(&claude_json).unwrap();
    std::fs::write(
        codex.join("config.toml"),
        "[mcp_servers.crewdesk]\ncommand = \"crewdesk-hub\"\nargs = [\"mcp\", \"serve\"]\n",
    )
    .unwrap();
    assert_eq!(status(&fixture)["status"], "pass");
    assert_eq!(
        std::fs::read(&claude_json).unwrap(),
        before,
        "doctor must not write config"
    );
}

#[test]
fn help_accepts_group_and_subcommand_and_ls_json_delegates() {
    let fixture = Fixture::new();
    let direct = fixture.run(&["pane", "list", "--help"]);
    let via_help = fixture.run(&["help", "pane", "list"]);
    assert_eq!(via_help.status.code(), Some(0), "{}", describe(&via_help));
    assert_eq!(stdout(&direct), stdout(&via_help));
    assert!(!stdout(&via_help).is_empty());
    for alias in ["ls", "list-sessions"] {
        let ls = fixture.run(&[alias, "--json"]);
        let session = fixture.run(&["session", "list", "--json"]);
        assert_eq!(ls.status.code(), session.status.code(), "{}", describe(&ls));
        assert_eq!(stdout(&ls), stdout(&session));
        let error: Value =
            serde_json::from_slice(&ls.stderr).unwrap_or_else(|e| panic!("{e}: {}", describe(&ls)));
        assert_eq!(error["error"]["code"], "server_not_running");
    }
}
