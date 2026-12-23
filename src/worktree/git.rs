//! Git's NUL-delimited porcelain is used as data; user values are never shell code.
use crate::api::ApiError;
use crate::process_path::for_child;
use serde::Serialize;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(super) struct Entry {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: Option<String>,
    pub prunable: Option<String>,
    pub primary: bool,
}

pub(super) fn path_text(path: &Path) -> Result<&str, ApiError> {
    path.to_str()
        .ok_or_else(|| ApiError::invalid("worktree paths must be valid UTF-8"))
}

fn absolute(path: &str) -> Result<&Path, ApiError> {
    let value = Path::new(path);
    if path.is_empty() || path.contains('\0') || !value.is_absolute() {
        return Err(ApiError::invalid(
            "worktree paths must be absolute and must not contain NUL",
        ));
    }
    Ok(value)
}

pub(super) fn existing_dir(path: &str) -> Result<PathBuf, ApiError> {
    let path = absolute(path)?;
    let path = path.canonicalize().map_err(|e| {
        ApiError::new(
            "path_not_found",
            format!("cannot resolve {}: {e}", path.display()),
        )
    })?;
    if !path.is_dir() {
        return Err(ApiError::invalid("worktree path must be a directory"));
    }
    path_text(&path)?;
    Ok(path)
}

pub(super) fn new_target(path: &str) -> Result<PathBuf, ApiError> {
    let path = absolute(path)?;
    match path.symlink_metadata() {
        Ok(_) => {
            return Err(ApiError::new(
                "worktree_exists",
                "destination already exists; choose a new path or open an existing worktree",
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(ApiError::invalid(format!(
                "cannot inspect destination: {e}"
            )));
        }
    }
    let mut ancestor = path;
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        let part = ancestor
            .file_name()
            .ok_or_else(|| ApiError::invalid("cannot resolve destination parent"))?;
        suffix.push(part.to_os_string());
        ancestor = ancestor
            .parent()
            .ok_or_else(|| ApiError::invalid("destination has no parent"))?;
    }
    let mut target = ancestor
        .canonicalize()
        .map_err(|e| ApiError::invalid(format!("cannot resolve destination parent: {e}")))?;
    if !target.is_dir() {
        return Err(ApiError::invalid("destination parent must be a directory"));
    }
    for part in suffix.into_iter().rev() {
        target.push(part);
    }
    path_text(&target)?;
    Ok(target)
}

/// Git with hooks, fsmonitor, prompts and inherited repository variables switched off.
fn command(repo: &Path, args: &[&str]) -> Result<Command, ApiError> {
    let mut command = Command::new("git");
    // An existing executable is a file, so no post-checkout hook can exist below it.
    // This avoids relying on platform-specific /dev/null or creating temporary hook dirs.
    let mut no_hooks = OsString::from("core.hooksPath=");
    let executable = std::env::current_exe()
        .map_err(|e| ApiError::new("git_failed", format!("cannot disable Git hooks: {e}")))?;
    no_hooks.push(for_child(&executable)?);
    command
        .arg("-C")
        .arg(for_child(repo)?)
        .arg("-c")
        .arg(no_hooks)
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"]);
    // Without this, Git for Windows skips deep build directories with only a warning.
    #[cfg(windows)]
    command.args(["-c", "core.longpaths=true"]);
    command
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    // A server started from another worktree must not accidentally operate on that repo.
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
        "GIT_NAMESPACE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(key);
    }
    crate::brand::configure_child(&mut command)
        .map_err(|error| ApiError::new("git_failed", error.to_string()))?;
    Ok(command)
}

fn spawn_error(e: std::io::Error) -> ApiError {
    ApiError::new(
        if e.kind() == std::io::ErrorKind::NotFound {
            "git_not_found"
        } else {
            "git_failed"
        },
        format!("cannot run Git: {e}"),
    )
}

pub(super) fn run(repo: &Path, args: &[&str]) -> Result<Output, ApiError> {
    command(repo, args)?.output().map_err(spawn_error)
}

