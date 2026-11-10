use super::*;
use router::Model;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crew-scheduler-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn plan(&self) -> Plan {
        #[cfg(windows)]
        let command = [
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-Command",
            "[Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"done\"}')",
        ];
        #[cfg(not(windows))]
        let command = [
            "sh",
            "-c",
            "printf '%s' '{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"done\"}'",
        ];
        Plan {
            state_file: self.0.join("state.json"),
            max_parallel: 2,
            budget_microusd: 100,
            router: RouterConfig {
                command: vec![],
                timeout_ms: 10000,
                luna: None,
                models: vec![Model {
                    id: "local-fixture".into(),
                    input_microusd_per_million: 1_000_000,
                    output_microusd_per_million: 1_000_000,
                }],
            },
            agents: ["a", "b"]
                .map(|id| Agent {
                    id: id.into(),
                    capabilities: vec!["code".into()],
                    command: command.iter().map(|s| (*s).to_owned()).collect(),
                })
                .to_vec(),
            tasks: ["first", "second"]
                .map(|id| Task {
                    id: id.into(),
                    capability: "code".into(),
                    prompt: "fixture".into(),
                    cwd: self.0.clone(),
                    write_scopes: vec![id.into()],
                    depends_on: vec![],
                    priority: 0,
                    input_tokens: 5,
                    output_tokens: 5,
                    timeout_ms: 10000,
                })
                .to_vec(),
        }
    }
    fn state(&self, plan: &Plan) -> State {
        State {
            plan_sha256: "fixture".into(),
            tasks: plan
                .tasks
                .iter()
                .map(|t| (t.id.clone(), TaskState::default()))
                .collect(),
            messages: vec![],
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Only files created by this test; no recursive cleanup.
        for name in [
            "state.json",
            "state.pending",
            "plan.json",
            "trace",
            "consumer-started",
            "plan.json.lock",
            "state.json.lock",
            "alias.json",
            "state.pending",
        ] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        // Per-task cwd dirs used by the cancellation test; each holds only its "started" marker.
        for dir in ["task_a", "task_b", "task_c"] {
            let _ = std::fs::remove_file(self.0.join(dir).join("started"));
            let _ = std::fs::remove_dir(self.0.join(dir));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[test]
fn two_plan_names_share_one_state_lock() {
    let f = Fixture::new();
    let plan = f.plan();
    let bytes = serde_json::to_vec(&plan).unwrap();
    let state_lock = PathBuf::from(format!("{}.lock", plan.state_file.display()));
    std::fs::write(&state_lock, b"other scheduler").unwrap();
    for name in ["plan.json", "alias.json"] {
        let path = f.0.join(name);
        std::fs::write(&path, &bytes).unwrap();
        let error = run(&[
            "run".into(),
            path.to_string_lossy().into_owned(),
            "--execute".into(),
        ])
        .unwrap_err();
        assert!(error.to_string().contains("locked"));
    }
    assert!(!plan.state_file.exists());
}

#[test]
fn actual_usage_overrun_stops_later_dispatch() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.max_parallel = 1;
    plan.budget_microusd = 1;
    for task in &mut plan.tasks {
        task.input_tokens = 0;
        task.output_tokens = 0;
    }
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert_eq!(state.tasks["first"].charged_microusd, 3);
    assert_eq!(state.tasks["second"].status, Status::Blocked);
    assert_eq!(total(&state).unwrap(), 3);
}

#[test]
fn state_save_preserves_existing_pending_sibling() {
    let f = Fixture::new();
    let plan = f.plan();
    let sentinel = plan.state_file.with_extension("pending");
    std::fs::write(&sentinel, b"user file").unwrap();
    save(&plan.state_file, &f.state(&plan)).unwrap();
    assert_eq!(std::fs::read(sentinel).unwrap(), b"user file");
}

#[test]
fn same_plan_bytes_in_different_directories_cannot_reuse_workspace_results() {
    let a = Fixture::new();
    let b = Fixture::new();
    let mut plan = a.plan();
    for task in &mut plan.tasks {
        task.cwd = ".".into();
    }
    let bytes = serde_json::to_vec(&plan).unwrap();
    let a_path = a.0.join("plan.json");
    let b_path = b.0.join("plan.json");
    std::fs::write(&a_path, &bytes).unwrap();
    std::fs::write(&b_path, &bytes).unwrap();
    let (_, state, path) = load(&a_path).unwrap();
    save(&path, &state).unwrap();
    assert!(
        load(&b_path)
            .unwrap_err()
            .to_string()
            .contains("plan changed")
    );
}

#[test]
fn dag_is_executed_and_finished_work_is_not_replayed() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.tasks[1].depends_on = vec!["first".into()];
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(state.tasks.values().all(|t| t.status == Status::Succeeded));
    assert_eq!(total(&state).unwrap(), 6);
    assert!(
        state
            .tasks
            .values()
            .all(|t| t.usage.is_some() && t.reserved_microusd == 0)
    );
    // A broken command must not run for already finished work.
    plan.agents[0].command = vec!["nonexistent-fixture-command".into()];
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert_eq!(total(&state).unwrap(), 6);
}

#[test]
fn failure_blocks_dependencies_and_retains_unknown_usage_estimate() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.agents.truncate(1);
    plan.agents[0].command = vec!["nonexistent-fixture-command".into()];
    plan.tasks[1].depends_on = vec!["first".into()];
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert_eq!(state.tasks["first"].status, Status::Failed);
    assert!(state.tasks["first"].usage.is_none());
    assert_eq!(state.tasks["first"].charged_microusd, 10);
    assert_eq!(state.tasks["second"].status, Status::Blocked);
}

