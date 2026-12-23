//! What `git worktree remove` would delete beyond the committed files, and the opt-in rules for
//! discarding regenerable build output. Nothing here follows a symlink or junction: Git for
//! Windows does not know junctions as links, so they are unlinked here before Git runs.
use super::git;
use crate::api::ApiError;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Paths named in a refusal or a reply.
const LISTED: usize = 10;
const LISTED_CHARS: usize = 200;
const CACHE_TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// Bounds of one removal check. Running out means unsafe, never clean.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub entries: usize,
    /// Bytes read while comparing ignored files with the main checkout.
    pub bytes: u64,
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            entries: 2_000_000,
            bytes: 256 * 1024 * 1024,
            time: Duration::from_secs(60),
        }
    }
}

struct Budget {
    entries: usize,
    bytes: u64,
    deadline: Instant,
}

impl Budget {
    fn new(limits: Limits) -> Self {
        Self {
            entries: limits.entries,
            bytes: limits.bytes,
            deadline: Instant::now() + limits.time,
        }
    }

    fn time(&self) -> Result<(), ApiError> {
        if Instant::now() > self.deadline {
            return Err(unverified("the check took too long"));
        }
        Ok(())
    }

    fn entry(&mut self) -> Result<(), ApiError> {
        self.entries = self
            .entries
            .checked_sub(1)
            .ok_or_else(|| unverified("the worktree has too many files to check"))?;
        self.time()
    }

    fn read(&mut self, bytes: u64) -> Result<(), ApiError> {
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .ok_or_else(|| unverified("there is too much ignored data to compare"))?;
        self.time()
    }
}

fn unverified(reason: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        "worktree_unverified",
        format!("cannot prove this worktree is safe to remove: {reason}; nothing was removed"),
    )
}

/// What a checked removal still has to do before Git removes the checkout.
#[derive(Debug, Default)]
pub(super) struct Cleanup {
    /// Regenerable build output to delete, `/`-separated and relative to the worktree.
    pub discard: Vec<String>,
    /// Symlinks and junctions Git does not track; removed as links.
    unlink: Vec<String>,
}

/// Check everything `git worktree remove` would delete. With `discard` off, any modified,
/// untracked or ignored file refuses the removal. With it on, ignored files are allowed when
/// they are regenerable build output or byte-identical to the same path in `main`.
pub(super) fn inspect(
    target: &Path,
    main: Option<&Path>,
    discard: bool,
    limits: Limits,
) -> Result<Cleanup, ApiError> {
    let mut budget = Budget::new(limits);
    let records = git::status(
        target,
        if discard {
            "--ignored=matching"
        } else {
            "--ignored"
        },
    )?;
    if !discard && !records.is_empty() {
        let ignored = records.iter().any(|change| change.ignored);
        // Listed with one entry per ignored directory when Git can say so.
        let compact = git::status(target, "--ignored=matching").unwrap_or_default();
        let mut blocked = Blocked::default();
        for change in if compact.is_empty() { records } else { compact } {
            blocked.add(change.path);
        }
        return Err(blocked.refusal(if ignored {
            ". --discard-build-output allows regenerable build output"
        } else {
            ""
        }));
    }
    let (tracked, submodules) = git::tracked(target)?;
    let tracked = Tracked(tracked);
    let walk = walk(target, &mut budget)?;
    // A junction standing in for a tracked directory can look clean to Git.
    let mut blocked = Blocked::default();
    for link in walk.links.iter().filter(|link| tracked.under(link)) {
        blocked.add(link.clone());
    }
    if !blocked.is_empty() {
        return Err(blocked.refusal(
            ". A link or junction replaces a tracked directory there; restore the directory first",
        ));
    }
    let mut judge = Judge {
        root: target,
        main,
        tracked: &tracked,
        nested: &walk.nested,
        budget,
        discard: BTreeSet::new(),
        blocked,
    };
    if discard {
        for change in records {
            if change.ignored {
                judge.ignored(&change.path)?;
            } else {
                judge.blocked.add(change.path);
            }
        }
    }
    if !judge.blocked.is_empty() {
        return Err(judge.blocked.refusal(""));
    }
    let discard = judge.discard;
    // Git refuses submodules only after this function returns; do not discard anything first.
    if !discard.is_empty()
        && (walk
            .nested
            .iter()
            .any(|path| submodules.contains(&path.to_lowercase()))
            || git::git_path(target, "--absolute-git-dir")?
                .join("modules")
                .is_dir())
    {
        return Err(ApiError::new(
            "worktree_dirty",
            "worktree contains submodules, which Git cannot remove; nothing was removed",
        ));
    }
    let unlink = walk
        .links
        .into_iter()
        .filter(|link| !tracked.contains(link))
        .filter(|link| {
            !discard.iter().any(|root| {
                link.strip_prefix(root.as_str())
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
            })
        })
        .collect();
    Ok(Cleanup {
        discard: discard.into_iter().collect(),
        unlink,
    })
}

