//! On-demand, in-memory recent sessions. Loading this module performs no I/O.
//! Run `refresh` on a worker. Only explicit activation calls native resolution;
//! this module never starts an agent, creates a pane, or persists display data.
use crewdesk_sessions::{
    self as core, Agent, Budget, Cancel, Clock, Completeness, Diagnostic, Entry, Profile,
    SessionKey,
    discovery::{self, DiscoveryCursor},
};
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
                MAX_FILES,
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

pub struct SessionService {
    config: SessionConfig,
    codex_titles: HashMap<String, String>,
    resolver: Box<dyn NativeResolver>,
    scans: Vec<SourceScan>,
    entries: Vec<Entry>,
    seen: HashMap<SessionKey, u64>,
    availability: HashMap<SessionKey, Option<SafeReason>>,
    owners: HashMap<SessionKey, Owner>,
    files: HashMap<(usize, PathBuf), CachedFile>,
    listings: HashMap<usize, CachedListing>,
    /// Sources whose visit in this generation failed transiently (cancelled, stale,
    /// unreadable or out of budget); their unseen rows are retained.
    transient: HashSet<(usize, PathBuf)>,
    generation: u64,
    next_source: usize,
    last_tick: Option<u64>,
    last_completed: Option<u64>,
    scanning: bool,
    partial: bool,
    diagnostics: Vec<SafeDiagnostic>,
    previous: Vec<SessionRow>,
}
impl SessionService {
    /// Inert: even filesystem/native installation discovery is delayed.
    pub fn new(config: SessionConfig) -> Self {
        Self::with_resolver(config, Box::new(InstalledNativeResolver::default()))
    }
    pub fn with_resolver(config: SessionConfig, resolver: Box<dyn NativeResolver>) -> Self {
        Self {
            config,
            codex_titles: HashMap::new(),
            resolver,
            scans: Vec::new(),
            entries: Vec::new(),
            seen: HashMap::new(),
            availability: HashMap::new(),
            owners: HashMap::new(),
            files: HashMap::new(),
            listings: HashMap::new(),
            transient: HashSet::new(),
            generation: 0,
            next_source: 0,
            last_tick: None,
            last_completed: None,
            scanning: false,
            partial: false,
            diagnostics: Vec::new(),
            previous: Vec::new(),
        }
    }
    fn record(&mut self, reason: SafeReason) {
        self.partial = true;
        if let Some(item) = self.diagnostics.iter_mut().find(|d| d.reason == reason) {
            item.count = item.count.saturating_add(1);
        } else {
            self.diagnostics.push(SafeDiagnostic { reason, count: 1 });
        }
    }
    pub fn snapshot(&self, privacy: bool) -> SessionSnapshot {
        let rows = self
            .entries
            .iter()
            .take(MAX_ROWS)
            .map(|entry| {
                let id = opaque_key(entry);
                let title = self
                    .owners
                    .get(&entry.key)
                    .filter(|_| entry.agent == Agent::Codex)
                    .and_then(|owner| filename_id(entry.agent, &owner.path))
                    .and_then(|id| self.codex_titles.get(&id))
                    .filter(|title| title.as_str() != core::GENERIC_TITLE)
                    .unwrap_or(&entry.title);
                SessionRow {
                    stale: self.seen.get(&entry.key) != Some(&self.generation),
                    id,
                    generic_title: privacy || title == core::GENERIC_TITLE,
                    title: if privacy {
                        core::GENERIC_TITLE.into()
                    } else {
                        title.clone()
                    },
                    agent: agent_label(entry.agent).into(),
                    project: if privacy {
                        "Project".into()
                    } else {
                        core::safe_title(
                            entry
                                .cwd
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str()),
                            false,
                        )
                    },
                    activity: entry.activity.clone().unwrap_or_default(),
                    activity_at: entry.activity_epoch_ms(),
                    activity_source: if entry.activity.is_none() {
                        ActivitySource::Unknown
                    } else if entry.agent == Agent::OpenCode {
                        ActivitySource::StoreUpdated
                    } else {
                        ActivitySource::RecordTimestamp
                    },
                    message_count: entry.message_count,
                    resume_unavailable: self.availability.get(&entry.key).copied().flatten(),
                }
            })
            .collect();
        let sources = self
            .config
            .roots
            .iter()
            .enumerate()
            .map(|(i, root)| SourceStatus {
                agent: agent_label(root.agent).into(),
                profile: profile_label(root.profile),
                partial: self.scans.get(i).is_none_or(|s| s.partial || !s.done),
                reason: self.scans.get(i).and_then(|s| s.reason),
            })
            .collect();
        SessionSnapshot {
            generation: self.generation,
            rows,
            sources,
            partial: self.partial || self.scanning,
            scanning: self.scanning,
            diagnostics: self.diagnostics.clone(),
            ..Default::default()
        }
    }
    /// Serialized mutable access coalesces refresh triggers. Each source gets at
    /// most 64 discovery records before rotation; candidate parsing also rotates.
    /// A source whose `(len, modified)` is unchanged is re-applied from cache and
    /// spends no parse budget.
    /// The deadline is cooperative, not a claim about arbitrary OS I/O latency.
    pub fn refresh(
        &mut self,
        request: RefreshRequest,
        clock: &dyn Clock,
        cancel: &dyn Cancel,
    ) -> SessionSnapshot {
        let now = clock.now_ms();
        let due = request.force
            || if self.scanning {
                self.last_tick
                    .is_none_or(|last| now.saturating_sub(last) >= BURST_MS)
            } else {
                self.last_completed
                    .is_none_or(|last| now.saturating_sub(last) >= POLL_MS)
            };
        if due {
            self.last_tick = Some(now);
            if !self.scanning {
                // Names only enrich verified rollout entries. Explicit source roots
                // never implicitly read a sibling index or the user's real home.
                self.codex_titles.clear();
                if let Some(path) = self.config.codex_titles_path.as_ref()
                    && discovery::approved_local(path)
                    && let Ok(bytes) = bounded_tail(path, MAX_BYTES)
                {
                    // The index is append-only: read its newest lines first and keep
                    // the first name seen per id, so the latest rename wins even when
                    // the deadline stops the loop early.
                    let lines = bytes
                        .split(|b| *b == b'\n')
                        .rev()
                        .filter(|line| !line.is_empty())
                        .take(MAX_RECORDS);
                    for line in lines {
                        if cancel.cancelled() || clock.now_ms() >= now.saturating_add(TICK_MS) {
                            break;
                        }
                        if line.len() <= LINE_LIMIT
                            && let Ok(record) = serde_json::from_slice::<CodexTitleRecord>(line)
                            && core::valid_id(Agent::Codex, &record.id)
                        {
                            self.codex_titles.entry(record.id).or_insert_with(|| {
                                core::safe_title(Some(&record.thread_name), false)
                            });
                        }
                    }
                }
                self.generation = self.generation.saturating_add(1);
                self.partial = false;
                self.diagnostics.clear();
                self.scans.clear();
                self.transient.clear();
                for (i, root) in self.config.roots.iter().enumerate() {
                    // A walk that starts from a cached listing owns it until completion.
                    let cached = self.listings.remove(&i).filter(|l| !l.dirs.is_empty());
                    if !discovery::approved_local(&root.path) {
                        self.scans.push(SourceScan {
                            done: true,
                            partial: true,
                            incomplete: true,
                            reason: Some(if root.path.exists() {
                                SafeReason::Denied
                            } else {
                                SafeReason::Unavailable
                            }),
                            ..SourceScan::idle()
                        });
                    } else if root.path.is_file() {
                        self.scans.push(SourceScan {
                            pending: VecDeque::from([root.path.clone()]),
                            ..SourceScan::idle()
                        });
                    } else if let Some(listing) = cached {
                        self.scans.push(SourceScan {
                            checking: Some(ListingCheck { listing, next: 0 }),
                            ..SourceScan::idle()
                        });
                    } else {
                        self.scans.push(SourceScan::walk(&root.path));
                    }
                }
                let unavailable: Vec<_> = self.scans.iter().filter_map(|s| s.reason).collect();
                for reason in unavailable {
                    self.record(reason);
                }
                self.scanning = true;
            }
            let tick_deadline = now.saturating_add(TICK_MS);
            let mut parses = 0;
            for _ in 0..MAX_STEPS {
                if parses >= MAX_FILES || self.scans.is_empty() || self.scans.iter().all(|s| s.done)
                {
                    break;
                }
                if clock.now_ms() >= tick_deadline {
                    break;
                }
                if cancel.cancelled() {
                    self.record(Diagnostic::Cancelled.into());
                    break;
                }
                let index = self.next_source % self.scans.len();
                self.next_source = (index + 1) % self.scans.len();
                if self.scans[index].done {
                    continue;
                }
                if let Some(check) = self.scans[index].checking.as_mut() {
                    match check_listing(check, tick_deadline, clock) {
                        ListingState::Pending => continue,
                        ListingState::Unchanged => {
                            let scan = &mut self.scans[index];
                            if let Some(check) = scan.checking.take() {
                                scan.pending = check.listing.files.iter().cloned().collect();
                                scan.reused = Some(check.listing);
                            }
                        }
                        ListingState::Changed => {
                            let root = self.config.roots[index].path.clone();
                            self.scans[index] = SourceScan::walk(&root);
                        }
                    }
                }
                if self.scans[index].pending.is_empty()
                    && let Some(cursor) = self.scans[index].cursor.as_mut()
                {
                    let mut quantum = Budget {
                        bytes_left: MAX_BYTES,
                        records_left: 64,
                        line_limit: LINE_LIMIT,
                        deadline_ms: tick_deadline,
                        clock,
                        cancel,
                    };
                    let page = cursor.next_page(&mut quantum, 1);
                    for reason in page.diagnostics {
                        // Quantum exhaustion is normal continuation, not a source failure.
                        if reason != Diagnostic::Budget || !page.has_more {
                            self.scans[index].partial = true;
                            self.scans[index].incomplete = true;
                            self.scans[index].uncacheable = true;
                            self.scans[index].reason = Some(reason.into());
                            self.record(reason.into());
                        }
                    }
                    if page.completeness == Completeness::Partial && !page.has_more {
                        self.partial = true;
                        self.scans[index].partial = true;
                        self.scans[index].incomplete = true;
                        self.scans[index].uncacheable = true;
                    }
                    let candidate_paths: Vec<PathBuf> = page
                        .candidates
                        .into_iter()
                        .map(|c| c.path().to_owned())
                        .collect();
                    let scan = &mut self.scans[index];
                    if !scan.uncacheable {
                        if scan.discovered_files.len() + candidate_paths.len() > MAX_LISTING_FILES {
                            scan.uncacheable = true;
                            scan.discovered_files = Vec::new();
                        } else {
                            scan.discovered_files
                                .extend(candidate_paths.iter().cloned());
                        }
                    }
                    scan.pending.extend(candidate_paths);
                    if !page.has_more
                        && let Some(cursor) = scan.cursor.take()
                    {
                        match cursor.into_visited_dirs() {
                            Some(dirs) => scan.discovered_dirs = dirs,
                            None => scan.uncacheable = true,
                        }
                    }
                }
                if let Some(path) = self.scans[index].pending.pop_front() {
                    let mut file_budget = Budget {
                        bytes_left: MAX_BYTES,
                        records_left: MAX_RECORDS,
                        line_limit: LINE_LIMIT,
                        deadline_ms: tick_deadline,
                        clock,
                        cancel,
                    };
                    let key = (index, path.clone());
                    if self.visit(index, path.clone(), &mut file_budget, clock) {
                        parses += 1;
                        // Retry a deadline-cut parse once with a fresh tick; a file
                        // that always outlasts a tick must not stall the generation.
                        if clock.now_ms() >= tick_deadline
                            && !self.files.contains_key(&key)
                            && self.scans[index].retried.insert(path.clone())
                        {
                            self.scans[index].pending.push_front(path);
                        }
                    }
                }
                let scan = &mut self.scans[index];
                scan.done =
                    scan.cursor.is_none() && scan.pending.is_empty() && scan.checking.is_none();
            }
            if self.scans.iter().all(|s| s.done) {
                // Only a complete walk may remove unseen entries. An incomplete walk,
                // or a transient failure of the owning file, retains them with
                // stale=true, and activation rechecks the source. A per-file
                // diagnostic elsewhere in the source does not block pruning.
                self.entries.retain(|e| {
                    self.seen.get(&e.key) == Some(&self.generation)
                        || self.owners.get(&e.key).is_none_or(|o| {
                            self.scans[o.source].incomplete
                                || self.transient.contains(&(o.source, o.path.clone()))
                        })
                });
                self.prune();
                // Cache only paths that the last complete generation still reached.
                self.files
                    .retain(|_, cached| cached.visited == self.generation);
                // Cache a listing only from a traversal that saw the whole tree: a walk
                // stopped by the depth limit, an unreadable directory or a discovery
                // diagnostic must re-walk. A malformed session file makes the source
                // partial but says nothing about the tree, so it does not block caching.
                for (index, scan) in self.scans.iter_mut().enumerate() {
                    let listing = match scan.reused.take() {
                        Some(listing) => Some(listing),
                        None if !scan.uncacheable && !scan.discovered_dirs.is_empty() => {
                            Some(CachedListing {
                                dirs: std::mem::take(&mut scan.discovered_dirs),
                                files: std::mem::take(&mut scan.discovered_files),
                            })
                        }
                        None => None,
                    };
                    match listing {
                        Some(listing) => self.listings.insert(index, listing),
                        None => self.listings.remove(&index),
                    };
                }
                self.scanning = false;
                self.last_completed = Some(now);
            }
        }
        let mut snapshot = self.snapshot(request.privacy);
        snapshot.changed_ids = snapshot
            .rows
            .iter()
            .filter(|row| self.previous.iter().find(|old| old.id == row.id) != Some(*row))
            .map(|r| r.id.clone())
            .collect();
        snapshot.removed_ids = self
            .previous
            .iter()
            .filter(|old| !snapshot.rows.iter().any(|row| row.id == old.id))
            .map(|r| r.id.clone())
            .collect();
        self.previous = snapshot.rows.clone();
        snapshot
    }
    pub fn prepare_resume(
        &self,
        key: &str,
        clock: &dyn Clock,
        cancel: &dyn Cancel,
    ) -> Result<NativeResumePlan, SafeReason> {
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(SafeReason::Stale);
        }
        let entry = self
            .entries
            .iter()
            .find(|entry| opaque_key(entry) == key)
            .ok_or(SafeReason::Stale)?;
        let native = self.resolver.resolve(entry.agent, entry.profile)?;
        let mut budget = Budget {
            bytes_left: MAX_BYTES,
            records_left: MAX_RECORDS,
            line_limit: LINE_LIMIT,
            deadline_ms: clock.now_ms().saturating_add(TICK_MS),
            clock,
            cancel,
        };
        let spec = core::prepare_resume(
            entry,
            &core::ResumeEvidence {
                source_unchanged: true,
                installed_profile: native.profile,
                native_executable_verified: true,
            },
            &mut budget,
        )
        .map_err(SafeReason::from)?;
        Ok(NativeResumePlan {
            program: native.program,
            args: spec.args,
            cwd: spec.cwd,
        })
    }
}

