//! Whether a removed worktree's branch is merged into the default branch, and its deletion.
//! Only local branches are deleted, and only with the object ID the proof was made for.
use super::git;
use crate::api::ApiError;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

/// Newest default-branch commits searched for a squash merge.
const SCANNED_COMMITS: &str = "--max-count=200";
const PATCH_FLAGS: [&str; 7] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
    "--unified=3",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// What happens to the branch, and why.
#[derive(Debug)]
pub(super) struct Report {
    pub deleted: bool,
    pub reason: &'static str,
    detail: String,
    head: Option<String>,
    into: Option<String>,
}

impl Report {
    fn kept(reason: &'static str, detail: impl Into<String>, head: Option<String>) -> Self {
        Self {
            deleted: false,
            reason,
            detail: detail.into(),
            head,
            into: None,
        }
    }

    pub fn proven(&self) -> bool {
        self.reason.starts_with("merged_")
    }

    /// `flag` is `deleted`, or `would_delete` in a dry run.
    pub fn json(&self, flag: &str) -> Value {
        let mut value = json!({
            "reason": self.reason, "detail": self.detail, "head": self.head, "into": self.into,
        });
        value[flag] = json!(if flag == "deleted" {
            self.deleted
        } else {
            self.proven()
        });
        value
    }
}

/// Decide without changing anything. `removing` is a worktree about to go away, whose own
/// checkout of the branch does not count.
pub(super) fn evaluate(repo: &Path, branch: Option<&str>, removing: Option<&Path>) -> Report {
    let Some(branch) = branch else {
        return Report::kept(
            "detached_head",
            "the worktree had no branch checked out",
            None,
        );
    };
    decide(repo, branch, removing).unwrap_or_else(|e| {
        Report::kept(
            "check_failed",
            format!("cannot prove the branch is merged: {}", e.message),
            None,
        )
    })
}

/// Delete the branch a `proven` report was made for. It stays if it moved since the proof.
pub(super) fn delete(repo: &Path, branch: &str, mut report: Report) -> Report {
    if !report.proven() {
        return report;
    }
    let Some(head) = report.head.clone() else {
        return report;
    };
    let reference = format!("refs/heads/{branch}");
    let deleted = git::success(repo, &["update-ref", "--no-deref", "-d", &reference, &head]);
    if let Err(e) = deleted {
        return Report::kept(
            "ref_moved",
            format!(
                "the branch changed after it was checked, or could not be deleted: {}",
                e.message
            ),
            Some(head),
        );
    }
    // Another worktree may have checked it out between the check and the deletion.
    if !matches!(in_use(repo, branch, None), Ok(None)) {
        let restored = git::success(repo, &["update-ref", "--no-deref", &reference, &head, ""]);
        return Report::kept(
            "checked_out",
            match restored {
                Ok(_) => "another worktree checked the branch out; it was restored".into(),
                Err(e) => format!(
                    "another worktree checked the branch out and restoring it at {head} failed: {}",
                    e.message
                ),
            },
            Some(head),
        );
    }
    // As `git branch -d` does; a branch without upstream settings has no such section.
    let _ = git::run(
        repo,
        &["config", "--remove-section", &format!("branch.{branch}")],
    );
    report.deleted = true;
    report
}

fn decide(repo: &Path, branch: &str, removing: Option<&Path>) -> Result<Report, ApiError> {
    git::validate_branch(repo, branch)?;
    let reference = format!("refs/heads/{branch}^{{commit}}");
    let Some(head) = line(repo, &["rev-parse", "--verify", "--quiet", &reference])? else {
        return Ok(Report::kept("no_commit", "the branch has no commit", None));
    };
    let kept = |reason, detail: String| Ok(Report::kept(reason, detail, Some(head.clone())));
    let default = default_branch(repo)?;
    if default.protected.contains(&branch.to_lowercase()) {
        return kept(
            "default_branch",
            format!("{branch} is a default branch and is never deleted"),
        );
    }
    if let Some(path) = in_use(repo, branch, removing)? {
        return kept("checked_out", format!("the branch is in use by {path}"));
    }
    if default.targets.is_empty() {
        return kept(
            "default_unknown",
            "cannot tell which branch is the default".into(),
        );
    }
    for target in &default.targets {
        if let Some(reason) = proof(repo, &head, target)? {
            return Ok(Report {
                deleted: false,
                reason,
                detail: format!("every change on the branch is in {target}"),
                head: Some(head.clone()),
                into: Some(target.clone()),
            });
        }
    }
    kept(
        "not_merged",
        format!(
            "cannot prove the branch is merged into {}",
            default.targets.join(" or ")
        ),
    )
}

/// The first output line, or `None` when Git exits 1 to say there is no answer.
fn line(repo: &Path, args: &[&str]) -> Result<Option<String>, ApiError> {
    let output = git::run(repo, args)?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty()));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    Err(ApiError::new(
        "git_failed",
        String::from_utf8_lossy(&output.stderr).trim().to_string(),
    ))
}

