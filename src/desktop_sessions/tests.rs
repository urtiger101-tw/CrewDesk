use super::*;
use std::{
    cell::Cell,
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::UNIX_EPOCH,
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "crewdesk-session-fixture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn dir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Fixed(Cell<u64>);
impl Clock for Fixed {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
impl Cancel for Fixed {
    fn cancelled(&self) -> bool {
        false
    }
}
struct FakeNative(PathBuf);
impl NativeResolver for FakeNative {
    fn resolve(&self, _: Agent, profile: Profile) -> Result<VerifiedNative, SafeReason> {
        Ok(VerifiedNative {
            program: self.0.clone(),
            profile,
        })
    }
}
fn service(roots: Vec<SessionRoot>, f: &Fixture) -> SessionService {
    SessionService::with_resolver(
        SessionConfig::explicit(roots).unwrap(),
        Box::new(FakeNative(f.0.join("argv-echo.exe"))),
    )
}
fn root(agent: Agent, path: PathBuf) -> SessionRoot {
    SessionRoot {
        agent,
        path,
        profile: match agent {
            Agent::Claude => Profile::ClaudeSdk,
            Agent::Codex => Profile::CodexRollout,
            Agent::OpenCode => Profile::OpenCode1193,
        },
    }
}
fn jsonl(agent: Agent, store: &Path, cwd: &Path, id: &str, title: &str) -> PathBuf {
    let (path, lines) = match agent {
        Agent::Claude => (
            store.join(format!("{id}.jsonl")),
            vec![serde_json::json!({
                "type":"user", "sessionId":id, "cwd":cwd, "timestamp":"2026-01-01T00:00:00Z",
                "message":{"role":"user","content":title}
            })],
        ),
        Agent::Codex => (
            store.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")),
            vec![
                serde_json::json!({"type":"session_meta","timestamp":"2026-01-01T00:00:00Z","payload":{"id":id,"cwd":cwd}}),
                serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":title}]}}),
            ],
        ),
        Agent::OpenCode => unreachable!(),
    };
    let mut bytes = Vec::new();
    for line in lines {
        serde_json::to_writer(&mut bytes, &line).unwrap();
        bytes.push(b'\n');
    }
    fs::write(&path, bytes).unwrap();
    path
}
fn finish(service: &mut SessionService, clock: &Fixed) -> SessionSnapshot {
    for _ in 0..16 {
        let snapshot = service.refresh(
            RefreshRequest {
                force: true,
                privacy: false,
            },
            clock,
            clock,
        );
        if !snapshot.scanning {
            return snapshot;
        }
    }
    panic!("synthetic scan did not complete within fixture bound")
}
fn pe(path: &Path, machine: u16) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bytes = vec![0; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
    bytes[128..132].copy_from_slice(b"PE\0\0");
    bytes[132..134].copy_from_slice(&machine.to_le_bytes());
    bytes[134..136].copy_from_slice(&1u16.to_le_bytes());
    bytes[148..150].copy_from_slice(&112u16.to_le_bytes());
    bytes[150..152].copy_from_slice(&2u16.to_le_bytes());
    bytes[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
    fs::write(path, bytes).unwrap();
}
fn npm(f: &Fixture, agent: Agent, version: &str) -> (PathBuf, PathBuf) {
    let bin = f.dir("npm");
    let (name, dep, relative) = if agent == Agent::Codex {
        (
            "@openai/codex",
            "@openai/codex-win32-x64",
            "vendor/x86_64-pc-windows-msvc/bin/codex.exe",
        )
    } else {
        ("opencode-ai", "opencode-windows-x64", "bin/opencode.exe")
    };
    let package_root = bin.join("node_modules").join(name);
    let platform = package_root.join("node_modules").join(dep);
    fs::create_dir_all(&platform).unwrap();
    fs::write(package_root.join("package.json"), serde_json::to_vec(&serde_json::json!({"name":name,"version":version,"optionalDependencies":HashMap::from([(dep, version)])})).unwrap()).unwrap();
    fs::write(
        platform.join("package.json"),
        serde_json::to_vec(
            &serde_json::json!({"name":dep,"version":version,"os":["win32"],"cpu":["x64"]}),
        )
        .unwrap(),
    )
    .unwrap();
    let program = platform.join(relative);
    pe(&program, 0x8664);
    (bin, program)
}

#[test]
fn construction_and_explicit_empty_config_are_inert() {
    let f = Fixture::new();
    let mut service = service(vec![], &f);
    assert!(service.snapshot(false).rows.is_empty());
    assert_eq!(service.snapshot(false).generation, 0);
    assert!(finish(&mut service, &Fixed(Cell::new(0))).rows.is_empty());
    assert!(SessionConfig::explicit(vec![root(Agent::Claude, PathBuf::from("relative"))]).is_err());
}

#[test]
fn codex_index_names_enrich_only_real_sessions_and_refresh_without_reparsing_rollouts() {
    let f = Fixture::new();
    let store = f.dir("sessions");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000101";
    jsonl(Agent::Codex, &store, &cwd, id, "First real request");
    let index = f.0.join("session_index.jsonl");
    fs::write(&index, format!("{{\"id\":\"{id}\",\"thread_name\":\"Old name\"}}\n{{\"id\":\"{id}\",\"thread_name\":\"我的實際工作階段\"}}\n{{\"id\":\"00000000-0000-4000-8000-000000000102\",\"thread_name\":\"No rollout\"}}\n")).unwrap();
    let mut service = service(vec![root(Agent::Codex, store)], &f);
    let clock = Fixed(Cell::new(0));
    let original = finish(&mut service, &clock);
    assert_eq!(
        original.rows[0].title, "First real request",
        "explicit roots do not read sibling indexes"
    );
    service.config.codex_titles_path = Some(index.clone());
    let named = finish(&mut service, &clock);
    assert_eq!(
        named.rows.len(),
        1,
        "a name index cannot invent resumable sessions"
    );
    assert_eq!(named.rows[0].title, "我的實際工作階段");
    assert_eq!(named.rows[0].id, original.rows[0].id);
    assert!(!named.rows[0].generic_title);
    assert_eq!(service.snapshot(true).rows[0].title, core::GENERIC_TITLE);
    fs::write(
        &index,
        format!("{{\"id\":\"{id}\",\"thread_name\":\"Renamed session\"}}\n"),
    )
    .unwrap();
    assert_eq!(
        finish(&mut service, &clock).rows[0].title,
        "Renamed session"
    );
    fs::write(
        &index,
        format!("{{\"id\":\"{id}\",\"thread_name\":\"api_key=hidden\"}}\n"),
    )
    .unwrap();
    assert_eq!(
        finish(&mut service, &clock).rows[0].title,
        "First real request"
    );
    fs::remove_file(index).unwrap();
    assert_eq!(
        finish(&mut service, &clock).rows[0].title,
        "First real request"
    );
}

#[test]
fn stale_source_and_deleted_cwd_never_produce_a_plan() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let source = jsonl(
        Agent::Claude,
        &store,
        &cwd,
        "00000000-0000-4000-8000-000000000001",
        "Synthetic topic",
    );
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let snapshot = finish(&mut service, &clock);
    let key = &snapshot.rows[0].id;
    assert!(service.prepare_resume(key, &clock, &clock).is_ok());
    fs::remove_dir(&cwd).unwrap();
    assert_eq!(
        service.prepare_resume(key, &clock, &clock).err(),
        Some(SafeReason::MissingCwd)
    );
    fs::create_dir(&cwd).unwrap();
    fs::write(source, b"changed\n").unwrap();
    assert_eq!(
        service.prepare_resume(key, &clock, &clock).err(),
        Some(SafeReason::Stale)
    );
}

#[test]
fn argv_and_cwd_remain_separate_lossless_os_values() {
    let f = Fixture::new();
    let store = f.dir("codex");
    let cwd = f.dir("space 空間 '&;$()` project");
    let id = "00000000-0000-4000-8000-000000000002";
    jsonl(Agent::Codex, &store, &cwd, id, "Synthetic topic");
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Codex, store)], &f);
    let snapshot = finish(&mut service, &clock);
    let plan = service
        .prepare_resume(&snapshot.rows[0].id, &clock, &clock)
        .unwrap();
    let canonical = fs::canonicalize(cwd).unwrap();
    assert_eq!(
        plan.args,
        vec![
            OsString::from("resume"),
            id.into(),
            "-C".into(),
            canonical.as_os_str().to_owned()
        ]
    );
    assert_eq!(plan.cwd, canonical);
    assert_eq!(plan.program, f.0.join("argv-echo.exe"));
}

