//! Integration tests for central controller configuration, task composer proposal,
//! fallback mechanisms, and contract API adherence.
use crew::automation::decision::{
    CONTROLLER_EFFORT, CONTROLLER_MODEL, Config, Mode, controller_status,
    controller_status_from_path, validate as validate_config,
};
use crew::automation::orchestrator::{
    Agent, ComposeRequest, Plan, State, Status, Task, TaskMessage, TaskState, inspect_plan_state,
    propose_plan,
};
use crew::automation::router::{Model, RouterConfig};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(100);

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crew-test-{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn controller_status_offline_non_probing_reports_models_and_fallbacks() {
    // Default controller configuration query without network/probing
    let default_status = controller_status(None);
    assert_eq!(default_status.mode, Mode::Local);
    assert_eq!(default_status.controller_model, CONTROLLER_MODEL);
    assert_eq!(default_status.controller_effort, CONTROLLER_EFFORT);
    assert!(default_status.is_default);
    assert!(
        !default_status.controller_probed,
        "status never probes network"
    );
    assert!(
        default_status
            .controller_models
            .contains(&"gpt-6-luna".to_string())
    );
    assert!(
        default_status
            .controller_efforts
            .contains(&"high".to_string())
    );

    // Explicit valid configuration (e.g. gpt-6.1-sol / xhigh)
    let explicit_cfg = Config {
        mode: Mode::Local,
        controller_model: "gpt-6.1-sol".into(),
        controller_effort: "xhigh".into(),
        ..Config::default()
    };
    validate_config(&explicit_cfg).expect("valid configuration");
    let explicit_status = controller_status(Some(&explicit_cfg));
    assert_eq!(explicit_status.controller_model, "gpt-6.1-sol");
    assert_eq!(explicit_status.controller_effort, "xhigh");
    assert!(!explicit_status.is_default);
    assert!(!explicit_status.controller_probed);

    // Unsupported controller model refused
    let invalid_cfg = Config {
        mode: Mode::Local,
        controller_model: "unsupported-paid-model".into(),
        ..Config::default()
    };
    assert!(
        validate_config(&invalid_cfg).is_err(),
        "unsupported controller model must be rejected before any execution"
    );

    // None path returns default status
    let from_none_path =
        controller_status_from_path(None).expect("None path returns default status");
    assert_eq!(from_none_path.controller_model, CONTROLLER_MODEL);
    // Non-existent path returns Err
    assert!(controller_status_from_path(Some(&PathBuf::from("does_not_exist.json"))).is_err());
}

#[test]
fn natural_language_task_proposal_offline_local_produces_reviewable_plan() {
    let temp = TempDir::new("propose");
    let out_plan = temp.0.join("proposed_plan.json");

    let req = ComposeRequest {
        objective: "Add user profile settings page with validation tests".into(),
        cwd: temp.0.clone(),
        write_scopes: vec![PathBuf::from("src/ui"), PathBuf::from("tests/ui")],
        agents: vec![
            Agent {
                id: "coder".into(),
                capabilities: vec!["code".into()],
                command: vec!["cargo".into(), "check".into()],
            },
            Agent {
                id: "tester".into(),
                capabilities: vec!["test".into()],
                command: vec!["cargo".into(), "test".into()],
            },
        ],
        max_tasks: Some(4),
        budget_microusd: 0,
        router: None,
    };

    // Propose offline without external adapter
    let (receipt, plan) = propose_plan(&req, None, &out_plan).expect("propose plan succeeded");

    assert_eq!(receipt.mode, Mode::Local);
    assert_eq!(receipt.source, "rules");
    assert!(!receipt.execution_requested);
    assert!(
        out_plan.exists(),
        "Plan file was written to disk for review"
    );
    assert!(!plan.tasks.is_empty(), "Plan contains generated tasks");
    assert!(plan.tasks.len() <= 4, "Task count respects max_tasks bound");

    // Verify write scopes are strictly subsets of approved scopes
    for task in &plan.tasks {
        for scope in &task.write_scopes {
            assert!(
                req.write_scopes
                    .iter()
                    .any(|s| scope.starts_with(s) || s.starts_with(scope)),
                "Task write scope {:?} must lie within approved scopes {:?}",
                scope,
                req.write_scopes
            );
        }
    }
}

#[test]
fn proposal_preserves_adjacent_files_and_resolves_nested_relative_output() {
    let relative_root = PathBuf::from("target").join(format!(
        "compose-path-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = TempDir(std::env::current_dir().unwrap().join(&relative_root));
    std::fs::create_dir_all(temp.0.join("nested")).unwrap();
    let out = relative_root.join("nested/plan.json");
    let sentinel = temp.0.join("nested/plan.request.tmp.json");
    std::fs::write(&sentinel, b"existing operator data").unwrap();
    let req = ComposeRequest {
        objective: "Implement a scoped change".into(),
        cwd: temp.0.clone(),
        write_scopes: vec!["src".into()],
        agents: vec![Agent {
            id: "coder".into(),
            capabilities: vec!["code".into()],
            command: vec!["echo".into()],
        }],
        max_tasks: Some(1),
        budget_microusd: 0,
        router: None,
    };
    let (_, plan) = propose_plan(&req, None, &out).unwrap();
    assert!(plan.state_file.is_absolute());
    assert_eq!(
        plan.state_file.parent().unwrap(),
        sentinel.parent().unwrap().canonicalize().unwrap()
    );
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"existing operator data");
    assert!(
        propose_plan(&req, None, &out).is_err(),
        "existing plan must not be replaced"
    );
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"existing operator data");
    let files = std::fs::read_dir(temp.0.join("nested")).unwrap().count();
    assert_eq!(
        files, 2,
        "temporary requests are removed on success and failure"
    );
}

#[test]
fn deterministic_fallback_on_adapter_unavailable() {
    let temp = TempDir::new("fallback_unavailable");
    let out_plan = temp.0.join("fallback_plan.json");

    let req = ComposeRequest {
        objective: "Refactor network transport layer".into(),
        cwd: temp.0.clone(),
        write_scopes: vec![PathBuf::from("src/net")],
        agents: vec![Agent {
            id: "engineer".into(),
            capabilities: vec!["code".into()],
            command: vec!["echo".into()],
        }],
        max_tasks: Some(2),
        budget_microusd: 0,
        router: None,
    };

    let unavailable_config = Config {
        mode: Mode::Auto,
        command: vec!["nonexistent_controller_adapter_binary_xyz".into()],
        timeout_ms: 1000,
        ..Config::default()
    };

    let (receipt, plan) = propose_plan(&req, Some(&unavailable_config), &out_plan)
        .expect("propose plan falls back cleanly to local rules");

    assert_eq!(receipt.mode, Mode::Auto);
    assert_eq!(receipt.source, "rules");
    assert!(
        receipt.fallback_reason.is_some(),
        "fallback reason is documented"
    );
    assert!(!receipt.execution_requested);
    assert_eq!(
        plan.tasks.len(),
        1,
        "fallback produces 1 local task for manual workflow"
    );
    assert!(out_plan.exists());
}

#[test]
fn deterministic_fallback_on_adapter_timeout_and_malformed_response() {
    let temp = TempDir::new("fallback_timeout_malformed");

    let req = ComposeRequest {
        objective: "Build database migration runner".into(),
        cwd: temp.0.clone(),
        write_scopes: vec![PathBuf::from("src/db")],
        agents: vec![Agent {
            id: "dba".into(),
            capabilities: vec!["code".into()],
            command: vec!["echo".into()],
        }],
        max_tasks: Some(2),
        budget_microusd: 0,
        router: None,
    };

    // Timeout fixture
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

    let timeout_config = Config {
        mode: Mode::Auto,
        command: timeout_cmd,
        timeout_ms: 50,
        ..Config::default()
    };
    let out_plan1 = temp.0.join("timeout_plan.json");
    let (receipt1, plan1) = propose_plan(&req, Some(&timeout_config), &out_plan1)
        .expect("propose plan falls back on timeout");
    assert_eq!(receipt1.source, "rules");
    assert!(receipt1.fallback_reason.is_some());
    assert_eq!(plan1.tasks.len(), 1);

    // Malformed response fixture
    #[cfg(windows)]
    let malformed_cmd = vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        "[Console]::Out.Write('<html>502 Bad Gateway</html>')".into(),
    ];
    #[cfg(not(windows))]
    let malformed_cmd = vec!["printf".into(), "<html>502 Bad Gateway</html>".into()];

    let malformed_config = Config {
        mode: Mode::Auto,
        command: malformed_cmd,
        timeout_ms: 5000,
        ..Config::default()
    };
    let out_plan2 = temp.0.join("malformed_plan.json");
    let (receipt2, plan2) = propose_plan(&req, Some(&malformed_config), &out_plan2)
        .expect("propose plan falls back on malformed output");
    assert_eq!(receipt2.source, "rules");
    assert!(receipt2.fallback_reason.is_some());
    assert_eq!(plan2.tasks.len(), 1);
}

