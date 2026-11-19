//! `events list|wait` on a real isolated daemon: busy panes cannot evict lifecycle events, and
//! `--kind`/`--pane` waits ignore output that does not match.
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Server {
    root: PathBuf,
    socket: String,
}

impl Server {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-events");
        let socket = format!("{}.sock", root.file_name().unwrap().to_string_lossy());
        let shell = if cfg!(windows) {
            "cmd.exe /Q"
        } else {
            "/bin/sh"
        };
        std::fs::write(
            root.join("config.toml"),
            format!("persist = false\nautomatic_rename = false\nshell = {shell:?}\n"),
        )
        .unwrap();
        Self { root, socket }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .stdin(Stdio::null());
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    fn api(&self, args: &[&str]) -> Value {
        let output = self.output(args);
        assert!(output.status.success(), "{args:?}: {}", describe(&output));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
    }

    /// One workspace whose panes p1..pN each sit at a shell prompt.
    fn panes(&self, count: usize) -> Vec<String> {
        self.api(&["workspace", "create", "events"]);
        let ids: Vec<String> = (1..=count).map(|n| format!("p{n}")).collect();
        for pair in ids.windows(2) {
            self.api(&["pane", "split", &pair[0], "--direction", "right"]);
        }
        for id in &ids {
            self.api(&[
                "pane",
                "wait-output",
                id,
                "--regex",
                r"[>$#%]\s*$",
                "--timeout",
                "15000",
            ]);
        }
        ids
    }

    /// Start a shell loop that prints one line after another (one PTY read after another) until
    /// the fixture drops; the shell then exits so teardown never races a flooding pane.
    fn flood(&self, pane: &str) {
        let stop = self.root.join("stop");
        let command = if cfg!(windows) {
            format!(
                "for /L %i in (1,1,100000000) do @if exist \"{}\" (exit) else (echo events-cli-output-%i)",
                stop.display()
            )
        } else {
            format!(
                "i=0; while [ ! -e '{}' ]; do echo events-cli-output-$i; i=$((i+1)); done; exit",
                stop.display()
            )
        };
        self.api(&["pane", "run", pane, &command]);
    }

    fn report(&self, pane: &str, state: &str) {
        self.api(&[
            "pane",
            "report-agent",
            pane,
            "--source",
            "events-test",
            "--agent",
            "fixture",
            "--state",
            state,
        ]);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::write(self.root.join("stop"), "");
        std::thread::sleep(Duration::from_millis(500));
        let _ = self.output(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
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

fn events(value: &Value) -> &Vec<Value> {
    value["events"].as_array().unwrap()
}

#[test]
fn ten_thousand_output_chunks_leave_an_earlier_agent_status_readable() {
    let server = Server::new();
    let panes = server.panes(3);
    server.report(&panes[0], "working");
    let status = server.api(&["events", "list", "--kind", "agent.status", "--pane", "p1"]);
    assert_eq!(status["filter_applied"], true, "{status}");
    let [status] = events(&status).as_slice() else {
        panic!("expected one agent.status event: {status}");
    };
    let status_cursor = status["cursor"].as_u64().unwrap();
    for pane in &panes {
        server.flood(pane);
    }
    let started = Instant::now();
    let deadline = started + Duration::from_secs(240);
    loop {
        let latest = server.api(&["events", "list", "--limit", "1"])["latest_cursor"]
            .as_u64()
            .unwrap();
        if latest >= status_cursor + 10_000 {
            eprintln!("10000 events after the status in {:?}", started.elapsed());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {} events after the status",
            latest - status_cursor
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let journal = server.api(&["events", "list", "--after", "0", "--limit", "512"]);
    assert_eq!(journal["events_lost"], false, "{journal}");
    let all = events(&journal);
    assert!(
        all.iter()
            .any(|e| e["cursor"] == status_cursor && e["kind"] == "agent.status"),
        "{journal}"
    );
    let outputs: Vec<_> = all.iter().filter(|e| e["kind"] == "pane.output").collect();
    assert!(outputs.len() <= 3, "one pane.output per pane: {outputs:?}");
    let filtered = server.api(&["events", "list", "--kind", "agent.", "--pane", "%1"]);
    assert_eq!(events(&filtered)[0]["cursor"], status_cursor, "{filtered}");
    assert_eq!(filtered["events_lost"], false, "{filtered}");
}

#[test]
fn filtered_wait_ignores_output_and_wakes_only_on_a_match() {
    let server = Server::new();
    let panes = server.panes(2);
    server.flood(&panes[0]);
    let latest = server.api(&["events", "list", "--limit", "1"])["latest_cursor"]
        .as_u64()
        .unwrap()
        .to_string();
    let started = Instant::now();
    let idle = server.api(&[
        "events",
        "wait",
        "--after",
        &latest,
        "--kind",
        "agent.status",
        "--pane",
        "p1",
        "--timeout",
        "300",
    ]);
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(
        events(&idle).is_empty(),
        "output must not wake the wait: {idle}"
    );
    assert_eq!(idle["filter_applied"], true);
    assert!(idle["cursor"].as_u64().unwrap() >= latest.parse::<u64>().unwrap());

    let after = idle["cursor"].as_u64().unwrap().to_string();
    let waiter = server
        .command()
        .args([
            "events",
            "wait",
            "--after",
            &after,
            "--kind",
            "agent.status",
            "--pane",
            "p1",
            "--timeout",
            "30000",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    server.report(&panes[1], "working");
    server.report(&panes[0], "working");
    let output = waiter.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    let woke: Value = serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone();
    let [event] = events(&woke).as_slice() else {
        panic!("expected only p1's status: {woke}");
    };
    assert_eq!(event["kind"], "agent.status");
    assert_eq!(event["pane_id"], "p1");
}

#[test]
fn bad_filters_are_usage_errors_with_an_example() {
    let server = Server::new();
    for args in [
        &["events", "wait", "--kind", ""][..],
        &["events", "wait", "--kind="],
        &["events", "list", "--pane", "x1"],
        &["events", "list", "--pane"],
        &["events", "tail"],
    ] {
        let output = server.output(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            describe(&output)
        );
        assert!(output.stdout.is_empty(), "{}", describe(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.starts_with("crewdesk-hub: "),
            "{}",
            describe(&output)
        );
        assert!(
            stderr.contains("example: crewdesk-hub events wait"),
            "{stderr}"
        );
        assert!(!stderr.contains("crew events"), "{stderr}");
    }
    // Usage errors are found client-side: no daemon was started for them.
    let probe = server.output(&["pane", "list"]);
    assert_eq!(probe.status.code(), Some(1), "{}", describe(&probe));
}