#[test]
fn unchanged_rows_debounce_privacy_and_deletion_are_visible() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let source = jsonl(
        Agent::Claude,
        &store,
        &cwd,
        "00000000-0000-4000-8000-000000000001",
        "Synthetic topic",
    );
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.changed_ids.len(), 1);
    let same = service.refresh(RefreshRequest::default(), &clock, &clock);
    assert_eq!(same.generation, first.generation);
    assert!(same.changed_ids.is_empty());
    let private = service.refresh(
        RefreshRequest {
            force: false,
            privacy: true,
        },
        &clock,
        &clock,
    );
    assert_eq!(private.rows[0].title, core::GENERIC_TITLE);
    assert_eq!(private.rows[0].project, "Project");
    assert!(!private.rows[0].matches("Synthetic topic"));
    fs::remove_file(source).unwrap();
    clock.0.set(POLL_MS);
    let deleted = finish(&mut service, &clock);
    assert!(deleted.rows.is_empty());
    assert_eq!(deleted.removed_ids.len(), 1);
}

#[test]
fn busy_source_does_not_starve_quiet_source_across_ticks() {
    struct Stepping(Cell<u64>);
    impl Clock for Stepping {
        fn now_ms(&self) -> u64 {
            let now = self.0.get();
            self.0.set(now + 1);
            now
        }
    }
    let f = Fixture::new();
    let busy = f.dir("busy");
    let quiet = f.dir("quiet");
    let cwd = f.dir("project");
    for i in 0..300 {
        fs::write(busy.join(format!("ignored-{i}.txt")), b"synthetic").unwrap();
    }
    jsonl(
        Agent::Codex,
        &quiet,
        &cwd,
        "00000000-0000-4000-8000-000000000002",
        "Quiet topic",
    );
    let mut service = service(
        vec![root(Agent::Claude, busy), root(Agent::Codex, quiet)],
        &f,
    );
    let clock = Stepping(Cell::new(0));
    let first = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &NeverCancel,
    );
    let next = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &NeverCancel,
    );
    assert!(
        first
            .rows
            .iter()
            .chain(&next.rows)
            .any(|r| r.agent == "Codex")
    );
    assert!(first.partial);
}

#[test]
fn legacy_and_unknown_sqlite_sources_are_visible_unavailable() {
    let f = Fixture::new();
    let legacy = f.dir("legacy");
    let unknown = f.dir("unknown");
    fs::write(legacy.join("ses_fixture.json"), b"{\"id\":\"ses_fixture\"}").unwrap();
    fs::write(
        unknown.join("opencode.db"),
        b"synthetic unsupported database",
    )
    .unwrap();
    let mut service = service(
        vec![
            SessionRoot {
                agent: Agent::OpenCode,
                profile: Profile::OpenCodeLegacy,
                path: legacy,
            },
            root(Agent::OpenCode, unknown),
        ],
        &f,
    );
    let snapshot = finish(&mut service, &Fixed(Cell::new(0)));
    assert!(snapshot.rows.is_empty());
    assert!(snapshot.partial);
    assert!(
        snapshot
            .sources
            .iter()
            .all(|s| s.partial && s.reason.is_some())
    );
}

#[test]
fn native_npm_package_version_and_pe_architecture_are_verified() {
    let f = Fixture::new();
    let (bin, program) = npm(&f, Agent::Codex, "0.166.0");
    let resolver = InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
    assert_eq!(
        resolver
            .resolve(Agent::Codex, Profile::CodexRollout)
            .unwrap()
            .program,
        fs::canonicalize(&program).unwrap()
    );
    pe(&program, 0xaa64);
    assert_eq!(
        resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
        Some(SafeReason::NativeArchitecture)
    );
    let f2 = Fixture::new();
    let (bin, _) = npm(&f2, Agent::OpenCode, "1.19.3");
    let resolver = InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
    assert!(
        resolver
            .resolve(Agent::OpenCode, Profile::OpenCode1193)
            .is_ok()
    );
    assert_eq!(
        resolver.resolve(Agent::OpenCode, Profile::OpenCodeV2).err(),
        Some(SafeReason::NativeVersion)
    );
}

