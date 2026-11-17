//! Read-only, bounded session metadata. This crate never starts a process.
pub mod discovery;
#[cfg(feature = "sqlite")]
pub mod sqlite;
#[cfg(test)]
mod tests;
mod title;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};
use title::prompt_candidate;

pub use title::{GENERIC_TITLE, GENERIC_TITLE_EN, GENERIC_TITLE_ZH, safe_title};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    ClaudeSdk,
    CodexRollout,
    OpenCode1193,
    OpenCodeV2,
    OpenCodeLegacy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Diagnostic {
    Malformed,
    Oversized,
    Budget,
    Cancelled,
    Unsupported,
    IdMismatch,
    MissingCwd,
    Stale,
    Denied,
    Io,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Completeness {
    Complete,
    Partial,
}

/// Only the digest leaves the index; the input ID and store identity are never formatted.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct SessionKey([u8; 32]);

impl SessionKey {
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

fn make_key(agent: Agent, store: &[u8], id: &str) -> SessionKey {
    let mut h = Sha256::new();
    h.update(b"crewdesk-session-v1\0");
    h.update([agent as u8]);
    h.update((store.len() as u64).to_be_bytes());
    h.update(store);
    h.update(id.as_bytes());
    SessionKey(h.finalize().into())
}

/// No Debug implementation: paths, IDs and display titles are sensitive.
#[derive(Clone)]
pub struct Entry {
    pub key: SessionKey,
    pub agent: Agent,
    pub profile: Profile,
    pub title: String,
    pub cwd: Option<PathBuf>,
    pub activity: Option<String>,
    pub message_count: Option<u64>,
    activity_epoch_ms: Option<i64>,
    id: String,
    source: Option<SourceStamp>,
}

impl Entry {
    /// Last record timestamp (or store `time_updated`) as UTC Unix epoch milliseconds.
    pub fn activity_epoch_ms(&self) -> Option<i64> {
        self.activity_epoch_ms
    }
}

#[derive(Clone)]
struct SourceStamp {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
    identity: (u64, u64),
    fingerprint: [u8; 32],
    reject_wal: bool,
    sampled: bool,
    recheck_header: bool,
}
impl SourceStamp {
    fn capture(path: &Path, budget: &mut Budget<'_>, reject_wal: bool) -> Result<Self, Diagnostic> {
        Self::capture_with_sampling(path, budget, reject_wal, reject_wal)
    }
    fn capture_with_sampling(
        path: &Path,
        budget: &mut Budget<'_>,
        reject_wal: bool,
        sampled: bool,
    ) -> Result<Self, Diagnostic> {
        if !discovery::approved_local(path) {
            return Err(Diagnostic::Denied);
        }
        if reject_wal && wal_exists(path) {
            return Err(Diagnostic::Unsupported);
        }
        let mut file = std::fs::File::open(path).map_err(|_| Diagnostic::Io)?;
        let m = file.metadata().map_err(|_| Diagnostic::Io)?;
        if !m.is_file() {
            return Err(Diagnostic::Denied);
        }
        let identity = file_identity(&file).ok_or(Diagnostic::Io)?;
        let modified = m.modified().map_err(|_| Diagnostic::Io)?;
        let mut hash = Sha256::new();
        hash.update(m.len().to_be_bytes());
        let mut buffer = [0u8; 8192];
        let window = 32768u64;
        // Large sources use bounded edge samples, not a whole-file digest.
        let sections = if sampled && m.len() > window * 2 {
            vec![(0, window), (m.len() - window, window)]
        } else {
            vec![(0, m.len())]
        };
        for (offset, mut remaining) in sections {
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| Diagnostic::Io)?;
            while remaining > 0 {
                budget.check()?;
                let size = remaining.min(buffer.len() as u64) as usize;
                if size > budget.bytes_left {
                    return Err(Diagnostic::Budget);
                }
                let n = file.read(&mut buffer[..size]).map_err(|_| Diagnostic::Io)?;
                if n == 0 {
                    return Err(Diagnostic::Stale);
                }
                hash.update(&buffer[..n]);
                budget.bytes_left -= n;
                remaining -= n as u64;
            }
        }
        let after = file.metadata().map_err(|_| Diagnostic::Io)?;
        if after.len() != m.len()
            || after.modified().ok() != Some(modified)
            || file_identity(&file) != Some(identity)
            || !discovery::approved_local(path)
            || (reject_wal && wal_exists(path))
        {
            return Err(Diagnostic::Stale);
        }
        Ok(Self {
            path: path.to_owned(),
            len: m.len(),
            modified,
            identity,
            fingerprint: hash.finalize().into(),
            reject_wal,
            sampled,
            recheck_header: false,
        })
    }
    fn current(&self, budget: &mut Budget<'_>) -> Result<bool, Diagnostic> {
        let m = Self::capture_with_sampling(&self.path, budget, self.reject_wal, self.sampled)?;
        Ok(m.len == self.len
            && m.modified == self.modified
            && m.identity == self.identity
            && m.fingerprint == self.fingerprint)
    }
    fn byte_cost(&self) -> usize {
        if self.sampled {
            self.len.min(65536) as usize
        } else {
            self.len.min(usize::MAX as u64) as usize
        }
    }
}

fn wal_exists(path: &Path) -> bool {
    let mut name = path.as_os_str().to_os_string();
    name.push("-wal");
    PathBuf::from(name).exists()
}

#[cfg(unix)]
fn file_identity(file: &std::fs::File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().ok()?;
    Some((m.dev(), m.ino()))
}
#[cfg(windows)]
fn file_identity(file: &std::fs::File) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // SAFETY: this structure contains integer fields, all valid when zero-initialized.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: file keeps its handle alive and info is writable for the entire call.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    if ok == 0 {
        return None;
    }
    Some((
        info.dwVolumeSerialNumber as u64,
        ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
    ))
}
#[cfg(not(any(unix, windows)))]
fn file_identity(_file: &std::fs::File) -> Option<(u64, u64)> {
    None
}

