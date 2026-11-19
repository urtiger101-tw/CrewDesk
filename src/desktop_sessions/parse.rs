//! Per-source parsing, cache bookkeeping and label helpers.
use super::*;

pub(super) fn agent_label(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude",
        Agent::Codex => "Codex",
        Agent::OpenCode => "OpenCode",
    }
}
pub(super) fn profile_label(profile: Profile) -> &'static str {
    match profile {
        Profile::ClaudeSdk => "claude_sdk",
        Profile::CodexRollout => "codex_rollout",
        Profile::OpenCode1193 => "1.19.3",
        Profile::OpenCodeV2 => "session_v2",
        Profile::OpenCodeLegacy => "legacy",
    }
}
pub(super) fn opaque_key(entry: &Entry) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in entry.key.bytes() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
pub(super) fn filename_id(agent: Agent, path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".jsonl")?;
    let id = match agent {
        Agent::Claude => stem,
        Agent::Codex if stem.starts_with("rollout-") && stem.len() >= 37 => {
            stem.get(stem.len() - 36..)?
        }
        _ => return None,
    };
    core::valid_id(agent, id).then(|| id.to_owned())
}

/// Last parsed result of one source, reusable only for its exact `(len, modified)`.
pub(super) struct CachedFile {
    pub(super) len: u64,
    pub(super) modified: SystemTime,
    pub(super) entries: Vec<Entry>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// Generation that last reached this path; complete generations prune older ones.
    pub(super) visited: u64,
}

/// The source whose most recent parse produced a row with this key.
pub(super) struct Owner {
    pub(super) source: usize,
    pub(super) path: PathBuf,
}

/// Output of one source visit, before it is applied to the service.
pub(super) struct Parsed {
    pub(super) entries: Vec<Entry>,
    pub(super) errors: Vec<Diagnostic>,
    /// False for SQLite sources, which are never cached.
    pub(super) reusable: bool,
}

/// A cached result may persist only when a fresh parse of the same bytes must agree.
/// Transient failures never persist. A budget cut persists only for a source larger
/// than one whole tick budget, parsed with a whole budget: its bounded prefix is then
/// the designed partial result rather than a function of the tick's leftovers.
pub(super) fn cacheable(diagnostics: &[Diagnostic], len: u64, full_tick: bool) -> bool {
    diagnostics.iter().all(|reason| match reason {
        Diagnostic::Malformed
        | Diagnostic::Oversized
        | Diagnostic::Unsupported
        | Diagnostic::IdMismatch
        | Diagnostic::Denied
        | Diagnostic::MissingCwd => true,
        Diagnostic::Budget => full_tick && len > MAX_BYTES as u64,
        Diagnostic::Cancelled | Diagnostic::Stale | Diagnostic::Io => false,
    })
}

/// A failure that says nothing about whether the file's session still exists.
pub(super) fn transient_failure(reason: &Diagnostic) -> bool {
    matches!(
        reason,
        Diagnostic::Cancelled | Diagnostic::Stale | Diagnostic::Io | Diagnostic::Budget
    )
}

/// A row whose project directory is missing or unapproved cannot be resumed.
pub(super) fn availability_for(entry: &Entry) -> Option<SafeReason> {
    let cwd_ok = entry
        .cwd
        .as_ref()
        .is_some_and(|p| discovery::approved_local(p) && p.is_dir());
    (!cwd_ok).then_some(SafeReason::MissingCwd)
}

pub(super) fn file_root(root: &SessionRoot) -> &Path {
    if root.path.is_file() {
        root.path.parent().unwrap_or(&root.path)
    } else {
        &root.path
    }
}

pub(super) fn store_key(root: &SessionRoot) -> Vec<u8> {
    // Table profiles are distinct stores even inside one DB;
    // never merge session/session_v2 solely on a shared ID.
    let mut store = root.path.as_os_str().as_encoded_bytes().to_vec();
    store.push(0);
    store.extend_from_slice(profile_label(root.profile).as_bytes());
    store
}

pub(super) fn parse_source(
    root: &SessionRoot,
    path: &Path,
    budget: &mut Budget<'_>,
    clock: &dyn Clock,
) -> Parsed {
    if root.agent == Agent::OpenCode {
        return parse_opencode(root, path, budget, clock);
    }
    let Some(id) = filename_id(root.agent, path) else {
        let unsupported = path.extension().is_some_and(|x| x == "jsonl");
        let errors = if unsupported {
            vec![Diagnostic::Unsupported]
        } else {
            Vec::new()
        };
        return Parsed {
            entries: Vec::new(),
            errors,
            reusable: true,
        };
    };
    note_parse();
    let parsed = core::index_jsonl(
        file_root(root),
        path,
        root.agent,
        &id,
        &store_key(root),
        budget,
        false,
    );
    Parsed {
        entries: parsed.entry.into_iter().collect(),
        errors: parsed.diagnostics,
        reusable: true,
    }
}

pub(super) fn parse_opencode(
    root: &SessionRoot,
    path: &Path,
    budget: &mut Budget<'_>,
    clock: &dyn Clock,
) -> Parsed {
    let mut parsed = Parsed {
        entries: Vec::new(),
        errors: Vec::new(),
        reusable: false,
    };
    if root.profile == Profile::OpenCodeLegacy || path.extension().is_some_and(|x| x == "json") {
        parsed.errors.push(Diagnostic::Unsupported);
    } else if root.path == path || path.extension().is_some_and(|x| x == "db") {
        let started = Instant::now();
        let remaining = Duration::from_millis(
            budget
                .deadline_ms
                .saturating_sub(clock.now_ms())
                .min(TICK_MS),
        );
        let db = core::sqlite::read_database(
            file_root(root),
            path,
            root.profile,
            &store_key(root),
            budget,
            false,
            MAX_ROWS,
            Arc::new(move || started.elapsed() >= remaining),
        );
        parsed.entries = db.entries;
        parsed.errors = db.diagnostics;
    }
    parsed
}

#[cfg(test)]
pub(super) fn note_parse() {
    PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
}
#[cfg(not(test))]
pub(super) fn note_parse() {}