#[test]
fn installed_agent_versions_accept_windows_revision_and_codex_0168() {
    for version in ["2.1.322", "2.1.322.0"] {
        assert!(compatible(Agent::Claude, Profile::ClaudeSdk, version));
    }
    for version in ["2.1.322.1", "2.1.322.0.extra", "3.0.0"] {
        assert!(!compatible(Agent::Claude, Profile::ClaudeSdk, version));
    }
    for version in [
        "0.166.0",
        "0.167.0",
        "0.167.0.0",
        "0.167.1",
        "0.168.0",
        "0.168.0.0",
    ] {
        assert!(compatible(Agent::Codex, Profile::CodexRollout, version));
    }
    assert!(!compatible(Agent::Codex, Profile::CodexRollout, "0.168.1"));
    let f = Fixture::new();
    let (bin, program) = npm(&f, Agent::Codex, "0.167.0");
    let mut bins = vec![f.dir("empty-path-entry"); 91];
    bins.push(bin);
    let resolver = InstalledNativeResolver::explicit(vec![], bins, NativeArchitecture::X64);
    assert_eq!(
        resolver
            .resolve(Agent::Codex, Profile::CodexRollout)
            .unwrap()
            .program,
        fs::canonicalize(program).unwrap()
    );
}

#[test]
fn codex_0167_patch_alias_requires_matching_identity_version_and_architecture() {
    let f = Fixture::new();
    let (bin, program) = npm(&f, Agent::Codex, "0.167.1");
    let root = bin.join("node_modules/@openai/codex");
    let platform = root.join("node_modules/@openai/codex-win32-x64");
    fs::write(root.join("package.json"), br#"{"name":"@openai/codex","version":"0.167.1","optionalDependencies":{"@openai/codex-win32-x64":"npm:@openai/codex@0.167.1-win32-x64"}}"#).unwrap();
    let metadata = platform.join("package.json");
    fs::write(
        &metadata,
        br#"{"name":"@openai/codex","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#,
    )
    .unwrap();
    let resolver = InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
    assert_eq!(
        resolver
            .resolve(Agent::Codex, Profile::CodexRollout)
            .unwrap()
            .program,
        fs::canonicalize(&program).unwrap()
    );
    assert!(compatible(Agent::Codex, Profile::CodexRollout, "0.167.1.0"));
    assert!(!compatible(Agent::Codex, Profile::CodexRollout, "0.167.2"));
    fs::write(
        &metadata,
        br#"{"name":"wrong-package","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#,
    )
    .unwrap();
    assert_eq!(
        resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
        Some(SafeReason::NativeVersion)
    );
    fs::write(
        &metadata,
        br#"{"name":"@openai/codex","version":"0.167.2-win32-x64","os":["win32"],"cpu":["x64"]}"#,
    )
    .unwrap();
    assert_eq!(
        resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
        Some(SafeReason::NativeVersion)
    );
    fs::write(
        &metadata,
        br#"{"name":"@openai/codex","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#,
    )
    .unwrap();
    pe(&program, 0xaa64);
    assert_eq!(
        resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
        Some(SafeReason::NativeArchitecture)
    );
}

#[test]
fn wrappers_backups_and_untrusted_platform_metadata_cannot_resolve() {
    let f = Fixture::new();
    let bin = f.dir("wrappers");
    for ext in ["cmd", "ps1"] {
        fs::write(
            bin.join(format!("codex.{ext}")),
            b"synthetic wrapper must never execute",
        )
        .unwrap();
    }
    let resolver = InstalledNativeResolver::explicit(
        vec![(Agent::Codex, bin.join("codex.cmd"))],
        vec![bin],
        NativeArchitecture::X64,
    );
    assert!(
        resolver
            .resolve(Agent::Codex, Profile::CodexRollout)
            .is_err()
    );
    let backup = f.dir(".codex-backup").join("codex.exe");
    pe(&backup, 0x8664);
    assert_eq!(
        verify_pe(&backup, NativeArchitecture::X64, None).err(),
        Some(SafeReason::NativeUnavailable)
    );
    let f2 = Fixture::new();
    let (bin, program) = npm(&f2, Agent::Codex, "0.166.0");
    let platform = program.ancestors().nth(4).unwrap();
    fs::write(
        platform.join("package.json"),
        br#"{"name":"@openai/codex-win32-x64","version":"0.166.0","os":["linux"],"cpu":["x64"]}"#,
    )
    .unwrap();
    assert!(
        InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64)
            .resolve(Agent::Codex, Profile::CodexRollout)
            .is_err()
    );
}

#[test]
fn display_and_search_exclude_secret_markers_and_assistant_text() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("password=synthetic_project_secret");
    let id = "00000000-0000-4000-8000-000000000001";
    let source = jsonl(
        Agent::Claude,
        &store,
        &cwd,
        id,
        "Authorization: Bearer synthetic_title_secret",
    );
    let mut bytes = fs::read(&source).unwrap();
    bytes.extend(serde_json::to_vec(&serde_json::json!({"type":"assistant","sessionId":id,"message":{"role":"assistant","content":"synthetic_assistant_secret"}})).unwrap());
    bytes.push(b'\n');
    fs::write(source, bytes).unwrap();
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let snapshot = finish(&mut service, &Fixed(Cell::new(0)));
    assert_eq!(snapshot.rows.len(), 1);
    for marker in [
        "synthetic_title_secret",
        "synthetic_project_secret",
        "synthetic_assistant_secret",
    ] {
        assert!(!snapshot.rows[0].matches(marker));
    }
}