impl SessionService {
    /// Records one source-level diagnostic exactly as a fresh parse does.
    fn report(&mut self, index: usize, reason: Diagnostic) {
        self.scans[index].partial = true;
        self.scans[index].reason = Some(reason.into());
        self.record(reason.into());
    }

    /// Visits one discovered source. Returns true only when the parser actually ran.
    fn visit(
        &mut self,
        index: usize,
        path: PathBuf,
        budget: &mut Budget<'_>,
        clock: &dyn Clock,
    ) -> bool {
        let key = (index, path);
        let identity = std::fs::metadata(&key.1)
            .ok()
            .and_then(|m| m.modified().ok().map(|t| (m.len(), t)));
        if let Some(identity) = identity
            && self.reuse(&key, identity)
        {
            return false;
        }
        self.files.remove(&key);
        // A budget cut is a property of the file only when this visit started with a
        // whole tick budget and ended before the deadline; otherwise it depends on
        // what earlier sources in the same tick consumed.
        let full_tick = budget.bytes_left >= MAX_BYTES;
        let parsed = parse_source(&self.config.roots[index], &key.1, budget, clock);
        let full_tick = full_tick && clock.now_ms() < budget.deadline_ms;
        for reason in &parsed.errors {
            self.report(index, *reason);
        }
        if parsed.errors.iter().any(transient_failure) {
            self.transient.insert(key.clone());
        }
        if let Some((len, modified)) = identity
            && parsed.reusable
            && cacheable(&parsed.errors, len, full_tick)
            && self.files.len() < MAX_CACHED_FILES
        {
            let cached = CachedFile {
                len,
                modified,
                entries: parsed.entries.clone(),
                diagnostics: parsed.errors.clone(),
                visited: self.generation,
            };
            self.files.insert(key.clone(), cached);
        }
        self.apply_entries(index, &key.1, parsed.entries);
        true
    }

