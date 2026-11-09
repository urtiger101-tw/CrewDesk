use super::*;
use crate::automation::router::Model;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crew-planner-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn template(&self) -> Value {
        serde_json::json!({
            "state_file": "state.json",
            "max_parallel": 2,
            "budget_microusd": 100_000,
            "router": {
                "models": [{
                    "id": "configured-worker",
                    "input_microusd_per_million": 1000,
                    "output_microusd_per_million": 2000
                }]
            },
            "agents": [
                {"id": "worker", "capabilities": ["code", "test"], "command": ["worker-adapter", "{model}", "{prompt}"]},
                {"id": "tester", "capabilities": ["test"], "command": ["test-adapter", "{prompt}"]},
                // Review is bound to its own agent, so the scheduler cannot reuse the writer.
                {"id": "reviewer", "capabilities": ["review"], "command": ["review-adapter", "{model}", "{prompt}"]}
            ],
            "tasks": []
        })
    }
    fn request(&self) -> Value {
        serde_json::json!({
            "objective": "add search and cover it with tests",
            "cwd": ".",
            "write_scopes": ["src", "tests"],
            "max_tasks": 4,
            "task_defaults": {"input_tokens": 10, "output_tokens": 20, "timeout_ms": 5000},
            "template": self.template()
        })
    }
    fn write_request(&self, value: &Value) -> PathBuf {
        let path = self.path("request.json");
        std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
        path
    }
    /// A controller adapter fixture that echoes a fixed proposal envelope.
    fn config(&self, stdout: &str, mode: Mode) -> Config {
        #[cfg(windows)]
        let command = vec![
            "powershell.exe".into(),
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-Command".into(),
            format!(
                "[Console]::In.ReadToEnd() | Out-Null; [Console]::Out.Write('{}')",
                stdout.replace('\'', "''")
            ),
        ];
        #[cfg(not(windows))]
        let command = vec![
            "sh".into(),
            "-c".into(),
            format!(
                "cat >/dev/null; printf '%s' '{}'",
                stdout.replace('\'', "'\\''")
            ),
        ];
        Config {
            mode,
            command,
            timeout_ms: 10_000,
            ..Config::default()
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["request.json", "plan.json", "state.json", "controller.json"] {
            let _ = std::fs::remove_file(self.path(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn proposal(tasks: Value) -> String {
    serde_json::json!({
        "kind": "orchestrate",
        "source": "luna",
        "result": {"tasks": tasks, "considered": 2},
        "confidence": null,
        "reasons": ["controller fixture"],
        "cost": null,
        "tokens": {"inputTokens": 10, "outputTokens": 5, "totalTokens": 15},
        "calls": 1,
        "latencyMs": 3,
        "controllerModel": "gpt-6-luna",
        "controllerEffort": "high"
    })
    .to_string()
}

fn read_plan(path: &Path) -> Plan {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn without_a_controller_the_plan_is_one_local_task_that_is_never_executed() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    let (receipt, plan) = propose(&request, None, &out).unwrap();
    assert_eq!(receipt.mode, Mode::Local);
    assert_eq!(receipt.source, "rules");
    assert_eq!(receipt.calls, 0);
    assert!(receipt.controller_model.is_none());
    assert!(receipt.controller_effort.is_none());
    assert!(receipt.fallback_reason.is_none());
    assert!(!receipt.execution_requested);
    assert_eq!(plan.tasks.len(), 1);
    let task = &plan.tasks[0];
    assert_eq!(task.id, "task-1");
    assert_eq!(task.capability, "code");
    assert_eq!(task.prompt, "add search and cover it with tests");
    assert!(task.depends_on.is_empty());
    assert_eq!(
        task.write_scopes,
        [PathBuf::from("src"), PathBuf::from("tests")]
    );
    assert_eq!(task.input_tokens, 10);
    assert_eq!(task.output_tokens, 20);
    assert_eq!(task.timeout_ms, 5000);
    assert_eq!(task.cwd, std::fs::canonicalize(&f.0).unwrap());
    // The template's execution surface is preserved verbatim.
    assert_eq!(plan.max_parallel, 2);
    assert_eq!(plan.budget_microusd, 100_000);
    assert_eq!(plan.agents.len(), 3);
    assert_eq!(plan.router.models[0].id, "configured-worker");
    // The produced file is a normal plan and carries no state or execution side effects.
    assert!(!f.path("state.json").exists());
    assert_eq!(read_plan(&out).tasks.len(), 1);
}

#[test]
fn proposal_paths_stay_anchored_when_the_output_directory_changes() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let output_dir = f.path("elsewhere");
    std::fs::create_dir(&output_dir).unwrap();
    let out = output_dir.join("plan.json");
    let (_, plan) = propose(&request, None, &out).unwrap();
    let root = std::fs::canonicalize(&f.0).unwrap();
    assert_eq!(plan.state_file, root.join("state.json"));
    assert_eq!(plan.tasks[0].cwd, root);
    let (loaded, _, _) = super::super::load(&out).unwrap();
    assert_eq!(loaded.state_file, plan.state_file);
    assert_eq!(loaded.tasks[0].cwd, plan.tasks[0].cwd);
    assert!(!plan.state_file.exists());
    std::fs::remove_file(&out).unwrap();
    std::fs::remove_dir(&output_dir).unwrap();
}

#[test]
fn a_controller_proposal_becomes_a_validated_multi_task_plan() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    let config = f.config(
        &proposal(serde_json::json!([
            {"id": "implement", "capability": "code", "prompt": "write the search module",
             "dependsOn": [], "writeScopes": ["src"], "priority": 10},
            {"id": "cover", "capability": "test", "prompt": "add search tests",
             "dependsOn": ["implement"], "writeScopes": ["tests"], "priority": 5},
            {"id": "review", "capability": "review", "prompt": "review the search change",
             "dependsOn": ["implement", "cover"], "writeScopes": ["src", "tests"], "priority": 0}
        ])),
        Mode::Luna,
    );
    let (receipt, plan) = propose(&request, Some(&config), &out).unwrap();
    assert_eq!(receipt.source, "luna");
    assert_eq!(receipt.calls, 1);
    assert_eq!(receipt.controller_model.as_deref(), Some("gpt-6-luna"));
    assert_eq!(receipt.controller_effort.as_deref(), Some("high"));
    assert_eq!(receipt.tasks, ["implement", "cover", "review"]);
    assert!(!receipt.execution_requested);
    assert_eq!(plan.tasks.len(), 3);
    assert_eq!(plan.tasks[1].depends_on, ["implement"]);
    assert_eq!(plan.tasks[2].write_scopes.len(), 2);
    // Review is a distinct capability bound to a distinct agent, so the scheduler cannot
    // hand the review task back to the implementing agent.
    let review = &plan.tasks[2];
    let capable: Vec<_> = plan
        .agents
        .iter()
        .filter(|agent| agent.capabilities.contains(&review.capability))
        .map(|agent| agent.id.as_str())
        .collect();
    assert_eq!(capable, ["reviewer"]);
    assert!(!capable.contains(&"worker"));
    // Every produced task carries the caller's cwd and the caller's defaults.
    for task in &plan.tasks {
        assert_eq!(task.cwd, std::fs::canonicalize(&f.0).unwrap());
        assert_eq!(task.timeout_ms, 5000);
        assert_eq!(task.input_tokens, 10);
    }
    // Nothing was executed: the adapter's own argv never ran and no state was created.
    assert!(!f.path("state.json").exists());
}

#[test]
fn auto_with_a_broken_controller_falls_back_to_one_local_task_and_reports_why() {
    let f = Fixture::new();
    let mut request = f.request();
    request["max_tasks"] = serde_json::json!(3);
    let request = f.write_request(&request);
    let out = f.path("plan.json");
    for config in [
        // Missing executable.
        Config {
            mode: Mode::Auto,
            command: vec!["crewdesk-missing-planner-adapter".into()],
            timeout_ms: 1000,
            ..Config::default()
        },
        // A capability no agent offers.
        f.config(
            &proposal(serde_json::json!([
                {"id": "t", "capability": "deploy", "prompt": "deploy", "dependsOn": [],
                 "writeScopes": ["src"], "priority": 0}
            ])),
            Mode::Auto,
        ),
        // A write scope the caller never approved.
        f.config(
            &proposal(serde_json::json!([
                {"id": "t", "capability": "code", "prompt": "write", "dependsOn": [],
                 "writeScopes": ["secrets"], "priority": 0}
            ])),
            Mode::Auto,
        ),
        // A dependency cycle.
        f.config(
            &proposal(serde_json::json!([
                {"id": "a", "capability": "code", "prompt": "a", "dependsOn": ["b"],
                 "writeScopes": ["src"], "priority": 0},
                {"id": "b", "capability": "test", "prompt": "b", "dependsOn": ["a"],
                 "writeScopes": ["tests"], "priority": 0}
            ])),
            Mode::Auto,
        ),
        // More tasks than max_tasks.
        f.config(
            &proposal(serde_json::json!([
                {"id": "a", "capability": "code", "prompt": "a", "dependsOn": [], "writeScopes": ["src"], "priority": 0},
                {"id": "b", "capability": "test", "prompt": "b", "dependsOn": [], "writeScopes": ["tests"], "priority": 0},
                {"id": "c", "capability": "code", "prompt": "c", "dependsOn": [], "writeScopes": ["src"], "priority": 0},
                {"id": "d", "capability": "code", "prompt": "d", "dependsOn": [], "writeScopes": ["src"], "priority": 0}
            ])),
            Mode::Auto,
        ),
    ] {
        let _ = std::fs::remove_file(&out);
        let (receipt, plan) = propose(&request, Some(&config), &out).unwrap();
        assert_eq!(receipt.source, "rules");
        assert_eq!(receipt.calls, 0);
        assert!(receipt.fallback_reason.is_some(), "{:?}", receipt);
        assert_eq!(plan.tasks.len(), 1);
    }
}

#[test]
fn auto_fallback_covers_every_model_attempt_failure_including_validation() {
    let f = Fixture::new();
    let mut request = f.request();
    request["max_tasks"] = serde_json::json!(3);
    let request = f.write_request(&request);
    let out = f.path("plan.json");
    // Shaped like the adapter's envelope but the proposal itself is invalid in each case, so
    // parse/compose/validate must all sit inside the same fallback boundary.
    let envelopes = [
        // result is an object without a tasks array.
        serde_json::json!({}).to_string(),
        // dependency cycle, rejected only by the scheduler-level cycle check.
        proposal(serde_json::json!([
            {"id": "a", "capability": "code", "prompt": "a", "dependsOn": ["b"],
             "writeScopes": ["src"], "priority": 0},
            {"id": "b", "capability": "test", "prompt": "b", "dependsOn": ["a"],
             "writeScopes": ["tests"], "priority": 0}
        ])),
        // A task id that only becomes invalid after normalization.
        proposal(serde_json::json!([
            {"id": "  ", "capability": "code", "prompt": "a", "dependsOn": [],
             "writeScopes": ["src"], "priority": 0}
        ])),
        // Wrong result shape for the kind.
        serde_json::json!({
            "kind": "orchestrate", "source": "luna", "result": {"tasks": "not an array"},
            "confidence": null, "reasons": [], "cost": null, "tokens": null,
            "calls": 1, "latencyMs": 1,
            "controllerModel": "gpt-6-luna", "controllerEffort": "high"
        })
        .to_string(),
    ];
    for envelope in envelopes {
        let _ = std::fs::remove_file(&out);
        let config = f.config(&envelope, Mode::Auto);
        let (receipt, plan) = propose(&request, Some(&config), &out).unwrap();
        assert_eq!(receipt.source, "rules", "{envelope}");
        assert_eq!(receipt.calls, 0);
        assert!(receipt.fallback_reason.is_some(), "{envelope}");
        assert!(receipt.controller_model.is_none());
        assert_eq!(plan.tasks.len(), 1);
        assert_eq!(plan.tasks[0].id, "task-1");
        // The fallback plan itself is written and schedulable.
        assert_eq!(read_plan(&out).tasks.len(), 1);
    }
}

#[test]
fn auto_fallback_covers_adapter_unavailable_timeout_and_malformed_response() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");

    // 1. Adapter unavailable (executable not found)
    let unavailable = Config {
        mode: Mode::Auto,
        command: vec!["crewdesk-nonexistent-adapter-executable".into()],
        timeout_ms: 1000,
        ..Config::default()
    };
    let _ = std::fs::remove_file(&out);
    let (receipt, plan) = propose(&request, Some(&unavailable), &out).unwrap();
    assert_eq!(receipt.mode, Mode::Auto);
    assert_eq!(receipt.source, "rules");
    assert!(receipt.fallback_reason.is_some());
    assert_eq!(plan.tasks.len(), 1);
    assert_eq!(plan.tasks[0].id, "task-1");

    // 2. Adapter timeout (process exceeds timeout_ms)
    #[cfg(windows)]
    let timeout_cmd = vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        "Start-Sleep -Milliseconds 500".into(),
    ];
    #[cfg(not(windows))]
    let timeout_cmd = vec!["sleep".into(), "1".into()];
    let timed_out = Config {
        mode: Mode::Auto,
        command: timeout_cmd,
        timeout_ms: 50,
        ..Config::default()
    };
    let _ = std::fs::remove_file(&out);
    let (receipt, plan) = propose(&request, Some(&timed_out), &out).unwrap();
    assert_eq!(receipt.mode, Mode::Auto);
    assert_eq!(receipt.source, "rules");
    assert!(receipt.fallback_reason.is_some());
    assert_eq!(plan.tasks.len(), 1);

    // 3. Adapter malformed response (raw non-JSON bytes)
    let malformed = f.config(
        "<html><head><title>502 Bad Gateway</title></head></html>",
        Mode::Auto,
    );
    let _ = std::fs::remove_file(&out);
    let (receipt, plan) = propose(&request, Some(&malformed), &out).unwrap();
    assert_eq!(receipt.mode, Mode::Auto);
    assert_eq!(receipt.source, "rules");
    assert!(receipt.fallback_reason.is_some());
    assert_eq!(plan.tasks.len(), 1);
    assert_eq!(plan.tasks[0].id, "task-1");
}

#[test]
fn strict_mode_reports_controller_failures_instead_of_falling_back() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    let strict = f.config(
        &proposal(serde_json::json!([
            {"id": "t", "capability": "deploy", "prompt": "x", "dependsOn": [],
             "writeScopes": ["src"], "priority": 0}
        ])),
        Mode::Luna,
    );
    assert!(propose(&request, Some(&strict), &out).is_err());
    assert!(
        !out.exists(),
        "a rejected proposal must not leave a plan file"
    );
    let missing = Config {
        mode: Mode::Luna,
        command: vec!["crewdesk-missing-planner-adapter".into()],
        timeout_ms: 1000,
        ..Config::default()
    };
    assert!(propose(&request, Some(&missing), &out).is_err());
    assert!(!out.exists());
}