#[test]
fn cancellation_returns_a_partial_generation_without_a_launch_plan() {
    struct Stop;
    impl Cancel for Stop {
        fn cancelled(&self) -> bool {
            true
        }
    }
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    jsonl(
        Agent::Claude,
        &store,
        &cwd,
        "00000000-0000-4000-8000-000000000001",
        "Synthetic topic",
    );
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let clock = Fixed(Cell::new(0));
    let snapshot = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &Stop,
    );
    assert!(snapshot.partial && snapshot.scanning && snapshot.rows.is_empty());
    assert!(
        snapshot
            .diagnostics
            .iter()
            .any(|d| d.reason == SafeReason::Cancelled)
    );
    assert_eq!(
        service.prepare_resume(&"0".repeat(64), &clock, &Stop).err(),
        Some(SafeReason::Stale)
    );
}

#[test]
fn fix1_activity_dst_calendar_does_not_recompute_utc_elapsed() {
    let at_utc = 10 * DAY_MS + HOUR_MS / 2;
    for hours in [24, 25] {
        let now_utc = at_utc + hours * HOUR_MS;
        // An autumn transition changes UTC-4 to UTC-5; local difference is
        // one hour shorter. The elapsed threshold must still use UTC.
        let at_local = at_utc - 4 * HOUR_MS;
        let now_local = now_utc - 5 * HOUR_MS;
        assert_eq!(
            activity_label(now_utc - at_utc, at_local, now_local, false),
            "yesterday"
        );
        assert_eq!(
            activity_label(now_utc - at_utc, at_local, now_local, true),
            "昨天"
        );
    }
    assert_eq!(
        activity_label(
            23 * HOUR_MS,
            at_utc - 4 * HOUR_MS,
            at_utc + 18 * HOUR_MS,
            false
        ),
        "23 h ago"
    );
}

#[test]
fn local_activity_calendar_uses_the_converted_instant_and_preserves_elapsed_time() {
    let at = 1_793_750_543_781;
    let formatted = local_activity_timestamp(at).expect("local timezone available");
    assert_eq!(formatted.len(), 19);
    assert_eq!(
        relative_activity_local(at, at + 3 * MINUTE_MS, false),
        "3 min ago"
    );
    assert_eq!(
        relative_activity_local(at, at + 3 * MINUTE_MS, true),
        "3 分鐘前"
    );
    assert_eq!(
        relative_activity_local(at, at + 30 * DAY_MS, false),
        formatted[..10]
    );
}

#[test]
fn relative_activity_boundaries_read_in_both_languages() {
    // 1970-01-11 12:00 UTC, so every day-level case below stays on a known date.
    let now = 10 * DAY_MS + 12 * HOUR_MS;
    let cases = [
        (now, "just now", "剛剛"),
        (now - (MINUTE_MS - 1), "just now", "剛剛"),
        (now - MINUTE_MS, "1 min ago", "1 分鐘前"),
        (now - (HOUR_MS - 1), "59 min ago", "59 分鐘前"),
        (now - HOUR_MS, "1 h ago", "1 小時前"),
        (now - (DAY_MS - 1), "23 h ago", "23 小時前"),
        (now - DAY_MS, "yesterday", "昨天"),
        (now - 2 * DAY_MS, "2 days ago", "2 天前"),
        (now - 6 * DAY_MS, "6 days ago", "6 天前"),
        (now - 7 * DAY_MS, "1970-01-04", "1970-01-04"),
        (now + HOUR_MS, "just now", "剛剛"),
        (now + 30 * DAY_MS, "just now", "剛剛"),
    ];
    for (at, english, chinese) in cases {
        assert_eq!(relative_activity(at, now, false), english, "at={at}");
        assert_eq!(relative_activity(at, now, true), chinese, "at={at}");
    }
}

#[test]
fn relative_activity_calendar_dates_cover_epoch_leap_day_and_negative_days() {
    // Reference instants checked against `date -u`.
    let cases = [
        (0, 7 * DAY_MS, "1970-01-01"),
        (-DAY_MS, 6 * DAY_MS, "1969-12-31"),
        (
            1_709_208_000_000,
            1_709_208_000_000 + 30 * DAY_MS,
            "2024-02-29",
        ),
        (
            1_793_750_543_781,
            1_793_750_543_781 + 7 * DAY_MS,
            "2026-11-04",
        ),
    ];
    for (at, now, date) in cases {
        assert_eq!(relative_activity(at, now, false), date, "at={at}");
        assert_eq!(relative_activity(at, now, true), date, "at={at}");
    }
}

fn claude_file(store: &Path, id: &str, cwd: &Path, timestamp: &str, content: serde_json::Value) {
    let row = serde_json::json!({
        "type": "user", "sessionId": id, "cwd": cwd, "timestamp": timestamp,
        "message": {"role": "user", "content": content},
    });
    fs::write(store.join(format!("{id}.jsonl")), format!("{row}\n")).unwrap();
}

#[test]
fn snapshot_flags_generic_titles_and_carries_activity_instants() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let real_id = "00000000-0000-4000-8000-000000000031";
    let meta_id = "00000000-0000-4000-8000-000000000032";
    let odd_id = "00000000-0000-4000-8000-000000000033";
    claude_file(
        &store,
        real_id,
        &cwd,
        "2026-01-01T08:00:00+08:00",
        serde_json::json!("Port the lexer"),
    );
    claude_file(
        &store,
        meta_id,
        &cwd,
        "2026-01-01T00:00:00Z",
        serde_json::json!("<command-name>/clear</command-name>"),
    );
    claude_file(
        &store,
        odd_id,
        &cwd,
        "2026-02-30T00:00:00Z",
        serde_json::json!("Odd date prompt"),
    );
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let snapshot = finish(&mut service, &clock);
    assert_eq!(snapshot.rows.len(), 3);

    let real = snapshot
        .rows
        .iter()
        .find(|r| r.title == "Port the lexer")
        .unwrap();
    assert!(!real.generic_title);
    assert_eq!(real.activity, "2026-01-01T08:00:00+08:00");
    assert_eq!(real.activity_at, Some(1_767_225_600_000));

    let generic: Vec<_> = snapshot.rows.iter().filter(|r| r.generic_title).collect();
    assert_eq!(generic.len(), 1);
    assert_eq!(generic[0].title, core::GENERIC_TITLE);
    assert_eq!(generic[0].activity_at, Some(1_767_225_600_000));

    let odd = snapshot
        .rows
        .iter()
        .find(|r| r.title == "Odd date prompt")
        .unwrap();
    assert_eq!(odd.activity.as_str(), "2026-02-30T00:00:00Z");
    assert_eq!(odd.activity_at, None);

    let private = service.snapshot(true);
    assert_eq!(private.rows.len(), 3);
    assert!(
        private
            .rows
            .iter()
            .all(|r| r.generic_title && r.title == core::GENERIC_TITLE)
    );
}
fn parses() -> usize {
    PARSE_CALLS.with(Cell::get)
}
fn enums() -> usize {
    ENUM_CALLS.with(Cell::get)
}
fn synthetic_id(i: u32) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}
fn set_mtime(path: &Path, secs: u64) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;
        let file = fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
    #[cfg(not(windows))]
    {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
}