fn exists(repo: &Path, reference: &str) -> Result<bool, ApiError> {
    Ok(
        git::run(repo, &["show-ref", "--verify", "--quiet", reference])?
            .status
            .success(),
    )
}

struct DefaultBranch {
    /// Lowercased names that are never deleted.
    protected: BTreeSet<String>,
    /// Full refs of the default branch: the local one and its remote-tracking copy.
    targets: Vec<String>,
}

fn default_branch(repo: &Path) -> Result<DefaultBranch, ApiError> {
    let refs = git::success(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname) %(symref)",
            "refs/remotes",
        ],
    )?;
    let refs = String::from_utf8_lossy(&refs);
    // (remote, branch) of every `refs/remotes/<remote>/HEAD`.
    let heads: Vec<(&str, &str)> = refs
        .lines()
        .filter_map(|line| {
            let (name, target) = line.split_once(' ')?;
            let prefix = name.strip_suffix("HEAD")?;
            let branch = target.strip_prefix(prefix)?;
            let remote = prefix.strip_prefix("refs/remotes/")?.strip_suffix('/')?;
            Some((remote, branch))
        })
        .collect();
    let configured = line(repo, &["config", "--get", "init.defaultBranch"])?;
    let advertised = heads
        .iter()
        .find(|(remote, _)| *remote == "origin")
        .or_else(|| {
            heads
                .iter()
                .all(|h| h.1 == heads[0].1)
                .then(|| heads.first())?
        });
    let mut name = advertised.map(|(_, branch)| branch.to_string());
    for candidate in [configured.as_deref(), Some("main"), Some("master")]
        .into_iter()
        .flatten()
    {
        if name.is_none() && exists(repo, &format!("refs/heads/{candidate}"))? {
            name = Some(candidate.to_string());
        }
    }
    let protected = ["main", "master"]
        .into_iter()
        .chain(configured.as_deref())
        .chain(heads.iter().map(|(_, branch)| *branch))
        .chain(name.as_deref())
        .map(str::to_lowercase)
        .collect();
    let mut targets = Vec::new();
    if let Some(name) = &name {
        let mut candidates = vec![
            format!("refs/heads/{name}"),
            format!("refs/remotes/origin/{name}"),
        ];
        if let Some((remote, _)) = advertised.filter(|(remote, _)| *remote != "origin") {
            candidates.push(format!("refs/remotes/{remote}/{name}"));
        }
        for reference in candidates {
            if exists(repo, &reference)? {
                targets.push(reference);
            }
        }
    }
    Ok(DefaultBranch { protected, targets })
}

/// Where the branch is checked out, or held by an unfinished rebase or bisect.
fn in_use(repo: &Path, branch: &str, removing: Option<&Path>) -> Result<Option<String>, ApiError> {
    let wanted = branch.to_lowercase();
    for entry in git::list(repo)? {
        let path = Path::new(&entry.path);
        if removing.is_some_and(|removing| super::same_path(path, removing)) {
            continue;
        }
        if entry
            .branch
            .is_some_and(|name| name.to_lowercase() == wanted)
        {
            return Ok(Some(entry.path));
        }
    }
    let common = git::git_path(repo, "--git-common-dir")?;
    let unreadable = |e: std::io::Error| {
        ApiError::new(
            "git_failed",
            format!("cannot read the state of other worktrees: {e}"),
        )
    };
    let mut directories = vec![common.clone()];
    match std::fs::read_dir(common.join("worktrees")) {
        Ok(entries) => {
            for entry in entries {
                directories.push(entry.map_err(unreadable)?.path());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(e)),
    }
    let reference = format!("refs/heads/{wanted}");
    for directory in directories {
        for state in [
            "rebase-merge/head-name",
            "rebase-merge/update-refs",
            "rebase-apply/head-name",
            "BISECT_START",
        ] {
            match std::fs::read_to_string(directory.join(state)) {
                Ok(text) => {
                    if text.lines().any(|line| {
                        let line = line.trim().to_lowercase();
                        line == reference || line == wanted
                    }) {
                        return Ok(Some(format!(
                            "an unfinished rebase or bisect ({})",
                            directory.display()
                        )));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(unreadable(e)),
            }
        }
    }
    Ok(None)
}

/// By ancestry, by a merge that would change nothing, or by the patch of a squash commit.
fn proof(repo: &Path, head: &str, target: &str) -> Result<Option<&'static str>, ApiError> {
    let ancestor = git::run(
        repo,
        &[
            "--no-replace-objects",
            "merge-base",
            "--is-ancestor",
            head,
            target,
        ],
    )?;
    if ancestor.status.success() {
        return Ok(Some("merged_ancestor"));
    }
    let Some(base) = line(repo, &["--no-replace-objects", "merge-base", target, head])? else {
        return Ok(None);
    };
    let changed = git::success(
        repo,
        &[
            "--no-replace-objects",
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &base,
            head,
        ],
    )?;
    let changed: BTreeSet<&[u8]> = changed
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
        .collect();
    // Commits that cancel each other out leave no content to prove: only ancestry counts.
    if changed.is_empty() {
        return Ok(None);
    }
    let merge = MergeCheck::new(repo)?;
    if merge.adds_nothing(repo, target, head)? {
        return Ok(Some("merged_tree"));
    }
    let candidates = squash_candidates(repo, &base, target, &changed)?;
    if candidates.is_empty() {
        return Ok(None);
    }
    let mut diff = vec!["--no-replace-objects", "diff"];
    diff.extend(PATCH_FLAGS);
    diff.extend([base.as_str(), head]);
    let mine = patch_ids(repo, &diff)?;
    let Some((mine, _)) = mine.first() else {
        return Ok(None);
    };
    let mut log = vec![
        "--no-replace-objects",
        "log",
        "--no-walk=unsorted",
        "--no-show-signature",
        "-p",
        "--format=commit %H",
    ];
    log.extend(PATCH_FLAGS);
    log.extend(candidates.iter().map(String::as_str));
    for (patch, commit) in patch_ids(repo, &log)? {
        // Patch IDs ignore whitespace; the merge at that commit does not.
        if patch == *mine && merge.adds_nothing(repo, &commit, head)? {
            return Ok(Some("merged_patch_id"));
        }
    }
    Ok(None)
}

/// `(patch ID, commit ID)` for each patch the `producer` command prints.
fn patch_ids(repo: &Path, producer: &[&str]) -> Result<Vec<(String, String)>, ApiError> {
    let output = git::pipe(repo, producer, &["patch-id", "--stable"])?;
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            let (patch, commit) = line.split_once(' ')?;
            Some((patch.to_string(), commit.trim().to_string()))
        })
        .collect())
}