    /// Re-applies an unchanged source's cached result through the same bookkeeping
    /// as a fresh parse. Returns false when the caller must parse the source.
    fn reuse(&mut self, key: &(usize, PathBuf), identity: (u64, SystemTime)) -> bool {
        let (entries, diagnostics) = {
            let Some(cached) = self.files.get(key) else {
                return false;
            };
            if (cached.len, cached.modified) != identity {
                return false;
            }
            (cached.entries.clone(), cached.diagnostics.clone())
        };
        if diagnostics.iter().any(transient_failure) {
            self.transient.insert(key.clone());
        }
        for reason in diagnostics {
            self.report(key.0, reason);
        }
        if entries.is_empty() {
            if let Some(cached) = self.files.get_mut(key) {
                cached.visited = self.generation;
            }
            return true;
        }
        let all_present_and_owned = entries.iter().all(|e| {
            self.owners
                .get(&e.key)
                .is_some_and(|owner| owner.source == key.0 && owner.path == key.1)
                && self.entries.iter().any(|existing| existing.key == e.key)
        });
        if all_present_and_owned {
            for entry in &entries {
                self.availability.insert(entry.key, availability_for(entry));
                self.seen.insert(entry.key, self.generation);
            }
            self.settle();
        } else {
            self.apply_entries(key.0, &key.1, entries);
        }
        if let Some(cached) = self.files.get_mut(key) {
            cached.visited = self.generation;
        }
        true
    }