#[test]
fn unchanged_sources_are_reused_without_reparsing() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 0..40 {
        jsonl(
            Agent::Claude,
            &store,
            &cwd,
            &synthetic_id(i),
            "Synthetic topic",
        );
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows.len(), 40);
    let parsed_once = parses();
    assert_eq!(parsed_once, 40);

    clock.0.set(POLL_MS);
    let again = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &clock,
    );
    assert!(!again.scanning, "an unchanged tree finishes in one tick");
    assert_eq!(parses(), parsed_once);
    assert_eq!(again.rows, first.rows);
    assert_eq!(again.diagnostics, first.diagnostics);
    assert!(again.changed_ids.is_empty() && again.removed_ids.is_empty());
}

#[test]
fn modified_source_is_reparsed_when_only_its_mtime_changes() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000001";
    let source = jsonl(Agent::Claude, &store, &cwd, id, "Synthetic topic");
    set_mtime(&source, 1_000);
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows[0].title, "Synthetic topic");
    let parsed_once = parses();

    let first_len = fs::metadata(&source).unwrap().len();
    jsonl(Agent::Claude, &store, &cwd, id, "Synthetic topiX");
    assert_eq!(fs::metadata(&source).unwrap().len(), first_len);
    set_mtime(&source, 2_000);
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(parses(), parsed_once + 1);
    assert_eq!(second.rows[0].title, "Synthetic topiX");
    assert!(second.changed_ids.len() == 1);
}

#[test]
fn modified_source_with_new_length_is_reparsed_and_row_updates() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000001";
    jsonl(Agent::Claude, &store, &cwd, id, "Synthetic topic");
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    let parsed_once = parses();
    jsonl(
        Agent::Claude,
        &store,
        &cwd,
        id,
        "A much longer replacement topic",
    );
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(parses(), parsed_once + 1);
    assert_eq!(second.rows.len(), 1);
    assert_eq!(second.rows[0].id, first.rows[0].id);
    assert_eq!(second.rows[0].title, "A much longer replacement topic");
}

#[test]
fn deleted_source_disappears_and_its_cache_entry_is_dropped() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let source = jsonl(
        Agent::Claude,
        &store,
        &cwd,
        "00000000-0000-4000-8000-000000000001",
        "Synthetic topic",
    );
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    assert_eq!(finish(&mut service, &clock).rows.len(), 1);
    assert_eq!(service.files.len(), 1);
    fs::remove_file(source).unwrap();
    clock.0.set(POLL_MS);
    let gone = finish(&mut service, &clock);
    assert!(gone.rows.is_empty());
    assert_eq!(gone.removed_ids.len(), 1);
    assert!(service.files.is_empty());
    assert!(service.seen.is_empty() && service.owners.is_empty());
}

#[test]
fn reused_diagnostics_match_a_fresh_parse() {
    let f = Fixture::new();
    let store = f.dir("claude");
    fs::write(
        store.join("00000000-0000-4000-8000-0000000000aa.jsonl"),
        b"{not json\n",
    )
    .unwrap();
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let first = finish(&mut service, &clock);
    assert!(!first.diagnostics.is_empty());
    let parsed_once = parses();
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(second.diagnostics, first.diagnostics);
    assert_eq!(parses(), parsed_once);
    assert!(second.partial);
}

#[test]
fn source_larger_than_one_tick_is_cached_as_its_bounded_partial() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000001";
    let source = jsonl(Agent::Claude, &store, &cwd, id, "Synthetic topic");
    let filler = serde_json::json!({
        "type": "assistant", "sessionId": id,
        "message": {"role": "assistant", "content": "x".repeat(900)},
    });
    let line = format!("{filler}\n");
    let mut bytes = fs::read(&source).unwrap();
    while bytes.len() <= MAX_BYTES + 4096 {
        bytes.extend_from_slice(line.as_bytes());
    }
    fs::write(&source, bytes).unwrap();
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let first = finish(&mut service, &clock);
    assert!(first.partial);
    let parsed_once = parses();
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(parses(), parsed_once);
    assert_eq!(second.rows, first.rows);
}

fn oversized_source(store: &Path, cwd: &Path, id: &str) {
    let source = jsonl(Agent::Claude, store, cwd, id, "Synthetic topic");
    let filler = serde_json::json!({
        "type": "assistant", "sessionId": id,
        "message": {"role": "assistant", "content": "x".repeat(900)},
    });
    let line = format!(
        "{filler}
"
    );
    let mut bytes = fs::read(&source).unwrap();
    while bytes.len() <= MAX_BYTES + 4096 {
        bytes.extend_from_slice(line.as_bytes());
    }
    fs::write(&source, bytes).unwrap();
}

#[test]
fn oversized_sources_converge_to_cached_partials() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 1..=2 {
        oversized_source(&store, &cwd, &synthetic_id(i));
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let first = finish(&mut service, &clock);
    assert!(first.partial);
    let mut counts = Vec::new();
    for _ in 0..3 {
        clock.0.set(clock.0.get() + POLL_MS);
        finish(&mut service, &clock);
        counts.push(parses());
    }
    // Each oversized source is parsed at most twice in total: once when it is
    // visited, and once more if its first visit did not start with a whole budget.
    assert!(parses() <= 4, "parses={}", parses());
    assert_eq!(
        counts[1], counts[2],
        "the last generations must reuse everything"
    );
}

