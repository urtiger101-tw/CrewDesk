//! MVP acceptance tests for P0-P2 against the pure core, the durable store and the
//! real Inbox store. These use a fake transport for agents: they prove the runtime
//! contract, not that a real Codex or Claude CLI accepted work.
use super::daemon::{apply, deliver};
use super::human::HumanOp;
use super::lease::{HEARTBEAT_TTL_MS, OFFER_MS, RUN_MS};
use super::policy::Caller;
use super::schema::{Provider, TaskSpec, TaskStatus};
use super::state::CollabState;
use super::{Request, store};
use serde_json::Value;

fn agent(name: &str) -> Caller {
    Caller::Agent(name.into())
}

fn register(s: &mut CollabState, name: &str, caps: &[&str], now: u64) -> String {
    let req = Request::Register {
        caller: Some(1),
        provider: Provider::Codex,
        role: "dev".into(),
        capabilities: caps.iter().map(|c| c.to_string()).collect(),
        max_parallel: 1,
    };
    let out = apply(s, &agent(name), req, now).unwrap();
    out.value["agent"]["instance_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn create(s: &mut CollabState, by: &Caller, spec: TaskSpec, now: u64) -> Value {
    apply(s, by, Request::Create { caller: None, spec }, now)
        .unwrap()
        .value
}

fn spec(title: &str) -> TaskSpec {
    TaskSpec {
        title: title.into(),
        priority: 50,
        max_attempts: 2,
        ..Default::default()
    }
}

fn status(s: &CollabState, id: &str) -> TaskStatus {
    s.tasks[id].status
}

fn accept(s: &mut CollabState, who: &str, id: &str, now: u64) -> String {
    let out = apply(
        s,
        &agent(who),
        Request::Accept {
            caller: None,
            task_id: id.into(),
        },
        now,
    )
    .unwrap();
    out.value["lease_token"].as_str().unwrap().to_string()
}

#[test]
fn simultaneous_agents_and_a_assigns_b_through_offer_and_accept() {
    let mut s = CollabState::default();
    register(&mut s, "architect", &["design"], 0);
    register(&mut s, "builder", &["rust"], 0);
    register(&mut s, "reviewer", &["review"], 0);
    let t = create(
        &mut s,
        &agent("architect"),
        TaskSpec {
            to: Some("builder".into()),
            ..spec("Build store")
        },
        1,
    );
    let id = t["task"]["task_id"].as_str().unwrap().to_string();
    assert_eq!(t["task"]["created_by"], "architect");
    s.tick(2, None);
    assert_eq!(status(&s, &id), TaskStatus::Assigned);
    let mut sent = Vec::new();
    deliver(&mut s, |key, to, text| {
        sent.push((key.to_string(), to.to_string(), text));
        Ok("m-1".into())
    });
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, "builder");
    // The offer is not receipt: a different agent cannot accept it.
    assert!(
        apply(
            &mut s,
            &agent("reviewer"),
            Request::Accept {
                caller: None,
                task_id: id.clone()
            },
            3
        )
        .is_err()
    );
    let token = accept(&mut s, "builder", &id, 3);
    let req = Request::Finish {
        caller: None,
        task_id: id.clone(),
        lease: token,
        ok: true,
        review: true,
        note: None,
    };
    apply(&mut s, &agent("builder"), req, 4).unwrap();
    assert_eq!(status(&s, &id), TaskStatus::Review);
    // AC-11: the author cannot review itself; another agent can.
    let own = Request::Review {
        caller: None,
        task_id: id.clone(),
        approve: true,
        note: None,
    };
    assert_eq!(
        apply(&mut s, &agent("builder"), own.clone(), 5)
            .unwrap_err()
            .code,
        "forbidden"
    );
    apply(&mut s, &agent("reviewer"), own, 5).unwrap();
    assert_eq!(status(&s, &id), TaskStatus::Succeeded);
}