/// Single-parent commits on `target` since `base` that touch exactly the branch's files.
fn squash_candidates(
    repo: &Path,
    base: &str,
    target: &str,
    changed: &BTreeSet<&[u8]>,
) -> Result<Vec<String>, ApiError> {
    let range = format!("{base}..{target}");
    let log = git::success(
        repo,
        &[
            "--no-replace-objects",
            "log",
            "-z",
            "--no-merges",
            "--no-renames",
            "--no-show-signature",
            "--name-only",
            "--format=%x01%H",
            SCANNED_COMMITS,
            &range,
        ],
    )?;
    let mut commits: Vec<(String, BTreeSet<&[u8]>)> = Vec::new();
    for field in log.split(|b| *b == 0).filter(|field| !field.is_empty()) {
        if let Some(commit) = field.strip_prefix(b"\x01") {
            commits.push((
                String::from_utf8_lossy(commit).trim().to_string(),
                BTreeSet::new(),
            ));
        } else if let Some((_, names)) = commits.last_mut() {
            names.insert(field.strip_prefix(b"\n").unwrap_or(field));
        }
    }
    Ok(commits
        .into_iter()
        .filter(|(_, names)| names == changed)
        .map(|(commit, _)| commit)
        .collect())
}

/// `git merge-tree` with everything that could silently drop a change switched off.
struct MergeCheck {
    options: Vec<String>,
}

impl MergeCheck {
    fn new(repo: &Path) -> Result<Self, ApiError> {
        // In-tree attributes such as `merge=union` are read from an empty tree instead.
        let Some(empty) = line(repo, &["hash-object", "-t", "tree", "--stdin"])? else {
            return Err(ApiError::new("git_failed", "cannot name the empty tree"));
        };
        let mut options = vec![
            format!("--attr-source={empty}"),
            "--no-replace-objects".into(),
            "-c".into(),
            "merge.renormalize=false".into(),
        ];
        // A custom merge driver such as `ours` must fail here rather than pick a side.
        let drivers = line_all(
            repo,
            &[
                "config",
                "--name-only",
                "--get-regexp",
                r"^merge\..*\.driver$",
            ],
        )?;
        for key in drivers {
            options.push("-c".into());
            options.push(format!("{key}=false"));
        }
        Ok(Self { options })
    }

    /// Whether merging `head` into `target` cleanly gives exactly `target`'s tree.
    fn adds_nothing(&self, repo: &Path, target: &str, head: &str) -> Result<bool, ApiError> {
        let mut args: Vec<&str> = self.options.iter().map(String::as_str).collect();
        args.extend(["merge-tree", "--write-tree", target, head]);
        let output = git::run(repo, &args)?;
        // Exit 1 is a conflict; other failures (an old Git) are no proof either.
        if !output.status.success() {
            return Ok(false);
        }
        let merged = String::from_utf8_lossy(&output.stdout);
        let tree = line(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{target}^{{tree}}"),
            ],
        )?;
        Ok(tree.is_some_and(|tree| merged.lines().next() == Some(tree.as_str())))
    }
}

fn line_all(repo: &Path, args: &[&str]) -> Result<Vec<String>, ApiError> {
    let output = git::run(repo, args)?;
    match output.status.code() {
        Some(0 | 1) => Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()),
        _ => Err(ApiError::new(
            "git_failed",
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        )),
    }
}