#[test]
fn unchanged_tree_causes_zero_parses() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 0..10 {
        jsonl(
            Agent::Claude,
            &store,
            &cwd,
            &synthetic_id(i),
            "Synthetic topic",
        );
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let p_start = parses();
    let e_start = enums();
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows.len(), 10);
    let first_parses = parses() - p_start;
    let first_enums = enums() - e_start;
    assert_eq!(first_parses, 10);
    assert_eq!(first_enums, 1);

    clock.0.set(POLL_MS);
    let p_idle = parses();
    let e_idle = enums();
    let second = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &clock,
    );
    assert!(!second.scanning);
    assert_eq!(parses() - p_idle, 0, "an unchanged tree causes zero parses");
    assert_eq!(
        enums() - e_idle,
        0,
        "an unchanged tree causes zero enumerations"
    );
    assert_eq!(second.rows, first.rows);
}

#[test]
fn changed_file_is_reparsed() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000001";
    let source = jsonl(Agent::Claude, &store, &cwd, id, "Original topic");
    set_mtime(&source, 1_000);
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows[0].title, "Original topic");

    let p_before = parses();
    jsonl(Agent::Claude, &store, &cwd, id, "Updated topic");
    set_mtime(&source, 2_000);
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(parses() - p_before, 1, "a changed file must be reparsed");
    assert_eq!(second.rows[0].title, "Updated topic");
}

#[test]
fn new_file_is_discovered() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 0..3 {
        jsonl(
            Agent::Claude,
            &store,
            &cwd,
            &synthetic_id(i),
            "Initial topic",
        );
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows.len(), 3);

    // Add a new file to the directory (this updates store mtime on disk)
    let p_before = parses();
    let e_before = enums();
    let new_id = "00000000-0000-4000-8000-000000000099";
    jsonl(
        Agent::Claude,
        &store,
        &cwd,
        new_id,
        "Newly discovered topic",
    );
    set_mtime(&store, 5_000);

    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(
        enums() - e_before,
        1,
        "new file addition triggers re-enumeration"
    );
    assert_eq!(
        parses() - p_before,
        1,
        "only the new file is parsed, existing files are reused"
    );
    assert_eq!(second.rows.len(), 4);
    assert!(
        second
            .rows
            .iter()
            .any(|r| r.title == "Newly discovered topic")
    );
}

#[test]
fn deleted_file_is_removed() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let mut files = Vec::new();
    for i in 0..3 {
        files.push(jsonl(
            Agent::Claude,
            &store,
            &cwd,
            &synthetic_id(i),
            "Topic",
        ));
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows.len(), 3);

    // Remove one file
    let p_before = parses();
    let e_before = enums();
    fs::remove_file(&files[0]).unwrap();
    set_mtime(&store, 6_000);

    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(
        enums() - e_before,
        1,
        "file deletion triggers re-enumeration"
    );
    assert_eq!(
        parses() - p_before,
        0,
        "remaining files are reused, zero parses"
    );
    assert_eq!(second.rows.len(), 2);
    assert_eq!(second.removed_ids.len(), 1);
}

#[test]
fn changed_directory_mtime_triggers_re_enumeration() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 0..3 {
        jsonl(Agent::Claude, &store, &cwd, &synthetic_id(i), "Topic");
    }
    set_mtime(&store, 1_000);
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert_eq!(first.rows.len(), 3);

    // Touch the directory mtime without touching any files
    let p_before = parses();
    let e_before = enums();
    set_mtime(&store, 2_000);

    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(
        enums() - e_before,
        1,
        "changed directory mtime triggers re-enumeration"
    );
    assert_eq!(
        parses() - p_before,
        0,
        "unchanged files are reused, zero parses"
    );
    assert_eq!(second.rows.len(), 3);
    assert_eq!(second.rows, first.rows);
}

/// Review finding 1: a walk cut short by the depth limit must not become a
/// cached "complete" listing, or the next walk would drop unseen sessions.
#[test]
fn partial_walk_is_never_cached_as_complete() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    jsonl(Agent::Claude, &store, &cwd, &synthetic_id(0), "Topic");
    fs::create_dir_all(store.join("a/b/c/d/e/f/g")).unwrap();
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert!(first.partial, "the depth limit makes the walk partial");
    assert!(service.listings.is_empty(), "a partial walk is not cached");

    let e_before = enums();
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(enums() - e_before, 1, "the next walk enumerates again");
    assert!(second.partial, "an incomplete source stays partial");
}

/// Review 2 finding 4: one malformed session file must not disable the
/// listing cache for the whole source.
#[test]
fn malformed_file_does_not_disable_the_listing_cache() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    for i in 0..3 {
        jsonl(Agent::Claude, &store, &cwd, &synthetic_id(i), "Topic");
    }
    fs::write(store.join("broken.jsonl"), b"{not json\n").unwrap();
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    finish(&mut service, &clock);
    assert_eq!(
        service.listings.len(),
        1,
        "the complete traversal is cached"
    );

    let e_before = enums();
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert_eq!(enums() - e_before, 0, "an idle walk reuses the listing");
    assert_eq!(second.rows.len(), 3);
}

/// Review finding 2: validating a large cached listing yields at the tick
/// deadline instead of checking every directory in one call.
#[test]
fn listing_validation_yields_at_the_tick_deadline() {
    struct Step(Cell<u64>);
    impl Clock for Step {
        fn now_ms(&self) -> u64 {
            let now = self.0.get();
            self.0.set(now + 10);
            now
        }
    }
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    jsonl(Agent::Claude, &store, &cwd, &synthetic_id(0), "Topic");
    for i in 0..200 {
        fs::create_dir_all(store.join(format!("dir-{i:03}"))).unwrap();
    }
    let fixed = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    finish(&mut service, &fixed);
    let dirs = service.listings.get(&0).map_or(0, |l| l.dirs.len());
    assert!(dirs > 200, "the complete walk cached every directory");

    let e_before = enums();
    let step = Step(Cell::new(POLL_MS));
    let request = RefreshRequest {
        force: true,
        privacy: false,
    };
    let first = service.refresh(request, &step, &NeverCancel);
    assert!(
        first.scanning,
        "validation stops at the deadline and resumes"
    );
    let mut last = first;
    for _ in 0..64 {
        if !last.scanning {
            break;
        }
        last = service.refresh(request, &step, &NeverCancel);
    }
    assert!(!last.scanning);
    assert_eq!(enums() - e_before, 0, "the validated listing is reused");
    assert_eq!(last.rows.len(), 1);
}