    /// Applies a freshly parsed source: a same-key row is replaced, then rows are re-sorted.
    fn apply_entries(&mut self, index: usize, path: &Path, entries: Vec<Entry>) {
        for entry in entries {
            let key = entry.key;
            if let Some(old) = self.entries.iter().position(|e| e.key == key) {
                self.entries.remove(old);
            }
            self.availability.insert(key, availability_for(&entry));
            self.owners.insert(
                key,
                Owner {
                    source: index,
                    path: path.to_owned(),
                },
            );
            self.seen.insert(key, self.generation);
            self.entries.push(entry);
        }
        core::sort_entries(&mut self.entries);
        self.settle();
    }

    /// Keeps at most MAX_ROWS current and MAX_ROWS stale rows in sorted order.
    /// Rows are sorted whenever they change, so a trim needs no re-sort.
    fn settle(&mut self) {
        if self.entries.len() <= MAX_ROWS {
            return;
        }
        // Keep the new generation's top rows separately from stale display rows:
        // a deleted recent row must not evict an older valid candidate before final
        // removal can run.
        let mut current = 0;
        let mut stale = 0;
        self.entries.retain(|entry| {
            let count = if self.seen.get(&entry.key) == Some(&self.generation) {
                &mut current
            } else {
                &mut stale
            };
            *count += 1;
            *count <= MAX_ROWS
        });
        if current > MAX_ROWS {
            self.record(SafeReason::Budget);
        }
        self.prune();
    }

    /// Side tables never outlive their entries.
    fn prune(&mut self) {
        let live: HashSet<SessionKey> = self.entries.iter().map(|e| e.key).collect();
        self.seen.retain(|key, _| live.contains(key));
        self.availability.retain(|key, _| live.contains(key));
        self.owners.retain(|key, _| live.contains(key));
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

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// Short relative label for an activity instant. Minutes and hours use elapsed time.
/// Day-level labels and the older calendar date use UTC day boundaries, because this
/// pure function has no local timezone. Future instants read as "just now".
pub fn relative_activity(at_ms: i64, now_ms: i64, zh: bool) -> String {
    let elapsed = now_ms.saturating_sub(at_ms);
    activity_label(elapsed, at_ms, now_ms, zh)
}

/// Elapsed time is UTC; calendar values may use the local timezone for dates.
fn activity_label(elapsed: i64, at_ms: i64, now_ms: i64, zh: bool) -> String {
    if elapsed < MINUTE_MS {
        return String::from(if zh { "剛剛" } else { "just now" });
    }
    if elapsed < HOUR_MS {
        let minutes = elapsed / MINUTE_MS;
        return if zh {
            format!("{minutes} 分鐘前")
        } else {
            format!("{minutes} min ago")
        };
    }
    if elapsed < DAY_MS {
        let hours = elapsed / HOUR_MS;
        return if zh {
            format!("{hours} 小時前")
        } else {
            format!("{hours} h ago")
        };
    }
    let days = now_ms.div_euclid(DAY_MS) - at_ms.div_euclid(DAY_MS);
    match days {
        1 => String::from(if zh { "昨天" } else { "yesterday" }),
        2..=6 => {
            if zh {
                format!("{days} 天前")
            } else {
                format!("{days} days ago")
            }
        }
        _ => {
            let (year, month, day) = civil_from_days(at_ms.div_euclid(DAY_MS));
            format!("{year:04}-{month:02}-{day:02}")
        }
    }
}

/// Convert an epoch instant for local calendar display; keep elapsed durations UTC.
fn local_calendar_ms(at_ms: i64) -> Option<i64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        };
        let ticks =
            u64::try_from(at_ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?).ok()?;
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = FILETIME::default();
        let mut utc_system = SYSTEMTIME::default();
        let mut local_system = SYSTEMTIME::default();
        // Both pointers reference live, initialized values for the duration of the call.
        if unsafe { FileTimeToSystemTime(&utc, &mut utc_system) } == 0
            || unsafe {
                SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_system, &mut local_system)
            } == 0
            || unsafe { SystemTimeToFileTime(&local_system, &mut local) } == 0
        {
            return None;
        }
        let ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
        i64::try_from(ticks / 10_000)
            .ok()?
            .checked_sub(11_644_473_600_000)
    }
    #[cfg(unix)]
    {
        let seconds = libc::time_t::try_from(at_ms.div_euclid(1000)).ok()?;
        let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
        // localtime_r initializes the output on success and retains no pointers.
        if unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) }.is_null() {
            return None;
        }
        let local = unsafe { local.assume_init() };
        at_ms.checked_add(local.tm_gmtoff.checked_mul(1000)?)
    }
}