/// `git <producer> | git <consumer>`, without buffering the producer's output here.
pub(super) fn pipe(repo: &Path, producer: &[&str], consumer: &[&str]) -> Result<Vec<u8>, ApiError> {
    let mut first = command(repo, producer)?
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(spawn_error)?;
    let output = match first.stdout.take() {
        Some(stdout) => command(repo, consumer)?.stdin(stdout).output(),
        None => Err(std::io::Error::other("missing pipe")),
    };
    let status = first.wait().map_err(spawn_error)?;
    let output = output.map_err(spawn_error)?;
    if !output.status.success() {
        return Err(failure(&output));
    }
    if !status.success() {
        return Err(ApiError::new(
            "git_failed",
            format!("Git exited with {status}"),
        ));
    }
    Ok(output.stdout)
}

fn failure(output: &Output) -> ApiError {
    let stderr: String = String::from_utf8_lossy(&output.stderr)
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(2000)
        .collect();
    ApiError::new(
        "git_failed",
        format!("Git exited with {}: {}", output.status, stderr.trim()),
    )
}

pub(super) fn success(repo: &Path, args: &[&str]) -> Result<Vec<u8>, ApiError> {
    let output = run(repo, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failure(&output))
    }
}

pub(super) fn repository(path: &str) -> Result<PathBuf, ApiError> {
    let path = existing_dir(path)?;
    let output = run(&path, &["rev-parse", "--show-toplevel"])?;
    if !output.status.success() {
        return Err(ApiError::new(
            "not_git_repository",
            format!("{} is not a Git checkout", path.display()),
        ));
    }
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|_| ApiError::invalid("repository path must be valid UTF-8"))?;
    // Git appends one LF. Do not trim real whitespace in the repository's name.
    let root = stdout.strip_suffix('\n').unwrap_or(stdout);
    existing_dir(root)
}

pub(super) fn list(repo: &Path) -> Result<Vec<Entry>, ApiError> {
    parse(&success(repo, &["worktree", "list", "--porcelain", "-z"])?)
}

pub(super) fn git_path(repo: &Path, flag: &str) -> Result<PathBuf, ApiError> {
    let output = success(repo, &["rev-parse", "--path-format=absolute", flag])?;
    let text = std::str::from_utf8(&output)
        .map_err(|_| ApiError::new("invalid_git_output", "Git returned a non-UTF-8 directory"))?;
    existing_dir(text.strip_suffix('\n').unwrap_or(text))
}

/// A stale registration or changed .git pointer must never authorize a removal.
pub(super) fn validate_checkout(repo: &Path, target: &Path, primary: bool) -> Result<(), ApiError> {
    let mismatch = || {
        ApiError::new(
            "worktree_mismatch",
            "checkout .git directory does not match this repository's worktree registration",
        )
    };
    if repository(path_text(target)?)? != target
        || git_path(repo, "--git-common-dir")? != git_path(target, "--git-common-dir")?
    {
        return Err(mismatch());
    }
    if !primary {
        let directory = git_path(target, "--absolute-git-dir")?;
        let backlink = std::fs::read_to_string(directory.join("gitdir")).map_err(|_| mismatch())?;
        let backlink = Path::new(backlink.strip_suffix('\n').unwrap_or(&backlink))
            .canonicalize()
            .map_err(|_| mismatch())?;
        if backlink != target.join(".git").canonicalize().map_err(|_| mismatch())? {
            return Err(mismatch());
        }
    }
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Vec<Entry>, ApiError> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ApiError::new(
            "invalid_git_output",
            "Git returned a non-UTF-8 worktree path",
        )
    })?;
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    for field in text.split('\0') {
        if field.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        let (key, value) = field.split_once(' ').unwrap_or((field, ""));
        if key == "worktree" {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(Entry {
                path: value.into(),
                primary: entries.is_empty(),
                ..Entry::default()
            });
            continue;
        }
        let entry = current.as_mut().ok_or_else(|| {
            ApiError::new("invalid_git_output", "Git worktree record has no path")
        })?;
        match key {
            "HEAD" => entry.head = Some(value.into()),
            "branch" => {
                entry.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).into())
            }
            "detached" => entry.detached = true,
            "bare" => entry.bare = true,
            "locked" => entry.locked = Some(value.into()),
            "prunable" => entry.prunable = Some(value.into()),
            _ => {} // Future optional fields must not break older Crew versions.
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    if entries.is_empty() || entries.iter().any(|e| e.path.is_empty()) {
        return Err(ApiError::new(
            "invalid_git_output",
            "Git returned an empty worktree listing",
        ));
    }
    Ok(entries)
}

