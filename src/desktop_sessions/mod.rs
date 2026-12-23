//! On-demand, in-memory recent sessions. Loading this module performs no I/O.
//! Run `refresh` on a worker. Only explicit activation calls native resolution;
//! this module never starts an agent, creates a pane, or persists display data.
use crewdesk_sessions::{
    self as core, Agent, Budget, Cancel, Clock, Completeness, Diagnostic, Entry, Profile,
    SessionKey,
    discovery::{self, DiscoveryCursor},
};
mod activity;
mod native;
mod parse;
mod service;
#[cfg(test)]
mod tests;

pub use self::activity::*;
#[cfg(test)]
use self::activity::{DAY_MS, HOUR_MS, MINUTE_MS, activity_label};
pub use self::native::*;
use self::parse::*;
pub use self::service::*;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

const MAX_ROOTS: usize = 16;
const MAX_NATIVE_CANDIDATES: usize = 256;
const MAX_ROWS: usize = 100;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_RECORDS: usize = 4096;
const MAX_FILES: usize = 256;
const LINE_LIMIT: usize = 64 * 1024;
const TICK_MS: u64 = 250;
pub const BURST_MS: u64 = 500;
/// Background re-walk of the conversation stores. The list is history, so a minute of
/// latency is fine (the refresh button walks at once); a walk of a large store costs
/// most of a CPU-second.
pub const POLL_MS: u64 = 60_000;
/// Walk steps per tick. Reused sources and discovery pages spend steps, not parse budget.
const MAX_STEPS: usize = MAX_FILES * 32;
/// Hard bound on cached source results; complete generations also prune it.
const MAX_CACHED_FILES: usize = MAX_ROOTS * MAX_FILES;
#[cfg(test)]
thread_local! {
    /// Test seam: counts parser invocations on the calling thread.
    static PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test seam: counts directory tree enumerations on the calling thread.
    static ENUM_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn note_enumeration() {
    ENUM_CALLS.with(|calls| calls.set(calls.get() + 1));
}
#[cfg(not(test))]
fn note_enumeration() {}

/// Fixed categories only: never format parser errors, paths, IDs or raw titles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SafeReason {
    Configuration,
    Unavailable,
    Denied,
    Unsupported,
    Budget,
    Cancelled,
    Stale,
    MissingCwd,
    NativeUnavailable,
    NativeVersion,
    NativeArchitecture,
}
impl std::fmt::Display for SafeReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Configuration => "Session configuration is unavailable",
            Self::Unavailable => "Session source is unavailable; retry refresh",
            Self::Denied => "Session source is not an approved local path",
            Self::Unsupported => "Session format is not supported",
            Self::Budget => "Session refresh is partial; retry refresh",
            Self::Cancelled => "Session refresh was cancelled",
            Self::Stale => "Session changed; refresh before opening",
            Self::MissingCwd => "Session project directory is unavailable",
            Self::NativeUnavailable => "Configure a supported native agent installation",
            Self::NativeVersion => "Installed agent version does not support this session profile",
            Self::NativeArchitecture => "Native agent architecture is not supported",
        })
    }
}
impl std::error::Error for SafeReason {}
impl From<Diagnostic> for SafeReason {
    fn from(value: Diagnostic) -> Self {
        match value {
            Diagnostic::Budget | Diagnostic::Oversized => Self::Budget,
            Diagnostic::Cancelled => Self::Cancelled,
            Diagnostic::Stale | Diagnostic::IdMismatch => Self::Stale,
            Diagnostic::MissingCwd => Self::MissingCwd,
            Diagnostic::Denied => Self::Denied,
            Diagnostic::Io => Self::Unavailable,
            Diagnostic::Malformed | Diagnostic::Unsupported => Self::Unsupported,
        }
    }
}

