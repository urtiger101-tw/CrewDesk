//! `worktree create` launch options and the opt-in removal flags, against a private daemon.
mod common;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PREFIX: &str = "crewdesk-worktree-test-";

struct Fixture {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
}

impl Fixture {
    /// A private daemon with one `marker` profile, and a repository on `main` under `repo`.
    fn start() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!("{}-{nonce}", std::process::id());
        let root = std::env::temp_dir().join(format!("{PREFIX}{suffix}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut fixture = Self {
            socket: format!("{PREFIX}{suffix}.sock"),
            root,
            child: None,
        };
        let config = json!({"persist":false,"sidebar":false,"toolbar":false,"pane_titles":"off",
            "pane_utf8":false,"agent_detection":false,"lang":"en","scrollback":200,
            "shell": if cfg!(windows) { "powershell.exe -NoLogo -NoProfile" } else { "/bin/sh" },
            "profiles": [{"name":"marker","command":"git",
                "args":["config","--file","launched.txt","crew.from","profile"]}]});
        std::fs::write(
            fixture.root.join("config.toml"),
            toml::to_string(&config).unwrap(),
        )
        .unwrap();
        let repo = fixture.repo();
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitignore"), "target\n").unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[package]\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        fixture.child = Some(
            fixture
                .command()
                .arg("__server")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while !fixture.run(&["api", "snapshot"]).status.success() {
            assert!(Instant::now() < deadline, "private server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(
            fixture.result(&["doctor", "--json"])["pid"],
            fixture.child.as_ref().unwrap().id(),
            "endpoint must be the child owned by this fixture"
        );
        fixture
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn command(&self) -> Command {
        assert!(self.socket.starts_with(PREFIX));
        let mut command = common::command(&self.root);
        command
            .current_dir(&self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    fn result(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            describe(&output)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
    }

    /// Exit 1 with `{"error":{...}}` on stderr; returns the error object.
    fn error(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            describe(&output)
        );
        serde_json::from_slice::<Value>(&output.stderr)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", describe(&output)))["error"]
            .clone()
    }

    /// `worktree create` for a new branch named like its directory.
    fn create(&self, name: &str, extra: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = ["worktree", "create", "--repo"]
            .into_iter()
            .map(str::to_string)
            .collect();
        args.extend([text(&self.repo()), "--path".into()]);
        args.extend([text(&self.root.join(name)), "--branch".into(), name.into()]);
        args.extend(extra.iter().map(|arg| arg.to_string()));
        args
    }

    /// The value the launched command wrote into the worktree with `git config`.
    fn launched(&self, name: &str) -> String {
        let file = self.root.join(name).join("launched.txt");
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let content = std::fs::read_to_string(&file).unwrap_or_default();
            if let Some((_, value)) = content.split_once("from = ") {
                return value.trim().to_string();
            }
            assert!(Instant::now() < deadline, "the pane never ran the command");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = self.run(&["server", "stop"]);
            let deadline = Instant::now() + Duration::from_secs(5);
            while child.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        if std::thread::panicking() {
            eprintln!("preserved worktree test artifacts: {}", self.root.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_string()
}

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn describe(output: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=crew",
            "-c",
            "user.email=crew@example.invalid",
        ])
        .args(args)
        .output()
        .expect("git is required");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        describe(&output)
    );
}

#[test]
fn create_starts_a_command_a_profile_or_an_account_in_the_new_pane() {
    let fixture = Fixture::start();
    let command = "git config --file launched.txt crew.from command";
    let reply = fixture.result(&strs(
        &fixture.create("by-command", &["--command", command]),
    ));
    assert_eq!(reply["launched"], true, "{reply}");
    assert_eq!(reply["workspace"]["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(fixture.launched("by-command"), "command");

    let reply = fixture.result(&strs(
        &fixture.create("by-profile", &["--profile", "marker"]),
    ));
    assert_eq!(reply["launched"], true, "{reply}");
    assert_eq!(fixture.launched("by-profile"), "profile");

    let added = fixture.run(&["account", "add", "work"]);
    assert!(added.status.success(), "{}", describe(&added));
    let marker = if cfg!(windows) {
        "git config --file launched.txt crew.from $env:CREWDESK_ACCOUNT"
    } else {
        "git config --file launched.txt crew.from $CREWDESK_ACCOUNT"
    };
    fixture.result(&strs(
        &fixture.create("by-account", &["--account", "work", "--command", marker]),
    ));
    assert_eq!(fixture.launched("by-account"), "work");

    let plain = fixture.result(&strs(&fixture.create("plain", &[])));
    assert!(plain.get("launched").is_none(), "{plain}");
}

#[test]
fn a_failed_launch_leaves_a_usable_worktree() {
    let fixture = Fixture::start();
    // Unknown names are refused before anything is created.
    for (option, code) in [
        ("--profile", "profile_not_found"),
        ("--account", "account_not_found"),
    ] {
        let error = fixture.error(&strs(&fixture.create("typo", &[option, "missing"])));
        assert_eq!(error["code"], code, "{error}");
        assert!(!fixture.root.join("typo").exists());
    }

    // The command guard refuses this one only when the pane is about to start.
    let error = fixture.error(&strs(
        &fixture.create("blocked", &["--command", "git reset --hard"]),
    ));
    assert_eq!(error["code"], "agent_launch_failed", "{error}");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("command_blocked"), "{message}");
    assert!(message.contains("worktree open --path"), "{message}");
    let worktree = fixture.root.join("blocked");
    assert!(worktree.join("Cargo.toml").is_file());
    let repo = text(&fixture.repo());
    let listed = fixture.result(&["worktree", "list", "--repo", &repo]);
    assert_eq!(listed["worktrees"].as_array().unwrap().len(), 2, "{listed}");
    let opened = fixture.result(&[
        "worktree",
        "open",
        "--repo",
        &repo,
        "--path",
        &text(&worktree),
    ]);
    assert_eq!(opened["opened"], true, "{opened}");
}

#[test]
fn removal_flags_work_through_the_cli() {
    let fixture = Fixture::start();
    fixture.result(&strs(&fixture.create("done", &["--no-open"])));
    let worktree = fixture.root.join("done");
    std::fs::create_dir_all(worktree.join("target")).unwrap();
    std::fs::write(worktree.join("target/out.bin"), "binary").unwrap();
    let (repo, path) = (text(&fixture.repo()), text(&worktree));
    let remove = ["worktree", "remove", "--repo", &repo, "--path", &path];

    let error = fixture.error(&remove);
    assert_eq!(error["code"], "worktree_dirty", "{error}");
    assert!(
        error["message"].as_str().unwrap().contains("target"),
        "{error}"
    );

    let flags = ["--discard-build-output", "--delete-merged-branch"];
    let plan = fixture.result(&[&remove[..], &flags, &["--dry-run"]].concat());
    assert_eq!(plan["would"]["remove"]["discarded"][0], "target", "{plan}");
    assert_eq!(
        plan["would"]["remove"]["branch_result"]["would_delete"], true,
        "{plan}"
    );
    assert!(worktree.join("target/out.bin").is_file());

    let reply = fixture.result(&[&remove[..], &flags].concat());
    assert_eq!(reply["removed"], true, "{reply}");
    assert_eq!(reply["branch_deleted"], true, "{reply}");
    assert_eq!(reply["branch_result"]["reason"], "merged_ancestor");
    assert_eq!(reply["discarded_count"], 1, "{reply}");
    assert!(!worktree.exists());
}
