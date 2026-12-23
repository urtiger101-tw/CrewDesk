//! Bounded, round-robin local discovery with an opaque in-memory continuation.
use crate::{Budget, Completeness, Diagnostic};
use std::{
    collections::{BinaryHeap, HashSet, VecDeque},
    fs::{self, ReadDir},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

/// Bound on directories one walk records for change detection.
const MAX_VISITED_DIRS: usize = 4096;

pub struct Candidate {
    path: PathBuf,
    pub source_index: usize,
}
impl Candidate {
    pub fn path(&self) -> &Path {
        &self.path
    }
}
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub completeness: Completeness,
    pub diagnostics: Vec<Diagnostic>,
    pub has_more: bool,
}

pub fn is_network(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("\\\\?\\unc\\") || lower.starts_with("\\\\.\\") {
        return true;
    }
    if lower.starts_with("\\\\?\\") {
        return false;
    }
    s.starts_with("\\\\") || s.starts_with("//")
}

/// GetDriveTypeW's unknown, no-root and remote values are fail-closed.
pub fn local_drive_type(kind: u32) -> bool {
    matches!(kind, 2 | 3 | 5 | 6)
}

#[cfg(windows)]
fn local_volume(path: &Path) -> bool {
    use std::{os::windows::ffi::OsStrExt, path::Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let drive = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => d,
            _ => return false,
        },
        _ => return false,
    };
    let root = format!("{}:\\", drive as char);
    let wide: Vec<u16> = std::ffi::OsStr::new(&root)
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: wide retains a NUL-terminated local drive root for the entire call.
    local_drive_type(unsafe { GetDriveTypeW(wide.as_ptr()) })
}
#[cfg(target_os = "linux")]
fn local_volume(path: &Path) -> bool {
    use std::{io::Read, os::unix::ffi::OsStrExt};
    let file = match fs::File::open("/proc/self/mountinfo") {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut data = Vec::new();
    if file.take(1_048_577).read_to_end(&mut data).is_err() || data.len() > 1_048_576 {
        return false;
    }
    let target = path.as_os_str().as_bytes();
    let mut selected: Option<(usize, bool)> = None;
    for line in data.split(|b| *b == b'\n') {
        let Some(separator) = line.windows(3).position(|w| w == b" - ") else {
            continue;
        };
        let Some(mount) = line[..separator].split(|b| *b == b' ').nth(4) else {
            continue;
        };
        let Some(kind) = line[separator + 3..].split(|b| *b == b' ').next() else {
            continue;
        };
        let mut decoded = Vec::with_capacity(mount.len());
        let mut i = 0;
        while i < mount.len() {
            if mount[i] == b'\\'
                && i + 3 < mount.len()
                && mount[i + 1..i + 4]
                    .iter()
                    .all(|b| (b'0'..=b'7').contains(b))
            {
                let value = u16::from(mount[i + 1] - b'0') * 64
                    + u16::from(mount[i + 2] - b'0') * 8
                    + u16::from(mount[i + 3] - b'0');
                if value > u16::from(u8::MAX) {
                    return false;
                }
                decoded.push(value as u8);
                i += 4;
            } else {
                decoded.push(mount[i]);
                i += 1;
            }
        }
        let matches = target.starts_with(&decoded)
            && (decoded == b"/"
                || target.len() == decoded.len()
                || target.get(decoded.len()) == Some(&b'/'));
        if matches && selected.is_none_or(|(len, _)| decoded.len() > len) {
            let local = [
                b"ext2".as_slice(),
                b"ext3",
                b"ext4",
                b"xfs",
                b"btrfs",
                b"tmpfs",
                b"overlay",
                b"zfs",
                b"f2fs",
                b"vfat",
                b"exfat",
                b"ntfs",
                b"ntfs3",
            ]
            .contains(&kind);
            selected = Some((decoded.len(), local));
        }
    }
    selected.is_some_and(|(_, local)| local)
}
#[cfg(not(any(windows, target_os = "linux")))]
fn local_volume(_path: &Path) -> bool {
    false
}

fn is_link(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

pub fn approved_local(path: &Path) -> bool {
    if !path.is_absolute() || is_network(path) || !local_volume(path) {
        return false;
    }
    let mut prefix = PathBuf::new();
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return false;
        }
        prefix.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&prefix) {
            Ok(m) if !is_link(&m) => (),
            _ => return false,
        }
    }
    true
}