#[test]
fn request_boundaries_protect_the_callers_execution_surface() {
    let f = Fixture::new();
    let out = f.path("plan.json");
    let cases = [
        // Nonempty template tasks: the scheduler plan is caller-owned.
        {
            let mut request = f.request();
            request["template"]["tasks"] = serde_json::json!([
                {"id": "x", "capability": "code", "prompt": "x", "cwd": ".",
                 "write_scopes": ["src"], "depends_on": [], "priority": 0,
                 "input_tokens": 1, "output_tokens": 1, "timeout_ms": 1}
            ]);
            request
        },
        // Absolute or parent-escaping scopes.
        {
            let mut request = f.request();
            request["write_scopes"] = serde_json::json!(["../outside"]);
            request
        },
        // Empty objective.
        {
            let mut request = f.request();
            request["objective"] = serde_json::json!("  ");
            request
        },
        // Missing cwd.
        {
            let mut request = f.request();
            request["cwd"] = serde_json::json!("does-not-exist");
            request
        },
        // Unknown field.
        {
            let mut request = f.request();
            request["execute"] = serde_json::json!(true);
            request
        },
    ];
    for request in cases {
        let path = f.write_request(&request);
        assert!(propose(&path, None, &out).is_err(), "{request}");
        assert!(!out.exists());
    }
}

