use crewdesk_sessions::{
    Agent, Budget, Cancel, Clock, Completeness, Diagnostic, GENERIC_TITLE, Profile, ResumeEvidence,
    parse_jsonl, prepare_resume, safe_title,
};

#[test]
fn known_short_access_keys_and_jwts_never_become_visible_titles() {
    for value in [
        "AKIAIOSFODNN7EXAMPLE",
        "Investigate AKIAIOSFODNN7EXAMPLE.",
        "(ASIAIOSFODNN7EXAMPLE)",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJzeW50aGV0aWMifQ.c3ludGhldGljc2lnbmF0dXJl",
        "Investigate jwt=eyJhbGciOiJub25lIn0.eyJzdWIiOiJzeW50aGV0aWMifQ.",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJzeW50aGV0aWMifQ.c3ludGhldGljc2lnbmF0dXJl.",
        "'eyJhbGciOiJub25lIn0.eyJzdWIiOiJzeW50aGV0aWMifQ.'.",
    ] {
        assert_eq!(safe_title(Some(value), false), GENERIC_TITLE);
    }
    assert_eq!(
        safe_title(Some("Release 1.2.3 and AWS documentation"), false),
        "Release 1.2.3 and AWS documentation"
    );
}
use std::{io::Cursor, path::PathBuf};

struct Fixed;
impl Clock for Fixed {
    fn now_ms(&self) -> u64 {
        0
    }
}
impl Cancel for Fixed {
    fn cancelled(&self) -> bool {
        false
    }
}
fn budget() -> Budget<'static> {
    Budget {
        bytes_left: 1_048_576,
        records_left: 4096,
        line_limit: 65536,
        deadline_ms: 250,
        clock: &Fixed,
        cancel: &Fixed,
    }
}

#[test]
fn all_thirteen_jsonl_fixtures_are_profiled_without_tool_leaks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let cases = [
        (
            "claude/00000000-0000-4000-8000-000000000001.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000001",
            Some("Custom Architecture Plan"),
        ),
        (
            "claude/00000000-0000-4000-8000-000000000002.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000002",
            Some("Explore session index implementation"),
        ),
        (
            "claude/00000000-0000-4000-8000-000000000003.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000003",
            Some("修復 CrewDesk 側邊欄渲染 bug (PR #148)"),
        ),
        (
            "claude/00000000-0000-4000-8000-000000000004.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000004",
            Some(GENERIC_TITLE),
        ),
        (
            "claude/00000000-0000-4000-8000-000000000005.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000005",
            None,
        ),
        (
            "claude/00000000-0000-4000-8000-000000000006.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000006",
            None,
        ),
        (
            "claude/00000000-0000-4000-8000-000000000007.jsonl",
            Agent::Claude,
            "00000000-0000-4000-8000-000000000007",
            Some("Session whose project directory was deleted before resume activation"),
        ),
        (
            "codex/rollout-2026-01-01T12-00-00-00000000-0000-4000-8000-000000000010.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000010",
            Some("Implement session index parser"),
        ),
        (
            "codex/rollout-2026-01-01T12-10-00-00000000-0000-4000-8000-000000000011.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000011",
            Some("Legacy session title without session_id"),
        ),
        (
            "codex/rollout-2026-01-01T12-20-00-00000000-0000-4000-8000-000000000012.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000012",
            Some("Duplicate event message test"),
        ),
        (
            "codex/rollout-2026-01-01T12-30-00-00000000-0000-4000-8000-000000000013.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000013",
            Some(GENERIC_TITLE),
        ),
        (
            "codex/rollout-2026-01-01T12-40-00-00000000-0000-4000-8000-000000000014.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000014",
            Some(GENERIC_TITLE),
        ),
        (
            "codex/rollout-2026-01-01T12-50-00-00000000-0000-4000-8000-000000000015.jsonl",
            Agent::Codex,
            "00000000-0000-4000-8000-000000000015",
            None,
        ),
    ];
    for (path, agent, id, expected) in cases {
        let data = std::fs::read(root.join(path)).unwrap();
        let result = parse_jsonl(
            Cursor::new(data),
            agent,
            id,
            b"synthetic-store",
            &mut budget(),
            false,
        );
        assert_eq!(
            result.entry.as_ref().map(|e| e.title.as_str()),
            expected,
            "{path}"
        );
        assert_eq!(
            result.completeness,
            if expected.is_some() {
                Completeness::Complete
            } else {
                Completeness::Partial
            }
        );
        if let Some(e) = result.entry {
            assert_eq!(e.message_count, None);
            assert!(!e.title.contains("synthetic_secret"));
        }
    }
}