/// Paths remain private to the worker, and intentionally have no Debug/Serialize.
pub struct SessionRoot {
    pub agent: Agent,
    pub profile: Profile,
    pub path: PathBuf,
}
pub struct SessionConfig {
    roots: Vec<SessionRoot>,
    codex_titles_path: Option<PathBuf>,
}
#[derive(Deserialize)]
struct CodexTitleRecord {
    id: String,
    thread_name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RootConfig {
    agent: String,
    path: PathBuf,
    #[serde(default)]
    profile: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RootFile {
    roots: Vec<RootConfig>,
}
impl SessionConfig {
    /// Explicit roots replace all discovery defaults, including an empty list.
    pub fn explicit(roots: Vec<SessionRoot>) -> Result<Self, SafeReason> {
        if roots.len() > MAX_ROOTS
            || roots.iter().any(|r| {
                !r.path.is_absolute()
                    || discovery::is_network(&r.path)
                    || r.path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                    || !matches!(
                        (r.agent, r.profile),
                        (Agent::Claude, Profile::ClaudeSdk)
                            | (Agent::Codex, Profile::CodexRollout)
                            | (
                                Agent::OpenCode,
                                Profile::OpenCode1193
                                    | Profile::OpenCodeV2
                                    | Profile::OpenCodeLegacy
                            )
                    )
            })
        {
            return Err(SafeReason::Configuration);
        }
        Ok(Self {
            roots,
            codex_titles_path: None,
        })
    }

    /// `CREWDESK_SESSION_ROOTS` is either a JSON array of root objects or an
    /// absolute local JSON file containing `{"roots":[...]}`. Invalid explicit
    /// configuration fails closed; it never falls back to real agent homes.
    pub fn from_environment() -> Result<Self, SafeReason> {
        if let Some(value) = std::env::var_os("CREWDESK_SESSION_ROOTS") {
            let text = value.to_str().ok_or(SafeReason::Configuration)?;
            let objects: Vec<RootConfig> = if text.trim_start().starts_with('[') {
                if text.len() > LINE_LIMIT {
                    return Err(SafeReason::Configuration);
                }
                serde_json::from_str(text).map_err(|_| SafeReason::Configuration)?
            } else {
                let path = Path::new(text);
                if !discovery::approved_local(path) || !path.is_file() {
                    return Err(SafeReason::Configuration);
                }
                let bytes = bounded_file(path, LINE_LIMIT)?;
                serde_json::from_slice::<RootFile>(&bytes)
                    .map_err(|_| SafeReason::Configuration)?
                    .roots
            };
            let mut roots = Vec::with_capacity(objects.len().min(MAX_ROOTS));
            for object in objects {
                let (agent, profile) = match (object.agent.as_str(), object.profile.as_deref()) {
                    ("claude", None | Some("claude_sdk")) => (Agent::Claude, Profile::ClaudeSdk),
                    ("codex", None | Some("codex_rollout")) => {
                        (Agent::Codex, Profile::CodexRollout)
                    }
                    ("opencode", None | Some("1.19.3")) => (Agent::OpenCode, Profile::OpenCode1193),
                    ("opencode", Some("session_v2")) => (Agent::OpenCode, Profile::OpenCodeV2),
                    ("opencode", Some("legacy")) => (Agent::OpenCode, Profile::OpenCodeLegacy),
                    _ => return Err(SafeReason::Configuration),
                };
                roots.push(SessionRoot {
                    agent,
                    profile,
                    path: object.path,
                });
            }
            return Self::explicit(roots);
        }
        let home = dirs::home_dir().ok_or(SafeReason::Configuration)?;
        let claude = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        let codex = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        let opencode = std::env::var_os("OPENCODE_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".local/share"))
                    .join("opencode")
            });
        let mut config = Self::explicit(vec![
            SessionRoot {
                agent: Agent::Claude,
                profile: Profile::ClaudeSdk,
                path: claude.join("projects"),
            },
            SessionRoot {
                agent: Agent::Codex,
                profile: Profile::CodexRollout,
                path: codex.join("sessions"),
            },
            SessionRoot {
                agent: Agent::OpenCode,
                profile: Profile::OpenCode1193,
                path: opencode,
            },
        ])?;
        config.codex_titles_path = Some(codex.join("session_index.jsonl"));
        Ok(config)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub project: String,
    pub activity: String,
    /// UTC Unix epoch milliseconds of `activity`; `None` when the timestamp is unknown.
    pub activity_at: Option<i64>,
    pub activity_source: ActivitySource,
    pub message_count: Option<u64>,
    /// A candidate is revalidated at activation; this is not agent readiness.
    pub resume_unavailable: Option<SafeReason>,
    pub stale: bool,
    /// `title` is the bilingual generic fallback (or the privacy placeholder); show
    /// the localized generic label instead.
    pub generic_title: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActivitySource {
    RecordTimestamp,
    StoreUpdated,
    Unknown,
}
impl SessionRow {
    /// Search is deliberately restricted to exactly the displayed safe values.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        [&self.title, &self.agent, &self.project, &self.activity]
            .iter()
            .any(|value| value.to_lowercase().contains(&query))
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SafeDiagnostic {
    pub reason: SafeReason,
    pub count: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceStatus {
    pub agent: String,
    pub profile: &'static str,
    pub partial: bool,
    pub reason: Option<SafeReason>,
}
#[derive(Clone, Default)]
pub struct SessionSnapshot {
    pub generation: u64,
    pub rows: Vec<SessionRow>,
    pub partial: bool,
    pub scanning: bool,
    pub changed_ids: Vec<String>,
    pub removed_ids: Vec<String>,
    pub diagnostics: Vec<SafeDiagnostic>,
    pub sources: Vec<SourceStatus>,
}
#[derive(Clone, Copy, Default)]
pub struct RefreshRequest {
    pub force: bool,
    pub privacy: bool,
}
pub struct SystemClock(Instant);
impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}
impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        self.0.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
}
pub struct NeverCancel;
impl Cancel for NeverCancel {
    fn cancelled(&self) -> bool {
        false
    }
}

struct SourceScan {
    cursor: Option<DiscoveryCursor>,
    pending: VecDeque<PathBuf>,
    discovered_files: Vec<PathBuf>,
    discovered_dirs: Vec<(PathBuf, SystemTime)>,
    /// A cached listing still being validated, a bounded chunk per walk step.
    checking: Option<ListingCheck>,
    /// The validated listing this walk reused; restored to the cache on completion.
    reused: Option<CachedListing>,
    /// This walk's listing cannot be cached: too many files, or untracked directories.
    uncacheable: bool,
    done: bool,
    partial: bool,
    /// The walk did not see the whole source (unapproved root, discovery failure or
    /// a partial page), so an unseen row may still exist. A per-file diagnostic
    /// marks the source `partial` but never `incomplete`.
    incomplete: bool,
    /// Paths already requeued once after crossing the tick deadline; a second
    /// over-deadline result is accepted so the generation can complete.
    retried: HashSet<PathBuf>,
    reason: Option<SafeReason>,
}
impl SourceScan {
    fn idle() -> Self {
        Self {
            cursor: None,
            pending: VecDeque::new(),
            discovered_files: Vec::new(),
            discovered_dirs: Vec::new(),
            checking: None,
            reused: None,
            uncacheable: false,
            done: false,
            partial: false,
            incomplete: false,
            retried: HashSet::new(),
            reason: None,
        }
    }
    fn walk(root: &Path) -> Self {
        note_enumeration();
        Self {
            cursor: Some(DiscoveryCursor::new(
                std::slice::from_ref(&root.to_path_buf()),
                5,
                // The whole tree is walked again for every further buffer of files.
                MAX_LISTING_FILES,
            )),
            ..Self::idle()
        }
    }
}

/// A complete walk's directory mtimes and candidate files. Only a walk that
/// finished without any partial result is cached.
struct CachedListing {
    dirs: Vec<(PathBuf, SystemTime)>,
    files: Vec<PathBuf>,
}

struct ListingCheck {
    listing: CachedListing,
    next: usize,
}

enum ListingState {
    Unchanged,
    Changed,
    Pending,
}

/// Directories validated between deadline checks.
const CHECK_CHUNK: usize = 32;
/// Bound on the candidate paths one cached listing holds.
const MAX_LISTING_FILES: usize = MAX_CACHED_FILES;

fn dir_unchanged(dir: &Path, cached: SystemTime) -> bool {
    discovery::approved_local(dir)
        && std::fs::metadata(dir)
            .ok()
            .filter(std::fs::Metadata::is_dir)
            .and_then(|meta| meta.modified().ok())
            == Some(cached)
}

/// Validates the next chunk of cached directories, stopping at the tick deadline.
fn check_listing(check: &mut ListingCheck, deadline: u64, clock: &dyn Clock) -> ListingState {
    for _ in 0..CHECK_CHUNK {
        let Some((dir, cached)) = check.listing.dirs.get(check.next) else {
            break;
        };
        if !dir_unchanged(dir, *cached) {
            return ListingState::Changed;
        }
        check.next += 1;
        if clock.now_ms() >= deadline {
            break;
        }
    }
    if check.next >= check.listing.dirs.len() {
        ListingState::Unchanged
    } else {
        ListingState::Pending
    }
}

/// Explicit server activation helper; ordinary CLI startup must not call it.
/// Bounded retries cannot guarantee discovery of an arbitrarily large store.
pub fn prepare_default(key: &str) -> Result<NativeResumePlan, SafeReason> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SafeReason::Stale);
    }
    let mut service = SessionService::new(SessionConfig::from_environment()?);
    let clock = SystemClock::default();
    for _ in 0..40 {
        let snapshot = service.refresh(
            RefreshRequest {
                force: true,
                privacy: true,
            },
            &clock,
            &NeverCancel,
        );
        if snapshot.rows.iter().any(|row| row.id == key) {
            return service.prepare_resume(key, &clock, &NeverCancel);
        }
        if !snapshot.scanning {
            return Err(SafeReason::Stale);
        }
        if clock.now_ms() >= 10_000 {
            return Err(SafeReason::Budget);
        }
    }
    Err(SafeReason::Budget)
}