#[test]
fn max_tasks_is_clamped_and_out_must_differ_from_state_file() {
    let f = Fixture::new();
    let mut request = f.request();
    request["max_tasks"] = serde_json::json!(500);
    let path = f.write_request(&request);
    let out = f.path("plan.json");
    let config = f.config(
        &proposal(
            (0..12)
                .map(|index| {
                    serde_json::json!({
                        "id": format!("task-{index}"), "capability": "code",
                        "prompt": "work", "dependsOn": [], "writeScopes": ["src"], "priority": 0
                    })
                })
                .collect::<Vec<_>>()
                .into(),
        ),
        Mode::Luna,
    );
    let (_, plan) = propose(&path, Some(&config), &out).unwrap();
    assert_eq!(
        plan.tasks.len(),
        12,
        "max_tasks is clamped to the hard limit"
    );

    let _ = std::fs::remove_file(&out);
    let state = f.path("state.json");
    let error = propose(&path, None, &state).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("differ from template.state_file"),
        "{error:#}"
    );
    assert!(!state.exists());
}

#[test]
fn out_must_differ_from_state_file_ignoring_ascii_case_on_windows() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let upper = f.path("STATE.JSON");
    let result = propose(&request, None, &upper);
    if cfg!(windows) {
        let error = result.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("differ from template.state_file"),
            "{error:#}"
        );
        assert!(!upper.exists());
    } else {
        // On a case-sensitive filesystem these are genuinely different files.
        result.unwrap();
        let _ = std::fs::remove_file(&upper);
    }
}