pub struct ParseResult {
    pub entry: Option<Entry>,
    pub completeness: Completeness,
    pub diagnostics: Vec<Diagnostic>,
}

pub trait Clock {
    fn now_ms(&self) -> u64;
}
pub trait Cancel {
    fn cancelled(&self) -> bool;
}

pub struct Budget<'a> {
    pub bytes_left: usize,
    pub records_left: usize,
    pub line_limit: usize,
    pub deadline_ms: u64,
    pub clock: &'a dyn Clock,
    pub cancel: &'a dyn Cancel,
}
impl Budget<'_> {
    pub fn check(&self) -> Result<(), Diagnostic> {
        if self.cancel.cancelled() {
            Err(Diagnostic::Cancelled)
        } else if self.clock.now_ms() >= self.deadline_ms
            || self.bytes_left == 0
            || self.records_left == 0
        {
            Err(Diagnostic::Budget)
        } else {
            Ok(())
        }
    }
}

pub fn valid_id(agent: Agent, id: &str) -> bool {
    match agent {
        Agent::Claude | Agent::Codex => {
            id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| {
                    if [8, 13, 18, 23].contains(&i) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        }
        Agent::OpenCode => id.strip_prefix("ses_").is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 80
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }),
    }
}

/// Buffers at most line_limit bytes per record; oversized lines are drained within
/// the total budget and reported as partial, without inspecting their contents.
pub fn parse_jsonl<R: Read>(
    reader: R,
    agent: Agent,
    filename_id: &str,
    store: &[u8],
    budget: &mut Budget<'_>,
    privacy: bool,
) -> ParseResult {
    let mut result = ParseResult {
        entry: None,
        completeness: Completeness::Complete,
        diagnostics: Vec::new(),
    };
    if !matches!(agent, Agent::Claude | Agent::Codex) || !valid_id(agent, filename_id) {
        result.completeness = Completeness::Partial;
        result.diagnostics.push(Diagnostic::Unsupported);
        return result;
    }
    let mut reader = BufReader::new(reader.take(budget.bytes_left as u64));
    let mut line = Vec::with_capacity(budget.line_limit.min(8192));
    let mut id_seen = false;
    let mut identity_cwd_bound = false;
    let mut cwd: Option<String> = None;
    let mut activity: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut custom: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut automatic: Option<String> = None;
    'records: loop {
        if let Err(e) = budget.check() {
            result.completeness = Completeness::Partial;
            result.diagnostics.push(e);
            if e == Diagnostic::Budget {
                break;
            }
            return result;
        }
        line.clear();
        let mut oversized = false;
        let mut ended = false;
        loop {
            if let Err(e) = budget.check() {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(e);
                if e == Diagnostic::Budget {
                    break 'records;
                }
                return result;
            }
            let available = match reader.fill_buf() {
                Ok(v) => v,
                Err(_) => {
                    result.completeness = Completeness::Partial;
                    result.diagnostics.push(Diagnostic::Io);
                    return result;
                }
            };
            if available.is_empty() {
                ended = true;
                break;
            }
            let n = available
                .iter()
                .position(|&b| b == b'\n')
                .map_or(available.len(), |n| n + 1);
            if n > budget.bytes_left {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(Diagnostic::Budget);
                break 'records;
            }
            if line.len().saturating_add(n) > budget.line_limit {
                oversized = true;
            }
            if !oversized {
                line.extend_from_slice(&available[..n]);
            }
            let newline = available[n - 1] == b'\n';
            reader.consume(n);
            budget.bytes_left -= n;
            if newline {
                break;
            }
            if budget.bytes_left == 0 {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(Diagnostic::Budget);
                break 'records;
            }
        }
        if oversized {
            result.completeness = Completeness::Partial;
            if !result.diagnostics.contains(&Diagnostic::Oversized) {
                result.diagnostics.push(Diagnostic::Oversized);
            }
            // Large tool payloads and injected instructions are not titles. Drain
            // the record within the total budget, then read the next JSONL record.
            budget.records_left -= 1;
            continue;
        }
        if line.is_empty() && ended {
            break;
        }
        budget.records_left -= 1;
        let row: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(_) => {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(Diagnostic::Malformed);
                if ended {
                    // Torn final record (no trailing newline): keep what was
                    // bound so far; the identity/cwd guard below still applies.
                    break;
                }
                return result;
            }
        };
        let kind = row.get("type").and_then(Value::as_str).unwrap_or("");
        let source = if agent == Agent::Codex && kind == "session_meta" {
            row.get("payload").unwrap_or(&Value::Null)
        } else {
            &row
        };
        let known_claude = matches!(
            kind,
            "user"
                | "assistant"
                | "system"
                | "progress"
                | "attachment"
                | "summary"
                | "custom-title"
                | "ai-title"
        );
        let row_id = if agent == Agent::Claude && known_claude {
            source.get("sessionId")
        } else if kind == "session_meta" {
            source.get("id")
        } else {
            None
        };
        if let Some(v) = row_id {
            let matches = v.as_str() == Some(filename_id)
                && (agent != Agent::Codex
                    || source
                        .get("session_id")
                        .is_none_or(|x| x.as_str() == Some(filename_id)));
            if !matches {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(Diagnostic::IdMismatch);
                return result;
            }
            id_seen = true;
            if source.get("cwd").and_then(Value::as_str).is_some() {
                identity_cwd_bound = true;
            }
        }
        if ((agent == Agent::Claude && known_claude) || kind == "session_meta")
            && let Some(path) = source.get("cwd").and_then(Value::as_str)
        {
            if cwd.as_deref().is_some_and(|old| old != path) {
                result.completeness = Completeness::Partial;
                result.diagnostics.push(Diagnostic::Stale);
                return result;
            }
            cwd = Some(path.to_owned());
        }
        if let Some(t) = row.get("timestamp").and_then(Value::as_str)
            && t.len() >= 20
            && t.len() <= 35
            && t.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'T' | b'Z' | b'+' | b'.'))
        {
            activity = Some(t.to_owned());
        }
        if agent == Agent::Claude && kind == "summary" {
            summary = row
                .get("customTitle")
                .or_else(|| row.get("summary"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(summary);
        }
        if agent == Agent::Claude && kind == "custom-title" {
            custom = row
                .get("customTitle")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(custom);
        }
        if agent == Agent::Claude && kind == "ai-title" {
            automatic = row
                .get("aiTitle")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(automatic);
        }
        if prompt.is_none()
            && agent == Agent::Claude
            && kind == "user"
            && row.get("isMeta").and_then(Value::as_bool) != Some(true)
            && row.get("isCompactSummary").and_then(Value::as_bool) != Some(true)
            && let Some(message) = row
                .get("message")
                .filter(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        {
            prompt = text_content(message.get("content"), "text");
        }
        if prompt.is_none()
            && agent == Agent::Codex
            && kind == "response_item"
            && let Some(p) = row.get("payload").filter(|p| {
                p.get("type").and_then(Value::as_str) == Some("message")
                    && p.get("role").and_then(Value::as_str) == Some("user")
            })
        {
            prompt = text_content(p.get("content"), "input_text");
        }
        if ended {
            break;
        }
    }
    if !id_seen || (result.completeness == Completeness::Partial && !identity_cwd_bound) {
        result.completeness = Completeness::Partial;
        if result.diagnostics.is_empty() {
            result.diagnostics.push(Diagnostic::Unsupported);
        }
        return result;
    }
    result.entry = Some(Entry {
        key: make_key(agent, store, filename_id),
        agent,
        profile: if agent == Agent::Claude {
            Profile::ClaudeSdk
        } else {
            Profile::CodexRollout
        },
        title: safe_title(
            custom
                .as_deref()
                .or(summary.as_deref())
                .or(automatic.as_deref())
                .or(prompt.as_deref()),
            privacy,
        ),
        cwd: cwd.map(PathBuf::from),
        activity_epoch_ms: activity.as_deref().and_then(utc_millis),
        activity,
        message_count: None,
        id: filename_id.to_owned(),
        source: None,
    });
    result
}

/// Index an approved root's file and bind its observed identity to any entry.
pub fn index_jsonl(
    root: &Path,
    path: &Path,
    agent: Agent,
    filename_id: &str,
    store: &[u8],
    budget: &mut Budget<'_>,
    privacy: bool,
) -> ParseResult {
    let fail = |diagnostic| ParseResult {
        entry: None,
        completeness: Completeness::Partial,
        diagnostics: vec![diagnostic],
    };
    if !discovery::approved_local(root) || !path.starts_with(root) || !valid_id(agent, filename_id)
    {
        return fail(Diagnostic::Denied);
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return fail(Diagnostic::Unsupported);
    };
    let valid_name = match agent {
        Agent::Claude => name == format!("{filename_id}.jsonl"),
        Agent::Codex => {
            name.starts_with("rollout-") && name.ends_with(&format!("-{filename_id}.jsonl"))
        }
        Agent::OpenCode => false,
    };
    if !valid_name {
        return fail(Diagnostic::Unsupported);
    }
    let mut stamp = match SourceStamp::capture_with_sampling(path, budget, false, true) {
        Ok(v) => v,
        Err(d) => return fail(d),
    };
    let reserved_bytes = stamp.byte_cost();
    if budget.bytes_left <= reserved_bytes || budget.records_left <= 1 {
        return fail(Diagnostic::Budget);
    }
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return fail(Diagnostic::Io),
    };
    // Keep enough budget for the second source check even when parsing reaches its cap.
    budget.bytes_left -= reserved_bytes;
    budget.records_left -= 1;
    let mut parsed = parse_jsonl(file, agent, filename_id, store, budget, privacy);
    budget.bytes_left += reserved_bytes;
    budget.records_left += 1;
    match stamp.current(budget) {
        Ok(true) => (),
        Ok(false) => return fail(Diagnostic::Stale),
        Err(d) => return fail(d),
    }
    if let Some(entry) = parsed.entry.as_mut() {
        stamp.recheck_header = true;
        entry.source = Some(stamp);
    }
    parsed
}