#[test]
fn reservation_blocks_dispatch_above_budget() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.budget_microusd = 9;
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(
        state
            .tasks
            .values()
            .all(|t| t.status == Status::Blocked && t.agent.is_none())
    );
    assert_eq!(total(&state).unwrap(), 0);
}

#[test]
fn cycles_unknown_dependencies_and_scope_escapes_are_rejected() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.tasks[0].depends_on = vec!["second".into()];
    plan.tasks[1].depends_on = vec!["first".into()];
    assert!(validate(&plan).is_err());
    plan.tasks[1].depends_on = vec!["unknown".into()];
    assert!(validate(&plan).is_err());
    plan.tasks[0].depends_on.clear();
    plan.tasks[1].depends_on.clear();
    plan.tasks[0].write_scopes = vec!["../escape".into()];
    assert!(validate(&plan).is_err());
}

#[test]
fn scopes_use_component_boundaries_and_prior_running_state_is_not_replayed() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.tasks[0].write_scopes = vec!["src".into()];
    plan.tasks[1].write_scopes = vec!["src/file.rs".into()];
    assert!(conflicts(&plan.tasks[0], &plan.tasks[1]));
    plan.tasks[1].write_scopes = vec!["src-other".into()];
    assert!(!conflicts(&plan.tasks[0], &plan.tasks[1]));
    let mut state = f.state(&plan);
    state.tasks.get_mut("first").unwrap().status = Status::Running;
    assert!(
        execute(&plan, &mut state, &plan.state_file)
            .unwrap_err()
            .to_string()
            .contains("interrupted")
    );
}

#[test]
fn plan_hash_prevents_reusing_old_results_and_run_requires_execution_flag() {
    let f = Fixture::new();
    let plan = f.plan();
    let path = f.0.join("plan.json");
    std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let (_, state, state_path) = load(&path).unwrap();
    save(&state_path, &state).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.push(b'\n');
    std::fs::write(&path, bytes).unwrap();
    assert!(
        load(&path)
            .unwrap_err()
            .to_string()
            .contains("plan changed")
    );
    assert!(
        run(&["run".into(), path.to_string_lossy().into_owned()])
            .unwrap_err()
            .to_string()
            .contains("--execute")
    );
}

#[test]
fn priority_decides_which_task_gets_a_limited_budget() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.max_parallel = 1;
    plan.budget_microusd = 10;
    plan.tasks[1].priority = 10;
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert_eq!(state.tasks["second"].status, Status::Succeeded);
    assert_eq!(state.tasks["first"].status, Status::Blocked);
}

#[test]
fn luna_missing_adapter_keeps_tasks_running_with_persisted_effort_and_no_replay() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.router.luna = Some(super::super::decision::Config {
        mode: super::super::decision::Mode::Auto,
        command: vec!["crewdesk-missing-luna-adapter-fixture".into()],
        timeout_ms: 1000,
        ..super::super::decision::Config::default()
    });
    #[cfg(windows)]
    for agent in &mut plan.agents {
        agent.command[4] = "& { param($effort) $request=[Console]::In.ReadToEnd()|ConvertFrom-Json; if ($request.effort -ne 'medium' -or $effort -ne $request.effort) { exit 19 }; [Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"effort received\"}') }".into();
        agent.command.push("{effort}".into());
    }
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(
        state
            .tasks
            .values()
            .all(|entry| entry.status == Status::Succeeded),
        "{:?}",
        state.tasks
    );
    let persisted: State =
        serde_json::from_slice(&std::fs::read(&plan.state_file).unwrap()).unwrap();
    for task in persisted.tasks.values() {
        let route = task.route.as_ref().unwrap();
        assert_eq!(route.model, "local-fixture");
        assert_eq!(route.source.as_deref(), Some("rules"));
        assert!(route.fallback_reason.is_some());
        assert!(route.effort.is_some());
    }
    let before = std::fs::read(&plan.state_file).unwrap();
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert_eq!(before, std::fs::read(&plan.state_file).unwrap());
}