#[test]
fn a_new_proposal_never_adopts_an_existing_plan_state() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    let state = f.path("state.json");
    // A leftover state from another plan would fail the scheduler's plan hash check later.
    std::fs::write(&state, b"{\"plan_sha256\":\"stale\",\"tasks\":{}}").unwrap();
    let error = propose(&request, None, &out).unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error:#}");
    assert!(
        !out.exists(),
        "no plan may be written for a rejected request"
    );
    // The stale state is left untouched: refusing is safer than deleting someone's state.
    assert_eq!(
        std::fs::read(&state).unwrap(),
        b"{\"plan_sha256\":\"stale\",\"tasks\":{}}"
    );
    let _ = std::fs::remove_file(&state);
}

#[test]
fn out_must_differ_from_the_request_file() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let error = propose(&request, None, &request).unwrap_err();
    assert!(
        error.to_string().contains("differ from the request file"),
        "{error:#}"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&request).unwrap()).unwrap()["objective"],
        "add search and cover it with tests"
    );
}

#[test]
fn an_existing_plan_file_is_never_overwritten() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    std::fs::write(&out, b"{\"keep\":true}").unwrap();
    let error = propose(&request, None, &out).unwrap_err();
    assert!(
        error.to_string().contains("refusing to overwrite"),
        "{error:#}"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"{\"keep\":true}");
}