struct Walk {
    directories: VecDeque<(PathBuf, usize)>,
    active: Option<(ReadDir, usize)>,
    done: bool,
}
/// Never serialized or logged: it contains private local paths and open iterators.
pub struct DiscoveryCursor {
    roots: Vec<PathBuf>,
    walks: Vec<Walk>,
    next_source: usize,
    max_depth: usize,
    max_buffered: usize,
    pending_dirs: usize,
    /// While walking: the smallest `max_buffered` files in emission order, largest on top.
    found: BinaryHeap<(usize, PathBuf)>,
    /// While emitting: the page queue, next file last.
    candidates: Vec<Candidate>,
    visited_dirs: Vec<(PathBuf, SystemTime)>,
    visited_set: HashSet<PathBuf>,
    /// A walked directory has no recorded mtime (unreadable, or over the cap), so the
    /// recorded set cannot vouch for an unchanged tree.
    dirs_untracked: bool,
    emitting: bool,
    overflow: bool,
    last_emitted: Option<(usize, PathBuf)>,
    incomplete: bool,
    diagnostics: Vec<Diagnostic>,
}
impl DiscoveryCursor {
    pub fn new(roots: &[PathBuf], max_depth: usize, max_buffered: usize) -> Self {
        let mut diagnostics = Vec::new();
        let walks: Vec<Walk> = roots
            .iter()
            .take(max_buffered)
            .map(|root| {
                if !approved_local(root) {
                    diagnostics.push(Diagnostic::Denied);
                    Walk {
                        directories: VecDeque::new(),
                        active: None,
                        done: true,
                    }
                } else {
                    Walk {
                        directories: VecDeque::from([(root.clone(), 0)]),
                        active: None,
                        done: false,
                    }
                }
            })
            .collect();
        let incomplete = !diagnostics.is_empty() || roots.len() > max_buffered;
        if roots.len() > max_buffered {
            diagnostics.push(Diagnostic::Budget);
        }
        let pending_dirs = walks.iter().map(|w| w.directories.len()).sum();
        Self {
            roots: roots.iter().take(max_buffered).cloned().collect(),
            walks,
            next_source: 0,
            max_depth,
            max_buffered,
            pending_dirs,
            found: BinaryHeap::new(),
            candidates: Vec::new(),
            visited_dirs: Vec::new(),
            visited_set: HashSet::new(),
            dirs_untracked: false,
            emitting: false,
            overflow: false,
            last_emitted: None,
            incomplete,
            diagnostics,
        }
    }