#[test]
fn luna_plan_does_not_launch_its_configured_adapter() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.router.luna = Some(super::super::decision::Config {
        mode: super::super::decision::Mode::Auto,
        command: vec!["crewdesk-missing-luna-adapter-fixture".into()],
        timeout_ms: 1000,
        ..super::super::decision::Config::default()
    });
    let path = f.0.join("plan.json");
    std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    run(&["plan".into(), path.to_string_lossy().into_owned()]).unwrap();
    assert!(!plan.state_file.exists());
}

#[test]
#[cfg(windows)]
fn parallel_limit_and_conflicting_scopes_are_enforced_during_real_execution() {
    let f = Fixture::new();
    let mut plan = f.plan();
    let script = "$s=Get-Content state.json -Raw|ConvertFrom-Json; $n=@($s.tasks.psobject.Properties.Value | Where-Object status -eq running).Count; Start-Sleep -Milliseconds 200; [Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"' + $n + '\"}')";
    for agent in &mut plan.agents {
        agent.command[4] = script.into();
    }
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(state.tasks.values().all(|t| t.status == Status::Succeeded));
    assert!(state.tasks.values().any(|t| t.note == "2"));
    plan.max_parallel = 1;
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(state.tasks.values().all(|t| t.note == "1"));
    plan.max_parallel = 2;
    plan.tasks[1].write_scopes = plan.tasks[0].write_scopes.clone();
    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();
    assert!(state.tasks.values().all(|t| t.note == "1"));
}

