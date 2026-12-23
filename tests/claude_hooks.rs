//! The injected Claude hooks against a private hub: the real hook command reads fixture
//! payloads on stdin and the pane's agent record is read back through the CLI.
#![cfg(windows)]

mod common;

use serde_json::{Value, json};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SESSION: &str = "8f0c7c1e-1111-4222-8333-000000000001";

struct Hub {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
}

impl Hub {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!("{}-{stamp}", std::process::id());
        let root = std::env::temp_dir().join(format!("crewdesk-hooks-{suffix}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("config.toml"),
            r#"persist = true
agent_detection = true
shell = "powershell.exe -NoLogo -NoProfile -NoExit -Command \"function global:prompt { 'PS > ' }\""
"#,
        )
        .unwrap();
        let snapshot = json!({
            "version": 1,
            "sessions": [{
                "id": 1, "name": "main", "cwd": root, "env": {},
                "cols": 100, "rows": 24, "sidebar": true, "active_window": 0,
                "windows": [{"id": 1, "name": "powershell", "manual_name": false,
                    "zoomed": false, "active": 0, "layout": {"Leaf": {"cwd": root}}
                }]
            }]
        });
        std::fs::write(
            root.join("state.json"),
            serde_json::to_vec_pretty(&snapshot).unwrap(),
        )
        .unwrap();
        let mut hub = Self {
            root,
            socket: format!("crewdesk-hooks-{suffix}.sock"),
            child: None,
        };
        hub.start();
        hub
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en");
        command
    }