#[test]
fn oversized_invalid_and_cancelled_sources_never_produce_an_entry() {
    let id = "00000000-0000-4000-8000-000000000001";
    let over = vec![b'x'; 2 * 1024 * 1024];
    let result = parse_jsonl(
        Cursor::new(over),
        Agent::Claude,
        id,
        b"store",
        &mut budget(),
        false,
    );
    assert!(result.entry.is_none());
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| matches!(d, Diagnostic::Oversized | Diagnostic::Budget))
    );
    let invalid = parse_jsonl(
        Cursor::new(vec![0xff, b'\n']),
        Agent::Claude,
        id,
        b"store",
        &mut budget(),
        false,
    );
    assert_eq!(invalid.diagnostics, vec![Diagnostic::Malformed]);
    struct Stop;
    impl Cancel for Stop {
        fn cancelled(&self) -> bool {
            true
        }
    }
    let mut b = budget();
    b.cancel = &Stop;
    let stopped = parse_jsonl(
        Cursor::new(b"{}\n"),
        Agent::Claude,
        id,
        b"store",
        &mut b,
        false,
    );
    assert_eq!(stopped.diagnostics, vec![Diagnostic::Cancelled]);
}

#[test]
fn privacy_mode_sensitive_titles_and_unicode_are_safe() {
    assert_eq!(safe_title(Some("ordinary topic"), true), GENERIC_TITLE);
    for s in [
        "Authorization: Bearer abc",
        "api_key=secretvalue",
        "https://user:password@example.org",
        "\u{1b}[31mhidden",
        "hello\u{202e}hidden",
    ] {
        assert_eq!(safe_title(Some(s), false), GENERIC_TITLE);
    }
    assert_eq!(
        safe_title(Some("繁體中文\n一般話題"), false),
        "繁體中文 一般話題"
    );
    assert_eq!(
        safe_title(Some(&"e\u{301}".repeat(101)), false),
        "e\u{301}".repeat(100)
    );
}

#[test]
fn key_is_stable_and_scoped_to_store_and_deleted_cwd_never_plans_launch() {
    let id = "00000000-0000-4000-8000-000000000007";
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude")
        .join(format!("{id}.jsonl"));
    let bytes = std::fs::read(path).unwrap();
    let a = parse_jsonl(
        Cursor::new(&bytes),
        Agent::Claude,
        id,
        b"store-a",
        &mut budget(),
        false,
    )
    .entry
    .unwrap();
    let b = parse_jsonl(
        Cursor::new(&bytes),
        Agent::Claude,
        id,
        b"store-a",
        &mut budget(),
        false,
    )
    .entry
    .unwrap();
    let c = parse_jsonl(
        Cursor::new(&bytes),
        Agent::Claude,
        id,
        b"store-b",
        &mut budget(),
        false,
    )
    .entry
    .unwrap();
    assert_eq!(a.key, b.key);
    assert_ne!(a.key, c.key);
    let evidence = ResumeEvidence {
        source_unchanged: true,
        installed_profile: Profile::ClaudeSdk,
        native_executable_verified: true,
    };
    assert!(matches!(
        prepare_resume(&a, &evidence, &mut budget()),
        Err(Diagnostic::MissingCwd)
    ));
    let stale = ResumeEvidence {
        source_unchanged: false,
        ..evidence
    };
    assert!(matches!(
        prepare_resume(&a, &stale, &mut budget()),
        Err(Diagnostic::Stale)
    ));
}

#[test]
fn legacy_json_is_explicitly_unsupported() {
    assert_eq!(
        crewdesk_sessions::legacy_unsupported().diagnostics,
        vec![Diagnostic::Unsupported]
    );
}