#[test]
fn busy_agent_keeps_work_queued_and_gets_it_later() {
    let mut s = CollabState::default();
    register(&mut s, "builder", &["rust"], 0);
    let a = create(
        &mut s,
        &Caller::Human,
        TaskSpec {
            to: Some("builder".into()),
            ..spec("one")
        },
        1,
    )["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = create(
        &mut s,
        &Caller::Human,
        TaskSpec {
            to: Some("builder".into()),
            ..spec("two")
        },
        1,
    )["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    s.tick(2, None);
    assert_eq!(status(&s, &a), TaskStatus::Assigned);
    assert_eq!(
        status(&s, &b),
        TaskStatus::Queued,
        "max_parallel 1 keeps the second queued, not dropped"
    );
    let token = accept(&mut s, "builder", &a, 3);
    apply(
        &mut s,
        &agent("builder"),
        Request::Finish {
            caller: None,
            task_id: a,
            lease: token,
            ok: true,
            review: false,
            note: None,
        },
        4,
    )
    .unwrap();
    s.tick(5, None);
    assert_eq!(status(&s, &b), TaskStatus::Assigned);
}

#[test]
fn retry_with_same_key_is_deduplicated_and_conflicting_content_rejected() {
    let mut s = CollabState::default();
    let k = TaskSpec {
        key: Some("k1".into()),
        ..spec("same")
    };
    let first = create(&mut s, &Caller::Human, k.clone(), 1);
    let again = create(&mut s, &Caller::Human, k.clone(), 2);
    assert_eq!(first["task"]["task_id"], again["task"]["task_id"]);
    assert_eq!(again["deduplicated"], true);
    assert_eq!(s.tasks.len(), 1);
    let other = TaskSpec {
        title: "different".into(),
        ..k
    };
    let err = apply(
        &mut s,
        &Caller::Human,
        Request::Create {
            caller: None,
            spec: other,
        },
        3,
    )
    .unwrap_err();
    assert_eq!(err.code, "task_conflict");
}

#[test]
fn exclusive_lease_two_claimers_one_winner() {
    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    register(&mut s, "b", &[], 0);
    let id = create(&mut s, &Caller::Human, spec("race"), 1)["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    let first = apply(
        &mut s,
        &agent("a"),
        Request::Claim {
            caller: None,
            task_id: id.clone(),
        },
        2,
    );
    let second = apply(
        &mut s,
        &agent("b"),
        Request::Claim {
            caller: None,
            task_id: id.clone(),
        },
        2,
    );
    assert!(first.is_ok());
    assert_eq!(second.unwrap_err().code, "lease_held");
    assert_eq!(s.tasks[&id].assigned_agent_id.as_deref(), Some("a"));
}

#[test]
fn concurrent_claims_through_the_store_have_one_winner() {
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-collab-race-{}",
        super::lease::fresh_token()
    ));
    let path = dir.join("s.json");
    store::with_state(&path, |s| {
        for n in 0..8 {
            register(s, &format!("agent{n}"), &[], 0);
        }
        create(s, &Caller::Human, spec("race"), 1);
        Ok(())
    })
    .unwrap();
    let winners: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let path = path.clone();
                scope.spawn(move || {
                    store::with_state(&path, |s| {
                        apply(
                            s,
                            &agent(&format!("agent{n}")),
                            Request::Claim {
                                caller: None,
                                task_id: "T-1".into(),
                            },
                            2,
                        )
                    })
                    .is_ok()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| usize::from(h.join().unwrap()))
            .sum()
    });
    assert_eq!(winners, 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn expired_offer_requeues_and_lost_runner_needs_recovery() {
    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    let offered = create(&mut s, &Caller::Human, spec("offer"), 1)["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    s.tick(1, None);
    assert_eq!(status(&s, &offered), TaskStatus::Assigned);
    // Agent keeps heartbeating but never accepts: offer expires and returns to queue.
    s.agents.get_mut("a").unwrap().last_heartbeat_ms = OFFER_MS + 5;
    s.tasks.get_mut(&offered).unwrap().paused = true; // keep it from being re-offered this tick
    s.tick(OFFER_MS + 5, None);
    assert_eq!(status(&s, &offered), TaskStatus::Queued);
    s.tasks.get_mut(&offered).unwrap().paused = false;
    s.tick(OFFER_MS + 6, None);
    let token = accept(&mut s, "a", &offered, OFFER_MS + 7);
    apply(
        &mut s,
        &agent("a"),
        Request::Progress {
            caller: None,
            task_id: offered.clone(),
            lease: token.clone(),
            blocked: false,
            note: None,
        },
        OFFER_MS + 8,
    )
    .unwrap();
    // Re-register = new instance. The old lease must not be able to report success.
    register(&mut s, "a", &[], OFFER_MS + 9);
    let zombie = Request::Finish {
        caller: None,
        task_id: offered.clone(),
        lease: token,
        ok: true,
        review: false,
        note: None,
    };
    assert_eq!(
        apply(&mut s, &agent("a"), zombie, OFFER_MS + 10)
            .unwrap_err()
            .code,
        "lease_invalid"
    );
    s.tick(OFFER_MS + 10, None);
    assert_eq!(status(&s, &offered), TaskStatus::RecoveryRequired);
    let _ = RUN_MS;
}

#[test]
fn human_pause_takeover_reassign_and_agents_cannot_use_them() {
    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    register(&mut s, "b", &[], 0);
    let id = create(
        &mut s,
        &Caller::Human,
        TaskSpec {
            to: Some("a".into()),
            ..spec("work")
        },
        1,
    )["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    let pause = Request::Human {
        caller: None,
        task_id: id.clone(),
        op: HumanOp::Pause,
    };
    assert_eq!(
        apply(&mut s, &agent("a"), pause.clone(), 1)
            .unwrap_err()
            .code,
        "forbidden"
    );
    apply(&mut s, &Caller::Human, pause, 1).unwrap();
    s.tick(2, None);
    assert_eq!(
        status(&s, &id),
        TaskStatus::Queued,
        "paused tasks are not offered"
    );
    apply(
        &mut s,
        &Caller::Human,
        Request::Human {
            caller: None,
            task_id: id.clone(),
            op: HumanOp::Resume,
        },
        3,
    )
    .unwrap();
    s.tick(3, None);
    let token = accept(&mut s, "a", &id, 4);
    apply(
        &mut s,
        &Caller::Human,
        Request::Human {
            caller: None,
            task_id: id.clone(),
            op: HumanOp::Takeover,
        },
        5,
    )
    .unwrap();
    assert_eq!(s.tasks[&id].assigned_agent_id.as_deref(), Some("human"));
    let late = Request::Progress {
        caller: None,
        task_id: id.clone(),
        lease: token,
        blocked: false,
        note: None,
    };
    assert_eq!(
        apply(&mut s, &agent("a"), late, 6).unwrap_err().code,
        "lease_invalid"
    );
    let reassign = Request::Human {
        caller: None,
        task_id: id.clone(),
        op: HumanOp::Reassign {
            to: Some("b".into()),
        },
    };
    apply(&mut s, &Caller::Human, reassign, 7).unwrap();
    s.tick(8, None);
    assert_eq!(s.tasks[&id].assigned_agent_id.as_deref(), Some("b"));
}

#[test]
fn restart_restores_tasks_and_redelivers_with_the_same_inbox_key() {
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-collab-restart-{}",
        super::lease::fresh_token()
    ));
    let tasks = dir.join("collab.json");
    let inbox = dir.join("inbox.json");
    store::with_state(&tasks, |s| {
        register(s, "builder", &["rust"], 0);
        create(
            s,
            &Caller::Human,
            TaskSpec {
                required_capabilities: vec!["rust".into()],
                ..spec("persist")
            },
            1,
        );
        s.tick(2, None);
        Ok(())
    })
    .unwrap();
    // "Daemon restart": a fresh load sees the assigned task and its undelivered offer.
    let mut ids = Vec::new();
    for _ in 0..2 {
        let mut s = store::load(&tasks).unwrap();
        assert_eq!(status(&s, "T-1"), TaskStatus::Assigned);
        s.tasks.get_mut("T-1").unwrap().offer_message_id = None; // crash before delivery was recorded
        deliver(&mut s, |key, to, text| {
            crate::inbox::deliver_to(&inbox, key, to, text)
        });
        ids.push(s.tasks["T-1"].offer_message_id.clone().unwrap());
        store::save(&tasks, &s).unwrap();
    }
    assert_eq!(
        ids[0], ids[1],
        "re-delivery after restart reuses the Inbox message"
    );
    let raw: Value = serde_json::from_slice(&std::fs::read(&inbox).unwrap()).unwrap();
    assert_eq!(raw["messages"].as_array().unwrap().len(), 1);
    assert_eq!(raw["messages"][0]["from"], "crewdesk");
    assert_eq!(raw["messages"][0]["kind"], "handoff");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn local_routing_works_with_no_advisor_and_bad_advice_is_ignored() {
    struct Wrong;
    impl super::router::AgentAdvisor for Wrong {
        fn recommend(
            &self,
            _: &super::schema::Task,
            _: &[&super::schema::AgentRecord],
        ) -> Option<String> {
            Some("ghost".into())
        }
    }
    let mut s = CollabState::default();
    register(&mut s, "generalist", &["docs", "review", "rust"], 0);
    register(&mut s, "rustacean", &["rust"], 0);
    register(&mut s, "offline", &["rust"], 0);
    s.agents.get_mut("offline").unwrap().last_heartbeat_ms = 0;
    let now = HEARTBEAT_TTL_MS + 1;
    for a in ["generalist", "rustacean"] {
        s.agents.get_mut(a).unwrap().last_heartbeat_ms = now;
    }
    create(
        &mut s,
        &Caller::Human,
        TaskSpec {
            required_capabilities: vec!["rust".into()],
            ..spec("r")
        },
        now,
    );
    s.tick(now, Some(&Wrong));
    assert_eq!(
        s.tasks["T-1"].assigned_agent_id.as_deref(),
        Some("rustacean")
    );
}

#[test]
fn overlapping_write_scopes_never_run_in_parallel() {
    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    register(&mut s, "b", &[], 0);
    for t in ["x", "y"] {
        create(
            &mut s,
            &Caller::Human,
            TaskSpec {
                write_scopes: vec!["src/collab/**".into()],
                ..spec(t)
            },
            1,
        );
    }
    s.tick(2, None);
    let active = s.tasks.values().filter(|t| t.status.active()).count();
    assert_eq!(active, 1);
}

#[test]
fn safety_rules_identity_secrets_and_reserved_names() {
    let mut s = CollabState::default();
    let reg = || Request::Register {
        caller: None,
        provider: Provider::Generic,
        role: "x".into(),
        capabilities: vec![],
        max_parallel: 1,
    };
    assert_eq!(
        apply(&mut s, &Caller::Pane, reg(), 0).unwrap_err().code,
        "forbidden"
    );
    assert!(apply(&mut s, &agent("crewdesk"), reg(), 0).is_err());
    let secret = TaskSpec {
        detail: "use ghp_0123456789".into(),
        ..spec("leak")
    };
    assert!(
        apply(
            &mut s,
            &Caller::Human,
            Request::Create {
                caller: None,
                spec: secret
            },
            0
        )
        .is_err()
    );
    register(&mut s, "a", &[], 0);
    let token = apply(
        &mut s,
        &agent("a"),
        Request::Create {
            caller: None,
            spec: spec("t"),
        },
        0,
    )
    .unwrap();
    assert!(!token.value.to_string().contains("lease_token"));
    let claimed = apply(
        &mut s,
        &agent("a"),
        Request::Claim {
            caller: None,
            task_id: "T-1".into(),
        },
        1,
    )
    .unwrap();
    let listed = apply(&mut s, &Caller::Human, Request::List { status: None }, 1)
        .unwrap()
        .value;
    let tok = claimed.value["lease_token"].as_str().unwrap();
    assert!(
        !listed.to_string().contains(tok),
        "lists never reveal lease tokens"
    );
    assert!(
        claimed
            .events
            .iter()
            .all(|(_, d)| !d.to_string().contains(tok))
    );
}

#[test]
fn frozen_schema_roundtrip() {
    let mut s = CollabState::default();
    register(&mut s, "a", &["rust"], 0);
    create(&mut s, &Caller::Human, spec("x"), 0);
    let text = serde_json::to_string(&s).unwrap();
    let back: CollabState = serde_json::from_str(&text).unwrap();
    assert_eq!(back, s);
    assert_eq!(
        serde_json::to_value(TaskStatus::RecoveryRequired).unwrap(),
        "recovery_required"
    );
    assert_eq!(serde_json::to_value(Provider::Claude).unwrap(), "claude");
}

#[test]
fn offer_loop_pauses_at_max_handoffs() {
    use super::scheduler::MAX_HANDOFFS;
    use super::schema::EventKind;

    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    let id = create(&mut s, &Caller::Human, spec("flaky offer"), 1)["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut now = 1;
    let mut guard_events = Vec::new();
    for expected_offer in 1..=MAX_HANDOFFS {
        s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
        let out = s.tick(now, None);
        assert_eq!(status(&s, &id), TaskStatus::Assigned);
        assert_eq!(s.tasks[&id].offers, expected_offer);
        assert!(!s.tasks[&id].paused);
        guard_events.extend(
            out.events
                .into_iter()
                .filter(|(k, _)| *k == EventKind::TaskGuard),
        );
        // Expire the unaccepted offer on the next tick.
        now += OFFER_MS + 1;
    }
    assert!(guard_events.is_empty());

    // The next tick expires offer #6, sees offers - handoff_base == MAX_HANDOFFS, pauses the
    // task instead of offering a 7th time, and emits collab.task.guard once.
    s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
    let out = s.tick(now, None);
    assert_eq!(status(&s, &id), TaskStatus::Queued);
    assert!(s.tasks[&id].paused);
    assert_eq!(s.tasks[&id].offers, MAX_HANDOFFS);
    let guards: Vec<_> = out
        .events
        .iter()
        .filter(|(k, _)| *k == EventKind::TaskGuard)
        .collect();
    assert_eq!(guards.len(), 1);
    assert_eq!(guards[0].0.as_str(), "collab.task.guard");
    assert_eq!(
        guards[0].1,
        serde_json::json!({
            "task_id": id,
            "reason": "max_handoffs",
            "offers": MAX_HANDOFFS,
        })
    );

    // Subsequent ticks do not re-emit the guard event or re-offer the paused task.
    now += 1000;
    s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
    let repeat = s.tick(now, None);
    assert!(
        repeat
            .events
            .iter()
            .all(|(k, _)| *k != EventKind::TaskGuard && *k != EventKind::TaskOffered)
    );
    assert!(s.tasks[&id].paused);
    assert_eq!(s.tasks[&id].offers, MAX_HANDOFFS);
}

#[test]
fn human_resume_grants_a_fresh_budget() {
    use super::scheduler::MAX_HANDOFFS;
    use super::schema::EventKind;

    let mut s = CollabState::default();
    register(&mut s, "a", &[], 0);
    let id = create(&mut s, &Caller::Human, spec("resume budget"), 1)["task"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut now = 1;
    for _ in 0..=MAX_HANDOFFS {
        s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
        s.tick(now, None);
        now += OFFER_MS + 1;
    }
    assert!(s.tasks[&id].paused);
    assert_eq!(s.tasks[&id].offers, MAX_HANDOFFS);

    // Human resume resets the handoff budget baseline to the current offer count.
    apply(
        &mut s,
        &Caller::Human,
        Request::Human {
            caller: None,
            task_id: id.clone(),
            op: HumanOp::Resume,
        },
        now,
    )
    .unwrap();
    assert!(!s.tasks[&id].paused);
    assert_eq!(s.tasks[&id].handoff_base, MAX_HANDOFFS);

    // Gets a full fresh budget of MAX_HANDOFFS more offers, then pauses at 2 * MAX_HANDOFFS.
    for extra in 1..=MAX_HANDOFFS {
        s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
        s.tick(now, None);
        assert_eq!(status(&s, &id), TaskStatus::Assigned);
        assert_eq!(s.tasks[&id].offers, MAX_HANDOFFS + extra);
        now += OFFER_MS + 1;
    }
    s.agents.get_mut("a").unwrap().last_heartbeat_ms = now;
    let out = s.tick(now, None);
    assert!(s.tasks[&id].paused);
    assert_eq!(s.tasks[&id].offers, MAX_HANDOFFS * 2);
    let guards: Vec<_> = out
        .events
        .iter()
        .filter(|(k, _)| *k == EventKind::TaskGuard)
        .collect();
    assert_eq!(guards.len(), 1);
    assert_eq!(guards[0].1["offers"], MAX_HANDOFFS * 2);
}

#[test]
fn store_without_handoff_base_still_loads() {
    let mut s = CollabState::default();
    create(&mut s, &Caller::Human, spec("compat"), 10);
    // Untouched task (handoff_base == 0) omits the field so older hubs still read it.
    let serialized = serde_json::to_string(&s).unwrap();
    assert!(
        !serialized.contains("handoff_base"),
        "zero handoff_base must be skipped on serialize: {serialized}"
    );

    // Pre-G2 store JSON without `handoff_base` loads cleanly with handoff_base = 0.
    let legacy = r#"{
        "version": 1,
        "next_task": 2,
        "agents": {},
        "tasks": {
            "T-1": {
                "task_id": "T-1",
                "created_by": "human",
                "spec": {
                    "key": null,
                    "title": "legacy",
                    "detail": "",
                    "required_capabilities": [],
                    "depends_on": [],
                    "write_scopes": [],
                    "priority": 50,
                    "max_attempts": 2,
                    "to": null,
                    "parent_id": null
                },
                "status": "queued",
                "assigned_agent_id": null,
                "lease": null,
                "paused": false,
                "attempts": 0,
                "offers": 3,
                "offer_message_id": null,
                "note": null,
                "created_ms": 1,
                "updated_ms": 1
            }
        }
    }"#;
    let loaded: CollabState = serde_json::from_str(legacy).unwrap();
    assert_eq!(loaded.tasks["T-1"].offers, 3);
    assert_eq!(loaded.tasks["T-1"].handoff_base, 0);
}