pub(super) fn validate_branch(repo: &Path, branch: &str) -> Result<(), ApiError> {
    if branch.is_empty()
        || branch.starts_with('-')
        || branch == "HEAD"
        || branch.chars().any(char::is_control)
    {
        return Err(ApiError::invalid(
            "branch must be a valid literal Git branch name",
        ));
    }
    let reference = format!("refs/heads/{branch}");
    if !run(repo, &["check-ref-format", &reference])?
        .status
        .success()
    {
        return Err(ApiError::invalid(
            "branch must be a valid literal Git branch name",
        ));
    }
    Ok(())
}

pub(super) fn create(
    repo: &Path,
    target: &Path,
    branch: &str,
    base: Option<&str>,
) -> Result<(), ApiError> {
    let argument = for_child(target)?;
    let path = path_text(&argument)?;
    let reference = format!("refs/heads/{branch}");
    let exists = run(repo, &["show-ref", "--verify", "--quiet", &reference])?;
    if exists.status.success() {
        if base.is_some() {
            return Err(ApiError::invalid(
                "--base can only be used when creating a new branch",
            ));
        }
        success(repo, &["worktree", "add", "--", path, branch])?;
    } else if exists.status.code() == Some(1) {
        let base = base.unwrap_or("HEAD");
        if base.is_empty() || base.chars().any(char::is_control) {
            return Err(ApiError::invalid(
                "base must be a nonempty Git revision without control characters",
            ));
        }
        let expression = format!("{base}^{{commit}}");
        let output = run(
            repo,
            &["rev-parse", "--verify", "--end-of-options", &expression],
        )?;
        if !output.status.success() {
            return Err(ApiError::new(
                "invalid_base",
                "base does not resolve to a commit",
            ));
        }
        let commit = std::str::from_utf8(&output.stdout)
            .map_err(|_| ApiError::new("invalid_git_output", "Git returned an invalid commit ID"))?
            .trim();
        if commit.is_empty() || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ApiError::new(
                "invalid_git_output",
                "Git returned an invalid commit ID",
            ));
        }
        success(repo, &["worktree", "add", "-b", branch, "--", path, commit])?;
    } else {
        return Err(failure(&exists));
    }
    Ok(())
}

/// One `git status` record. `path` is `/`-separated, without the directory's trailing slash.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Change {
    pub path: String,
    pub ignored: bool,
}

/// Modified, untracked and ignored paths. `ignored` is the `--ignored` argument: `--ignored`
/// lists every ignored file, `--ignored=matching` one record for an ignored directory.
pub(super) fn status(path: &Path, ignored: &str) -> Result<Vec<Change>, ApiError> {
    let output = command(
        path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            ignored,
        ],
    )?
    // The warning checked below must not be translated.
    .env("LC_ALL", "C")
    .output()
    .map_err(spawn_error)?;
    if !output.status.success() {
        return Err(failure(&output));
    }
    if skipped_directory(path, &String::from_utf8_lossy(&output.stderr)) {
        return Err(ApiError::new(
            "worktree_unverified",
            "Git could not read every directory of this worktree; nothing was removed",
        ));
    }
    parse_status(&output.stdout)
}

/// Git reports success after skipping a directory it cannot read; that listing proves nothing.
/// A link (say, a junction whose target is gone) is the exception: links are never followed,
/// so nothing behind one is at stake.
fn skipped_directory(root: &Path, stderr: &str) -> bool {
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix("warning: could not open directory '"))
        .any(|rest| {
            let Some((directory, _)) = rest.rsplit_once("': ") else {
                return true;
            };
            let mut path = root.to_path_buf();
            path.extend(directory.split('/').filter(|part| !part.is_empty()));
            !std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
        })
}

