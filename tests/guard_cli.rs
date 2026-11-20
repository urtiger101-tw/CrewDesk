//! `crewdesk-hub guard` CLI contract: usage errors (exit 2), human vs `--json` output,
//! `guard check`, hold/release/pause-all/resume-all, and JSON bridge `guard.*` methods.
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Hub {
    root: PathBuf,
    socket: String,
}

impl Hub {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-inputguard");
        let socket = format!("{}.sock", root.file_name().unwrap().to_string_lossy());
        let shell = if cfg!(windows) {
            format!(
                "'{}' -NoLogo -NoProfile",
                PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
                    .display()
            )
        } else {
            "'/bin/sh'".into()
        };
        fs::write(
            root.join("config.toml"),
            format!("persist = false\nshell = {}\n", json!(shell)),
        )
        .unwrap();
        Self { root, socket }
    }

    fn command(&self, caller: Option<&str>) -> Command {
        let mut c = common::command(&self.root);
        c.env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_PLUGIN_HOME", self.root.join("plugins"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .stdin(Stdio::null());
        if let Some(pane) = caller {
            c.env("CREWDESK_PANE_ID", pane);
        }
        c
    }

    fn run(&self, caller: Option<&str>, args: &[&str]) -> Output {
        self.command(caller).args(args).output().unwrap()
    }

    fn start(&self) -> String {
        let created = self.run(None, &["new", "-d", "-s", "guard-test"]);
        assert!(
            created.status.success(),
            "new -d failed: {}",
            String::from_utf8_lossy(&created.stderr)
        );
        let panes = self.run(None, &["pane", "list"]);
        assert!(panes.status.success());
        let v: Value = serde_json::from_slice(&panes.stdout).unwrap();
        v["result"]["panes"][0]["pane_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.command(None).args(["server", "stop"]).output();
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn describe(out: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn guard_usage_errors_exit_2_without_starting_a_daemon() {
    let hub = Hub::new();
    for args in [
        &["guard", "bogus"][..],
        &["guard", "hold"],
        &["guard", "hold", "not-a-pane"],
        &["guard", "hold", "p1", "--reason"],
        &["guard", "hold", "p1", "extra"],
        &["guard", "hold", "p1", "--dry-run"],
        &["guard", "release"],
        &["guard", "release", "p1", "--reason", "nope"],
        &["guard", "pause-all", "extra"],
        &["guard", "resume-all", "p1"],
        &["guard", "status", "--bogus"],
        &["guard", "status", "--json=1"],
        &["guard", "check"],
        &["guard", "check", "one", "two"],
    ] {
        let out = hub.run(None, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", describe(&out));
        assert!(out.stdout.is_empty(), "{args:?}: {}", describe(&out));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.starts_with("crewdesk-hub: ") && stderr.contains("crewdesk-hub guard --help"),
            "{args:?}: {}",
            describe(&out)
        );
    }

    // Help prints guard usage and exits 0 without starting a daemon.
    let help = hub.run(None, &["guard", "--help"]);
    assert_eq!(help.status.code(), Some(0), "{}", describe(&help));
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("guard hold <pN>"),
        "{}",
        describe(&help)
    );

    // Still no daemon running.
    let status = hub.run(None, &["guard", "status"]);
    assert_eq!(status.status.code(), Some(1), "{}", describe(&status));
    let err: Value = serde_json::from_slice(&status.stderr).unwrap();
    assert_eq!(err["error"]["code"], "server_not_running");
}

#[test]
fn guard_check_and_hold_lifecycle_work_in_human_json_and_bridge_modes() {
    let hub = Hub::new();
    let pane = hub.start();

    // guard check: human output by default.
    let blocked = hub.run(None, &["guard", "check", "git push --force"]);
    assert_eq!(blocked.status.code(), Some(0), "{}", describe(&blocked));
    let text = String::from_utf8_lossy(&blocked.stdout);
    assert!(
        text.contains("blocked") && text.contains("git-push-force"),
        "{text}"
    );

    let allowed = hub.run(None, &["guard", "check", "git push --force-with-lease"]);
    assert_eq!(allowed.status.code(), Some(0), "{}", describe(&allowed));
    assert!(
        String::from_utf8_lossy(&allowed.stdout).contains("allowed"),
        "{}",
        describe(&allowed)
    );

    // guard check --json returns structured result.
    let check_json = hub.run(None, &["guard", "check", "--json", "rm -rf /tmp/x"]);
    assert_eq!(
        check_json.status.code(),
        Some(0),
        "{}",
        describe(&check_json)
    );
    let v: Value = serde_json::from_slice(&check_json.stdout).unwrap();
    assert_eq!(v["result"]["blocked"], true, "{v}");
    assert_eq!(v["result"]["allowed"], false, "{v}");
    assert_eq!(v["result"]["rule"], "rm-rf", "{v}");
    assert_eq!(v["result"]["commands"], "block", "{v}");

    // Hold pane, inspect human and JSON status, and verify pane_held refusal.
    let hold = hub.run(None, &["guard", "hold", &pane, "--reason", "taking over"]);
    assert_eq!(hold.status.code(), Some(0), "{}", describe(&hold));
    assert!(
        String::from_utf8_lossy(&hold.stdout).contains("held"),
        "{}",
        describe(&hold)
    );

    let status_human = hub.run(None, &["guard", "status"]);
    assert_eq!(
        status_human.status.code(),
        Some(0),
        "{}",
        describe(&status_human)
    );
    let st_text = String::from_utf8_lossy(&status_human.stdout);
    assert!(
        st_text.contains("pause-all: off")
            && st_text.contains("commands: block")
            && st_text.contains(&pane)
            && st_text.contains("taking over"),
        "{st_text}"
    );

    let status_json = hub.run(None, &["guard", "status", "--json"]);
    assert_eq!(
        status_json.status.code(),
        Some(0),
        "{}",
        describe(&status_json)
    );
    let sv: Value = serde_json::from_slice(&status_json.stdout).unwrap();
    assert!(sv["result"]["paused_all"].is_null(), "{sv}");
    assert_eq!(sv["result"]["commands"], "block", "{sv}");
    assert_eq!(sv["result"]["held"][0]["pane"], pane.as_str(), "{sv}");
    assert_eq!(sv["result"]["held"][0]["reason"], "taking over", "{sv}");
    assert!(sv["result"]["held"][0]["since_ms"].is_u64(), "{sv}");

    // pane get includes the held object.
    let pane_get = hub.run(None, &["pane", "get", &pane]);
    let pv: Value = serde_json::from_slice(&pane_get.stdout).unwrap();
    assert_eq!(pv["result"]["pane"]["held"]["reason"], "taking over");

    // API input to the held pane fails with pane_held.
    let denied = hub.run(None, &["pane", "send-text", &pane, "echo hi"]);
    assert_eq!(denied.status.code(), Some(1), "{}", describe(&denied));
    let ev: Value = serde_json::from_slice(&denied.stderr).unwrap();
    assert_eq!(ev["error"]["code"], "pane_held", "{ev}");

    // Agent pane cannot release.
    let forbidden = hub.run(Some(&pane), &["guard", "release", &pane]);
    assert_eq!(forbidden.status.code(), Some(1), "{}", describe(&forbidden));
    let fv: Value = serde_json::from_slice(&forbidden.stderr).unwrap();
    assert_eq!(fv["error"]["code"], "forbidden", "{fv}");

    // Human outside any pane releases cleanly.
    let released = hub.run(None, &["guard", "release", &pane]);
    assert_eq!(released.status.code(), Some(0), "{}", describe(&released));
    assert!(
        String::from_utf8_lossy(&released.stdout).contains("released"),
        "{}",
        describe(&released)
    );

    // Bridge exposes guard.* methods.
    let mut bridge = hub
        .command(None)
        .args(["api", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = bridge.stdin.take().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"id": 1, "method": "guard.check", "params": {"args": ["git clean -xfd"]}})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"id": 2, "method": "guard.status", "params": {"args": []}})
        )
        .unwrap();
    }
    let out = bridge.wait_with_output().unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let r1 = lines.iter().find(|v| v["id"] == 1).unwrap();
    assert_eq!(r1["result"]["blocked"], true, "{r1}");
    assert_eq!(r1["result"]["rule"], "git-clean-force", "{r1}");
    let r2 = lines.iter().find(|v| v["id"] == 2).unwrap();
    assert_eq!(r2["result"]["commands"], "block", "{r2}");
}