#[test]
fn inspect_plan_state_reads_durable_state_offline() {
    let temp = TempDir::new("inspect");
    let state_file = temp.0.join("state.json");
    let plan_file = temp.0.join("plan.json");

    let plan = Plan {
        state_file: state_file.clone(),
        max_parallel: 1,
        budget_microusd: 0,
        router: RouterConfig {
            command: vec![],
            timeout_ms: 1000,
            luna: None,
            models: vec![Model {
                id: "local-rule".into(),
                input_microusd_per_million: 0,
                output_microusd_per_million: 0,
            }],
        },
        agents: vec![Agent {
            id: "coder".into(),
            capabilities: vec!["code".into()],
            command: vec!["cargo".into(), "check".into()],
        }],
        tasks: vec![Task {
            id: "t1".into(),
            capability: "code".into(),
            prompt: "do something".into(),
            cwd: temp.0.clone(),
            write_scopes: vec![PathBuf::from("src")],
            depends_on: vec![],
            priority: 0,
            input_tokens: 10,
            output_tokens: 10,
            timeout_ms: 1000,
        }],
    };
    let plan_bytes = serde_json::to_vec(&plan).unwrap();
    std::fs::write(&plan_file, &plan_bytes).unwrap();

    // 1. Inspect unexecuted plan state directly from disk
    let inspected_pending =
        inspect_plan_state(&plan_file).expect("inspect unexecuted plan succeeds");
    assert_eq!(inspected_pending.total_tasks, 1);
    assert_eq!(inspected_pending.pending, 1);
    assert_eq!(inspected_pending.succeeded, 0);

    // 2. Write real durable state with serialized TaskMessage using typed struct
    let mut tasks = std::collections::BTreeMap::new();
    tasks.insert(
        "t1".to_string(),
        TaskState {
            status: Status::Succeeded,
            agent: Some("coder".into()),
            route: None,
            reserved_microusd: 0,
            charged_microusd: 0,
            usage: None,
            note: "task complete".into(),
        },
    );
    let state = State {
        plan_sha256: inspected_pending.plan_sha256.clone(),
        tasks,
        messages: vec![TaskMessage {
            task_id: "t1".into(),
            source_agent: "coder".into(),
            target_agent: "reviewer".into(),
            summary: "task complete".into(),
            timestamp_secs: 1700000000,
        }],
    };
    std::fs::write(&state_file, serde_json::to_vec_pretty(&state).unwrap()).unwrap();

    // 3. Inspect populated durable state directly from disk
    let inspected_done = inspect_plan_state(&plan_file).expect("inspect durable state succeeds");
    assert_eq!(inspected_done.total_tasks, 1);
    assert_eq!(inspected_done.succeeded, 1);
    assert_eq!(inspected_done.pending, 0);
    assert_eq!(inspected_done.messages.len(), 1);
    assert_eq!(inspected_done.messages[0].summary, "task complete");
    assert_eq!(inspected_done.messages[0].task_id, "t1");
    assert_eq!(inspected_done.messages[0].source_agent, "coder");
    assert_eq!(inspected_done.messages[0].target_agent, "reviewer");
}
