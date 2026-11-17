//! Explicitly profiled OpenCode metadata only. Active WAL is unavailable until
//! read-only WAL visibility is validated on the supported Windows build.
use crate::{
    Agent, Budget, Completeness, Diagnostic, Entry, Profile, SourceStamp, discovery, make_key,
    safe_title, title::prompt_candidate, valid_id,
};
use rusqlite::{Connection, OpenFlags, limits::Limit};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct SqlResult {
    pub entries: Vec<Entry>,
    pub completeness: Completeness,
    pub diagnostics: Vec<Diagnostic>,
}

fn database_diagnostic(error: &rusqlite::Error) -> Diagnostic {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            Diagnostic::Io
        }
        _ => Diagnostic::Unsupported,
    }
}

/// interrupt is checked by SQLite's progress handler as well as between rows.
#[expect(
    clippy::too_many_arguments,
    reason = "Keep source identity, budgets and explicit read-only policy at the adapter boundary."
)]
pub fn read_database(
    root: &Path,
    path: &Path,
    profile: Profile,
    store: &[u8],
    budget: &mut Budget<'_>,
    privacy: bool,
    max_rows: usize,
    interrupt: Arc<dyn Fn() -> bool + Send + Sync>,
) -> SqlResult {
    let mut out = SqlResult {
        entries: Vec::new(),
        completeness: Completeness::Complete,
        diagnostics: Vec::new(),
    };
    let table = match profile {
        Profile::OpenCode1193 => "session",
        Profile::OpenCodeV2 => "session_v2",
        _ => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Unsupported);
            return out;
        }
    };
    if !discovery::approved_local(root)
        || !path.starts_with(root)
        || !discovery::approved_local(path)
        || !path.is_file()
    {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Denied);
        return out;
    }
    let stamp = match SourceStamp::capture(path, budget, true) {
        Ok(v) => v,
        Err(d) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(d);
            return out;
        }
    };
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    if PathBuf::from(wal).exists() {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Unsupported);
        return out;
    }
    // Opening a WAL-mode database creates -wal/-shm beside it, even read-only.
    // Check the header first so the unsupported contract has no side effect.
    let mut header = [0u8; 20];
    if std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut header))
        .is_err()
    {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Io);
        return out;
    }
    if header[18] == 2 || header[19] == 2 {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Unsupported);
        return out;
    }
    let mut db = match Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(v) => v,
        Err(_) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Io);
            return out;
        }
    };
    if db.busy_timeout(std::time::Duration::ZERO).is_err()
        || db
            .set_limit(
                Limit::SQLITE_LIMIT_LENGTH,
                budget.line_limit.min(i32::MAX as usize) as i32,
            )
            .is_err()
        || db
            .progress_handler(1000, Some(move || interrupt()))
            .is_err()
    {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Io);
        return out;
    }
    let schema_sql = format!("PRAGMA table_info({table})");
    let mut schema = match db.prepare(&schema_sql) {
        Ok(v) => v,
        Err(error) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(database_diagnostic(&error));
            return out;
        }
    };
    let columns = match schema.query_map([], |row| row.get::<_, String>(1)) {
        Ok(v) => v,
        Err(error) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(database_diagnostic(&error));
            return out;
        }
    };
    let mut names = Vec::new();
    for c in columns {
        if names.len() >= 128 || budget.check().is_err() {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Budget);
            return out;
        }
        budget.records_left -= 1;
        match c {
            Ok(c) => names.push(c),
            Err(error) => {
                out.completeness = Completeness::Partial;
                out.diagnostics.push(database_diagnostic(&error));
                return out;
            }
        }
    }
    if [
        "id",
        "directory",
        "title",
        "version",
        "time_created",
        "time_updated",
    ]
    .iter()
    .any(|name| !names.iter().any(|n| n == name))
    {
        out.completeness = Completeness::Partial;
        out.diagnostics.push(Diagnostic::Unsupported);
        return out;
    }
    let sql = format!(
        "SELECT id, directory, title, version, time_created, time_updated FROM {table} LIMIT ?1"
    );
    let mut stmt = match db.prepare(&sql) {
        Ok(v) => v,
        Err(error) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(database_diagnostic(&error));
            return out;
        }
    };
    let limit = max_rows.min(i64::MAX as usize - 1) as i64 + 1;
    let mut rows = match stmt.query([limit]) {
        Ok(v) => v,
        Err(_) => {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Io);
            return out;
        }
    };
    loop {
        if let Err(d) = budget.check() {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(d);
            return out;
        }
        let row = match rows.next() {
            Ok(Some(v)) => v,
            Ok(None) => break,
            Err(_) => {
                out.completeness = Completeness::Partial;
                out.diagnostics.push(Diagnostic::Io);
                return out;
            }
        };
        if out.entries.len() >= max_rows {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Budget);
            return out;
        }
        budget.records_left -= 1;
        let parsed = (|| -> rusqlite::Result<_> {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })();
        let (id, cwd, title, version, _created, updated) = match parsed {
            Ok(v) => v,
            Err(_) => {
                out.completeness = Completeness::Partial;
                out.diagnostics.push(Diagnostic::Malformed);
                continue;
            }
        };
        let used = id
            .len()
            .saturating_add(cwd.len())
            .saturating_add(title.as_ref().map_or(0, String::len))
            .saturating_add(version.len());
        if used > budget.bytes_left {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Budget);
            return out;
        }
        budget.bytes_left -= used;
        if !valid_id(Agent::OpenCode, &id)
            || (profile == Profile::OpenCode1193 && version != "1.19.3")
            || (profile == Profile::OpenCodeV2 && version != "dev")
        {
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Unsupported);
            continue;
        }
        out.entries.push(Entry {
            key: make_key(Agent::OpenCode, store, &id),
            agent: Agent::OpenCode,
            profile,
            title: safe_title(
                title.as_deref().and_then(prompt_candidate).as_deref(),
                privacy,
            ),
            cwd: Some(cwd.into()),
            activity: Some(updated.to_string()),
            activity_epoch_ms: Some(updated),
            message_count: None,
            id,
            source: Some(stamp.clone()),
        });
    }
    match stamp.current(budget) {
        Ok(true) => (),
        Ok(false) => {
            out.entries.clear();
            out.completeness = Completeness::Partial;
            out.diagnostics.push(Diagnostic::Stale);
        }
        Err(d) => {
            out.entries.clear();
            out.completeness = Completeness::Partial;
            out.diagnostics.push(d);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cancel, Clock, GENERIC_TITLE};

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

    #[test]
    fn opencode_titles_drop_harness_markup_and_keep_real_text() {
        let root =
            std::env::temp_dir().join(format!("crewdesk-sqlite-title-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("synthetic.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT NOT NULL, title TEXT, \
             version TEXT NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);\
             INSERT INTO session VALUES ('ses_meta001', 'C:/synthetic', \
             '<command-name>/clear</command-name>', '1.19.3', 1, 2);\
             INSERT INTO session VALUES ('ses_tags002', 'C:/synthetic', \
             'Fix <app-x>the parser</app-x>', '1.19.3', 1, 3);",
        )
        .unwrap();
        drop(db);
        let clock = Fixed;
        let mut budget = Budget {
            bytes_left: 1_048_576,
            records_left: 4096,
            line_limit: 65536,
            deadline_ms: 250,
            clock: &clock,
            cancel: &clock,
        };
        let result = read_database(
            &root,
            &path,
            Profile::OpenCode1193,
            b"synthetic",
            &mut budget,
            false,
            10,
            Arc::new(|| false),
        );
        std::fs::remove_dir_all(&root).unwrap();
        let mut titles: Vec<&str> = result.entries.iter().map(|e| e.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(titles, [GENERIC_TITLE, "Fix the parser"]);
    }
}