/// Review finding 3: a tree with more candidates than the listing bound is
/// walked normally but never cached.
#[test]
fn listing_over_the_bound_is_not_cached() {
    let f = Fixture::new();
    let store = f.dir("claude");
    for i in 0..=MAX_LISTING_FILES {
        fs::write(store.join(format!("entry-{i:05}.txt")), b"").unwrap();
    }
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let request = RefreshRequest {
        force: true,
        privacy: false,
    };
    let mut done = false;
    for _ in 0..512 {
        if !service.refresh(request, &clock, &clock).scanning {
            done = true;
            break;
        }
    }
    assert!(done, "the walk completes");
    assert!(
        service.listings.is_empty(),
        "an oversized listing is not cached"
    );
}

#[test]
#[ignore = "measurement on real stores per agy-r10-index-cache brief"]
fn real_store_baseline_measurement() {
    let Ok(config) = SessionConfig::from_environment() else {
        eprintln!("SessionConfig::from_environment() failed");
        return;
    };
    for r in &config.roots {
        eprintln!("Root: {:?} {:?} {:?}", r.agent, r.profile, r.path);
    }
    let mut service = SessionService::new(config);
    let clock = SystemClock::default();
    let start = std::time::Instant::now();
    let initial_parses_start = parses();
    let mut first = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &NeverCancel,
    );
    while first.scanning {
        first = service.refresh(
            RefreshRequest {
                force: false,
                privacy: false,
            },
            &clock,
            &NeverCancel,
        );
    }
    let initial_elapsed = start.elapsed();
    let initial_parses = parses() - initial_parses_start;
    for (i, s) in first.sources.iter().enumerate() {
        eprintln!(
            "Source {i}: {} partial={} reason={:?}",
            s.agent, s.partial, s.reason
        );
    }
    for d in &first.diagnostics {
        eprintln!("Diagnostic: {:?} count={}", d.reason, d.count);
    }
    eprintln!(
        "INITIAL: {:?}, parses: {}, rows: {}",
        initial_elapsed,
        initial_parses,
        first.rows.len()
    );
    eprintln!(
        "AFTER INITIAL: files={}, listings={}",
        service.files.len(),
        service.listings.len()
    );

    let start_idle = std::time::Instant::now();
    let idle_parses_start = parses();
    let mut idle = service.refresh(
        RefreshRequest {
            force: true,
            privacy: false,
        },
        &clock,
        &NeverCancel,
    );
    while idle.scanning {
        idle = service.refresh(
            RefreshRequest {
                force: false,
                privacy: false,
            },
            &clock,
            &NeverCancel,
        );
    }
    let idle_elapsed = start_idle.elapsed();
    let idle_parses = parses() - idle_parses_start;
    eprintln!(
        "IDLE: {:?}, parses: {}, rows: {}",
        idle_elapsed,
        idle_parses,
        idle.rows.len()
    );

    // A new file anywhere voids the cached listing, so the tree is walked again.
    service.listings.clear();
    let start_walk = std::time::Instant::now();
    let request = |force| RefreshRequest {
        force,
        privacy: false,
    };
    let mut walk = service.refresh(request(true), &clock, &NeverCancel);
    while walk.scanning {
        walk = service.refresh(request(false), &clock, &NeverCancel);
    }
    eprintln!(
        "CHANGED: {:?}, rows: {}",
        start_walk.elapsed(),
        walk.rows.len()
    );
}

/// Finding SESS-1: a per-file diagnostic on a sibling (here an oversized
/// record) must not keep a deleted session's row alive forever.
#[test]
fn deleted_session_is_pruned_when_a_sibling_file_is_oversized() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let deleted = jsonl(Agent::Claude, &store, &cwd, &synthetic_id(1), "Deleted");
    jsonl(Agent::Claude, &store, &cwd, &synthetic_id(2), "Kept");
    let big = jsonl(Agent::Claude, &store, &cwd, &synthetic_id(3), "Big");
    let huge = serde_json::json!({
        "type": "assistant", "sessionId": synthetic_id(3),
        "message": {"role": "assistant", "content": "x".repeat(LINE_LIMIT + 1024)},
    });
    let mut bytes = fs::read(&big).unwrap();
    bytes.extend_from_slice(format!("{huge}\n").as_bytes());
    fs::write(&big, bytes).unwrap();
    set_mtime(&store, 1_000);
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    let first = finish(&mut service, &clock);
    assert!(
        first.partial,
        "the oversized record makes the source partial"
    );
    assert!(
        first
            .diagnostics
            .iter()
            .any(|d| d.reason == SafeReason::Budget)
    );
    let before = first.rows.len();
    assert!(before >= 2);

    fs::remove_file(&deleted).unwrap();
    set_mtime(&store, 2_000);
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert!(second.partial, "the sibling still reports its diagnostic");
    assert_eq!(second.rows.len(), before - 1, "the deleted row is pruned");
    assert_eq!(second.removed_ids.len(), 1);
    assert!(second.rows.iter().all(|r| !r.stale));
}

/// A file that cannot be read this generation keeps its row as stale, while
/// a deleted file in the same source is still pruned.
#[test]
fn transiently_unreadable_session_keeps_its_row() {
    struct CancelOnce {
        after: usize,
        fired: Cell<bool>,
    }
    impl Cancel for CancelOnce {
        fn cancelled(&self) -> bool {
            // Fires once, inside the first parse of the generation under test.
            if !self.fired.get() && parses() > self.after {
                self.fired.set(true);
                return true;
            }
            false
        }
    }
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    let busy = jsonl(Agent::Claude, &store, &cwd, &synthetic_id(1), "Busy");
    let deleted = jsonl(Agent::Claude, &store, &cwd, &synthetic_id(2), "Deleted");
    set_mtime(&store, 1_000);
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    assert_eq!(finish(&mut service, &clock).rows.len(), 2);

    fs::remove_file(&deleted).unwrap();
    set_mtime(&busy, 5_000);
    set_mtime(&store, 2_000);
    clock.0.set(POLL_MS);
    let cancel = CancelOnce {
        after: parses(),
        fired: Cell::new(false),
    };
    let mut snapshot = None;
    for _ in 0..16 {
        let next = service.refresh(
            RefreshRequest {
                force: true,
                privacy: false,
            },
            &clock,
            &cancel,
        );
        if !next.scanning {
            snapshot = Some(next);
            break;
        }
    }
    let second = snapshot.expect("generation completes");
    assert!(cancel.fired.get(), "the busy file's parse was cancelled");
    assert_eq!(second.rows.len(), 1, "the deleted row is pruned");
    assert!(second.rows[0].stale, "the unreadable row is kept as stale");
    assert_eq!(second.removed_ids.len(), 1);
}

