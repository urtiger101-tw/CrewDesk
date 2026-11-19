//! `--dry-run` on destructive API commands, against a private daemon: plans report what
//! would close, stop or be removed and change nothing; refusals keep the real error codes.
mod common;

use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PREFIX: &str = "crewdesk-dry-run-test-";

struct Fixture {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
}

impl Fixture {
    /// Private config, state and socket; no daemon until `start`.
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!("{}-{nonce}", std::process::id());
        let root = std::env::temp_dir().join(format!("{PREFIX}{suffix}"));
        std::fs::create_dir_all(&root).unwrap();
        Self {
            socket: format!("{PREFIX}{suffix}.sock"),
            root,
            child: None,
        }
    }

    /// Workspace "dry": tab "pair" with two panes, tab "single" with one.
    fn start(mut self) -> Self {
        let config = json!({"persist":true,"sidebar":false,"toolbar":false,"pane_titles":"off",
            "pane_utf8":false,"agent_detection":false,"lang":"en","scrollback":200,
            "shell": if cfg!(windows) { "powershell.exe -NoLogo -NoProfile" } else { "/bin/sh" }});
        std::fs::write(
            self.root.join("config.toml"),
            toml::to_string(&config).unwrap(),
        )
        .unwrap();
        let root = &self.root;
        let leaf = |label| json!({"Leaf":{"cwd":root,"label":label,"agent":null,"agent_name":null,"resume":[]}});
        std::fs::write(self.root.join("state.json"), json!({"version":1,"sessions":[{
            "id":1,"name":"dry","cwd":root,"env":{},"cols":80,"rows":24,"sidebar":false,"active_window":0,
            "windows":[
                {"id":1,"name":"pair","manual_name":true,"zoomed":false,"active":0,
                    "layout":{"Split":{"dir":"H","ratio":0.5,"a":leaf("left"),"b":leaf("right")}}},
                {"id":2,"name":"single","manual_name":true,"zoomed":false,"active":0,"layout":leaf("alone")}]
        }]}).to_string()).unwrap();
        self.child = Some(
            self.command()
                .arg("__server")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.run(&["api", "snapshot"]).status.success() {
            assert!(Instant::now() < deadline, "private server did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(
            self.result(&["doctor", "--json"])["pid"],
            self.child.as_ref().unwrap().id(),
            "endpoint must be the child owned by this fixture"
        );
        self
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

    fn ok(&self, args: &[&str]) -> Output {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            describe(&output)
        );
        output
    }

    fn result(&self, args: &[&str]) -> Value {
        let output = self.ok(args);
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
    }

    /// Exit 1 with `{"error":{"code": ...}}` on stderr; returns the code.
    fn runtime_error(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            describe(&output)
        );
        assert!(output.stdout.is_empty(), "{args:?}: {}", describe(&output));
        let error: Value = serde_json::from_slice(&output.stderr)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", describe(&output)));
        error["error"]["code"].as_str().unwrap().to_owned()
    }

    fn panes(&self) -> Vec<(String, String)> {
        let snapshot = self.result(&["api", "snapshot"]);
        snapshot["sessions"][0]["windows"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|w| w["panes"].as_array().unwrap().clone())
            .map(|p| {
                (
                    p["pane_id"].as_str().unwrap().to_owned(),
                    p["label"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    }

    fn pane(&self, label: &str) -> String {
        self.panes()
            .into_iter()
            .find(|(_, l)| l == label)
            .unwrap_or_else(|| panic!("no pane labelled {label}"))
            .0
    }

    /// Kinds of the events recorded after `cursor`.
    fn events_after(&self, cursor: u64) -> Vec<String> {
        let after = cursor.to_string();
        let events = self.result(&["events", "list", "--after", &after, "--limit", "500"]);
        events["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap().to_owned())
            .collect()
    }

    fn cursor(&self) -> u64 {
        self.result(&["events", "list", "--limit", "1"])["latest_cursor"]
            .as_u64()
            .unwrap()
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
        } else {
            // Only matters if a regression spawned a daemon; harmless otherwise.
            let _ = self.run(&["kill-server"]);
        }
        if std::thread::panicking() {
            eprintln!("preserved dry-run test artifacts: {}", self.root.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn describe(output: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_usage(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "{}", describe(output));
    assert!(output.stdout.is_empty(), "{}", describe(output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("crewdesk-hub: "), "{}", describe(output));
}

const CLOSING: &[&str] = &[
    "pane.closed",
    "tab.closed",
    "workspace.closed",
    "worktree.removed",
];

fn assert_nothing_closed(fixture: &Fixture, cursor: u64) {
    let events = fixture.events_after(cursor);
    assert!(
        !events.iter().any(|kind| CLOSING.contains(&kind.as_str())),
        "{events:?}"
    );
    assert_eq!(fixture.panes().len(), 3);
}

#[test]
fn close_and_stop_dry_runs_report_plans_and_change_nothing() {
    let fixture = Fixture::new().start();
    let cursor = fixture.cursor();
    let (left, alone) = (fixture.pane("left"), fixture.pane("alone"));

    let plan = fixture.result(&["pane", "close", &left, "--dry-run"]);
    assert_eq!(plan["dry_run"], true, "{plan}");
    let would = &plan["would"];
    assert_eq!(would["close"].as_array().unwrap().len(), 1, "{plan}");
    assert_eq!(would["close"][0]["pane_id"], left.as_str());
    assert_eq!(would["close"][0]["label"], "left");
    assert!(would["close"][0]["state"].is_string(), "{plan}");
    assert!(would["close"][0].get("agent").is_some(), "{plan}");
    assert_eq!(would["closes_tab"], false);
    assert_eq!(would["closes_workspace"], false);
    assert_eq!(would["stops_server"], false);
    let got = fixture.result(&["pane", "get", &left]);
    assert_eq!(got["pane"]["pane_id"], left.as_str());

    let plan = fixture.result(&["pane", "close", "--dry-run", &alone]);
    assert_eq!(plan["would"]["closes_tab"], true, "{plan}");
    assert_eq!(plan["would"]["closes_workspace"], false, "{plan}");

    let plan = fixture.result(&["tab", "close", "pair", "--workspace", "dry", "--dry-run"]);
    let closing: Vec<&str> = plan["would"]["close"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["label"].as_str().unwrap())
        .collect();
    assert_eq!(closing, ["left", "right"], "{plan}");
    assert_eq!(plan["would"]["closes_tab"], true);
    assert_eq!(plan["would"]["closes_workspace"], false);

    let plan = fixture.result(&["workspace", "close", "dry", "--dry-run"]);
    assert_eq!(
        plan["would"]["close"].as_array().unwrap().len(),
        3,
        "{plan}"
    );
    assert_eq!(plan["would"]["closes_workspace"], true);
    // The fixture's only workspace: closing it would end the hub too.
    assert_eq!(plan["would"]["stops_server"], true, "{plan}");

    let plan = fixture.result(&["server", "stop", "--dry-run"]);
    assert_eq!(plan["would"]["stops_server"], true, "{plan}");
    assert_eq!(plan["dry_run"], true, "{plan}");
    assert_eq!(plan["would"]["sessions"], 1, "{plan}");
    assert_eq!(plan["would"]["panes"], 3, "{plan}");
    assert_eq!(plan["would"]["agents"], 0, "{plan}");
    // The daemon is still answering.
    fixture.result(&["api", "snapshot"]);
    assert_eq!(
        fixture.result(&["doctor", "--json"])["pid"],
        fixture.child.as_ref().unwrap().id()
    );

    assert_nothing_closed(&fixture, cursor);
}

#[test]
fn dry_run_refusals_keep_real_error_codes_and_misuse_exits_2() {
    let fixture = Fixture::new().start();
    let cursor = fixture.cursor();
    let left = fixture.pane("left");
    assert_eq!(
        fixture.runtime_error(&["pane", "close", "p999", "--dry-run"]),
        "pane_not_found"
    );
    assert_eq!(
        fixture.runtime_error(&["tab", "close", "t999", "--dry-run"]),
        "tab_not_found"
    );
    assert_eq!(
        fixture.runtime_error(&["workspace", "close", "missing", "--dry-run"]),
        "workspace_not_found"
    );
    for args in [
        &["pane", "read", &left, "--dry-run"][..],
        &["pane", "list", "--dry-run"],
        &["server", "stop", "--dry-run", "--dry-run"],
        &["pane", "close", &left, "--dry-run=1"],
        &["workspace", "close", "--", "--dry-run"],
    ] {
        let output = fixture.run(args);
        assert_usage(&output);
    }
    let output = fixture.run(&["pane", "read", &left, "--dry-run"]);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("pane close p1 --dry-run"),
        "{}",
        describe(&output)
    );
    assert_nothing_closed(&fixture, cursor);
}

#[test]
fn json_bridge_forwards_dry_run_through_the_cli_parser() {
    let fixture = Fixture::new().start();
    let left = fixture.pane("left");
    let mut child = fixture
        .command()
        .args(["api", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let line = json!({"id": 1, "method": "pane.close", "params": {"args": [left, "--dry-run"]}});
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{line}").unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let reply: Value = String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|l| {
            serde_json::from_str::<Value>(l)
                .ok()
                .filter(|v| v["id"] == 1)
        })
        .unwrap_or_else(|| panic!("no bridge reply: {}", describe(&output)));
    assert_eq!(reply["result"]["dry_run"], true, "{reply}");
    assert_eq!(
        reply["result"]["would"]["close"][0]["pane_id"],
        left.as_str()
    );
    fixture.result(&["pane", "get", &left]);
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
fn worktree_remove_dry_run_checks_like_removal_and_keeps_the_checkout() {
    let fixture = Fixture::new().start();
    let repo = fixture.root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&repo, &["worktree", "add", "-q", "-b", "dry-feat", "../wt"]);
    let worktree = fixture.root.join("wt");
    let (repo_arg, wt_arg) = (repo.to_str().unwrap(), worktree.to_str().unwrap());
    let cursor = fixture.cursor();

    let plan = fixture.result(&[
        "worktree",
        "remove",
        "--repo",
        repo_arg,
        "--path",
        wt_arg,
        "--dry-run",
    ]);
    assert_eq!(plan["dry_run"], true, "{plan}");
    assert_eq!(plan["would"]["remove"]["branch"], "dry-feat", "{plan}");
    assert_eq!(plan["would"]["remove"]["branch_deleted"], false, "{plan}");
    assert!(worktree.is_dir());

    std::fs::write(worktree.join("keep.txt"), "local work").unwrap();
    assert_eq!(
        fixture.runtime_error(&[
            "worktree",
            "remove",
            "--dry-run",
            "--repo",
            repo_arg,
            "--path",
            wt_arg,
        ]),
        "worktree_dirty"
    );
    assert!(worktree.join("keep.txt").is_file());
    assert_eq!(
        fixture.runtime_error(&[
            "worktree",
            "remove",
            "--repo",
            repo_arg,
            "--path",
            repo_arg,
            "--dry-run",
        ]),
        "worktree_primary"
    );
    let listed = fixture.result(&["worktree", "list", "--repo", repo_arg]);
    assert_eq!(listed["worktrees"].as_array().unwrap().len(), 2, "{listed}");
    assert_nothing_closed(&fixture, cursor);
}

#[test]
fn dry_runs_never_start_a_daemon() {
    let fixture = Fixture::new();
    let wt = fixture.root.join("wt");
    for args in [
        &["server", "stop", "--dry-run"][..],
        &["pane", "close", "p1", "--dry-run"],
        &["workspace", "close", "w1", "--dry-run"],
        // A real worktree request starts the daemon; its dry run must not.
        &[
            "worktree",
            "remove",
            "--path",
            wt.to_str().unwrap(),
            "--dry-run",
        ],
    ] {
        assert_eq!(
            fixture.runtime_error(args),
            "server_not_running",
            "{args:?}"
        );
    }
    assert_eq!(
        fixture.runtime_error(&["pane", "list"]),
        "server_not_running"
    );
}
