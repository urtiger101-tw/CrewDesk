//! The `orchestrator propose` path must carry the configured controller selection into its own
//! adapter request and receipt, exactly like the six decision kinds.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        // A process-wide counter keeps two concurrently running tests from sharing a directory
        // and deleting each other's fixtures.
        let dir = std::env::temp_dir().join(format!(
            "crew-planner-controller-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn request(&self) -> PathBuf {
        let value = serde_json::json!({
            "objective": "add search and cover it with tests",
            "cwd": ".",
            "write_scopes": ["src"],
            "max_tasks": 2,
            "task_defaults": {"input_tokens": 10, "output_tokens": 20, "timeout_ms": 5000},
            "template": serde_json::json!({
                "state_file": "state.json",
                "max_parallel": 1,
                "budget_microusd": 100_000,
                "router": {"models": [{
                    "id": "configured-worker",
                    "input_microusd_per_million": 1000,
                    "output_microusd_per_million": 2000
                }]},
                "agents": [{"id": "worker", "capabilities": ["code"], "command": ["worker-adapter", "{prompt}"]}],
                "tasks": []
            })
        });
        let path = self.path("request.json");
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The adapter fixture refuses to answer unless the propose request carries the selection it was
/// configured with, and it reports that same selection as provenance.
fn controller(model: &str, effort: &str, claim: bool) -> Config {
    let mut envelope = serde_json::json!({
        "kind": "orchestrate",
        "source": "luna",
        "result": {"tasks": [{
            "id": "implement", "capability": "code", "prompt": "write the search module",
            "dependsOn": [], "writeScopes": ["src"], "priority": 0
        }], "considered": 1},
        "confidence": null,
        "reasons": ["controller fixture"],
        "cost": null,
        "tokens": null,
        "calls": 1,
        "latencyMs": 1
    });
    if claim {
        envelope["controllerModel"] = serde_json::json!(model);
        envelope["controllerEffort"] = serde_json::json!(effort);
    }
    let stdout = envelope.to_string();
    #[cfg(windows)]
    let command = vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        format!(
            "$r = [Console]::In.ReadToEnd() | ConvertFrom-Json; if ($r.controller.model -ne '{model}' -or $r.controller.effort -ne '{effort}') {{ exit 8 }}; [Console]::Out.Write('{stdout}')",
            stdout = stdout.replace('\'', "''")
        ),
    ];
    #[cfg(not(windows))]
    let command = {
        // serde_json sorts object keys, so accept either key order but still
        // require both values inside the same `controller` object.
        let model_first =
            format!("\"controller\":{{\"model\":\"{model}\",\"effort\":\"{effort}\"}}");
        let effort_first =
            format!("\"controller\":{{\"effort\":\"{effort}\",\"model\":\"{model}\"}}");
        vec![
            "sh".into(),
            "-c".into(),
            format!(
                "input=$(cat); case \"$input\" in *'{model_first}'*|*'{effort_first}'*) ;; *) exit 8;; esac; printf '%s' '{stdout}'",
                stdout = stdout.replace('\'', "'\\''")
            ),
        ]
    };
    Config {
        mode: Mode::Luna,
        command,
        timeout_ms: 10_000,
        controller_model: model.to_owned(),
        controller_effort: effort.to_owned(),
    }
}

#[test]
fn propose_reports_the_selected_controller_in_its_request_and_receipt() {
    for (model, effort) in [
        ("gpt-6-luna", "high"),
        ("gpt-6.1-sol", "low"),
        ("gpt-6.1-terra", "xhigh"),
        ("gpt-6-astra", "max"),
    ] {
        let f = Fixture::new();
        let request = f.request();
        let out = f.path("plan.json");
        // The fixture exits non-zero when the propose request drops the selection, so this test
        // fails rather than silently accepting a lost selection.
        let (receipt, plan) = propose(&request, Some(&controller(model, effort, true)), &out)
            .unwrap_or_else(|error| panic!("{model}/{effort}: {error:#}"));
        assert_eq!(receipt.controller_model.as_deref(), Some(model));
        assert_eq!(receipt.controller_effort.as_deref(), Some(effort));
        assert_eq!(receipt.calls, 1);
        assert_eq!(plan.tasks.len(), 1);
    }
}

#[test]
fn a_nondefault_controller_selection_cannot_be_silently_omitted_by_propose() {
    let f = Fixture::new();
    let request = f.request();
    let out = f.path("plan.json");
    let error = propose(
        &request,
        Some(&controller("gpt-6.1-sol", "max", false)),
        &out,
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("did not report controller provenance"),
        "{error:#}"
    );
    assert!(!out.exists(), "a rejected proposal leaves no plan behind");
}

#[test]
fn propose_refuses_an_unsupported_controller_selection_before_the_adapter_runs() {
    let f = Fixture::new();
    let request = f.request();
    let out = f.path("plan.json");
    let config = Config {
        mode: Mode::Luna,
        command: vec!["crewdesk-nonexistent-controller-fixture".into()],
        timeout_ms: 1000,
        controller_model: "gpt-6.1-sol".into(),
        controller_effort: "ultra".into(),
    };
    let error = format!("{:#}", propose(&request, Some(&config), &out).unwrap_err());
    assert!(error.contains("controller_effort"), "{error}");
    assert!(!error.contains("nonexistent"), "{error}");
    assert!(!out.exists());
}
