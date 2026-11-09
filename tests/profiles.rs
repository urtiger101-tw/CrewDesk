//! Profile CLI, real private PTYs, and name-based persistence. No live endpoint.
mod common;

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Fixture {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
}

impl Fixture {
    fn new() -> Self {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("crewdesk-profile-test-{suffix}"));
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for name in ["appdata", "localappdata", "tmp", "xdg-config", "xdg-data"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        let config = json!({"persist":true,"agent_detection":false,"lang":"en","scrollback":1000,"shell":if cfg!(windows) {"powershell.exe -NoLogo -NoProfile"} else {"/bin/sh"}});
        std::fs::write(root.join("config.toml"), toml::to_string(&config).unwrap()).unwrap();
        Self {
            root,
            socket: format!("crewdesk-profile-test-{suffix}.sock"),
            child: None,
        }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        command
            .env_clear()
            .current_dir(&self.root)
            .stdin(Stdio::null());
        for key in ["PATH", "SystemRoot", "WINDIR", "COMSPEC", "PATHEXT"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .env("HOME", &self.root)
            .env("APPDATA", self.root.join("appdata"))
            .env("LOCALAPPDATA", self.root.join("localappdata"))
            .env("XDG_CONFIG_HOME", self.root.join("xdg-config"))
            .env("XDG_DATA_HOME", self.root.join("xdg-data"))
            .env("TMP", self.root.join("tmp"))
            .env("TEMP", self.root.join("tmp"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("CREWDESK_HOME", &self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command
                .env("USERPROFILE", dirs::home_dir().unwrap())
                .creation_flags(0x0800_0000);
        }
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.output(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str::<Value>(&self.ok(args)).unwrap()["result"].clone()
    }
    fn start(&mut self) {
        assert!(self.child.is_none());
        self.child = Some(
            self.command()
                .arg("__server")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.output(&["api", "snapshot"]).status.success() {
            assert!(
                Instant::now() < deadline,
                "private profile daemon did not start"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let doctor = self.json(&["doctor", "--json"]);
        assert_eq!(doctor["pid"], self.child.as_ref().unwrap().id());
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = self.output(&["server", "stop"]);
            let deadline = Instant::now() + Duration::from_secs(5);
            while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if child.try_wait().unwrap().is_none() {
                child.kill().unwrap();
            }
            child.wait().unwrap();
        }
    }
    fn add(&self, name: &str, value: &str, force: bool) {
        let (command, args) = if cfg!(windows) {
            ("cmd.exe", vec!["/C", "echo PROFILE_%PROFILE_VALUE%"])
        } else {
            (
                "/bin/sh",
                vec!["-c", "printf 'PROFILE_%s\\n' \"$PROFILE_VALUE\""],
            )
        };
        let mut words = vec![
            "profile".into(),
            "add".into(),
            name.into(),
            "--command".into(),
            command.into(),
        ];
        for arg in args {
            words.extend(["--arg".into(), arg.into()]);
        }
        words.extend([
            "--env".into(),
            format!("PROFILE_VALUE={value}"),
            "--env".into(),
            "OPENAI_API_KEY=HIDDEN_PROFILE_SECRET_DO_NOT_PERSIST".into(),
        ]);
        if force {
            words.push("--force".into());
        }
        self.ok(&words.iter().map(String::as_str).collect::<Vec<_>>());
    }
    fn wait(&self, pane: &str, marker: &str) {
        self.ok(&[
            "pane",
            "wait-output",
            pane,
            "--match",
            marker,
            "--source",
            "recent",
            "--timeout",
            "15000",
        ]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
        if let Ok(parent) = std::fs::canonicalize(std::env::temp_dir())
            && self.root.parent() == Some(parent.as_path())
            && self
                .root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("crewdesk-profile-test-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

#[test]
fn profile_cli_crud_config_ownership_and_secret_redaction() {
    let fixture = Fixture::new();
    fixture.add("one", "one", false);
    let list = fixture.ok(&["profile", "list", "--json"]);
    assert!(list.contains("OPENAI_API_KEY"));
    assert!(!list.contains("HIDDEN_PROFILE_SECRET_DO_NOT_PERSIST"));
    let plain = fixture.ok(&["profile", "list"]);
    assert!(!plain.contains("HIDDEN_PROFILE_SECRET_DO_NOT_PERSIST"));
    assert!(
        !fixture
            .output(&["profile", "add", "one", "--command", "cmd.exe"])
            .status
            .success()
    );
    fixture.add("one", "changed", true);
    let config_path = fixture.root.join("config.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[[profiles]]\nname='configured'\ncommand='tool'\n");
    std::fs::write(config_path, config).unwrap();
    let rejected = fixture.output(&["profile", "remove", "configured"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("config.toml"));
    fixture.ok(&["profile", "remove", "one"]);
    assert!(
        !fixture
            .ok(&["profile", "list", "--json"])
            .contains("\"one\"")
    );
}

#[test]
fn profiles_create_tabs_splits_workspaces_and_restore_current_env_by_name() {
    let mut fixture = Fixture::new();
    fixture.add("one", "one", false);
    fixture.add("two", "two", false);
    fixture.start();
    let workspace = fixture.json(&["workspace", "create", "profiled", "--profile", "one"]);
    let original = workspace["workspace"]["tabs"][0]["active_pane"]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.wait(&original, "PROFILE_one");
    let tab = fixture.json(&[
        "tab",
        "create",
        "second",
        "--workspace",
        "profiled",
        "--profile",
        "two",
    ]);
    let second = tab["tab"]["active_pane"].as_str().unwrap().to_owned();
    fixture.wait(&second, "PROFILE_two");
    let split = fixture.json(&[
        "pane",
        "split",
        &original,
        "--direction",
        "right",
        "--profile",
        "two",
    ]);
    let split = split["pane"]["pane_id"].as_str().unwrap().to_owned();
    fixture.wait(&split, "PROFILE_two");
    let explicit = fixture.json(&[
        "tab",
        "create",
        "explicit",
        "--workspace",
        "profiled",
        "--profile",
        "one",
        "--env",
        "PROFILE_VALUE=explicit",
    ]);
    let explicit = explicit["tab"]["active_pane"].as_str().unwrap().to_owned();
    fixture.wait(&explicit, "PROFILE_explicit");
    let title = fixture.json(&["pane", "get", &second]);
    assert!(
        title["pane"]["display"]["title"]
            .as_str()
            .unwrap()
            .contains(" · two")
    );
    assert!(
        !fixture
            .output(&["tab", "create", "--profile", "one", "--command", "echo BAD"])
            .status
            .success()
    );
    fixture.stop();
    let state = std::fs::read_to_string(fixture.root.join("state.json")).unwrap();
    assert!(!state.contains("HIDDEN_PROFILE_SECRET_DO_NOT_PERSIST"));
    assert!(!state.contains("OPENAI_API_KEY"));
    assert!(state.contains("\"profile\": \"one\""));
    fixture.add("one", "fresh", true);
    fixture.ok(&["profile", "remove", "two"]);
    fixture.start();
    let snapshot = fixture.json(&["api", "snapshot"]);
    let encoded = snapshot.to_string();
    assert!(encoded.contains("profile unavailable"));
    let missing = snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|workspace| workspace["windows"].as_array().unwrap())
        .flat_map(|tab| tab["panes"].as_array().unwrap())
        .find(|pane| {
            pane["display"]["title"]
                .as_str()
                .is_some_and(|title| title.contains("profile unavailable"))
        })
        .unwrap()["pane_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let fallback = fixture.json(&["pane", "split", &missing, "--direction", "right"]);
    let fallback = fallback["pane"]["pane_id"].as_str().unwrap().to_owned();
    let probe = if cfg!(windows) {
        "echo ('MISSING_SPLIT_' + $(if ($env:PROFILE_VALUE) {'BAD'} else {'EMPTY'}))"
    } else {
        "printf 'MISSING_SPLIT_%s\\n' \"${PROFILE_VALUE:-EMPTY}\""
    };
    fixture.ok(&["pane", "run", &fallback, probe]);
    fixture.wait(&fallback, "MISSING_SPLIT_EMPTY");
    assert!(
        !fixture
            .output(&[
                "pane",
                "split",
                &missing,
                "--direction",
                "right",
                "--profile",
                "two"
            ])
            .status
            .success()
    );
    // Restored p1 is the first saved leaf; restore never auto-runs the saved command.
    let probe = if cfg!(windows) {
        "echo ('RESTORE_' + $env:PROFILE_VALUE)"
    } else {
        "printf 'RESTORE_%s\\n' \"$PROFILE_VALUE\""
    };
    fixture.ok(&["pane", "run", "p1", probe]);
    fixture.wait("p1", "RESTORE_fresh");
    assert!(
        !std::fs::read_to_string(fixture.root.join("server.log"))
            .unwrap_or_default()
            .contains("HIDDEN_PROFILE_SECRET_DO_NOT_PERSIST")
    );
}