/// A walk that cannot see the source at all retains its unseen rows.
#[test]
fn incomplete_walk_still_retains_unseen_rows() {
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    jsonl(Agent::Claude, &store, &cwd, &synthetic_id(1), "Topic");
    let clock = Fixed(Cell::new(0));
    let mut service = service(vec![root(Agent::Claude, store.clone())], &f);
    assert_eq!(finish(&mut service, &clock).rows.len(), 1);
    fs::rename(&store, f.0.join("moved")).unwrap();
    clock.0.set(POLL_MS);
    let second = finish(&mut service, &clock);
    assert!(second.partial);
    assert_eq!(second.rows.len(), 1, "an unavailable root prunes nothing");
    assert!(second.rows[0].stale);
}

/// Finding SESS-4: a parse that always outlasts the tick is retried once,
/// then accepted, so the generation completes.
#[test]
fn slow_file_is_retried_once_then_generation_completes() {
    struct ParseClock;
    impl Clock for ParseClock {
        fn now_ms(&self) -> u64 {
            // Every parse moves the clock a whole second past the tick deadline.
            parses() as u64 * 1_000
        }
    }
    let f = Fixture::new();
    let store = f.dir("claude");
    let cwd = f.dir("project");
    jsonl(Agent::Claude, &store, &cwd, &synthetic_id(1), "Slow");
    let mut service = service(vec![root(Agent::Claude, store)], &f);
    let before = parses();
    let mut completed = false;
    for _ in 0..8 {
        let snapshot = service.refresh(
            RefreshRequest {
                force: true,
                privacy: false,
            },
            &ParseClock,
            &NeverCancel,
        );
        if !snapshot.scanning {
            completed = true;
            break;
        }
    }
    assert!(completed, "the generation must complete");
    assert_eq!(parses() - before, 2, "one parse plus exactly one retry");
}

fn codex_title_fixture(f: &Fixture) -> (SessionService, String) {
    let store = f.dir("sessions");
    let cwd = f.dir("project");
    let id = "00000000-0000-4000-8000-000000000101".to_owned();
    jsonl(Agent::Codex, &store, &cwd, &id, "First real request");
    let service = service(vec![root(Agent::Codex, store)], f);
    (service, id)
}

/// Finding SESS-8: when the deadline stops the index loop after one line, the
/// line read is the newest rename.
#[test]
fn codex_titles_prefer_the_newest_rename() {
    struct Steps(Cell<u64>);
    impl Clock for Steps {
        fn now_ms(&self) -> u64 {
            // 0 for the tick start, 200 for the first index line, then 400 for
            // good: the second index line is past the 250 ms deadline.
            let calls = self.0.get();
            self.0.set(calls + 1);
            calls.min(2) * 200
        }
    }
    let f = Fixture::new();
    let (mut service, id) = codex_title_fixture(&f);
    let index = f.0.join("session_index.jsonl");
    fs::write(
        &index,
        format!(
            "{{\"id\":\"{id}\",\"thread_name\":\"Old name\"}}\n{{\"id\":\"{id}\",\"thread_name\":\"New name\"}}\n"
        ),
    )
    .unwrap();
    service.config.codex_titles_path = Some(index);
    let clock = Steps(Cell::new(0));
    let mut last = None;
    for _ in 0..16 {
        let snapshot = service.refresh(
            RefreshRequest {
                force: true,
                privacy: false,
            },
            &clock,
            &NeverCancel,
        );
        if !snapshot.scanning {
            last = Some(snapshot);
            break;
        }
    }
    let snapshot = last.expect("generation completes");
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.rows[0].title, "New name");
}

/// Finding SESS-8: an index larger than the byte budget is read from its tail
/// instead of being ignored.
#[test]
fn oversized_codex_title_index_uses_its_tail() {
    let f = Fixture::new();
    let (mut service, id) = codex_title_fixture(&f);
    let index = f.0.join("session_index.jsonl");
    let mut bytes = format!("{{\"id\":\"{id}\",\"thread_name\":\"Too old\"}}\n").into_bytes();
    let filler = format!(
        "{{\"id\":\"00000000-0000-4000-8000-000000000999\",\"thread_name\":\"{}\"}}\n",
        "f".repeat(1_000)
    );
    while bytes.len() <= MAX_BYTES + 64 * 1024 {
        bytes.extend_from_slice(filler.as_bytes());
    }
    bytes.extend_from_slice(
        format!("{{\"id\":\"{id}\",\"thread_name\":\"Tail name\"}}\n").as_bytes(),
    );
    fs::write(&index, bytes).unwrap();
    service.config.codex_titles_path = Some(index);
    let snapshot = finish(&mut service, &Fixed(Cell::new(0)));
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.rows[0].title, "Tail name");
}

#[test]
fn bounded_tail_starts_at_a_line_boundary() {
    let f = Fixture::new();
    let path = f.0.join("tail.jsonl");
    fs::write(&path, b"aaaa\nbbbb\ncccc\n").unwrap();
    assert_eq!(bounded_tail(&path, 64).unwrap(), b"aaaa\nbbbb\ncccc\n");
    assert_eq!(bounded_tail(&path, 15).unwrap(), b"aaaa\nbbbb\ncccc\n");
    // A cut exactly on a line start keeps that line.
    assert_eq!(bounded_tail(&path, 10).unwrap(), b"bbbb\ncccc\n");
    // A cut inside a line drops the cut line.
    assert_eq!(bounded_tail(&path, 7).unwrap(), b"cccc\n");
    assert_eq!(bounded_tail(&path, 3).unwrap(), b"");
    assert!(bounded_tail(&f.0, 64).is_err(), "a directory is not read");
}