pub fn relative_activity_local(at_ms: i64, now_ms: i64, zh: bool) -> String {
    let elapsed = now_ms.saturating_sub(at_ms);
    if elapsed < DAY_MS {
        return relative_activity(at_ms, now_ms, zh);
    }
    match (local_calendar_ms(at_ms), local_calendar_ms(now_ms)) {
        (Some(at), Some(now)) => activity_label(elapsed, at, now, zh),
        _ => relative_activity(at_ms, now_ms, zh),
    }
}

pub fn local_activity_timestamp(at_ms: i64) -> Option<String> {
    let local = local_calendar_ms(at_ms)?;
    let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
    let seconds = local.rem_euclid(DAY_MS) / 1000;
    Some(format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    ))
}

/// Inverse of days-from-civil (H. Hinnant's algorithm): days since 1970-01-01 to (year, month, day).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn agent_label(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude",
        Agent::Codex => "Codex",
        Agent::OpenCode => "OpenCode",
    }
}
fn profile_label(profile: Profile) -> &'static str {
    match profile {
        Profile::ClaudeSdk => "claude_sdk",
        Profile::CodexRollout => "codex_rollout",
        Profile::OpenCode1193 => "1.19.3",
        Profile::OpenCodeV2 => "session_v2",
        Profile::OpenCodeLegacy => "legacy",
    }
}
fn opaque_key(entry: &Entry) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in entry.key.bytes() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
fn filename_id(agent: Agent, path: &Path) -> Option<String> {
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
struct CachedFile {
    len: u64,
    modified: SystemTime,
    entries: Vec<Entry>,
    diagnostics: Vec<Diagnostic>,
    /// Generation that last reached this path; complete generations prune older ones.
    visited: u64,
}

/// The source whose most recent parse produced a row with this key.
struct Owner {
    source: usize,
    path: PathBuf,
}

/// Output of one source visit, before it is applied to the service.
struct Parsed {
    entries: Vec<Entry>,
    errors: Vec<Diagnostic>,
    /// False for SQLite sources, which are never cached.
    reusable: bool,
}

/// A cached result may persist only when a fresh parse of the same bytes must agree.
/// Transient failures never persist. A budget cut persists only for a source larger
/// than one whole tick budget, parsed with a whole budget: its bounded prefix is then
/// the designed partial result rather than a function of the tick's leftovers.
fn cacheable(diagnostics: &[Diagnostic], len: u64, full_tick: bool) -> bool {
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
fn transient_failure(reason: &Diagnostic) -> bool {
    matches!(
        reason,
        Diagnostic::Cancelled | Diagnostic::Stale | Diagnostic::Io | Diagnostic::Budget
    )
}

/// A row whose project directory is missing or unapproved cannot be resumed.
fn availability_for(entry: &Entry) -> Option<SafeReason> {
    let cwd_ok = entry
        .cwd
        .as_ref()
        .is_some_and(|p| discovery::approved_local(p) && p.is_dir());
    (!cwd_ok).then_some(SafeReason::MissingCwd)
}

fn file_root(root: &SessionRoot) -> &Path {
    if root.path.is_file() {
        root.path.parent().unwrap_or(&root.path)
    } else {
        &root.path
    }
}

fn store_key(root: &SessionRoot) -> Vec<u8> {
    // Table profiles are distinct stores even inside one DB;
    // never merge session/session_v2 solely on a shared ID.
    let mut store = root.path.as_os_str().as_encoded_bytes().to_vec();
    store.push(0);
    store.extend_from_slice(profile_label(root.profile).as_bytes());
    store
}

fn parse_source(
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

fn parse_opencode(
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
fn note_parse() {
    PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
}
#[cfg(not(test))]
fn note_parse() {}

/// Deliberately no Debug/Serialize: OS argv/cwd contain private identifiers.
pub struct NativeResumePlan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
}
pub struct VerifiedNative {
    pub program: PathBuf,
    pub profile: Profile,
}
/// Injection boundary for synthetic native fixtures; implementations own trust
/// verification. Production uses the fixed layouts below, never a session path.
pub trait NativeResolver: Send + Sync {
    fn resolve(&self, agent: Agent, profile: Profile) -> Result<VerifiedNative, SafeReason>;
}
#[derive(Clone, Copy)]
pub enum NativeArchitecture {
    X64,
    Arm64,
}
impl NativeArchitecture {
    fn machine(self) -> u16 {
        match self {
            Self::X64 => 0x8664,
            Self::Arm64 => 0xaa64,
        }
    }
}
/// An explicit installation allowlist. Direct candidates need native PE version
/// resources; npm roots must be the active package, never a backup scan root.
pub struct InstalledNativeResolver {
    pub direct: Vec<(Agent, PathBuf)>,
    pub npm_bins: Vec<PathBuf>,
    pub architecture: NativeArchitecture,
    discover_environment: bool,
}
impl Default for InstalledNativeResolver {
    fn default() -> Self {
        Self {
            direct: Vec::new(),
            npm_bins: Vec::new(),
            architecture: if cfg!(target_arch = "aarch64") {
                NativeArchitecture::Arm64
            } else {
                NativeArchitecture::X64
            },
            discover_environment: true,
        }
    }
}
impl InstalledNativeResolver {
    pub fn explicit(
        direct: Vec<(Agent, PathBuf)>,
        npm_bins: Vec<PathBuf>,
        architecture: NativeArchitecture,
    ) -> Self {
        Self {
            direct,
            npm_bins,
            architecture,
            discover_environment: false,
        }
    }
}
impl NativeResolver for InstalledNativeResolver {
    fn resolve(&self, agent: Agent, profile: Profile) -> Result<VerifiedNative, SafeReason> {
        let mut direct = self.direct.clone();
        let mut bins = self.npm_bins.clone();
        if self.discover_environment {
            // This explicit fixture/configuration boundary replaces both direct
            // discovery and PATH probing. Invalid configuration never falls back.
            if let Some(value) = std::env::var_os("CREWDESK_NATIVE_NPM_BINS") {
                let text = value.to_str().ok_or(SafeReason::Configuration)?;
                if text.len() > LINE_LIMIT {
                    return Err(SafeReason::Configuration);
                }
                let bins: Vec<PathBuf> =
                    serde_json::from_str(text).map_err(|_| SafeReason::Configuration)?;
                if bins.len() > 64
                    || bins
                        .iter()
                        .any(|p| !discovery::approved_local(p) || !p.is_dir() || backup_path(p))
                {
                    return Err(SafeReason::Configuration);
                }
                return Self::explicit(Vec::new(), bins, self.architecture).resolve(agent, profile);
            }
            if let Some(home) = dirs::home_dir() {
                direct.push((Agent::Claude, home.join(".local/bin/claude.exe")));
            }
            if let Some(value) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&value)
                    .take(MAX_NATIVE_CANDIDATES)
                    .filter(|p| p.is_absolute())
                {
                    direct.push((
                        agent,
                        dir.join(format!("{}.exe", agent_label(agent).to_ascii_lowercase())),
                    ));
                    bins.push(dir);
                }
            }
        }
        let mut failure = SafeReason::NativeUnavailable;
        for (candidate_agent, path) in direct.into_iter().take(MAX_NATIVE_CANDIDATES) {
            if candidate_agent != agent || !path.is_file() {
                continue;
            }
            let result = (|| {
                let native = verify_pe(&path, self.architecture, None)?;
                let version = pe_version(&native, agent)?;
                if !compatible(agent, profile, &version) {
                    return Err(SafeReason::NativeVersion);
                }
                Ok(VerifiedNative {
                    program: native,
                    profile,
                })
            })();
            match result {
                Ok(native) => return Ok(native),
                Err(reason) => failure = reason,
            }
        }
        for bin in bins.into_iter().take(MAX_NATIVE_CANDIDATES) {
            match resolve_npm(&bin, agent, profile, self.architecture) {
                Ok(native) => return Ok(native),
                Err(SafeReason::NativeUnavailable) => (),
                Err(reason) => failure = reason,
            }
        }
        Err(failure)
    }
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    #[serde(default)]
    os: Vec<String>,
    #[serde(default)]
    cpu: Vec<String>,
    #[serde(default, rename = "optionalDependencies")]
    optional: HashMap<String, String>,
}
fn bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, SafeReason> {
    let file = File::open(path).map_err(|_| SafeReason::Unavailable)?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err(SafeReason::Budget);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SafeReason::Unavailable)?;
    if bytes.len() > limit {
        return Err(SafeReason::Budget);
    }
    Ok(bytes)
}
/// Reads at most the last `limit` bytes of a regular file, starting at a line
/// boundary: when the file is longer, the cut first line is discarded.
fn bounded_tail(path: &Path, limit: usize) -> Result<Vec<u8>, SafeReason> {
    let mut file = File::open(path).map_err(|_| SafeReason::Unavailable)?;
    let len = file
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)
        .ok_or(SafeReason::Budget)?
        .len();
    let skip = len.saturating_sub(limit as u64);
    // Start one byte early so a cut that lands exactly on a line start keeps that line.
    let start = skip.saturating_sub(1);
    file.seek(SeekFrom::Start(start))
        .map_err(|_| SafeReason::Unavailable)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + u64::from(skip > 0))
        .read_to_end(&mut bytes)
        .map_err(|_| SafeReason::Unavailable)?;
    if skip > 0 {
        let first = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |n| n + 1);
        bytes.drain(..first);
    }
    Ok(bytes)
}
fn package(path: &Path, name: &str) -> Result<Package, SafeReason> {
    let metadata = path.join("package.json");
    if !discovery::approved_local(&metadata) {
        return Err(SafeReason::NativeUnavailable);
    }
    let parsed: Package = serde_json::from_slice(&bounded_file(&metadata, LINE_LIMIT)?)
        .map_err(|_| SafeReason::NativeVersion)?;
    if parsed.name != name || parsed.version.len() > 64 {
        return Err(SafeReason::NativeVersion);
    }
    Ok(parsed)
}
fn compatible(agent: Agent, profile: Profile, version: &str) -> bool {
    // Windows PE FileVersion uses a fourth, zero revision component.
    let version = version
        .strip_suffix(".0")
        .filter(|v| semver(v))
        .unwrap_or(version);
    match (agent, profile) {
        (Agent::Claude, Profile::ClaudeSdk) => version.starts_with("2.") && semver(version),
        (Agent::Codex, Profile::CodexRollout) => {
            matches!(version, "0.166.0" | "0.167.0" | "0.167.1" | "0.168.0")
        }
        (Agent::OpenCode, Profile::OpenCode1193) => version == "1.19.3",
        (Agent::OpenCode, Profile::OpenCodeV2) => version == "dev",
        _ => false,
    }
}
fn semver(version: &str) -> bool {
    let mut count = 0;
    for part in version.split('.') {
        if part.is_empty() || part.len() > 10 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }
    count == 3
}
fn resolve_npm(
    bin: &Path,
    agent: Agent,
    profile: Profile,
    arch: NativeArchitecture,
) -> Result<VerifiedNative, SafeReason> {
    if !discovery::approved_local(bin) || backup_path(bin) {
        return Err(SafeReason::NativeUnavailable);
    }
    // Only fixed active roots adjacent to PATH shims. No wrappers are read.
    let (root, name) = match agent {
        Agent::Codex => (bin.join("node_modules/@openai/codex"), "@openai/codex"),
        Agent::OpenCode => (bin.join("node_modules/opencode-ai"), "opencode-ai"),
        Agent::Claude => return Err(SafeReason::NativeUnavailable),
    };
    let parent = package(&root, name)?;
    if !compatible(agent, profile, &parent.version) {
        return Err(SafeReason::NativeVersion);
    }
    // These are the reviewed Windows-x64 package profiles. Arm64 is explicit
    // unavailable until an architecture-specific package contract is approved.
    if !matches!(arch, NativeArchitecture::X64) {
        return Err(SafeReason::NativeArchitecture);
    }
    let (dependency, relative) = match agent {
        Agent::Codex => (
            "@openai/codex-win32-x64",
            "vendor/x86_64-pc-windows-msvc/bin/codex.exe",
        ),
        Agent::OpenCode => ("opencode-windows-x64", "bin/opencode.exe"),
        Agent::Claude => return Err(SafeReason::NativeUnavailable),
    };
    let alias = format!("npm:@openai/codex@{}-win32-x64", parent.version);
    let dependency_version = parent
        .optional
        .get(dependency)
        .ok_or(SafeReason::NativeVersion)?;
    let alias_install = agent == Agent::Codex && dependency_version == &alias;
    if dependency_version != &parent.version && !alias_install {
        return Err(SafeReason::NativeVersion);
    }
    for platform in [
        root.join("node_modules").join(dependency),
        bin.join("node_modules").join(dependency),
    ] {
        if !platform.exists() {
            continue;
        }
        let metadata = package(
            &platform,
            if alias_install {
                "@openai/codex"
            } else {
                dependency
            },
        )?;
        let expected_version = if alias_install {
            format!("{}-win32-x64", parent.version)
        } else {
            parent.version.clone()
        };
        if metadata.version != expected_version
            || metadata.os != ["win32"]
            || metadata.cpu != ["x64"]
        {
            return Err(SafeReason::NativeVersion);
        }
        let program = verify_pe(&platform.join(relative), arch, Some(&platform))?;
        return Ok(VerifiedNative { program, profile });
    }
    let program = verify_pe(&root.join(relative), arch, Some(&root))?;
    Ok(VerifiedNative { program, profile })
}

