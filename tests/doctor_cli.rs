//! `crewdesk-hub doctor` without a daemon: failing checks with hints, valid JSON, aliases,
//! help forms and did-you-mean. No daemon is ever started.
mod common;

#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Fixture {
    root: PathBuf,
    socket: String,
}

impl Fixture {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-doctor-cli");
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        Self {
            socket: format!("{name}.sock"),
            root,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command: Command = common::command(&self.root);
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_LANG", "en")
            .env("CLAUDE_CONFIG_DIR", self.root.join("no-claude"))
            .env("CODEX_HOME", self.root.join("no-codex"))
            .stdin(Stdio::null());
        command.args(args).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn checks(output: &Output) -> Value {
    let value: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", text(&output.stdout)));
    value["result"].clone()
}

#[test]
fn doctor_without_a_daemon_exits_1_with_hints_and_valid_json() {
    let fixture = Fixture::new();
    for args in [&["doctor", "--json"][..], &["--doctor", "--json"]] {
        let output = fixture.run(args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            text(&output.stdout)
        );
        let result = checks(&output);
        assert_eq!(result["ok"], false);
        let list = result["checks"].as_array().unwrap();
        let daemon = list.iter().find(|c| c["id"] == "daemon").unwrap();
        assert_eq!(daemon["status"], "fail");
        assert!(
            daemon["hint"]
                .as_str()
                .unwrap()
                .contains("crewdesk-hub new")
        );
        for id in [
            "version",
            "paths",
            "config",
            "shim",
            "mcp",
            "environment",
            "agent.claude",
        ] {
            assert!(list.iter().any(|c| c["id"] == id), "missing check {id}");
        }
        let mcp = list.iter().find(|c| c["id"] == "mcp").unwrap();
        assert_eq!(mcp["status"], "pass", "{mcp}");
        for check in list {
            assert!(["pass", "warn", "fail", "skip"].contains(&check["status"].as_str().unwrap()));
            assert!(check["summary"].is_string());
        }
    }
}

#[test]
fn doctor_text_is_a_table_with_fix_lines() {
    let fixture = Fixture::new();
    let output = fixture.run(&["doctor"]);
    assert_eq!(output.status.code(), Some(1));
    let out = text(&output.stdout);
    assert!(out.contains("[xx] daemon"), "{out}");
    assert!(out.contains("fix: "), "{out}");
    assert!(out.contains("failed"), "{out}");
}

#[test]
fn doctor_help_forms_exit_0_and_bad_flags_exit_2() {
    let fixture = Fixture::new();
    for args in [
        &["doctor", "help"][..],
        &["doctor", "--help"],
        &["doctor", "-h"],
        &["--doctor", "--help"],
    ] {
        let output = fixture.run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert!(
            text(&output.stdout).contains("crewdesk-hub doctor"),
            "{args:?}"
        );
    }
    let output = fixture.run(&["doctor", "--bogus"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn unknown_commands_get_a_suggestion_and_exit_2() {
    let fixture = Fixture::new();
    let output = fixture.run(&["docter"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).contains("Did you mean `crewdesk-hub doctor`?"),
        "{}",
        text(&output.stderr)
    );
    let output = fixture.run(&["frobnicate"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!text(&output.stderr).contains("Did you mean"));
}

#[test]
fn help_command_forwards_to_the_command_help() {
    let fixture = Fixture::new();
    let output = fixture.run(&["help", "doctor"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).contains("crewdesk-hub doctor"));
    let output = fixture.run(&["help"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).contains("Diagnostics:"));
}
