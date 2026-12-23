//! Removal with the opt-in flags against real temporary repositories.
use super::*;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git is required for worktree tests");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn write(dir: &Path, relative: &str, content: &str) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn commit(dir: &Path, relative: &str, content: &str) {
    write(dir, relative, content);
    git(dir, &["add", "-f", "--", relative]);
    git(dir, &["commit", "-q", "-m", relative]);
}

/// A junction on Windows, which needs no privilege; a symlink elsewhere.
fn link_directory(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let output = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            // `mklink` reads a `/` in a path as the start of a switch.
            .arg(link.components().collect::<PathBuf>())
            .arg(target.components().collect::<PathBuf>())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "mklink: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

struct Repo {
    root: PathBuf,
    main: PathBuf,
    shared: Shared,
}

impl Repo {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "crewdesk-wt-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let main = root.join("repo");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "crew"),
            ("user.email", "crew@example.invalid"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            git(&main, &["config", key, value]);
        }
        // No trailing slashes, so the patterns also match a symlink on Unix.
        commit(
            &main,
            ".gitignore",
            "target\nnode_modules\n.env\n*.local\ncache\n*.pyc\n",
        );
        commit(&main, "Cargo.toml", "[package]\n");
        commit(&main, "file.txt", "one\ntwo\nthree\n");
        Self {
            root,
            main,
            shared: Arc::new(Mutex::new(crate::server::test_state())),
        }
    }

    fn worktree(&self, branch: &str) -> PathBuf {
        let path = self.root.join(branch);
        git(
            &self.main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
            ],
        );
        path
    }

    fn request(&self, worktree: &Path, discard: bool, delete: bool) -> Request {
        Request::Remove {
            repo: self.main.to_str().unwrap().into(),
            path: worktree.to_str().unwrap().into(),
            discard_build_output: discard,
            delete_merged_branch: delete,
        }
    }

    fn remove(&self, worktree: &Path, discard: bool, delete: bool) -> Result<Value, ApiError> {
        match handle(&self.shared, self.request(worktree, discard, delete))? {
            Reply::Json(value) => Ok(value),
            Reply::Text(text) => panic!("{text}"),
        }
    }

    fn plan(&self, worktree: &Path, discard: bool, delete: bool) -> Result<Value, ApiError> {
        plan_remove(&self.shared, self.request(worktree, discard, delete))
    }

    fn has_branch(&self, name: &str) -> bool {
        !git(&self.main, &["branch", "--list", name]).is_empty()
    }

    /// A directory outside every checkout, with a file that must survive.
    fn outside(&self) -> PathBuf {
        let outside = self.root.join("outside");
        write(&outside, "precious.txt", "keep");
        outside
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn refusal(result: Result<Value, ApiError>) -> String {
    let error = result.unwrap_err();
    assert_eq!(error.code, "worktree_dirty", "{}", error.message);
    error.message
}

#[test]
fn build_output_refuses_by_default_and_is_discarded_with_the_flag() {
    let repo = Repo::new();
    let wt = repo.worktree("built");
    write(&wt, "target/debug/app.bin", "binary");
    write(&wt, "node_modules/pkg/index.js", "js");
    write(&wt, "scripts/__cache.pyc", "pyc");

    let message = refusal(repo.remove(&wt, false, false));
    assert!(message.contains("target"), "{message}");
    assert!(message.contains("--discard-build-output"), "{message}");
    assert!(wt.join("target/debug/app.bin").is_file());

    let plan = repo.plan(&wt, true, false).unwrap();
    let discard = plan["remove"]["discarded"].to_string();
    assert!(discard.contains("target") && discard.contains("node_modules"));
    assert_eq!(plan["remove"]["discarded_count"], 3, "{plan}");
    assert!(
        wt.join("target/debug/app.bin").is_file(),
        "a plan deletes nothing"
    );

    let reply = repo.remove(&wt, true, false).unwrap();
    assert_eq!(reply["removed"], true, "{reply}");
    assert_eq!(reply["discarded_count"], 3, "{reply}");
    assert_eq!(reply["branch_deleted"], false);
    assert!(reply.get("branch_result").is_none(), "{reply}");
    assert!(!wt.exists());
    assert!(repo.has_branch("built"));
}

#[test]
fn ambiguous_names_need_evidence_and_secrets_still_block() {
    let repo = Repo::new();
    let wt = repo.worktree("secrets");
    // `sub` has no Cargo.toml and this `target` no cache tag: it could be anything.
    write(&wt, "sub/target/notes", "hand written");
    write(&wt, ".env", "TOKEN=1");
    write(&wt, "target/debug/app.bin", "binary");

    let message = refusal(repo.remove(&wt, true, false));
    assert!(message.contains(".env"), "{message}");
    assert!(message.contains("sub/target/notes"), "{message}");
    assert!(!message.contains("app.bin"), "{message}");
    assert!(wt.join("target/debug/app.bin").is_file());

    std::fs::remove_file(wt.join(".env")).unwrap();
    write(
        &wt,
        "sub/target/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    );
    repo.remove(&wt, true, false).unwrap();
    assert!(!wt.exists());
}

#[test]
fn a_tracked_file_keeps_its_directory_from_being_discarded() {
    let repo = Repo::new();
    commit(&repo.main, "node_modules/vendored.js", "tracked");
    let wt = repo.worktree("vendored");
    write(&wt, "node_modules/local-notes", "not tracked");
    let message = refusal(repo.remove(&wt, true, false));
    assert!(message.contains("node_modules/local-notes"), "{message}");
    assert!(wt.join("node_modules/vendored.js").is_file());
}

#[test]
fn ignored_files_identical_to_the_main_checkout_do_not_block() {
    let repo = Repo::new();
    for relative in [".env", "cache/中文 設定.json", "cache/deep/a b"] {
        write(&repo.main, relative, "same\r\n");
    }
    let wt = repo.worktree("copies");
    for relative in [".env", "cache/中文 設定.json", "cache/deep/a b"] {
        write(&wt, relative, "same\r\n");
    }
    // Byte identity: a different line ending is a different file.
    write(&wt, "cache/deep/a b", "same\n");
    let message = refusal(repo.remove(&wt, true, false));
    assert!(message.contains("cache/deep/a b"), "{message}");
    assert!(
        !message.contains(".env") && !message.contains("中文"),
        "{message}"
    );
    refusal(repo.remove(&wt, false, false));

    write(&wt, "cache/deep/a b", "same\r\n");
    repo.remove(&wt, true, false).unwrap();
    assert!(!wt.exists());
    assert_eq!(
        std::fs::read_to_string(repo.main.join(".env")).unwrap(),
        "same\r\n"
    );
}

#[test]
fn nothing_behind_a_junction_is_deleted() {
    let repo = Repo::new();
    let outside = repo.outside();
    let wt = repo.worktree("linked");
    std::fs::create_dir_all(wt.join("target")).unwrap();
    link_directory(&outside, &wt.join("target/inside-build-output"));
    link_directory(&outside, &wt.join("node_modules"));

    repo.remove(&wt, true, false).unwrap();
    assert!(!wt.exists());
    assert_eq!(
        std::fs::read_to_string(outside.join("precious.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn an_unknown_link_blocks_and_is_not_followed() {
    let repo = Repo::new();
    let outside = repo.outside();
    let wt = repo.worktree("unknown-link");
    link_directory(&outside, &wt.join("cache"));
    for discard in [false, true] {
        let message = refusal(repo.remove(&wt, discard, false));
        assert!(message.contains("cache"), "{message}");
        assert!(outside.join("precious.txt").is_file());
    }
}

#[test]
fn a_link_git_does_not_report_is_unlinked_without_following_it() {
    let repo = Repo::new();
    let empty = repo.root.join("empty-outside");
    std::fs::create_dir_all(empty.join("kept-subdirectory")).unwrap();
    let wt = repo.worktree("empty-link");
    // Windows Git reports nothing for a junction to a directory without files.
    #[cfg(windows)]
    {
        link_directory(&empty, &wt.join("shared"));
        repo.remove(&wt, false, false).unwrap();
        assert!(!wt.exists(), "no leftover directory holding the junction");
    }
    #[cfg(unix)]
    {
        link_directory(&empty, &wt.join("shared"));
        refusal(repo.remove(&wt, false, false));
    }
    assert!(empty.join("kept-subdirectory").is_dir());
}

/// Common after `npm link`: Git warns that it cannot open the link and reports success.
#[test]
fn a_link_to_a_missing_directory_does_not_stop_the_removal() {
    for discard in [false, true] {
        let repo = Repo::new();
        let wt = repo.worktree("dangling");
        let gone = repo.root.join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::create_dir_all(wt.join("node_modules")).unwrap();
        link_directory(&gone, &wt.join("node_modules").join("linked-package"));
        #[cfg(windows)]
        link_directory(&gone, &wt.join("untracked-link"));
        std::fs::remove_dir(&gone).unwrap();
        // On Unix the symlink is itself an ignored file, so only the flag allows it.
        if cfg!(unix) && !discard {
            refusal(repo.remove(&wt, discard, false));
            continue;
        }
        repo.remove(&wt, discard, false).unwrap();
        assert!(!wt.exists(), "discard={discard}");
    }
}

#[test]
fn a_junction_replacing_a_tracked_directory_refuses() {
    let repo = Repo::new();
    commit(&repo.main, "assets/data.txt", "tracked");
    let wt = repo.worktree("replaced");
    std::fs::remove_dir_all(wt.join("assets")).unwrap();
    link_directory(&repo.main.join("assets"), &wt.join("assets"));
    for discard in [false, true] {
        refusal(repo.remove(&wt, discard, false));
        assert!(repo.main.join("assets/data.txt").is_file());
        assert!(wt.is_dir());
    }
}

#[test]
fn a_repository_inside_build_output_blocks() {
    let repo = Repo::new();
    let wt = repo.worktree("nested");
    let nested = wt.join("node_modules/checkout");
    std::fs::create_dir_all(&nested).unwrap();
    git(&nested, &["init", "-q"]);
    let message = refusal(repo.remove(&wt, true, false));
    assert!(message.contains("node_modules/checkout/.git"), "{message}");
    assert!(nested.join(".git").is_dir());
}

#[test]
fn long_and_non_ascii_build_output_is_removed() {
    let repo = Repo::new();
    let wt = repo.worktree("long");
    let mut deep = wt.canonicalize().unwrap().join("node_modules");
    for _ in 0..8 {
        deep.push("套件-package-with-a-long-name");
    }
    std::fs::create_dir_all(&deep).unwrap();
    let file = deep.join("index.js");
    std::fs::write(&file, "js").unwrap();
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
    write(&wt, "keep.local", "local");

    let message = refusal(repo.remove(&wt, true, false));
    assert!(message.contains("Blocking: keep.local"), "{message}");
    std::fs::remove_file(wt.join("keep.local")).unwrap();
    repo.remove(&wt, true, false).unwrap();
    assert!(!wt.exists());
}

#[test]
fn a_check_that_runs_out_of_budget_is_unsafe() {
    let repo = Repo::new();
    write(&repo.main, "cache/big", "0123456789");
    let wt = repo.worktree("budget");
    write(&wt, "cache/big", "0123456789");
    let target = wt.canonicalize().unwrap();
    let main = repo.main.canonicalize().unwrap();
    let inspect = |limits| files::inspect(&target, Some(&main), true, limits);
    inspect(files::Limits::default()).unwrap();
    let default = files::Limits::default();
    for limits in [
        files::Limits {
            entries: 2,
            ..default
        },
        files::Limits {
            bytes: 19,
            ..default
        },
        files::Limits {
            time: std::time::Duration::ZERO,
            ..default
        },
    ] {
        assert_eq!(inspect(limits).unwrap_err().code, "worktree_unverified");
    }
}

#[test]
fn removal_works_when_repo_points_at_the_worktree_itself() {
    let repo = Repo::new();
    let wt = repo.worktree("self");
    let path = wt.to_str().unwrap().to_string();
    let reply = handle(
        &repo.shared,
        Request::Remove {
            repo: path.clone(),
            path,
            discard_build_output: false,
            delete_merged_branch: true,
        },
    )
    .unwrap();
    let Reply::Json(reply) = reply else { panic!() };
    assert_eq!(reply["branch_deleted"], true, "{reply}");
    assert!(!wt.exists());
    assert!(!repo.has_branch("self"));
}

/// Remove with `--delete-merged-branch` and return `branch_result`.
fn settle(repo: &Repo, worktree: &Path, branch: &str) -> Value {
    let plan = repo.plan(worktree, false, true).unwrap();
    assert!(repo.has_branch(branch), "a plan deletes nothing");
    let reply = repo.remove(worktree, false, true).unwrap();
    assert_eq!(reply["removed"], true, "{reply}");
    let result = reply["branch_result"].clone();
    assert_eq!(reply["branch_deleted"], result["deleted"], "{reply}");
    assert_eq!(
        plan["remove"]["branch_result"]["would_delete"], result["deleted"],
        "{plan} {reply}"
    );
    assert_eq!(plan["remove"]["branch_result"]["reason"], result["reason"]);
    assert_eq!(
        repo.has_branch(branch),
        result["deleted"] != true,
        "{reply}"
    );
    assert!(!worktree.exists());
    result
}

#[test]
fn a_branch_in_the_default_branch_history_is_deleted() {
    let repo = Repo::new();
    let wt = repo.worktree("feat/ancestor");
    commit(&wt, "new.txt", "new");
    git(
        &repo.main,
        &["merge", "-q", "--no-ff", "--no-edit", "feat/ancestor"],
    );
    git(
        &repo.main,
        &["config", "branch.feat/ancestor.merge", "refs/heads/main"],
    );
    let head = git(&wt, &["rev-parse", "HEAD"]);
    let result = settle(&repo, &wt, "feat/ancestor");
    assert_eq!(result["reason"], "merged_ancestor", "{result}");
    assert_eq!(result["head"], head.as_str());
    assert_eq!(result["into"], "refs/heads/main");
    assert!(
        !git(&repo.main, &["config", "--list"]).contains("branch.feat/ancestor"),
        "branch settings go with the branch"
    );
}

#[test]
fn a_squash_merged_branch_is_deleted_by_its_merge_result() {
    let repo = Repo::new();
    let wt = repo.worktree("squashed");
    commit(&wt, "file.txt", "one\nTWO\nthree\n");
    commit(&wt, "other.txt", "other");
    git(&repo.main, &["merge", "-q", "--squash", "squashed"]);
    git(&repo.main, &["commit", "-q", "-m", "squash"]);
    commit(&repo.main, "later.txt", "later");
    let result = settle(&repo, &wt, "squashed");
    assert_eq!(result["reason"], "merged_tree", "{result}");
}

#[test]
fn a_squash_merge_edited_afterwards_is_found_by_patch_id() {
    let repo = Repo::new();
    let wt = repo.worktree("patched");
    commit(&wt, "file.txt", "one\nTWO\nthree\n");
    git(&repo.main, &["merge", "-q", "--squash", "patched"]);
    git(&repo.main, &["commit", "-q", "-m", "squash"]);
    commit(&repo.main, "file.txt", "one\ntwo again\nthree\n");
    let result = settle(&repo, &wt, "patched");
    assert_eq!(result["reason"], "merged_patch_id", "{result}");
}

#[test]
fn unmerged_work_keeps_the_branch() {
    let repo = Repo::new();
    let wt = repo.worktree("unmerged");
    commit(&wt, "new.txt", "new");
    let result = settle(&repo, &wt, "unmerged");
    assert_eq!(result["reason"], "not_merged", "{result}");

    // Differs from the default branch only in whitespace, which patch IDs ignore.
    let wt = repo.worktree("whitespace");
    commit(&wt, "file.txt", "one\n  two\nthree\n");
    commit(&repo.main, "file.txt", "one\n      two\nthree\n");
    let result = settle(&repo, &wt, "whitespace");
    assert_eq!(result["reason"], "not_merged", "{result}");

    // Commits that cancel out are not in the default branch either.
    let wt = repo.worktree("reverted");
    commit(&wt, "new.txt", "new");
    git(&wt, &["revert", "--no-edit", "HEAD"]);
    let result = settle(&repo, &wt, "reverted");
    assert_eq!(result["reason"], "not_merged", "{result}");
}

#[test]
fn merge_drivers_and_attributes_cannot_fake_a_merge() {
    let repo = Repo::new();
    commit(&repo.main, ".gitattributes", "file.txt merge=ours\n");
    git(&repo.main, &["config", "merge.ours.driver", "true"]);
    let wt = repo.worktree("driver");
    commit(&wt, "file.txt", "one\nmine\nthree\n");
    commit(&repo.main, "file.txt", "one\ntheirs\nthree\n");
    let result = settle(&repo, &wt, "driver");
    assert_eq!(result["reason"], "not_merged", "{result}");

    commit(&repo.main, ".gitattributes", "file.txt merge=union\n");
    let wt = repo.worktree("union");
    commit(&wt, "file.txt", "one\nthree\n");
    commit(&repo.main, "file.txt", "one\nchanged\nthree\n");
    let result = settle(&repo, &wt, "union");
    assert_eq!(result["reason"], "not_merged", "{result}");
}

#[test]
fn default_branches_are_never_deleted() {
    let repo = Repo::new();
    git(&repo.main, &["switch", "-q", "-c", "parked"]);
    let wt = repo.root.join("main-wt");
    git(
        &repo.main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "main"],
    );
    let result = settle(&repo, &wt, "main");
    assert_eq!(result["reason"], "default_branch", "{result}");
}

#[test]
fn a_branch_in_use_elsewhere_is_kept() {
    let repo = Repo::new();
    let wt = repo.worktree("twice");
    let other = repo.root.join("twice-again");
    git(
        &repo.main,
        &[
            "worktree",
            "add",
            "-q",
            "--force",
            other.to_str().unwrap(),
            "twice",
        ],
    );
    let result = settle(&repo, &wt, "twice");
    assert_eq!(result["reason"], "checked_out", "{result}");

    // A rebase detaches HEAD but still owns the branch it will move.
    git(&other, &["switch", "-q", "--detach"]);
    let admin = git(&other, &["rev-parse", "--absolute-git-dir"]);
    write(
        Path::new(&admin),
        "rebase-merge/head-name",
        "refs/heads/twice\n",
    );
    let report = branch::evaluate(&repo.main, Some("twice"), None);
    assert_eq!(report.reason, "checked_out", "{report:?}");
}

#[test]
fn a_branch_that_moved_after_the_proof_is_kept() {
    let repo = Repo::new();
    git(&repo.main, &["branch", "moving"]);
    let report = branch::evaluate(&repo.main, Some("moving"), None);
    assert!(report.proven(), "{report:?}");
    let wt = repo.root.join("moving");
    git(
        &repo.main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "moving"],
    );
    commit(&wt, "late.txt", "late");
    git(
        &repo.main,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let report = branch::delete(&repo.main, "moving", report);
    assert!(!report.deleted, "{report:?}");
    assert_eq!(report.reason, "ref_moved");
    assert!(repo.has_branch("moving"));
}

#[test]
fn the_remote_default_branch_proves_a_merge_and_is_left_alone() {
    let repo = Repo::new();
    git(&repo.main, &["switch", "-q", "-c", "trunk"]);
    let wt = repo.worktree("published");
    commit(&wt, "new.txt", "new");
    let head = git(&wt, &["rev-parse", "HEAD"]);
    // Only the remote-tracking default branch has the commit; the local `trunk` is stale.
    git(
        &repo.main,
        &["update-ref", "refs/remotes/origin/trunk", &head],
    );
    git(
        &repo.main,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/trunk",
        ],
    );
    git(
        &repo.main,
        &["update-ref", "refs/remotes/origin/published", &head],
    );
    let result = settle(&repo, &wt, "published");
    assert_eq!(result["into"], "refs/remotes/origin/trunk", "{result}");
    assert_eq!(
        git(&repo.main, &["rev-parse", "refs/remotes/origin/published"]),
        head
    );
    // The remote's default name is protected locally, whatever it is called.
    git(&repo.main, &["switch", "-q", "main"]);
    let report = branch::evaluate(&repo.main, Some("trunk"), None);
    assert_eq!(report.reason, "default_branch", "{report:?}");
}