fn verify_pe(
    path: &Path,
    arch: NativeArchitecture,
    contained: Option<&Path>,
) -> Result<PathBuf, SafeReason> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || !discovery::approved_local(path)
        || backup_path(path)
    {
        return Err(SafeReason::NativeUnavailable);
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| SafeReason::NativeUnavailable)?;
    if let Some(root) = contained {
        let root = std::fs::canonicalize(root).map_err(|_| SafeReason::NativeUnavailable)?;
        if !canonical.starts_with(root) {
            return Err(SafeReason::Denied);
        }
    }
    let mut file = File::open(&canonical).map_err(|_| SafeReason::NativeUnavailable)?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if &dos[..2] != b"MZ" {
        return Err(SafeReason::NativeUnavailable);
    }
    let offset = u32::from_le_bytes(
        dos[60..64]
            .try_into()
            .map_err(|_| SafeReason::NativeUnavailable)?,
    ) as u64;
    if offset > 1024 * 1024 {
        return Err(SafeReason::NativeUnavailable);
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut header = [0u8; 24];
    file.read_exact(&mut header)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if &header[..4] != b"PE\0\0" {
        return Err(SafeReason::NativeUnavailable);
    }
    if u16::from_le_bytes([header[4], header[5]]) != arch.machine() {
        return Err(SafeReason::NativeArchitecture);
    }
    if u16::from_le_bytes([header[22], header[23]]) & 0x2002 != 0x0002 {
        return Err(SafeReason::NativeUnavailable);
    }
    let optional_size = u16::from_le_bytes([header[20], header[21]]);
    if optional_size < 112 || u16::from_le_bytes([header[6], header[7]]) == 0 {
        return Err(SafeReason::NativeUnavailable);
    }
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if u16::from_le_bytes(magic) != 0x20b {
        return Err(SafeReason::NativeArchitecture);
    }
    Ok(canonical)
}

