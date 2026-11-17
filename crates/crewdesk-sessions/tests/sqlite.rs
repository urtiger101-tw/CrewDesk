#![cfg(feature = "sqlite")]
use crewdesk_sessions::{
    Budget, Cancel, Clock, Completeness, Diagnostic, GENERIC_TITLE, Profile, sqlite::read_database,
};
use rusqlite::Connection;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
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
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn fixture(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-session-fixture-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    let db_path = dir.join("synthetic.db");
    let db = Connection::open(&db_path).unwrap();
    let sql = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/opencode")
            .join(name),
    )
    .unwrap();
    db.execute_batch(&sql).unwrap();
    drop(db);
    (dir, db_path)
}

#[test]
fn locked_database_does_not_consume_sqlites_default_five_second_wait() {
    let (dir, path) = fixture("session_v1_19_3.sql");
    let lock = Connection::open(&path).unwrap();
    lock.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")
        .unwrap();
    let started = std::time::Instant::now();
    let result = read_database(
        &dir,
        &path,
        Profile::OpenCode1193,
        b"locked-fixture",
        &mut budget(),
        false,
        10,
        Arc::new(|| false),
    );
    let elapsed = started.elapsed();
    lock.execute_batch("ROLLBACK;").unwrap();
    drop(lock);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(result.entries.is_empty());
    assert_eq!(result.completeness, Completeness::Partial);
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "SQLite busy wait exceeded the bounded adapter: {elapsed:?}"
    );
}

#[test]
fn sqlite_profiles_and_missing_schema_are_bounded_and_fail_closed() {
    for (file, profile, count) in [
        ("session_v1_19_3.sql", Profile::OpenCode1193, 2),
        ("session_v2_dev.sql", Profile::OpenCodeV2, 2),
        ("missing_directory_schema.sql", Profile::OpenCode1193, 0),
    ] {
        let (dir, path) = fixture(file);
        let result = read_database(
            &dir,
            &path,
            profile,
            b"synthetic",
            &mut budget(),
            false,
            10,
            Arc::new(|| false),
        );
        assert_eq!(result.entries.len(), count);
        if count == 0 {
            assert_eq!(result.completeness, Completeness::Partial);
            assert!(result.diagnostics.contains(&Diagnostic::Unsupported));
        }
        if profile == Profile::OpenCodeV2 {
            assert!(result.entries.iter().any(|e| e.title == GENERIC_TITLE));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn row_cap_and_active_wal_are_explicitly_partial() {
    let (dir, path) = fixture("session_v1_19_3.sql");
    let capped = read_database(
        &dir,
        &path,
        Profile::OpenCode1193,
        b"store",
        &mut budget(),
        false,
        1,
        Arc::new(|| false),
    );
    assert_eq!(capped.entries.len(), 1);
    assert_eq!(capped.completeness, Completeness::Partial);
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    std::fs::write(PathBuf::from(wal), b"synthetic WAL sentinel").unwrap();
    let blocked = read_database(
        &dir,
        &path,
        Profile::OpenCode1193,
        b"store",
        &mut budget(),
        false,
        10,
        Arc::new(|| false),
    );
    assert!(blocked.entries.is_empty());
    assert!(blocked.diagnostics.contains(&Diagnostic::Unsupported));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wal_mode_database_is_unsupported_and_left_untouched() {
    let (dir, path) = fixture("session_v1_19_3.sql");
    {
        let db = Connection::open(&path).unwrap();
        let mode: String = db
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }
    let side = |suffix: &str| {
        let mut p = path.as_os_str().to_os_string();
        p.push(suffix);
        PathBuf::from(p)
    };
    // Closing the last connection checkpoints and removes the side files.
    assert!(!side("-wal").exists());
    assert!(!side("-shm").exists());
    let result = read_database(
        &dir,
        &path,
        Profile::OpenCode1193,
        b"wal-fixture",
        &mut budget(),
        false,
        10,
        Arc::new(|| false),
    );
    let wal_created = side("-wal").exists();
    let shm_created = side("-shm").exists();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(result.entries.is_empty());
    assert_eq!(result.completeness, Completeness::Partial);
    assert!(result.diagnostics.contains(&Diagnostic::Unsupported));
    assert!(!wal_created, "reader created a -wal file");
    assert!(!shm_created, "reader created a -shm file");
}