/// The first real prompt text in a message: harness metadata blocks are skipped,
/// and a mixed array yields its first non-metadata text block.
fn text_content(content: Option<&Value>, kind: &str) -> Option<String> {
    let content = content?;
    if let Some(text) = content.as_str() {
        return prompt_candidate(text);
    }
    let blocks = content.as_array()?;
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some(kind))
        .find_map(|b| prompt_candidate(b.get("text")?.as_str()?))
}

/// Caller supplies evidence from trusted executable resolution and source revalidation.
pub struct ResumeEvidence {
    pub source_unchanged: bool,
    pub installed_profile: Profile,
    pub native_executable_verified: bool,
}
pub struct ResumeSpec {
    pub executable: Agent,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
}

pub fn prepare_resume(
    entry: &Entry,
    evidence: &ResumeEvidence,
    budget: &mut Budget<'_>,
) -> Result<ResumeSpec, Diagnostic> {
    if !evidence.source_unchanged {
        return Err(Diagnostic::Stale);
    }
    if !evidence.native_executable_verified
        || evidence.installed_profile != entry.profile
        || !valid_id(entry.agent, &entry.id)
    {
        return Err(Diagnostic::Unsupported);
    }
    let cwd = entry
        .cwd
        .as_ref()
        .filter(|p| discovery::approved_local(p))
        .ok_or(Diagnostic::MissingCwd)?;
    let cwd = std::fs::canonicalize(cwd).map_err(|_| Diagnostic::MissingCwd)?;
    if !cwd.is_dir() || !discovery::approved_local(&cwd) {
        return Err(Diagnostic::MissingCwd);
    }
    match entry.source.as_ref().map(|source| source.current(budget)) {
        Some(Ok(true)) => (),
        Some(Err(Diagnostic::Budget)) => return Err(Diagnostic::Budget),
        Some(Err(Diagnostic::Cancelled)) => return Err(Diagnostic::Cancelled),
        _ => return Err(Diagnostic::Stale),
    }
    if let Some(source) = entry.source.as_ref().filter(|s| s.recheck_header) {
        let reserve = source.byte_cost();
        if budget.bytes_left <= reserve || budget.records_left <= 1 {
            return Err(Diagnostic::Budget);
        }
        let file = std::fs::File::open(&source.path).map_err(|_| Diagnostic::Stale)?;
        let head_bytes = (budget.bytes_left - reserve).min(65536);
        let head_records = (budget.records_left - 1).min(256);
        let mut head = Budget {
            bytes_left: head_bytes,
            records_left: head_records,
            line_limit: budget.line_limit,
            deadline_ms: budget.deadline_ms,
            clock: budget.clock,
            cancel: budget.cancel,
        };
        let parsed = parse_jsonl(file, entry.agent, &entry.id, b"", &mut head, true);
        budget.bytes_left -= head_bytes - head.bytes_left;
        budget.records_left -= head_records - head.records_left;
        let matched = parsed
            .entry
            .as_ref()
            .is_some_and(|fresh| fresh.id == entry.id && fresh.cwd == entry.cwd);
        if !matched {
            return Err(if parsed.diagnostics.contains(&Diagnostic::Cancelled) {
                Diagnostic::Cancelled
            } else if parsed.diagnostics.contains(&Diagnostic::Budget) {
                Diagnostic::Budget
            } else {
                Diagnostic::Stale
            });
        }
        match source.current(budget) {
            Ok(true) => (),
            Err(Diagnostic::Budget) => return Err(Diagnostic::Budget),
            Err(Diagnostic::Cancelled) => return Err(Diagnostic::Cancelled),
            _ => return Err(Diagnostic::Stale),
        }
    }
    let id = OsString::from(&entry.id);
    let args = match entry.agent {
        Agent::Claude => vec!["--resume".into(), id],
        Agent::Codex => vec!["resume".into(), id, "-C".into(), cwd.as_os_str().to_owned()],
        Agent::OpenCode => vec!["--session".into(), id],
    };
    Ok(ResumeSpec {
        executable: entry.agent,
        args,
        cwd,
    })
}

