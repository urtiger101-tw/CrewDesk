//! The CLI exit-code contract, checked without any server: 0 ok, 1 runtime/server error,
//! 2 usage or environment error found client-side before any side effect.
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
        let root = unique_temp::create("crewdesk-cli-contract");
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
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    /// No daemon answers this fixture's socket: nothing was spawned behind the test's back.
    fn assert_no_server(&self) {
        let output = self.run(&["pane", "list"]);
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        assert!(output.stdout.is_empty(), "{}", describe(&output));
        let error: Value = serde_json::from_slice(&output.stderr)
            .unwrap_or_else(|e| panic!("{e}: {}", describe(&output)));
        assert_eq!(error["error"]["code"], "server_not_running", "{error}");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Only matters if a regression spawned a daemon; harmless otherwise.
        let _ = self.run(&["kill-server"]);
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

fn assert_usage(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "{}", describe(output));
    assert!(output.stdout.is_empty(), "{}", describe(output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("crewdesk-hub: "), "{}", describe(output));
    assert!(!stderr.contains("crew: "), "{}", describe(output));
}

#[test]
fn version_prints_without_a_server() {
    let fixture = Fixture::new();
    for flag in ["--version", "-V", "version"] {
        let output = fixture.run(&[flag]);
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            format!("crewdesk-hub {}", env!("CARGO_PKG_VERSION"))
        );
        assert!(output.stderr.is_empty(), "{}", describe(&output));
    }
    let output = fixture.run(&["version", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    fixture.assert_no_server();
}

#[test]
fn api_groups_keep_json_errors_and_exit_codes() {
    let fixture = Fixture::new();
    // Usage error: human text plus a help hint, exit 2, nothing on stdout.
    let output = fixture.run(&["pane", "split", "p1", "--direction", "left"]);
    assert_usage(&output);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("crewdesk-hub pane --help"),
        "{}",
        describe(&output)
    );
    // Groups with JSON usage errors keep a single parseable stderr line.
    let output = fixture.run(&["msg", "--bogus-flag"]);
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    let error: Value = serde_json::from_slice(&output.stderr)
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&output)));
    assert_eq!(error["error"]["code"], "invalid_argument", "{error}");
    // Runtime error: JSON on stderr, exit 1.
    fixture.assert_no_server();
}

#[test]
fn client_side_usage_errors_exit_2() {
    let fixture = Fixture::new();
    for args in [
        &["doctor", "--bogus"][..],
        &["frobnicate"],
        &["kill-session"],
        &["attach-workspace"],
        &["attach-workspace", "bogus"],
        &["attach-workspace", "w1", "extra"],
        &["__attach-workspace-epoch", "w1"],
        &["api", "serve", "x"],
        &["api", "schema", "x"],
    ] {
        let output = fixture.run(args);
        assert_usage(&output);
    }
    let output = fixture.run(&["kill-session"]);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("kill-session -t NAME"),
        "{}",
        describe(&output)
    );
    fixture.assert_no_server();
}

#[test]
fn server_errors_still_exit_1() {
    let fixture = Fixture::new();
    for args in [&["ls"][..], &["kill-session", "-t", "x"], &["doctor"]] {
        let output = fixture.run(args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            describe(&output)
        );
    }
    // A missing server outranks the terminal check for attach (no create).
    let output = fixture.run(&["attach", "-t", "x"]);
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    fixture.assert_no_server();
}

#[test]
fn piped_attach_fails_fast_without_spawning_a_daemon() {
    let fixture = Fixture::new();
    for args in [&[][..], &["new", "-s", "x"], &["new-session"]] {
        let output = fixture.run(args);
        assert_usage(&output);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("interactive terminal") && stderr.contains("new -d -s NAME"),
            "{args:?}: {}",
            describe(&output)
        );
        fixture.assert_no_server();
    }
    assert!(!fixture.root.join("state.json").exists());
}