fn parse_status(bytes: &[u8]) -> Result<Vec<Change>, ApiError> {
    let invalid = || {
        ApiError::new(
            "worktree_unverified",
            "Git returned a status record that cannot be checked; nothing was removed",
        )
    };
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let mut fields = text.split('\0').filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(field) = fields.next() {
        let state = field.get(..2).ok_or_else(invalid)?;
        let path = field.get(3..).ok_or_else(invalid)?;
        // Renames and copies carry their source path in the next field.
        if state.contains(['R', 'C']) {
            fields.next().ok_or_else(invalid)?;
        }
        changes.push(Change {
            path: path.trim_end_matches('/').into(),
            ignored: state == "!!",
        });
    }
    Ok(changes)
}

/// Every tracked path, lowercased so that a case-only difference on disk still matches, and
/// the lowercased paths of the submodule entries among them.
pub(super) fn tracked(path: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>), ApiError> {
    let output = success(path, &["ls-files", "-z", "--stage"])?;
    // Lossy matches the lossy names of the directory walk.
    let text = String::from_utf8_lossy(&output);
    let (mut files, mut submodules) = (BTreeSet::new(), BTreeSet::new());
    for record in text.split('\0').filter(|record| !record.is_empty()) {
        let (info, name) = record
            .split_once('\t')
            .ok_or_else(|| ApiError::new("invalid_git_output", "Git returned an invalid index"))?;
        let name = name.to_lowercase();
        if info.starts_with("160000 ") {
            submodules.insert(name.clone());
        }
        files.insert(name);
    }
    Ok((files, submodules))
}

pub(super) fn remove(repo: &Path, target: &Path) -> Result<(), ApiError> {
    let argument = for_child(target)?;
    success(repo, &["worktree", "remove", "--", path_text(&argument)?])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nul_records_preserve_unicode_spaces_newlines_and_flags() {
        let entries = parse(b"worktree /repo one\0HEAD abc\0branch refs/heads/main\0\0worktree /tmp/\xe4\xb8\xad\xe6\x96\x87\nline\0HEAD def\0detached\0locked reason with spaces\0prunable stale record\0\0").unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].primary);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert_eq!(entries[1].path, "/tmp/中文\nline");
        assert!(!entries[1].primary);
        assert!(entries[1].detached);
        assert_eq!(entries[1].locked.as_deref(), Some("reason with spaces"));
        assert_eq!(entries[1].prunable.as_deref(), Some("stale record"));
    }
    #[test]
    fn status_records_keep_names_and_consume_rename_sources() {
        let changes = parse_status(
            "R  new\0old\0!! node_modules/\0?? 中文 name\nline\0 M a.txt\0".as_bytes(),
        )
        .unwrap();
        let paths: Vec<_> = changes
            .iter()
            .map(|c| (c.path.as_str(), c.ignored))
            .collect();
        assert_eq!(
            paths,
            [
                ("new", false),
                ("node_modules", true),
                ("中文 name\nline", false),
                ("a.txt", false),
            ]
        );
        for bytes in [b"R  new\0".as_slice(), b"x\0", b"?? bad\xff\0"] {
            assert_eq!(parse_status(bytes).unwrap_err().code, "worktree_unverified");
        }
    }
    #[test]
    fn an_unreadable_directory_makes_the_listing_unproven() {
        let root = std::env::temp_dir();
        let warning = |name: &str| {
            format!("warning: could not open directory '{name}/': Permission denied\n")
        };
        assert!(skipped_directory(&root, &warning("no-such-link")));
        assert!(skipped_directory(
            &root,
            "warning: could not open directory 'x"
        ));
        assert!(!skipped_directory(
            &root,
            "warning: in the working copy of 'a', LF will be replaced by CRLF\n"
        ));
    }
    #[test]
    fn invalid_porcelain_is_not_a_successful_empty_list() {
        for bytes in [
            b"".as_slice(),
            b"worktree \0\0",
            b"worktree /bad\xff\0",
            b"HEAD abc\0",
        ] {
            assert_eq!(parse(bytes).unwrap_err().code, "invalid_git_output");
        }
    }
}