#[test]
fn invalid_caller_settings_and_existing_output_never_start_the_adapter() {
    let f = Fixture::new();
    let marker = f.path("adapter-started");
    let out = f.path("plan.json");
    #[cfg(windows)]
    let command = vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        format!("[IO.File]::WriteAllText('{}','started')", marker.display()),
    ];
    #[cfg(not(windows))]
    let command = vec![
        "sh".into(),
        "-c".into(),
        "printf started > \"$1\"".into(),
        "marker".into(),
        marker.to_string_lossy().into_owned(),
    ];
    let mut invalid_parallel = f.request();
    invalid_parallel["template"]["max_parallel"] = serde_json::json!(0);
    let mut invalid_timeout = f.request();
    invalid_timeout["task_defaults"]["timeout_ms"] = serde_json::json!(0);
    for mode in [Mode::Auto, Mode::Luna] {
        let config = Config {
            mode,
            command: command.clone(),
            timeout_ms: 1000,
            ..Config::default()
        };
        for request in [&invalid_parallel, &invalid_timeout] {
            let request_path = f.write_request(request);
            assert!(propose(&request_path, Some(&config), &out).is_err());
            assert!(
                !marker.exists(),
                "invalid caller settings reached the adapter"
            );
            assert!(!out.exists());
        }
        let request_path = f.write_request(&f.request());
        std::fs::write(&out, b"caller-owned").unwrap();
        assert!(propose(&request_path, Some(&config), &out).is_err());
        assert!(!marker.exists(), "an existing output reached the adapter");
        assert_eq!(std::fs::read(&out).unwrap(), b"caller-owned");
        std::fs::remove_file(&out).unwrap();
    }
}