#[test]
fn source_and_cwd_are_rechecked_after_indexing() {
    let root = std::env::temp_dir().join(format!("crewdesk-session-resume-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let cwd = root.join("project with spaces & 繁體");
    std::fs::create_dir(&cwd).unwrap();
    let id = "00000000-0000-4000-8000-000000000007";
    let path = root.join(format!("{id}.jsonl"));
    let row = serde_json::json!({"type":"user", "sessionId":id, "cwd":cwd, "message":{"role":"user", "content":"Synthetic topic"}});
    std::fs::write(&path, format!("{row}\n")).unwrap();
    let mut entry = crewdesk_sessions::index_jsonl(
        &root,
        &path,
        Agent::Claude,
        id,
        b"store",
        &mut budget(),
        false,
    )
    .entry
    .unwrap();
    let evidence = ResumeEvidence {
        source_unchanged: true,
        installed_profile: Profile::ClaudeSdk,
        native_executable_verified: true,
    };
    let plan = prepare_resume(&entry, &evidence, &mut budget()).unwrap();
    assert_eq!(
        plan.args,
        vec![std::ffi::OsString::from("--resume"), id.into()]
    );
    assert_eq!(plan.cwd, std::fs::canonicalize(&cwd).unwrap());
    let changed = serde_json::json!({"type":"user", "sessionId":id, "cwd":cwd, "message":{"role":"user", "content":"Synthetic other"}});
    std::fs::write(&path, format!("{changed}\n")).unwrap();
    assert!(matches!(
        prepare_resume(&entry, &evidence, &mut budget()),
        Err(Diagnostic::Stale)
    ));
    entry = crewdesk_sessions::index_jsonl(
        &root,
        &path,
        Agent::Claude,
        id,
        b"store",
        &mut budget(),
        false,
    )
    .entry
    .unwrap();
    std::fs::remove_dir(&cwd).unwrap();
    assert!(matches!(
        prepare_resume(&entry, &evidence, &mut budget()),
        Err(Diagnostic::MissingCwd)
    ));
    std::fs::create_dir(&cwd).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(
        prepare_resume(&entry, &evidence, &mut budget()),
        Err(Diagnostic::Stale)
    ));
    std::fs::remove_dir(&cwd).unwrap();
    std::fs::remove_dir(&root).unwrap();
}

#[test]
fn windows_drive_classification_refuses_uncertain_and_network_types() {
    use crewdesk_sessions::discovery::local_drive_type;
    assert!(!local_drive_type(0));
    assert!(!local_drive_type(1));
    assert!(!local_drive_type(4));
    assert!(local_drive_type(2));
    assert!(local_drive_type(3));
}

#[test]
fn cursor_continues_small_ticks_and_orders_sources_then_paths() {
    use crewdesk_sessions::discovery::DiscoveryCursor;
    let root =
        std::env::temp_dir().join(format!("crewdesk-session-discovery-{}", std::process::id()));
    let a = root.join("a");
    let b = root.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    for name in ["z.jsonl", "a.jsonl", "m.jsonl"] {
        std::fs::write(a.join(name), b"x").unwrap();
    }
    for name in ["b.jsonl", "a.jsonl"] {
        std::fs::write(b.join(name), b"x").unwrap();
    }
    let mut cursor = DiscoveryCursor::new(&[a.clone(), b.clone()], 2, 32);
    let mut result = Vec::new();
    for _ in 0..50 {
        let mut tick = budget();
        tick.records_left = 2;
        let page = cursor.next_page(&mut tick, 2);
        for c in page.candidates {
            result.push((c.source_index, c.path().file_name().unwrap().to_os_string()));
        }
        if !page.has_more {
            assert_eq!(page.completeness, Completeness::Complete);
            break;
        }
    }
    let names: Vec<_> = result
        .iter()
        .map(|(s, n)| (*s, n.to_string_lossy().into_owned()))
        .collect();
    assert_eq!(
        names,
        [
            (0, "a.jsonl".into()),
            (0, "m.jsonl".into()),
            (0, "z.jsonl".into()),
            (1, "a.jsonl".into()),
            (1, "b.jsonl".into())
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn newest_known_activity_sorts_before_unknown_with_stable_key_ties() {
    let ids = [
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
        "00000000-0000-4000-8000-000000000003",
    ];
    let times = [
        "2026-01-01T00:00:00Z",
        "2026-02-01T00:00:00Z",
        "not a timestamp",
    ];
    let mut entries = Vec::new();
    for (id, time) in ids.into_iter().zip(times) {
        let row = serde_json::json!({"type":"user", "sessionId":id, "timestamp":time, "message":{"role":"user", "content":"topic"}});
        entries.push(
            parse_jsonl(
                Cursor::new(format!("{row}\n")),
                Agent::Claude,
                id,
                b"store",
                &mut budget(),
                false,
            )
            .entry
            .unwrap(),
        );
    }
    let newest = entries[1].key;
    let oldest = entries[0].key;
    let unknown = entries[2].key;
    crewdesk_sessions::sort_entries(&mut entries);
    assert_eq!(
        entries.iter().map(|e| e.key).collect::<Vec<_>>(),
        vec![newest, oldest, unknown]
    );
}

#[test]
fn five_hundred_candidates_continue_across_a_256_item_buffer() {
    use crewdesk_sessions::discovery::DiscoveryCursor;
    let root = std::env::temp_dir().join(format!("crewdesk-session-pages-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    for n in 0..500 {
        std::fs::write(root.join(format!("{n:03}.jsonl")), b"x").unwrap();
    }
    let mut cursor = DiscoveryCursor::new(std::slice::from_ref(&root), 1, 256);
    let mut names = Vec::new();
    for _ in 0..50 {
        let mut tick = budget();
        tick.records_left = 256;
        let page = cursor.next_page(&mut tick, 100);
        names.extend(
            page.candidates
                .iter()
                .map(|c| c.path().file_name().unwrap().to_string_lossy().into_owned()),
        );
        if !page.has_more {
            assert_eq!(page.completeness, Completeness::Complete);
            break;
        }
    }
    assert_eq!(
        names,
        (0..500)
            .map(|n| format!("{n:03}.jsonl"))
            .collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(root).unwrap();
}

const TORN_ID: &str = "00000000-0000-4000-8000-0000000000aa";

use proptest::prelude::*;
use proptest::test_runner::RngSeed;

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x4352_4557_4445_534b),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Harness metadata blocks preceding the user prompt never become session
    /// titles even when there are several in the first user record (d9b2b4a).
    #[test]
    fn prop_sessions_choose_first_user_text_after_harness_blocks(
        prompts in prop::collection::vec("[a-zA-Z]{1,12}", 1..6),
        text in "Review [a-zA-Z]{1,18}",
    ) {
        let mut blocks: Vec<_> = prompts.into_iter().map(|p| {
            serde_json::json!({"type": "text", "text": format!("<system-reminder>{p}</system-reminder>")})
        }).collect();
        blocks.push(serde_json::json!({"type": "text", "text": text}));
        blocks.push(serde_json::json!({"type": "text", "text": "Later content"}));
        let first = serde_json::json!({
            "type": "user", "sessionId": TORN_ID, "cwd": "C:\\fixture\\torn",
            "timestamp": "2026-01-01T12:10:00Z", "message": {"role": "user", "content": blocks},
        });
        let result = parse_jsonl(
            Cursor::new(serde_json::to_vec(&first).unwrap()), Agent::Claude,
            TORN_ID, b"synthetic-store", &mut budget(), false,
        );
        prop_assert_eq!(result.entry.unwrap().title, text);
    }

    /// A truncated final JSONL record cannot discard the earlier complete
    /// session title (fd2afb0).
    #[test]
    fn prop_sessions_torn_tail_keeps_complete_records(
        title in "Task [a-zA-Z]{1,24}",
        payload in "[a-z界]{1,24}",
        split in 1usize..140,
    ) {
        let first = serde_json::json!({
            "type": "user", "sessionId": TORN_ID, "cwd": "C:\\fixture\\torn",
            "timestamp": "2026-01-01T12:10:00Z", "message": {"role": "user", "content": title},
        });
        let last = serde_json::json!({"type": "assistant", "message": {"content": payload}});
        let mut data = serde_json::to_vec(&first).unwrap();
        let tail = serde_json::to_vec(&last).unwrap();
        data.push(b'\n');
        data.extend_from_slice(&tail[..split.min(tail.len() - 1)]);
        let result = parse_jsonl(
            Cursor::new(data), Agent::Claude, TORN_ID, b"synthetic-store", &mut budget(), false,
        );
        prop_assert_eq!(result.completeness, Completeness::Partial);
        prop_assert!(result.diagnostics.contains(&Diagnostic::Malformed));
        prop_assert_eq!(result.entry.unwrap().title, title);
    }
}

#[test]
fn torn_final_record_keeps_the_session_as_partial() {
    let data = format!(
        "{{\"type\":\"user\",\"sessionId\":\"{TORN_ID}\",\"cwd\":\"C:\\\\fixture\\\\torn\",\"timestamp\":\"2026-01-01T12:10:00Z\",\"message\":{{\"role\":\"user\",\"content\":\"Torn tail still resumable\"}}}}\n{{\"type\":\"assi"
    );
    let result = parse_jsonl(
        Cursor::new(data.into_bytes()),
        Agent::Claude,
        TORN_ID,
        b"synthetic-store",
        &mut budget(),
        false,
    );
    assert_eq!(result.completeness, Completeness::Partial);
    assert!(result.diagnostics.contains(&Diagnostic::Malformed));
    let entry = result.entry.expect("session kept despite torn tail");
    assert_eq!(entry.title, "Torn tail still resumable");
}

#[test]
fn torn_only_record_still_yields_no_entry() {
    let result = parse_jsonl(
        Cursor::new(b"{\"type\":\"assi".to_vec()),
        Agent::Claude,
        TORN_ID,
        b"synthetic-store",
        &mut budget(),
        false,
    );
    assert!(result.entry.is_none());
    assert_eq!(result.completeness, Completeness::Partial);
    assert!(result.diagnostics.contains(&Diagnostic::Malformed));
}
