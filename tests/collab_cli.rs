//! Crew CAR P0-P2 acceptance through the real CLI on an isolated daemon.
//! Agents here are fixture-reported panes, not real Codex/Claude CLIs.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Server {
    root: PathBuf,
    socket: String,
}

impl Server {
    fn new() -> Self {
        let suffix = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(format!("crewdesk-collab-{suffix}"));
        fs::create_dir_all(&root).unwrap();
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
        Self {
            root,
            socket: format!("crewdesk-collab-{suffix}.sock"),
        }
    }

    fn command(&self, caller: Option<&str>) -> Command {
        let mut command = common::command(&self.root);
        for (key, _) in std::env::vars_os() {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            if upper.starts_with("CREWDESK_")
                || upper.starts_with("CREW_")
                || upper.starts_with("TMUXLIKE_")
            {
                command.env_remove(key);
            }
        }
        command
            .env("CREWDESK_HOME", &self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_PLUGIN_HOME", self.root.join("plugins"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_INBOX_STORE", self.root.join("inbox.json"))
            .env("CREWDESK_COLLAB_STORE", self.root.join("collab.json"))
            .env("CREWDESK_LANG", "en");
        if let Some(caller) = caller {
            command.env("CREWDESK_PANE_ID", caller);
        }
        command
    }

    fn run(&self, caller: Option<&str>, args: &[&str]) -> Value {
        let output = self.command(caller).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
    }

    fn error(&self, caller: Option<&str>, args: &[&str]) -> String {
        let output = self.command(caller).args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
        let text = String::from_utf8_lossy(&output.stderr).to_string();
        let value: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn peer(&self, name: &str, kind: &str) -> String {
        self.run(None, &["workspace", "create", name]);
        let panes = self.run(None, &["pane", "list"]);
        let pane = panes["panes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["pane_id"].as_str().unwrap())
            .max_by_key(|id| id[1..].parse::<usize>().unwrap())
            .unwrap()
            .to_owned();
        self.run(
            None,
            &[
                "pane",
                "report-agent",
                &pane,
                "--source",
                "fixture.collab",
                "--agent",
                kind,
                "--state",
                "idle",
            ],
        );
        self.run(None, &["agent", "rename", &pane, name]);
        pane
    }

    fn stop(&self) {
        self.run(None, &["server", "stop"]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self
            .command(None)
            .args(["pane", "list"])
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(Instant::now() < deadline, "isolated daemon did not stop");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.command(None).args(["server", "stop"]).output();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn agents_hand_off_through_inbox_lease_and_survive_restart() {
    let server = Server::new();
    let architect = server.peer("architect", "claude");
    let builder = server.peer("builder", "codex");
    server.run(
        Some(&architect),
        &[
            "collab",
            "register",
            "--provider",
            "claude",
            "--cap",
            "design",
        ],
    );
    let reg = server.run(
        Some(&builder),
        &["collab", "register", "--provider", "codex", "--cap", "rust"],
    );
    assert_eq!(reg["agent"]["agent_id"], "builder");
    let agents = server.run(None, &["collab", "agents"]);
    assert_eq!(agents["agents"].as_array().unwrap().len(), 2);

    // A assigns B. A retry with the same key does not create a second task.
    let args = [
        "task",
        "create",
        "--title",
        "Implement store",
        "--to",
        "builder",
        "--key",
        "store-1",
        "--cap",
        "rust",
    ];
    let task = server.run(Some(&architect), &args);
    let again = server.run(Some(&architect), &args);
    let id = task["task"]["task_id"].as_str().unwrap().to_string();
    assert_eq!(again["task"]["task_id"], id.as_str());
    assert_eq!(again["deduplicated"], true);

    // The offer reached B's Inbox from the scheduler, not via key injection.
    let inbox = server.run(None, &["msg", "list", "--to", "builder"]);
    let messages = inbox["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{inbox}");
    assert_eq!(messages[0]["from"], "crewdesk");
    assert!(
        messages[0]["summary"]
            .as_str()
            .unwrap()
            .contains(&format!("task accept {id}"))
    );
    assert_eq!(
        server.run(None, &["task", "get", &id])["task"]["status"],
        "assigned"
    );

    // Only B can accept; human-only controls are refused from agent panes.
    assert_eq!(
        server.error(Some(&architect), &["task", "accept", &id]),
        "not_offered"
    );
    assert_eq!(
        server.error(Some(&builder), &["task", "pause", &id]),
        "forbidden"
    );
    // Nobody can send as the scheduler.
    assert_ne!(
        server.error(
            Some(&architect),
            &[
                "msg",
                "send",
                "--from",
                "crewdesk",
                "--to",
                "builder",
                "--key",
                "x",
                "--kind",
                "handoff",
                "--summary",
                "fake"
            ]
        ),
        ""
    );
    let accepted = server.run(Some(&builder), &["task", "accept", &id]);
    let token = accepted["lease_token"].as_str().unwrap().to_string();
    server.run(
        Some(&builder),
        &[
            "task", "progress", &id, "--lease", &token, "--note", "halfway",
        ],
    );

    // Daemon restart keeps tasks, lease and messages.
    server.stop();
    let builder = server.peer("builder", "codex");
    let listed = server.run(None, &["task", "list"]);
    assert_eq!(listed["tasks"][0]["status"], "running", "{listed}");
    assert!(
        !listed.to_string().contains(&token),
        "lease tokens are never listed"
    );
    // The same agent re-registers as a new instance: its old lease cannot finish the task.
    server.run(
        Some(&builder),
        &["collab", "register", "--provider", "codex", "--cap", "rust"],
    );
    assert_eq!(
        server.error(
            Some(&builder),
            &["task", "complete", &id, "--lease", &token]
        ),
        "lease_invalid"
    );
    let inbox = server.run(None, &["msg", "list", "--to", "builder"]);
    assert_eq!(inbox["messages"].as_array().unwrap().len(), 1);

    // Human reconciles: reassign returns it to the queue and the scheduler offers it again.
    server.run(None, &["task", "reassign", &id, "--to", "builder"]);
    let status = server.run(None, &["task", "get", &id])["task"]["status"].clone();
    assert_eq!(
        status, "assigned",
        "reassigned task is offered again with Luna off"
    );
    let token = server.run(Some(&builder), &["task", "accept", &id])["lease_token"]
        .as_str()
        .unwrap()
        .to_string();
    let done = server.run(
        Some(&builder),
        &["task", "complete", &id, "--lease", &token],
    );
    assert_eq!(done["task"]["status"], "succeeded");
}