/// Delete the approved build output and unlink the links, before Git removes the checkout.
/// A failure stops here, with the worktree still registered.
pub(super) fn apply(target: &Path, cleanup: &Cleanup) -> Result<(), ApiError> {
    for relative in cleanup.discard.iter().chain(&cleanup.unlink) {
        delete(target, relative).map_err(|e| {
            ApiError::new(
                "worktree_discard_failed",
                format!("cannot delete {relative}: {e}; the worktree was kept"),
            )
        })?;
    }
    Ok(())
}

/// The first paths of a list, safe to print.
pub(super) fn listed(paths: &[String]) -> Vec<String> {
    paths.iter().take(LISTED).map(|path| shown(path)).collect()
}

fn shown(path: &str) -> String {
    path.chars()
        .take(LISTED_CHARS)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// The blocking paths of a refusal: `.env` files first, then the shallowest.
#[derive(Default)]
struct Blocked {
    first: BTreeSet<(bool, usize, String)>,
    total: usize,
}

impl Blocked {
    fn add(&mut self, path: String) {
        let name = path.rsplit('/').next().unwrap_or(&path);
        let key = (!name.starts_with(".env"), path.matches('/').count(), path);
        if self.first.insert(key) {
            self.total += 1;
            if self.first.len() > LISTED {
                self.first.pop_last();
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.total == 0
    }

    fn refusal(&self, hint: &str) -> ApiError {
        let names: Vec<String> = self.first.iter().map(|(_, _, path)| shown(path)).collect();
        let more = match self.total - names.len() {
            0 => String::new(),
            count => format!(" (+{count} more)"),
        };
        ApiError::new(
            "worktree_dirty",
            format!(
                "worktree contains modified, untracked or ignored files; preserve or clean them explicitly before removal. Blocking: {}{more}{hint}",
                names.join(", ")
            ),
        )
    }
}

struct Tracked(BTreeSet<String>);

impl Tracked {
    fn contains(&self, path: &str) -> bool {
        self.0.contains(&path.to_lowercase())
    }

    /// Whether any tracked file lives below the directory `path`.
    fn under(&self, path: &str) -> bool {
        let prefix = format!("{}/", path.to_lowercase());
        self.0
            .range(prefix.clone()..)
            .next()
            .is_some_and(|first| first.starts_with(&prefix))
    }
}

fn child(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_string()
    } else {
        format!("{directory}/{name}")
    }
}

/// Joined one component at a time: verbatim Windows paths do not accept `/`.
fn join(root: &Path, relative: &str) -> Result<PathBuf, ApiError> {
    let mut path = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        if part == "." || part == ".." || (cfg!(windows) && part.contains(['\\', ':'])) {
            return Err(unverified("a path leaves the worktree"));
        }
        path.push(part);
    }
    Ok(path)
}

fn entries(directory: &Path, budget: &mut Budget) -> Result<Vec<(String, fs::FileType)>, ApiError> {
    raw_entries(directory, budget)?
        .into_iter()
        .map(|(name, kind)| {
            let name = name
                .into_string()
                .map_err(|_| unverified("a file name is not valid Unicode"))?;
            Ok((name, kind))
        })
        .collect()
}

fn raw_entries(
    directory: &Path,
    budget: &mut Budget,
) -> Result<Vec<(OsString, fs::FileType)>, ApiError> {
    let unreadable =
        |e: io::Error| unverified(format_args!("cannot read {}: {e}", directory.display()));
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).map_err(unreadable)? {
        budget.entry()?;
        let entry = entry.map_err(unreadable)?;
        // Does not follow links; on Windows a junction also reports `is_symlink`.
        found.push((entry.file_name(), entry.file_type().map_err(unreadable)?));
    }
    Ok(found)
}

#[derive(Default)]
struct Walk {
    links: Vec<String>,
    /// Directories below the root that hold their own `.git`.
    nested: Vec<String>,
}

/// Every link and nested repository in the worktree. Runs for every removal, so a tracked
/// name that is not Unicode (possible on Unix) is only a problem if it names a link.
fn walk(root: &Path, budget: &mut Budget) -> Result<Walk, ApiError> {
    let mut walk = Walk::default();
    let mut pending = vec![(root.to_path_buf(), String::new(), true)];
    while let Some((path, directory, unicode)) = pending.pop() {
        for (name, kind) in raw_entries(&path, budget)? {
            let text = name.to_string_lossy();
            let readable = unicode && name.to_str().is_some();
            if !directory.is_empty() && text.eq_ignore_ascii_case(".git") {
                walk.nested.push(directory.clone());
            }
            if kind.is_symlink() {
                if !readable {
                    return Err(unverified("a link name is not valid Unicode"));
                }
                walk.links.push(child(&directory, &text));
            } else if kind.is_dir() {
                pending.push((path.join(&name), child(&directory, &text), readable));
            }
        }
    }
    Ok(walk)
}