#[test]
#[cfg(windows)]
fn inter_agent_message_propagation_and_dependency_injection() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.tasks = vec![
        Task {
            id: "task_plan".into(),
            capability: "plan".into(),
            prompt: "Produce specification".into(),
            cwd: f.0.clone(),
            write_scopes: vec!["spec".into()],
            depends_on: vec![],
            priority: 10,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
        Task {
            id: "task_work".into(),
            capability: "work".into(),
            prompt: "Implement code".into(),
            cwd: f.0.clone(),
            write_scopes: vec!["code".into()],
            depends_on: vec!["task_plan".into()],
            priority: 5,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
    ];

    plan.agents[0].capabilities = vec!["plan".into()];
    plan.agents[1].capabilities = vec!["work".into()];
    let script1 = "[Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"spec validated\"}')";
    let script2 = "$in=[Console]::In.ReadToEnd(); $summary = if ($in -match 'spec validated') { 'verified dependency message received' } else { 'missing dependency' }; [Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"' + $summary + '\"}')";
    plan.agents[0].command[4] = script1.into();
    plan.agents[1].command[4] = script2.into();

    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();

    assert_eq!(state.tasks["task_plan"].status, Status::Succeeded);
    assert_eq!(state.tasks["task_work"].status, Status::Succeeded);
    assert_eq!(
        state.tasks["task_work"].note,
        "verified dependency message received"
    );

    assert_eq!(state.messages.len(), 1);
    let msg = &state.messages[0];
    assert_eq!(msg.task_id, "task_plan");
    assert_eq!(msg.source_agent, "a");
    assert_eq!(msg.target_agent, "b");
    assert_eq!(msg.summary, "spec validated");
}

#[test]
#[cfg(windows)]
fn message_ledger_records_actual_assigned_recipient_under_agent_contention() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.max_parallel = 2;

    plan.agents[0].id = "agent_primary".into();
    plan.agents[0].capabilities = vec!["code".into()];
    plan.agents[1].id = "agent_secondary".into();
    plan.agents[1].capabilities = vec!["code".into()];

    plan.tasks = vec![
        Task {
            id: "task_blocker".into(),
            capability: "code".into(),
            prompt: "blocker".into(),
            cwd: f.0.clone(),
            write_scopes: vec!["blocker".into()],
            depends_on: vec![],
            priority: 20,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
        Task {
            id: "task_producer".into(),
            capability: "code".into(),
            prompt: "producer".into(),
            cwd: f.0.clone(),
            write_scopes: vec!["producer".into()],
            depends_on: vec![],
            priority: 10,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
        Task {
            id: "task_consumer".into(),
            capability: "code".into(),
            prompt: "consumer".into(),
            cwd: f.0.clone(),
            write_scopes: vec!["consumer".into()],
            depends_on: vec!["task_producer".into()],
            priority: 5,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
    ];

    let script = "$inputData=[Console]::In.ReadToEnd()|ConvertFrom-Json; if ($inputData.task.id -eq 'task_blocker') { $deadline=[DateTime]::UtcNow.AddSeconds(8); while (!(Test-Path consumer-started) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 20 }; if (!(Test-Path consumer-started)) { exit 1 }; $summary='blocker done' } elseif ($inputData.task.id -eq 'task_producer') { $summary='producer payload' } else { [IO.File]::WriteAllText((Join-Path (Get-Location) 'consumer-started'),'started'); $summary='consumer done' }; @{usage=@{input_tokens=2;output_tokens=1};summary=$summary}|ConvertTo-Json -Compress";
    plan.agents[0].command[4] = script.into();
    plan.agents[1].command[4] = script.into();

    let mut state = f.state(&plan);
    execute(&plan, &mut state, &plan.state_file).unwrap();

    assert_eq!(state.tasks["task_blocker"].status, Status::Succeeded);
    assert_eq!(state.tasks["task_producer"].status, Status::Succeeded);
    assert_eq!(state.tasks["task_consumer"].status, Status::Succeeded);

    assert_eq!(
        state.tasks["task_blocker"].agent.as_deref(),
        Some("agent_primary")
    );
    assert_eq!(
        state.tasks["task_producer"].agent.as_deref(),
        Some("agent_secondary")
    );
    assert_eq!(
        state.tasks["task_consumer"].agent.as_deref(),
        Some("agent_secondary")
    );

    let consumer_msg = state
        .messages
        .iter()
        .find(|m| m.task_id == "task_producer")
        .expect("message from task_producer found");
    assert_eq!(consumer_msg.source_agent, "agent_secondary");
    assert_eq!(
        consumer_msg.target_agent, "agent_secondary",
        "Ledger must record actual assigned recipient under capacity contention"
    );
    assert_eq!(consumer_msg.summary, "producer payload");
}

#[test]
#[cfg(windows)]
fn active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay() {
    let f = Fixture::new();
    let mut plan = f.plan();
    plan.max_parallel = 2;
    // Each task runs in its own cwd so its worker can create a "started" marker there.
    let task_dirs = ["task_a", "task_b", "task_c"].map(|id| f.0.join(id));
    for dir in &task_dirs {
        std::fs::create_dir(dir).unwrap();
    }
    plan.tasks = vec![
        Task {
            id: "task_a".into(),
            capability: "code".into(),
            prompt: "worker a".into(),
            cwd: task_dirs[0].clone(),
            write_scopes: vec!["scope_a".into()],
            depends_on: vec![],
            priority: 10,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
        Task {
            id: "task_b".into(),
            capability: "code".into(),
            prompt: "worker b".into(),
            cwd: task_dirs[1].clone(),
            write_scopes: vec!["scope_b".into()],
            depends_on: vec![],
            priority: 10,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
        Task {
            id: "task_c".into(),
            capability: "code".into(),
            prompt: "worker c".into(),
            cwd: task_dirs[2].clone(),
            write_scopes: vec!["scope_c".into()],
            depends_on: vec!["task_a".into()],
            priority: 5,
            input_tokens: 5,
            output_tokens: 5,
            timeout_ms: 10000,
        },
    ];

    // The worker marks its start in its cwd, then stays in flight long enough for the cancel
    // (sent only after both markers exist) to land before it exits.
    let script = "Set-Content -LiteralPath started -Value started; Start-Sleep -Milliseconds 1000; [Console]::Out.Write('{\"usage\":{\"input_tokens\":2,\"output_tokens\":1},\"summary\":\"done\"}')";
    for agent in &mut plan.agents {
        agent.command[4] = script.into();
    }

    let mut state = f.state(&plan);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let markers = [task_dirs[0].join("started"), task_dirs[1].join("started")];

    std::thread::scope(|s| {
        s.spawn(|| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            for marker in &markers {
                while !marker.exists() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "worker marker {} was not written within 30 s",
                        marker.display()
                    );
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        execute_with_cancel(&plan, &mut state, &plan.state_file, Some(&cancel)).unwrap();
    });

    // 1. In-flight tasks "task_a" and "task_b" were drained and marked Succeeded
    assert_eq!(state.tasks["task_a"].status, Status::Succeeded);
    assert_eq!(state.tasks["task_b"].status, Status::Succeeded);
    // None left in Running
    assert!(!state.tasks.values().any(|t| t.status == Status::Running));

    // 2. Undispatched task "task_c" remains Pending
    assert_eq!(state.tasks["task_c"].status, Status::Pending);

    // 3. Resume without cancel: task_c runs to completion; succeeded tasks are not replayed
    execute_with_cancel(&plan, &mut state, &plan.state_file, None).unwrap();
    assert_eq!(state.tasks["task_c"].status, Status::Succeeded);
    assert!(state.tasks.values().all(|t| t.status == Status::Succeeded));
}