pub fn legacy_unsupported() -> ParseResult {
    ParseResult {
        entry: None,
        completeness: Completeness::Partial,
        diagnostics: vec![Diagnostic::Unsupported],
    }
}

/// Stable ordering across agents: newest known UTC instant first, then opaque key.
pub fn sort_entries(entries: &mut [Entry]) {
    entries.sort_unstable_by(|a, b| {
        b.activity_epoch_ms
            .cmp(&a.activity_epoch_ms)
            .then(a.key.cmp(&b.key))
    });
}

/// RFC 3339 instant as UTC epoch milliseconds. Accepts `Z` or a `±HH:MM` offset and
/// optional fractional seconds (digits beyond milliseconds are truncated). A missing
/// offset, malformed field or impossible date is unknown rather than guessed.
fn utc_millis(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let n = |range: std::ops::Range<usize>| b.get(range).and_then(decimal);
    let year = n(0..4)?;
    let month = n(5..7)?;
    let day = n(8..10)?;
    let hour = n(11..13)?;
    let minute = n(14..16)?;
    let second = n(17..19)?;
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=month_days[(month - 1) as usize]).contains(&day) {
        return None;
    }
    let mut pos = 19;
    let mut millis = 0;
    if b.get(pos) == Some(&b'.') {
        let start = pos + 1;
        pos = start;
        while b.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        let digits = &b[start..pos];
        if digits.is_empty() {
            return None;
        }
        let kept = digits.len().min(3);
        millis = decimal(&digits[..kept])? * 10_i64.pow((3 - kept) as u32);
    }
    let offset_minutes = match &b[pos..] {
        [b'Z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let hours = decimal(&[*h1, *h2])?;
            let minutes = decimal(&[*m1, *m2])?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let total = hours * 60 + minutes;
            if *sign == b'-' { -total } else { total }
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    let local_ms = (days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000 + millis;
    Some(local_ms - offset_minutes * 60_000)
}

fn decimal(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar (H. Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