struct Judge<'a> {
    root: &'a Path,
    main: Option<&'a Path>,
    tracked: &'a Tracked,
    nested: &'a [String],
    budget: Budget,
    discard: BTreeSet<String>,
    blocked: Blocked,
}

impl Judge<'_> {
    /// An ignored file or directory as Git reported it.
    fn ignored(&mut self, relative: &str) -> Result<(), ApiError> {
        self.budget.entry()?;
        let mut prefix = String::new();
        let mut directory = false;
        for part in relative.split('/') {
            prefix = child(&prefix, part);
            if part.eq_ignore_ascii_case(".git") {
                self.blocked.add(prefix);
                return Ok(());
            }
            let kind = fs::symlink_metadata(join(self.root, &prefix)?)
                .map_err(|e| unverified(format_args!("cannot inspect {}: {e}", shown(&prefix))))?
                .file_type();
            if kind.is_symlink() {
                return self.link(prefix);
            }
            directory = kind.is_dir();
            if directory && self.regenerable(&prefix, true)? {
                self.discard_directory(prefix);
                return Ok(());
            }
        }
        if directory {
            self.directory(prefix)
        } else {
            self.file(prefix)
        }
    }

    /// An ignored directory that is not build output as a whole: judge what it holds.
    fn directory(&mut self, relative: String) -> Result<(), ApiError> {
        let mut pending = vec![relative];
        while let Some(directory) = pending.pop() {
            for (name, kind) in entries(&join(self.root, &directory)?, &mut self.budget)? {
                let relative = child(&directory, &name);
                if name.eq_ignore_ascii_case(".git") {
                    self.blocked.add(relative);
                } else if kind.is_symlink() {
                    self.link(relative)?;
                } else if !kind.is_dir() {
                    self.file(relative)?;
                } else if self.regenerable(&relative, true)? {
                    self.discard_directory(relative);
                } else {
                    pending.push(relative);
                }
            }
        }
        Ok(())
    }

    fn discard_directory(&mut self, relative: String) {
        let inside = format!("{relative}/");
        match self
            .nested
            .iter()
            .find(|path| **path == relative || path.starts_with(&inside))
        {
            // A repository inside build output may hold commits that exist nowhere else.
            Some(repository) => self.blocked.add(child(repository, ".git")),
            None => {
                self.discard.insert(relative);
            }
        }
    }

    fn file(&mut self, relative: String) -> Result<(), ApiError> {
        if self.tracked.contains(&relative) {
            return Ok(());
        }
        if disposable(relative.rsplit('/').next().unwrap_or(&relative)) {
            self.discard.insert(relative);
        } else if !self.identical(&relative)? {
            self.blocked.add(relative);
        }
        Ok(())
    }

    /// A link holds no data of its own, but an ignored one can still be local configuration.
    fn link(&mut self, relative: String) -> Result<(), ApiError> {
        if self.tracked.contains(&relative) {
            return Ok(());
        }
        if self.regenerable(&relative, false)? {
            self.discard.insert(relative);
        } else if !self.same_link(&relative)? {
            self.blocked.add(relative);
        }
        Ok(())
    }

    /// `inspect_inside` is false for a link, whose contents must not be read.
    fn regenerable(&self, relative: &str, inspect_inside: bool) -> Result<bool, ApiError> {
        if self.tracked.contains(relative) || self.tracked.under(relative) {
            return Ok(false);
        }
        let (parent, name) = relative.rsplit_once('/').unwrap_or(("", relative));
        let inside = if inspect_inside {
            Some(join(self.root, relative)?)
        } else {
            None
        };
        Ok(build_output(
            &join(self.root, parent)?,
            name,
            inside.as_deref(),
        ))
    }

    /// The path in the main checkout, only if no component of it is a link: a link there could
    /// lead back into the worktree that is about to be deleted.
    fn counterpart(&self, relative: &str) -> Result<Option<(PathBuf, fs::Metadata)>, ApiError> {
        let Some(main) = self.main else {
            return Ok(None);
        };
        let mut path = main.to_path_buf();
        let mut parts = relative.split('/').peekable();
        while let Some(part) = parts.next() {
            path = join(&path, part)?;
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                return Ok(None);
            };
            if parts.peek().is_none() {
                return Ok(Some((path, metadata)));
            }
            if !metadata.is_dir() {
                return Ok(None);
            }
        }
        Ok(None)
    }

    fn same_link(&self, relative: &str) -> Result<bool, ApiError> {
        let Some((other, metadata)) = self.counterpart(relative)? else {
            return Ok(false);
        };
        Ok(metadata.file_type().is_symlink()
            && matches!(
                (fs::read_link(join(self.root, relative)?), fs::read_link(other)),
                (Ok(ours), Ok(theirs)) if ours == theirs
            ))
    }

    fn identical(&mut self, relative: &str) -> Result<bool, ApiError> {
        let Some((other, theirs)) = self.counterpart(relative)? else {
            return Ok(false);
        };
        let ours = join(self.root, relative)?;
        let Ok(metadata) = fs::symlink_metadata(&ours) else {
            return Ok(false);
        };
        if !metadata.is_file() || !theirs.is_file() || metadata.len() != theirs.len() {
            return Ok(false);
        }
        self.budget.read(metadata.len().saturating_mul(2))?;
        let (Ok(mut ours), Ok(mut theirs)) = (fs::File::open(ours), fs::File::open(other)) else {
            return Ok(false);
        };
        let (mut left, mut right) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
        loop {
            self.budget.time()?;
            let Ok(read) = ours.read(&mut left) else {
                return Ok(false);
            };
            if read == 0 {
                return Ok(matches!(theirs.read(&mut right), Ok(0)));
            }
            if theirs.read_exact(&mut right[..read]).is_err() || left[..read] != right[..read] {
                return Ok(false);
            }
        }
    }
}