    /// Scans sources one directory entry at a time, then emits globally ordered pages.
    /// `has_more` keeps this same opaque cursor alive; a cap or I/O error stays partial.
    pub fn next_page(&mut self, budget: &mut Budget<'_>, page_limit: usize) -> Discovery {
        if !self.emitting {
            while self.walks.iter().any(|w| !w.done) {
                if let Err(d) = budget.check() {
                    return Discovery {
                        candidates: Vec::new(),
                        completeness: Completeness::Partial,
                        diagnostics: vec![d],
                        has_more: true,
                    };
                }
                let index = self.next_source % self.walks.len();
                self.next_source = (index + 1) % self.walks.len();
                let walk = &mut self.walks[index];
                if walk.done {
                    continue;
                }
                if walk.active.is_none() {
                    let Some((dir, depth)) = walk.directories.pop_front() else {
                        walk.done = true;
                        continue;
                    };
                    self.pending_dirs -= 1;
                    if !approved_local(&dir) {
                        self.incomplete = true;
                        if !self.diagnostics.contains(&Diagnostic::Denied) {
                            self.diagnostics.push(Diagnostic::Denied);
                        }
                        continue;
                    }
                    match fs::read_dir(&dir) {
                        Ok(iter) => {
                            walk.active = Some((iter, depth));
                            self.record_dir(dir);
                        }
                        Err(_) => {
                            self.incomplete = true;
                            if !self.diagnostics.contains(&Diagnostic::Io) {
                                self.diagnostics.push(Diagnostic::Io);
                            }
                        }
                    }
                    continue;
                }
                budget.records_left -= 1;
                let (entry, depth) = {
                    let (iter, depth) = walk.active.as_mut().expect("active iterator");
                    (iter.next(), *depth)
                };
                let entry = match entry {
                    None => {
                        walk.active = None;
                        continue;
                    }
                    Some(Ok(e)) => e,
                    Some(Err(_)) => {
                        self.incomplete = true;
                        if !self.diagnostics.contains(&Diagnostic::Io) {
                            self.diagnostics.push(Diagnostic::Io);
                        }
                        continue;
                    }
                };
                // The directory was approved in full when it was opened, and a file is
                // approved again when it is read, so here only the entry itself can be a
                // link. Never follows one; on Windows the listing already holds the answer.
                let meta = match entry.metadata() {
                    Ok(m) => m,
                    Err(_) => {
                        self.incomplete = true;
                        if !self.diagnostics.contains(&Diagnostic::Io) {
                            self.diagnostics.push(Diagnostic::Io);
                        }
                        continue;
                    }
                };
                if is_link(&meta) {
                    self.incomplete = true;
                    if !self.diagnostics.contains(&Diagnostic::Denied) {
                        self.diagnostics.push(Diagnostic::Denied);
                    }
                    continue;
                }
                if meta.is_dir() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("subagents")
                    {
                        continue;
                    }
                    if depth >= self.max_depth {
                        self.incomplete = true;
                        if !self.diagnostics.contains(&Diagnostic::Budget) {
                            self.diagnostics.push(Diagnostic::Budget);
                        }
                        continue;
                    }
                    if self.pending_dirs >= self.max_buffered {
                        self.incomplete = true;
                        if !self.diagnostics.contains(&Diagnostic::Budget) {
                            self.diagnostics.push(Diagnostic::Budget);
                        }
                        continue;
                    }
                    walk.directories.push_back((entry.path(), depth + 1));
                    self.pending_dirs += 1;
                } else if meta.is_file() {
                    let path = entry.path();
                    if self
                        .last_emitted
                        .as_ref()
                        .is_some_and(|(source, old)| (index, &path) <= (*source, old))
                    {
                        continue;
                    }
                    let candidate = (index, path);
                    if self.found.len() < self.max_buffered {
                        self.found.push(candidate);
                    } else {
                        self.overflow = true;
                        if let Some(mut largest) = self.found.peek_mut()
                            && candidate < *largest
                        {
                            *largest = candidate;
                        }
                    }
                }
            }
            self.candidates = std::mem::take(&mut self.found)
                .into_sorted_vec()
                .into_iter()
                .rev()
                .map(|(source_index, path)| Candidate { path, source_index })
                .collect();
            self.emitting = true;
        }
        let mut page = Vec::with_capacity(page_limit.min(self.candidates.len()));
        for _ in 0..page_limit {
            match self.candidates.pop() {
                Some(item) => {
                    self.last_emitted = Some((item.source_index, item.path.clone()));
                    page.push(item);
                }
                None => break,
            }
        }
        let mut more = !self.candidates.is_empty();
        if !more && self.overflow && self.last_emitted.is_some() {
            let mut next = Self::new(&self.roots, self.max_depth, self.max_buffered);
            next.last_emitted = self.last_emitted.clone();
            next.incomplete |= self.incomplete;
            next.visited_dirs = std::mem::take(&mut self.visited_dirs);
            next.visited_set = std::mem::take(&mut self.visited_set);
            next.dirs_untracked |= self.dirs_untracked;
            for d in self.diagnostics.drain(..) {
                if !next.diagnostics.contains(&d) {
                    next.diagnostics.push(d);
                }
            }
            *self = next;
            more = true;
        }
        Discovery {
            candidates: page,
            completeness: if more || self.incomplete {
                Completeness::Partial
            } else {
                Completeness::Complete
            },
            diagnostics: std::mem::take(&mut self.diagnostics),
            has_more: more,
        }
    }

    fn record_dir(&mut self, dir: PathBuf) {
        if self.visited_set.contains(&dir) {
            return;
        }
        match fs::metadata(&dir).and_then(|meta| meta.modified()) {
            Ok(mtime) if self.visited_dirs.len() < MAX_VISITED_DIRS => {
                self.visited_set.insert(dir.clone());
                self.visited_dirs.push((dir, mtime));
            }
            _ => self.dirs_untracked = true,
        }
    }

    /// Every walked directory with its mtime, or None when some directory went
    /// unrecorded: then the set cannot prove a later tree unchanged.
    pub fn into_visited_dirs(self) -> Option<Vec<(PathBuf, SystemTime)>> {
        (!self.dirs_untracked).then_some(self.visited_dirs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cancel, Clock};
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
    fn a_busy_first_source_does_not_prevent_starting_the_second() {
        let root = std::env::temp_dir().join(format!("crewdesk-fair-scan-{}", std::process::id()));
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir(&b).unwrap();
        for i in 0..20 {
            fs::write(a.join(format!("{i}.jsonl")), b"x").unwrap();
        }
        fs::write(b.join("one.jsonl"), b"x").unwrap();
        let mut cursor = DiscoveryCursor::new(&[a, b], 1, 64);
        let mut budget = Budget {
            bytes_left: 1024,
            records_left: 2,
            line_limit: 64,
            deadline_ms: 100,
            clock: &Fixed,
            cancel: &Fixed,
        };
        let page = cursor.next_page(&mut budget, 10);
        assert!(page.has_more);
        assert!(cursor.found.iter().any(|(source, _)| *source == 1));
        drop(cursor);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_small_buffer_still_emits_every_file_once_in_order() {
        let root = std::env::temp_dir().join(format!("crewdesk-page-scan-{}", std::process::id()));
        let mut expected = Vec::new();
        for dir in ["a", "b"] {
            fs::create_dir_all(root.join(dir)).unwrap();
            for i in 0..25 {
                let file = root.join(dir).join(format!("{:02}.jsonl", (i * 7) % 25));
                fs::write(&file, b"x").unwrap();
                expected.push(file);
            }
        }
        expected.sort();
        for max_buffered in [4, 50, 256] {
            let mut cursor = DiscoveryCursor::new(std::slice::from_ref(&root), 2, max_buffered);
            let mut seen = Vec::new();
            loop {
                let mut budget = Budget {
                    bytes_left: 1024,
                    records_left: 64,
                    line_limit: 64,
                    deadline_ms: 100,
                    clock: &Fixed,
                    cancel: &Fixed,
                };
                let page = cursor.next_page(&mut budget, 3);
                seen.extend(page.candidates.iter().map(|c| c.path().to_owned()));
                if !page.has_more {
                    break;
                }
            }
            assert_eq!(seen, expected, "{max_buffered}");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