fn backup_path(path: &Path) -> bool {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .any(|part| {
            let part = part.to_ascii_lowercase();
            part.starts_with(".codex-")
                || matches!(part.as_str(), "backup" | "backups" | "staging" | ".staging")
        })
}

/// Bounded PE resource inspection; never run `--version` or a package script.
/// A direct native install without recognizable identity/version is unavailable.
fn pe_version(path: &Path, agent: Agent) -> Result<String, SafeReason> {
    let mut file = File::open(path).map_err(|_| SafeReason::NativeUnavailable)?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let offset = u32::from_le_bytes(
        dos[60..64]
            .try_into()
            .map_err(|_| SafeReason::NativeUnavailable)?,
    ) as u64;
    file.seek(SeekFrom::Start(offset + 6))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut count = [0u8; 2];
    file.read_exact(&mut count)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let sections = u16::from_le_bytes(count) as usize;
    if sections > 96 {
        return Err(SafeReason::NativeVersion);
    }
    file.seek(SeekFrom::Start(offset + 20))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    file.read_exact(&mut count)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    file.seek(SeekFrom::Start(
        offset + 24 + u16::from_le_bytes(count) as u64,
    ))
    .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut table = vec![0; sections * 40];
    file.read_exact(&mut table)
        .map_err(|_| SafeReason::NativeVersion)?;
    for section in table.chunks_exact(40) {
        if &section[..5] != b".rsrc" {
            continue;
        }
        let size = u32::from_le_bytes(
            section[16..20]
                .try_into()
                .map_err(|_| SafeReason::NativeVersion)?,
        ) as usize;
        let start = u32::from_le_bytes(
            section[20..24]
                .try_into()
                .map_err(|_| SafeReason::NativeVersion)?,
        ) as u64;
        if size > 2 * 1024 * 1024 {
            return Err(SafeReason::NativeVersion);
        }
        let mut bytes = vec![0; size];
        file.seek(SeekFrom::Start(start))
            .map_err(|_| SafeReason::NativeVersion)?;
        file.read_exact(&mut bytes)
            .map_err(|_| SafeReason::NativeVersion)?;
        let words: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        let resource = String::from_utf16_lossy(&words).to_ascii_lowercase();
        if !resource.contains(&agent_label(agent).to_ascii_lowercase()) {
            return Err(SafeReason::NativeVersion);
        }
        let marker: Vec<u16> = "FileVersion\0".encode_utf16().collect();
        if let Some(index) = words.windows(marker.len()).position(|w| w == marker) {
            let value: Vec<u16> = words[index + marker.len()..]
                .iter()
                .copied()
                .skip_while(|w| *w == 0)
                .take_while(|w| *w != 0)
                .take(64)
                .collect();
            return String::from_utf16(&value).map_err(|_| SafeReason::NativeVersion);
        }
    }
    Err(SafeReason::NativeVersion)
}