fn disposable(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | ".eslintcache")
        || [".pyc", ".pyo", ".tsbuildinfo"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// Whether a directory is regenerable build, dependency or cache output. A name that could also
/// hold hand-written files needs evidence beside it or inside it.
fn build_output(parent: &Path, name: &str, inside: Option<&Path>) -> bool {
    let file = |path: PathBuf| fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    let beside = |names: &[&str]| names.iter().any(|name| file(parent.join(name)));
    let holds = |name: &str| inside.is_some_and(|inside| file(inside.join(name)));
    if holds("CACHEDIR.TAG") && inside.is_some_and(tagged_cache) {
        return true;
    }
    match name {
        "node_modules" | "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache"
        | ".tox" | ".nox" | ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache"
        | ".angular" | ".dart_tool" | ".gradle" => true,
        "target" => beside(&["Cargo.toml", "pom.xml"]),
        "build" => {
            beside(&[
                "package.json",
                "pyproject.toml",
                "setup.py",
                "build.gradle",
                "build.gradle.kts",
            ]) || holds("CMakeCache.txt")
        }
        "dist" => beside(&["package.json", "pyproject.toml", "setup.py"]),
        "out" => beside(&["package.json"]) || holds("CMakeCache.txt"),
        "coverage" => beside(&["package.json"]),
        "bin" | "obj" => dotnet_project(parent),
        ".venv" | "venv" => holds("pyvenv.cfg"),
        _ => false,
    }
}

/// <https://bford.info/cachedir/>: the signature, not only the file name, declares a cache.
fn tagged_cache(directory: &Path) -> bool {
    let mut start = [0; CACHE_TAG.len()];
    fs::File::open(directory.join("CACHEDIR.TAG"))
        .and_then(|mut tag| tag.read_exact(&mut start))
        .is_ok_and(|()| start == CACHE_TAG)
}

fn dotnet_project(directory: &Path) -> bool {
    fs::read_dir(directory).is_ok_and(|entries| {
        entries.take(1000).flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            [".csproj", ".fsproj", ".vbproj"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
    })
}

/// Remove one approved path without following a link, including in the directories above it.
fn delete(root: &Path, relative: &str) -> io::Result<()> {
    let mut path = root.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let link = metadata.file_type().is_symlink();
        if parts.peek().is_some() {
            if link {
                return Err(io::Error::other("a directory above it became a link"));
            }
        } else if link {
            // Removes the link itself: directory links and junctions need `remove_dir`.
            return fs::remove_dir(&path).or_else(|_| fs::remove_file(&path));
        } else if metadata.is_dir() {
            return fs::remove_dir_all(&path);
        } else {
            return fs::remove_file(&path).or_else(|error| {
                let mut permissions = metadata.permissions();
                if !cfg!(windows) || !permissions.readonly() {
                    return Err(error);
                }
                // Windows only: clearing the read-only attribute, not widening Unix modes.
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                fs::set_permissions(&path, permissions)?;
                fs::remove_file(&path)
            });
        }
    }
    Ok(())
}
