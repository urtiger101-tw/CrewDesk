#![cfg(windows)]

mod common;

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct RestoredServer {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
}

impl RestoredServer {
    fn new(resume: Vec<String>) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!("{}-{stamp}", std::process::id());
        let root = std::env::temp_dir().join(format!("crewdesk-resume-{suffix}"));
        std::fs::create_dir_all(&root).unwrap();
        // PSReadLine 2.0 can throw at the right margin when the temporary cwd fills
        // the prompt row. Keep its real input loop, with a short deterministic prompt.
        std::fs::write(
            root.join("config.toml"),
            r#"persist = true
agent_detection = false
shell = "powershell.exe -NoLogo -NoProfile -NoExit -Command \"function global:prompt { 'PS > ' }\""
"#,
        )
        .unwrap();
        let snapshot = json!({
            "version": 1,
            "sessions": [{
                "id": 1, "name": "main", "cwd": root,
                "env": {"CREWDESK_TEST_RESUME_LOG": root.join("resume.log")},
                "cols": 100, "rows": 24, "sidebar": true, "active_window": 0,
                "windows": [{"id": 1, "name": "powershell", "manual_name": false,
                    "zoomed": false, "active": 0,
                    "layout": {"Leaf": {"cwd": root, "label": "saved-agent", "agent": "claude", "agent_name": "saved-peer", "resume": resume}}
                }]
            }]
        });
        std::fs::write(
            root.join("state.json"),
            serde_json::to_vec_pretty(&snapshot).unwrap(),
        )
        .unwrap();
        let mut server = Self {
            root,
            socket: format!("crewdesk-resume-{suffix}.sock"),
            child: None,
        };
        let mut command = server.command();
        command
            .arg("__server")
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
        server.child = Some(command.spawn().unwrap());
        let deadline = Instant::now() + Duration::from_secs(15);
        while !server
            .command()
            .args(["pane", "get", "p1"])
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(
                Instant::now() < deadline,
                "restore did not start: {}",
                std::fs::read_to_string(server.root.join("server.log")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        server.run(&[
            "pane",
            "wait-output",
            "p1",
            "--match",
            "PS ",
            "--timeout",
            "15000",
        ]);
        server
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        command
            .env("CREWDESK_HOME", &self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .env_remove("CREWDESK")
            .env_remove("CREWDESK_PANE_ID")
            .env_remove("CREWDESK_SERVER_PID");
        command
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
}

impl Drop for RestoredServer {
    fn drop(&mut self) {
        let _ = self.command().arg("kill-server").output();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if std::thread::panicking() {
            eprintln!("preserved failed test artifacts: {}", self.root.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

#[test]
fn doctor_reports_daemon_hazards_without_leaking_them_into_panes() {
    let server = RestoredServer::new(vec![]);
    let invalid = server
        .command()
        .args(["doctor", "invalid"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8(invalid.stderr)
            .unwrap()
            .contains("crewdesk-hub doctor")
    );
    let doctor = server.run(&["doctor", "--json"]);
    let diagnostics = &doctor["result"];
    assert_eq!(diagnostics["pid"], server.child.as_ref().unwrap().id());
    assert_eq!(diagnostics["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(diagnostics["socket"], server.socket);
    assert_eq!(diagnostics["client_socket"], server.socket);
    assert_eq!(diagnostics["client_version"], env!("CARGO_PKG_VERSION"));
    assert!(
        diagnostics["client_executable"]
            .as_str()
            .unwrap()
            .contains("crewdesk-hub")
    );
    let output = server.command().arg("doctor").output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&format!(
        "Client {} / daemon {} (PID {})",
        env!("CARGO_PKG_VERSION"),
        diagnostics["version"].as_str().unwrap(),
        diagnostics["pid"].as_u64().unwrap()
    )));
    assert!(text.contains(&format!(
        "Daemon executable: {}",
        diagnostics["executable"].as_str().unwrap()
    )));
    assert!(text.contains(&format!(
        "Pane colors: {}",
        diagnostics["pane_color_policy"].as_str().unwrap()
    )));
    assert!(text.contains(&format!(
        "Chrome colors: {}",
        diagnostics["chrome_color_policy"].as_str().unwrap()
    )));
    assert!(diagnostics["started_at_unix_ms"].as_u64().unwrap() > 0);
    assert!(
        diagnostics["environment_hazards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "NO_COLOR")
    );
    assert_eq!(
        server.run(&["doctor", "--json"])["result"]["started_at_unix_ms"],
        diagnostics["started_at_unix_ms"]
    );
    let path = server.root.join("colors.json");
    let command = format!(
        "@{{no_color=$env:NO_COLOR;term=$env:TERM;colorterm=$env:COLORTERM}} | ConvertTo-Json | Set-Content -Encoding UTF8 -LiteralPath '{}.tmp'; Move-Item -LiteralPath '{}.tmp' -Destination '{}'",
        path.display(),
        path.display(),
        path.display()
    );
    server.run(&["pane", "run", "p1", &command]);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "pane color probe did not finish: {}",
            String::from_utf8_lossy(
                &server
                    .command()
                    .args(["pane", "read", "p1"])
                    .output()
                    .unwrap()
                    .stdout
            )
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = std::fs::read_to_string(path).unwrap();
    let colors: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
    assert!(colors["no_color"].is_null() || colors["no_color"] == "");
    assert_eq!(colors["term"], "xterm-256color");
    assert_eq!(colors["colorterm"], "truecolor");
}

#[cfg(feature = "desktop")]
#[test]
fn desktop_executable_commands_share_cli_daemon_and_redirected_output() {
    let server = RestoredServer::new(vec![]);
    let cli_doctor = server.run(&["doctor", "--json"]);
    let cli_environment = server.command();
    let mut desktop = Command::new(env!("CARGO_BIN_EXE_crewdesk"));
    for (name, value) in cli_environment.get_envs() {
        if let Some(value) = value {
            desktop.env(name, value);
        } else {
            desktop.env_remove(name);
        }
    }
    let output = desktop.args(["doctor", "--json"]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let gui_doctor: Value = serde_json::from_slice(&output.stdout).unwrap();
    for field in ["pid", "executable", "socket", "client_socket", "version"] {
        assert_eq!(
            gui_doctor["result"][field], cli_doctor["result"][field],
            "{field}"
        );
    }
    assert!(
        gui_doctor["result"]["client_executable"]
            .as_str()
            .unwrap()
            .ends_with("crewdesk.exe")
    );

    let output = Command::new(env!("CARGO_BIN_EXE_crewdesk"))
        .args(["doctor", "--invalid-option"])
        .envs(
            cli_environment
                .get_envs()
                .filter_map(|(name, value)| value.map(|value| (name, value))),
        )
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("crewdesk-hub doctor"));
}

#[test]
fn live_sigma_named_process_is_detected_in_its_pane() {
    let server = RestoredServer::new(vec![]);
    let sigma = server.root.join("sigma.exe");
    // Detection promises executable-name evidence, not vendor authentication.
    // Reuse our own offline binary: api serve waits on the pane's stdin.
    std::fs::copy(env!("CARGO_BIN_EXE_crewdesk-hub"), &sigma).unwrap();
    assert!(
        server
            .command()
            .args(["set", "agent-detection", "on"])
            .output()
            .unwrap()
            .status
            .success()
    );
    // Type the command only after the shell has printed its prompt; otherwise the early
    // keystrokes can be lost before the shell reads them.
    server.run(&[
        "pane",
        "wait-output",
        "p1",
        "--regex",
        r"[>$#%]\s*$",
        "--timeout",
        "15000",
    ]);
    server.run(&[
        "pane",
        "run",
        "p1",
        &format!("& '{}' api serve", sigma.display()),
    ]);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let pane = server.run(&["pane", "get", "p1"]);
        if pane["result"]["pane"]["detected_agent"]["agent"] == "sigma" {
            assert_eq!(
                pane["result"]["pane"]["detected_agent"]["evidence"],
                "windows-descendant-process"
            );
            break;
        }
        assert!(Instant::now() < deadline, "Sigma was not detected: {pane}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Reads a log the child may still hold open. On Windows that open handle can fail the read
/// with a sharing violation (os error 32) for a moment, and the appended line may not be
/// complete yet. Retry until the read succeeds with a newline-terminated line, or the deadline
/// passes; the last outcome is returned so a real failure keeps its error.
fn read_log_settled(path: &std::path::Path, within: Duration) -> String {
    let deadline = Instant::now() + within;
    loop {
        let outcome = std::fs::read_to_string(path);
        let settled = matches!(&outcome, Ok(text) if text.ends_with('\n'));
        if settled || Instant::now() >= deadline {
            return outcome.unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn restored_agent_waits_for_explicit_resume_and_repeated_requests_execute_once() {
    let argv = vec![
        "powershell.exe".into(),
        "-NoProfile".into(),
        "-Command".into(),
        "Add-Content -LiteralPath $env:CREWDESK_TEST_RESUME_LOG -Value invoked".into(),
    ];
    let server = RestoredServer::new(argv.clone());
    let log = server.root.join("resume.log");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !log.exists(),
        "restore executed saved argv before explicit resume"
    );
    let pane = server.run(&["pane", "get", "p1"]);
    assert_eq!(pane["result"]["pane"]["restore_state"], "not-running");
    assert_eq!(pane["result"]["pane"]["agent"]["resume"], json!(argv));
    assert_eq!(
        server.run(&["pane", "resume", "p1"])["result"]["resume_status"],
        "requested"
    );
    assert_eq!(
        server.run(&["pane", "resume", "p1"])["result"]["resume_status"],
        "already-requested"
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while !log.exists() {
        assert!(
            Instant::now() < deadline,
            "resume command did not run: {}",
            String::from_utf8_lossy(
                &server
                    .command()
                    .args(["pane", "read", "p1"])
                    .output()
                    .unwrap()
                    .stdout
            )
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        read_log_settled(&log, Duration::from_secs(10))
            .lines()
            .count(),
        1
    );
    let duplicate = server
        .command()
        .args(["new", "-d", "-s", "main"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&duplicate.stderr);
    assert!(!duplicate.status.success());
    assert!(error.contains("crew attach -t main"), "{error}");
}

#[test]
fn restored_agent_without_saved_command_remains_visible_and_resume_is_retryable() {
    let server = RestoredServer::new(vec![]);
    for _ in 0..2 {
        let output = server
            .command()
            .args(["pane", "resume", "p1"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["code"], "resume_unavailable");
        let pane = server.run(&["pane", "get", "p1"]);
        assert_eq!(pane["result"]["pane"]["restore_state"], "not-running");
    }
}

#[test]
fn restored_pane_displays_its_state_resume_hint_and_saved_argv() {
    let server = RestoredServer::new(vec!["claude".into(), "--resume".into(), "abc".into()]);
    let output = server
        .command()
        .args(["debug-frame", "-t", "main", "--text"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let frame = String::from_utf8(output.stdout).unwrap();
    assert!(frame.contains("restored, not running"), "{frame}");
    assert!(frame.contains("C-b R"), "{frame}");
    assert!(frame.contains("claude"), "{frame}");
    assert!(frame.contains("--resume"), "{frame}");
}