    fn start(&mut self) {
        let mut command = self.command();
        command
            .arg("__server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        self.child = Some(command.spawn().unwrap());
        self.until("the hub to start", |hub| {
            hub.command()
                .args(["pane", "get", "p1"])
                .output()
                .unwrap()
                .status
                .success()
        });
        self.run(&[
            "pane",
            "wait-output",
            "p1",
            "--match",
            "PS ",
            "--timeout",
            "15000",
        ]);
    }

    fn stop(&mut self) {
        // Unlike `kill-server`, this saves the layout for the next start.
        let _ = self.command().args(["server", "stop"]).output();
        if let Some(mut child) = self.child.take() {
            let deadline = Instant::now() + Duration::from_secs(10);
            while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn until(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {}",
                std::fs::read_to_string(self.root.join("server.log")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn run(&self, args: &[&str]) -> Value {
        let output = self.command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn pane(&self) -> Value {
        self.run(&["pane", "get", "p1"])["result"]["pane"].take()
    }

    /// The command Claude runs for a hook, inside pane p1.
    fn invoke(&self, pane: &str, input: &[u8]) -> Output {
        let mut child = self
            .command()
            .args(["integration", "subagent-hook", "claude"])
            .env("CREWDESK_PANE_ID", pane)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    /// Deliver one payload and return the agent record it leaves.
    fn hook(&self, name: &str, extra: Value) -> Value {
        let mut input = json!({
            "session_id": SESSION,
            "prompt_id": "turn-1",
            "cwd": self.root,
            "hook_event_name": name,
        });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let output = self.invoke("p1", &serde_json::to_vec(&input).unwrap());
        assert!(output.status.success(), "{name}");
        // Anything on stdout could reach Claude.
        assert_eq!(String::from_utf8_lossy(&output.stdout), "", "{name}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "", "{name}");
        self.pane()["agent"].take()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop();
        if std::thread::panicking() {
            eprintln!("preserved failed test artifacts: {}", self.root.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn tool(id: &str, name: &str) -> Value {
    json!({"tool_name": name, "tool_use_id": id, "tool_input": {"command": name}})
}

fn child(mut extra: Value) -> Value {
    extra["agent_id"] = json!("a1b2c3");
    extra["agent_type"] = json!("Explore");
    extra
}

#[test]
fn hook_events_drive_the_pane_state_and_resume_command() {
    let mut hub = Hub::new();
    let resume = json!(["claude", "--resume", SESSION]);

    let agent = hub.hook("SessionStart", json!({"source": "startup"}));
    assert_eq!(agent["agent"], "claude");
    assert_eq!(agent["state"], "idle");
    assert_eq!(agent["resume"], resume);
    let state = |name: &str, extra: Value| hub.hook(name, extra)["state"].take();
    assert_eq!(
        state("UserPromptSubmit", json!({"prompt": "go"})),
        "working"
    );
    assert_eq!(
        state("PreToolUse", tool("q1", "AskUserQuestion")),
        "blocked"
    );
    assert_eq!(state("PreToolUse", tool("r1", "Read")), "blocked");
    assert_eq!(state("PostToolUse", tool("r1", "Read")), "blocked");
    assert_eq!(hub.pane()["status"], "blocked");
    assert_eq!(
        state("PostToolUse", tool("q1", "AskUserQuestion")),
        "working"
    );

    // The subagent view still works, and the child's request blocks the pane.
    assert_eq!(state("SubagentStart", child(json!({}))), "working");
    let views = hub.run(&["integration", "subagent", "list", "--pane", "p1"]);
    assert!(views.to_string().contains("a1b2c3"), "{views}");
    assert_eq!(state("PreToolUse", child(tool("s1", "Bash"))), "working");
    assert_eq!(
        state("PermissionRequest", child(tool("s1", "Bash"))),
        "blocked"
    );
    assert_eq!(
        state("PostToolBatch", child(json!({"tool_calls": []}))),
        "working"
    );
    // A result too large for the subagent view still ends the request, silently.
    assert_eq!(state("PreToolUse", tool("b1", "Bash")), "working");
    assert_eq!(state("PermissionRequest", tool("b1", "Bash")), "blocked");
    let mut large = tool("b1", "Bash");
    large["tool_response"] = json!("x".repeat(3 << 20));
    assert_eq!(state("PostToolUse", large), "working");
    let background = json!({"background_tasks": [{"type": "shell", "status": "running"}]});
    assert_eq!(state("Stop", background), "working");
    assert_eq!(state("Stop", json!({"background_tasks": []})), "idle");
    assert_eq!(state("SubagentStop", child(json!({}))), "idle");

    assert_eq!(
        hub.hook("SessionEnd", json!({"reason": "other"})),
        Value::Null
    );

    // The record and its resume command survive a hub restart.
    hub.hook("SessionStart", json!({"source": "resume"}));
    hub.stop();
    hub.start();
    let agent = hub.pane()["agent"].take();
    assert_eq!(agent["source"], "restore");
    assert_eq!(agent["resume"], resume);
}

#[test]
fn a_claude_that_dies_without_session_end_leaves_no_state() {
    let hub = Hub::new();
    // Detection goes by executable name; this one only waits.
    let claude = hub.root.join("claude.exe");
    let windows = std::env::var_os("SystemRoot").unwrap();
    std::fs::copy(PathBuf::from(windows).join("System32/cmd.exe"), &claude).unwrap();
    hub.run(&[
        "pane",
        "run",
        "p1",
        &format!("& '{}' /d /c 'ping -n 60 127.0.0.1'", claude.display()),
    ]);
    hub.until("claude to be detected", |hub| {
        hub.pane()["detected_agent"]["agent"] == "claude"
    });
    let agent = hub.hook("UserPromptSubmit", json!({"prompt": "go"}));
    assert_eq!(agent["state"], "working");
    // Let a scan see the running process with the hook record in place.
    std::thread::sleep(Duration::from_millis(1500));
    let pid = hub.pane()["detected_agent"]["process_id"].to_string();
    let killed = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid])
        .output()
        .unwrap();
    assert!(killed.status.success(), "{killed:?}");
    hub.until("the hook record to be released", |hub| {
        hub.pane()["agent"].is_null()
    });
}

#[test]
fn a_hub_that_is_absent_or_never_answers_does_not_hang_claude() {
    use interprocess::local_socket::{GenericNamespaced, ListenerOptions, prelude::*};
    let root = std::env::temp_dir().join(format!("crewdesk-hung-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let absent = format!("crewdesk-absent-{}.sock", std::process::id());
    let hung = format!("crewdesk-hung-{}.sock", std::process::id());
    // It accepts nothing: the first hook connects and gets no reply, and the next finds
    // the pipe busy.
    let _listener = ListenerOptions::new()
        .name(hung.as_str().to_ns_name::<GenericNamespaced>().unwrap())
        .create_sync()
        .unwrap();
    for (socket, stuck) in [(&absent, false), (&hung, true), (&hung, true)] {
        let mut child = common::command(&root)
            .args(["integration", "subagent-hook", "claude"])
            .env("CREWDESK_SOCKET", socket)
            .env("CREWDESK_LOG", root.join("server.log"))
            .env("CREWDESK_PANE_ID", "p1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"session_id":"s","hook_event_name":"UserPromptSubmit","prompt":"x"}"#)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("the hook hung on {socket}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = child.wait_with_output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{error}");
        assert!(output.stdout.is_empty());
        assert_eq!(error.contains("did not answer"), stuck, "{error}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn hooks_never_fail_claude() {
    let hub = Hub::new();
    for (pane, input) in [
        ("p1", &b"not json"[..]),
        (
            "p99",
            br#"{"session_id":"s","hook_event_name":"UserPromptSubmit","prompt":"x"}"#,
        ),
    ] {
        let output = hub.invoke(pane, input);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stdout.is_empty());
    }
    assert!(hub.pane()["agent"].is_null());
}