#[test]
fn proposal_config_respects_the_original_crew_path_boundary() {
    let protected = dirs::config_dir()
        .unwrap()
        .join("crew/luna-high-controller-protected.json");
    let error = super::super::run(&[
        "propose".into(),
        "request.json".into(),
        "--config".into(),
        protected.to_string_lossy().into_owned(),
        "--out".into(),
        "plan.json".into(),
    ])
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("protected original Crew"),
        "{error:#}"
    );
}

#[test]
fn propose_refuses_to_execute_and_rejects_unknown_options() {
    assert!(
        reject_execute(&["--execute".to_owned()])
            .unwrap_err()
            .to_string()
            .contains("never executes")
    );
    reject_execute(&[]).unwrap();
    // `run` is the parent module's dispatcher; only its propose arm is exercised here.
    let error = super::super::run(&["propose".into()]).unwrap_err();
    assert!(error.to_string().contains("request file"), "{error:#}");
    let error = super::super::run(&[
        "propose".into(),
        "request.json".into(),
        "--execute".into(),
        "--out".into(),
        "plan.json".into(),
    ])
    .unwrap_err();
    assert!(error.to_string().contains("never executes"), "{error:#}");
}

#[test]
fn orchestrate_is_not_a_general_decision_input() {
    let error = crate::automation::decision::decide(
        &Config::default(),
        Kind::Orchestrate,
        serde_json::json!({"objective": "x"}),
        Path::new("."),
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("use orchestrator propose"),
        "{error:#}"
    );
}

#[test]
fn a_duplicate_plan_dependency_or_id_is_rejected_before_writing() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    for tasks in [
        serde_json::json!([
            {"id": "same", "capability": "code", "prompt": "a", "dependsOn": [], "writeScopes": ["src"], "priority": 0},
            {"id": "same", "capability": "code", "prompt": "b", "dependsOn": [], "writeScopes": ["src"], "priority": 0}
        ]),
        serde_json::json!([
            {"id": "a", "capability": "code", "prompt": "a", "dependsOn": ["missing"], "writeScopes": ["src"], "priority": 0}
        ]),
        serde_json::json!([
            {"id": "a", "capability": "code", "prompt": "a", "dependsOn": ["a"], "writeScopes": ["src"], "priority": 0}
        ]),
        serde_json::json!([
            {"id": "a", "capability": "code", "prompt": "", "dependsOn": [], "writeScopes": ["src"], "priority": 0}
        ]),
        serde_json::json!([
            {"id": "a", "capability": "code", "prompt": "a", "dependsOn": [], "writeScopes": ["../escape"], "priority": 0}
        ]),
        serde_json::json!([]),
    ] {
        let config = f.config(&proposal(tasks), Mode::Luna);
        assert!(propose(&request, Some(&config), &out).is_err());
        assert!(!out.exists(), "no plan file may be created");
    }
}

#[test]
fn the_template_model_router_and_agents_are_never_taken_from_the_proposal() {
    let f = Fixture::new();
    let request = f.write_request(&f.request());
    let out = f.path("plan.json");
    // Model output that tries to smuggle execution fields is rejected by deny_unknown_fields.
    let mut envelope: Value = serde_json::from_str(&proposal(serde_json::json!([
        {"id": "a", "capability": "code", "prompt": "a", "dependsOn": [], "writeScopes": ["src"], "priority": 0}
    ])))
    .unwrap();
    envelope["result"]["tasks"][0]["command"] = serde_json::json!(["rm", "-rf", "/"]);
    let config = f.config(&envelope.to_string(), Mode::Auto);
    let (receipt, plan) = propose(&request, Some(&config), &out).unwrap();
    assert_eq!(
        receipt.source, "rules",
        "the smuggled field forces a fallback"
    );
    assert_eq!(plan.agents[0].command[0], "worker-adapter");
    assert_eq!(plan.router.models[0].id, "configured-worker");
    assert_eq!(plan.tasks.len(), 1);
}

#[test]
fn planner_targets_the_existing_router_model_type() {
    // Compile-time guard: the planner never introduces its own pricing model.
    let model = Model {
        id: "configured-worker".into(),
        input_microusd_per_million: 1000,
        output_microusd_per_million: 2000,
    };
    assert_eq!(model.id, "configured-worker");
}