#[cfg(test)]
mod tests {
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
        assert!(
            SessionConfig::explicit(vec![root(Agent::Claude, PathBuf::from("relative"))]).is_err()
        );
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
        let resolver =
            InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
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
        let resolver =
            InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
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
        fs::write(&metadata, br#"{"name":"@openai/codex","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#).unwrap();
        let resolver =
            InstalledNativeResolver::explicit(vec![], vec![bin], NativeArchitecture::X64);
        assert_eq!(
            resolver
                .resolve(Agent::Codex, Profile::CodexRollout)
                .unwrap()
                .program,
            fs::canonicalize(&program).unwrap()
        );
        assert!(compatible(Agent::Codex, Profile::CodexRollout, "0.167.1.0"));
        assert!(!compatible(Agent::Codex, Profile::CodexRollout, "0.167.2"));
        fs::write(&metadata, br#"{"name":"wrong-package","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#).unwrap();
        assert_eq!(
            resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
            Some(SafeReason::NativeVersion)
        );
        fs::write(&metadata, br#"{"name":"@openai/codex","version":"0.167.2-win32-x64","os":["win32"],"cpu":["x64"]}"#).unwrap();
        assert_eq!(
            resolver.resolve(Agent::Codex, Profile::CodexRollout).err(),
            Some(SafeReason::NativeVersion)
        );
        fs::write(&metadata, br#"{"name":"@openai/codex","version":"0.167.1-win32-x64","os":["win32"],"cpu":["x64"]}"#).unwrap();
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
        fs::write(platform.join("package.json"), br#"{"name":"@openai/codex-win32-x64","version":"0.166.0","os":["linux"],"cpu":["x64"]}"#).unwrap();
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

    fn claude_file(
        store: &Path,
        id: &str,
        cwd: &Path,
        timestamp: &str,
        content: serde_json::Value,
    ) {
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
}
