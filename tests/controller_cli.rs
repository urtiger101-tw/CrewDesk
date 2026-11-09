//! CLI boundary for the optional control model: `decision status` reports the configured
//! selection and refuses an unsupported one without contacting anything.
//!
//! These commands stay offline and never attach to a daemon.
use serde_json::{Value, json};
use std::process::{Command, Stdio};

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_crewdesk-hub"));
    // A valid private namespace lets startup validation run while ensuring these foreground
    // commands never address the user's server.
    command.env(
        "CREWDESK_SOCKET",
        format!("crewdesk-controller-fixture-{}.sock", std::process::id()),
    );
    command
}

#[test]
fn status_reports_the_default_controller_selection_offline() {
    let status = command().args(["decision", "status"]).output().unwrap();
    assert!(status.status.success(), "{status:?}");
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["controller_model"], "gpt-6-luna");
    assert_eq!(status["controller_effort"], "high");
    assert_eq!(status["controller_default_model"], "gpt-6-luna");
    assert_eq!(status["controller_default_effort"], "high");
    assert_eq!(status["controller_model_is_default"], true);
    assert_eq!(status["controller_effort_is_default"], true);
    assert_eq!(status["controller_probed"], false, "status never probes");
    assert_eq!(
        status["controller_models"],
        json!(["gpt-6-luna", "gpt-6.1-sol", "gpt-6.1-terra", "gpt-6-astra"])
    );
    assert_eq!(
        status["controller_efforts"],
        json!(["low", "medium", "high", "xhigh", "max"])
    );
    assert_eq!(
        status["controller_endpoint"],
        "https://api.openai.com/v1/responses"
    );
    assert_eq!(status["worker_effort_field"], "result.effort");
}

#[test]
fn status_reports_an_explicitly_selected_controller_without_probing() {
    let status = command()
        .args([
            "decision",
            "status",
            "--controller-model",
            "gpt-6.1-terra",
            "--controller-effort",
            "xhigh",
        ])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["controller_model"], "gpt-6.1-terra");
    assert_eq!(status["controller_effort"], "xhigh");
    assert_eq!(status["controller_model_is_default"], false);
    assert_eq!(status["controller_effort_is_default"], false);
    assert_eq!(status["controller_probed"], false);
}

#[test]
fn status_reads_the_selection_from_a_config_file() {
    let dir = std::env::temp_dir().join(format!("crew-controller-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("controller.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "mode": "local",
            "command": [],
            "timeout_ms": 60000,
            "controller_model": "gpt-6.1-sol",
            "controller_effort": "low"
        }))
        .unwrap(),
    )
    .unwrap();
    let status = command()
        .args([
            "decision",
            "status",
            "--config",
            path.to_str().unwrap(),
            // An explicit flag wins over the file, as with --mode.
            "--controller-effort",
            "max",
        ])
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["controller_model"], "gpt-6.1-sol");
    assert_eq!(status["controller_effort"], "max");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unsupported_selections_are_usage_or_configuration_errors() {
    for (model, effort) in [
        ("gpt-5", "high"),
        ("gpt-6-luna", "ultra"),
        // Whitespace is nonempty for the option parser but outside the allowlist.
        (" ", "high"),
    ] {
        let output = command()
            .args([
                "decision",
                "status",
                "--controller-model",
                model,
                "--controller-effort",
                effort,
            ])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{model}/{effort} must fail: {output:?}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("controller_"), "{model}/{effort}: {stderr}");
        assert!(
            !stderr.contains("api.openai.com"),
            "{model}/{effort} must not contact anything: {stderr}"
        );
    }
    // A config file with an unknown controller is refused before any adapter could run.
    let dir = std::env::temp_dir().join(format!("crew-controller-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("controller.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "mode": "luna",
            "command": ["crewdesk-nonexistent-controller-fixture"],
            "timeout_ms": 1000,
            "controller_model": "gpt-6.1-sol",
            "controller_effort": "none"
        }))
        .unwrap(),
    )
    .unwrap();
    let output = command()
        .args(["decision", "status", "--config", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("controller_effort"), "{stderr}");
    assert!(!stderr.contains("nonexistent"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_nondefault_selection_reaches_a_local_mode_decision_without_network() {
    // In local mode no adapter is launched, so a selection can only be a reported setting.
    let mut child = command()
        .args([
            "decision",
            "route",
            "--input",
            "-",
            "--mode",
            "local",
            "--controller-model",
            "gpt-6-astra",
            "--controller-effort",
            "max",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                &serde_json::to_vec(&json!({"task":"fix a test","models":[{"id":"only"}]}))
                    .unwrap(),
            )
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let decision: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(decision["source"], "rules");
    assert_eq!(decision["calls"], 0);
    // Local rules never claim a controller identity and never inherit the worker effort.
    assert!(decision.get("controllerModel").is_none());
    assert!(decision.get("controllerEffort").is_none());
}

#[test]
fn help_documents_the_selectable_models_and_efforts() {
    let help = command().args(["decision", "--help"]).output().unwrap();
    assert!(help.status.success(), "{help:?}");
    let text = String::from_utf8_lossy(&help.stdout);
    for expected in [
        "--controller-model",
        "--controller-effort",
        "gpt-6-luna",
        "gpt-6.1-sol",
        "gpt-6.1-terra",
        "gpt-6-astra",
        "low, medium, high (default), xhigh, max",
    ] {
        assert!(
            text.contains(expected),
            "help must mention {expected}: {text}"
        );
    }
}
