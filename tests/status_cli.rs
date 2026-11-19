//! `crewdesk-hub status` through the real CLI on an isolated detached daemon.
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Hub {
    root: PathBuf,
    socket: String,
}

impl Hub {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-status");
        let socket = format!("{}.sock", root.file_name().unwrap().to_string_lossy());
        let shell = if cfg!(windows) {
            format!(
                "'{}' -NoLogo -NoProfile",
                PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
                    .display()
            )
        } else {
            "'/bin/sh'".into()
        };
        fs::write(
            root.join("config.toml"),
            format!("persist = false\nshell = {}\n", json!(shell)),
        )
        .unwrap();
        Self { root, socket }
    }

    fn command(&self) -> Command {
        let mut c = common::command(&self.root);
        c.env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_PLUGIN_HOME", self.root.join("plugins"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en");
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.command().args(["server", "stop"]).output();
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[test]
fn no_server_exits_1_with_json_error_and_starts_nothing() {
    let hub = Hub::new();
    let out = hub.run(&["status"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let v: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["code"], "server_not_running", "{v}");
    // Still no daemon afterwards.
    assert_eq!(hub.run(&["status"]).status.code(), Some(1));
}

#[test]
fn bad_flag_exits_2_with_hint_and_empty_stdout() {
    let hub = Hub::new();
    for args in [&["status", "--bogus"][..], &["status", "--state", "sleepy"]] {
        let out = hub.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Example"));
    }
}

#[test]
fn detached_daemon_lists_blocked_agent_table_and_json() {
    let hub = Hub::new();
    let created = hub.run(&["new", "-d", "-s", "x"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let panes = hub.run(&["pane", "list"]);
    let v: Value = serde_json::from_slice(&panes.stdout).unwrap();
    let pane = v["result"]["panes"][0]["pane_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let report = hub.run(&[
        "pane",
        "report-agent",
        &pane,
        "--source",
        "fixture.status",
        "--agent",
        "claude",
        "--state",
        "blocked",
        "--message",
        "needs approval",
    ]);
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );

    let table = hub.run(&["status"]);
    assert!(table.status.success());
    let text = String::from_utf8_lossy(&table.stdout);
    assert!(
        text.contains(&pane) && text.contains("needs input") && text.contains("needs approval"),
        "{text}"
    );
    assert!(text.contains("1 need input"), "{text}");
    assert!(!text.contains('\u{1b}'));

    let json_out = hub.run(&["status", "--json"]);
    let v: Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(v["result"]["agents"][0]["pane_id"], pane.as_str());
    assert_eq!(v["result"]["counts"]["blocked"], 1);
    assert_eq!(v["result"]["counts"]["working"], 0);

    let none = hub.run(&["status", "--state", "working", "--json"]);
    let v: Value = serde_json::from_slice(&none.stdout).unwrap();
    assert!(v["result"]["agents"].as_array().unwrap().is_empty());
    let att = hub.run(&["status", "--attention", "--json"]);
    let v: Value = serde_json::from_slice(&att.stdout).unwrap();
    assert_eq!(v["result"]["agents"].as_array().unwrap().len(), 1);
}

#[test]
fn status_help_is_its_own_and_needs_no_server() {
    let hub = Hub::new();
    for flag in ["--help", "-h"] {
        let out = hub.run(&["status", flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("--attention"), "{flag}: {text}");
    }
    // Help never starts a daemon.
    assert_eq!(hub.run(&["status"]).status.code(), Some(1));
}
