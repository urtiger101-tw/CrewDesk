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
fn other_command_groups_exit_2_on_usage_errors() {
    let fixture = Fixture::new();
    for args in [
        &["plugin", "frobnicate"][..],
        &["plugin", "list", "extra"],
        &["plugin", "list", "--bogus"],
        &["plugin", "action"],
        &["plugin", "marketplace", "frobnicate"],
        &["lan", "frobnicate"],
        &["lan", "enable"],
        &["lan", "enable", "--listen", "not-an-address"],
        &["lan", "status", "extra"],
        &["profile", "frobnicate"],
        &["profile", "add"],
        &["profile", "add", "x", "--command"],
        &["profile", "list", "extra"],
        &["machine", "frobnicate"],
        &["machine", "list", "extra"],
        &["machine", "attach"],
        &["machine", "status", "--timeout-ms", "x"],
        &["federation", "frobnicate"],
        &["orchestrator", "frobnicate", "plan.json"],
        &["workflow", "frobnicate", "config.json"],
        &["workflow", "run", "config.json", "--poll-ms", "x"],
        &["decision", "frobnicate"],
    ] {
        let output = fixture.run(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            describe(&output)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).starts_with("crewdesk-hub: "),
            "{args:?}: {}",
            describe(&output)
        );
    }
    // `--machine` keeps its JSON error shape; only the exit code marks the usage error.
    let output = fixture.run(&["--machine"]);
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    let error: Value = serde_json::from_slice(&output.stderr)
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&output)));
    assert_eq!(error["error"]["code"], "remote_error", "{error}");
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

/// The session as `api snapshot` reports it: (workspace_id, attached clients, cols, rows).
#[cfg(windows)]
fn live_session(fixture: &Fixture, name: &str) -> (String, u64, u64, u64) {
    let output = fixture.detached(&["api", "snapshot"]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let session = value["result"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no session {name}: {value}"))
        .clone();
    (
        session["workspace_id"].as_str().unwrap().to_owned(),
        session["attached"].as_u64().unwrap(),
        session["cols"].as_u64().unwrap(),
        session["rows"].as_u64().unwrap(),
    )
}

#[cfg(windows)]
impl Fixture {
    /// No console at all: the client's terminal size falls back to its defaults (new -d:
    /// 120x30, attach: 80x24), so a stray attach handshake would visibly resize the session.
    fn detached(&self, args: &[&str]) -> Output {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        self.command()
            .creation_flags(DETACHED_PROCESS)
            .args(args)
            .output()
            .unwrap()
    }
}

#[cfg(windows)]
#[test]
fn piped_attach_to_a_live_session_never_attaches_or_resizes_it() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.root.join("config.toml"),
        "persist = false\nshell = \"powershell.exe -NoLogo -NoProfile\"\n",
    )
    .unwrap();
    let created = fixture.detached(&["new", "-d", "-s", "live"]);
    assert_eq!(created.status.code(), Some(0), "{}", describe(&created));
    let before = live_session(&fixture, "live");
    assert_eq!(before.1, 0, "{before:?}");
    // Precondition: an attach handshake from this client would change the size.
    assert_ne!((before.2, before.3), (80, 24), "{before:?}");
    let workspace = before.0.clone();
    for args in [
        &["attach", "-t", "live"][..],
        &["attach"],
        &[],
        &["attach-workspace", &workspace],
    ] {
        let output = fixture.detached(args);
        assert_usage(&output);
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("interactive terminal"),
            "{args:?}: {}",
            describe(&output)
        );
    }
    // Server-side lookups keep the attach handshake's error text and exit 1.
    let missing = fixture.detached(&["attach", "-t", "missing"]);
    assert_eq!(missing.status.code(), Some(1), "{}", describe(&missing));
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("can't find session: missing"),
        "{}",
        describe(&missing)
    );
    let missing = fixture.detached(&["attach-workspace", "w9999"]);
    assert_eq!(missing.status.code(), Some(1), "{}", describe(&missing));
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("can't find workspace: w9999"),
        "{}",
        describe(&missing)
    );
    assert_eq!(live_session(&fixture, "live"), before);
}

#[test]
fn bogus_lan_and_profile_subcommands_exit_2_even_with_a_corrupt_config() {
    let fixture = Fixture::new();
    std::fs::write(fixture.root.join("config.toml"), "this is = = not toml [").unwrap();
    for args in [
        &["lan", "bogus"][..],
        &["lan", "revoke"],
        &["lan", "status", "--bogus"],
        &["profile", "bogus"],
        &["profile", "list", "--bogus"],
        &["profile", "remove"],
    ] {
        let output = fixture.run(args);
        assert_usage(&output);
    }
}
