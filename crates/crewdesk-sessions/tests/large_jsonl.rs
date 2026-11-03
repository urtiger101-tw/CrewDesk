use crewdesk_sessions::{
    Agent, Budget, Cancel, Clock, Completeness, Diagnostic, Profile, ResumeEvidence, index_jsonl,
    parse_jsonl, prepare_resume,
};
use std::io::Write;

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
        records_left: 10_000,
        line_limit: 65_536,
        deadline_ms: 250,
        clock: &Fixed,
        cancel: &Fixed,
    }
}

#[test]
fn large_supported_jsonl_returns_only_safe_bounded_partial_metadata() {
    let root = std::env::temp_dir().join(format!("crewdesk-large-jsonl-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let cwd = root.join("synthetic project");
    std::fs::create_dir(&cwd).unwrap();
    let id = "00000000-0000-4000-8000-000000000010";
    let path = root.join(format!("rollout-2026-01-01T12-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(&path).unwrap();
    let meta = serde_json::json!({"type":"session_meta", "timestamp":"2026-01-01T12:00:00Z", "payload":{"id":id, "session_id":id, "cwd":cwd, "timestamp":"2026-01-01T12:00:00Z"}});
    let prompt = serde_json::json!({"type":"response_item", "payload":{"type":"message", "role":"user", "content":[{"type":"input_text", "text":"Synthetic design task"}]}});
    writeln!(file, "{meta}\n{prompt}").unwrap();
    let ignored = serde_json::json!({"type":"response_item", "payload":{"type":"function_call_output", "output":format!("tool_secret_never_display_{}", "x".repeat(600))}});
    for _ in 0..6_000 {
        writeln!(file, "{ignored}").unwrap();
    }
    drop(file);
    assert!(std::fs::metadata(&path).unwrap().len() > 3 * 1_048_576);

    let mut cap = budget();
    let indexed = index_jsonl(
        &root,
        &path,
        Agent::Codex,
        id,
        b"synthetic-store",
        &mut cap,
        false,
    );
    assert_eq!(indexed.completeness, Completeness::Partial);
    assert!(indexed.diagnostics.contains(&Diagnostic::Budget));
    let entry = indexed
        .entry
        .expect("the valid bounded head remains visible");
    assert_eq!(entry.title, "Synthetic design task");
    assert_eq!(entry.cwd.as_deref(), Some(cwd.as_path()));
    assert_eq!(entry.message_count, None);
    assert!(!entry.title.contains("tool_secret_never_display"));
    assert!(cap.bytes_left <= 1_048_576);
    assert!(!format!("{:?}", indexed.diagnostics).contains("tool_secret_never_display"));
    let evidence = ResumeEvidence {
        source_unchanged: true,
        installed_profile: Profile::CodexRollout,
        native_executable_verified: true,
    };
    let plan = prepare_resume(&entry, &evidence, &mut budget())
        .expect("recognized ID and cwd are revalidated");
    assert_eq!(plan.cwd, std::fs::canonicalize(&cwd).unwrap());
    assert_eq!(plan.args[0], "resume");
    assert_eq!(plan.args[1], id);
    let changed = meta
        .to_string()
        .replace(id, "00000000-0000-4000-8000-000000000011");
    let mut writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    writeln!(writer, "{changed}").unwrap();
    drop(writer);
    assert!(matches!(
        prepare_resume(&entry, &evidence, &mut budget()),
        Err(Diagnostic::Stale)
    ));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(cwd).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn conflicting_recognized_metadata_cannot_produce_an_entry() {
    let id = "00000000-0000-4000-8000-000000000010";
    for second in [
        serde_json::json!({"type":"session_meta", "payload":{"id":id, "cwd":"C:\\different"}}),
        serde_json::json!({"type":"session_meta", "payload":{"id":"00000000-0000-4000-8000-000000000011", "cwd":"C:\\fixture"}}),
    ] {
        let first =
            serde_json::json!({"type":"session_meta", "payload":{"id":id, "cwd":"C:\\fixture"}});
        let rows = format!("{first}\n{second}\n");
        let result = parse_jsonl(
            rows.as_bytes(),
            Agent::Codex,
            id,
            b"synthetic",
            &mut budget(),
            false,
        );
        assert!(result.entry.is_none());
        assert!(
            result.diagnostics.contains(&Diagnostic::Stale)
                || result.diagnostics.contains(&Diagnostic::IdMismatch)
        );
    }
}
