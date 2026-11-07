//! These foreground commands must never attach to or start a daemon.
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_crewdesk-cli"));
    // A valid private namespace lets startup validation run while ensuring these
    // foreground commands never address the user's server.
    command.env(
        "CREWDESK_SOCKET",
        format!("crewdesk-decision-fixture-{}.sock", std::process::id()),
    );
    command
}

#[test]
fn every_documented_example_runs_without_luna_node_or_a_daemon() {
    let examples = command().args(["decision", "examples"]).output().unwrap();
    assert!(examples.status.success(), "{:?}", examples);
    let examples: Value = serde_json::from_slice(&examples.stdout).unwrap();
    assert_eq!(examples.as_object().unwrap().len(), 6);
    for (kind, input) in examples.as_object().unwrap() {
        let mut child = command()
            .args(["decision", kind, "--input", "-", "--mode", "local"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(input).unwrap())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let decision: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(decision["source"], "rules");
        assert_eq!(decision["calls"], 0);
        assert!(decision["result"].is_object());
        if kind == "remember" {
            assert_eq!(decision["result"]["applied"], false);
        }
    }
}

#[test]
fn auto_without_adapter_falls_back_and_strict_mode_reports_failure() {
    let input = json!({"task":"fix a test","models":[{"id":"only"}]});
    for mode in ["auto", "luna"] {
        let mut child = command()
            .args(["decision", "route", "--input", "-", "--mode", mode])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&input).unwrap())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        if mode == "auto" {
            assert!(output.status.success());
            let decision: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(decision["result"]["model"], "only");
            assert!(
                decision["error"]
                    .as_str()
                    .unwrap()
                    .contains("not configured")
            );
        } else {
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("not configured"));
        }
    }
    let status = command().args(["decision", "status"]).output().unwrap();
    assert!(status.status.success());
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["mode"], "local");
    assert_eq!(status["local_available"], true);
    assert_eq!(status["adapter_probed"], false);
}
