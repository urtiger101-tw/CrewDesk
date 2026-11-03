mod common;

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Fixture {
    root: PathBuf,
    socket: String,
    daemon_started: bool,
}

impl Fixture {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("crewdesk-namespace-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("fake-original-bin")).unwrap();
        Self {
            root,
            socket: format!("crewdesk-namespace-{}-{stamp}.sock", std::process::id()),
            daemon_started: false,
        }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        let fake = self.root.join("fake-original-bin");
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path =
            std::env::join_paths(std::iter::once(fake).chain(std::env::split_paths(&inherited)))
                .unwrap();
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_FIXTURE_ROOT", &self.root)
            .env("CREWDESK_FIXTURE_ROLE", "probe")
            .env("PATH", path)
            // Synthetic values only. These names must be stripped without ever being used.
            .env("CREW_SOCKET", "crew-fake-original.sock")
            .env("crew_state", self.root.join("forbidden-state.json"))
            .env("TMUXLIKE_SOCKET", "tmuxlike-fake-original.sock");
        command
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command().args(args).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.daemon_started {
            let _ = self.run(&["server", "stop"]);
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn original_socket_overrides_are_rejected_without_ipc_or_autostart() {
    let fixture = Fixture::new();
    for socket in [
        "crew-eda.sock",
        "tmuxlike-eda.sock",
        "crewdesk-guard-private.sock",
        r"\\.\pipe\crew-eda.sock",
        r"\\.\pipe\crewdesk-private.sock",
    ] {
        let output = fixture
            .command()
            .env("CREWDESK_SOCKET", socket)
            .args(["workspace", "list"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["code"], "invalid_argument");
    }
    assert!(!fixture.root.join("forbidden-state.json").exists());
}

#[cfg(windows)]
#[test]
fn redirected_or_missing_os_profile_is_rejected_before_command_dispatch() {
    let fixture = Fixture::new();
    let redirected = fixture.root.join("redirected-profile");
    std::fs::create_dir(&redirected).unwrap();
    for profile in [None, Some(redirected.as_os_str())] {
        let mut command = fixture.command();
        match profile {
            Some(profile) => command.env("USERPROFILE", profile),
            None => command.env_remove("USERPROFILE"),
        };
        let output = command.args(["workspace", "list"]).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["code"], "invalid_argument");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("USERPROFILE")
        );
        assert!(std::fs::read_dir(&redirected).unwrap().next().is_none());
    }
    assert!(!fixture.root.join("state.json").exists());
    assert!(!fixture.root.join("forbidden-state.json").exists());
}

#[test]
fn private_root_boundary_rejects_relative_and_original_data_paths() {
    let fixture = Fixture::new();
    let mut forbidden = vec![PathBuf::from("relative")];
    // These are path-validation inputs only; no original file is opened or changed.
    if let Some(roaming) = dirs::config_dir() {
        forbidden.push(roaming.join("crew/fixture.json"));
    }
    if let Some(local) = dirs::data_local_dir() {
        forbidden.push(local.join("crew/fixture.json"));
    }
    #[cfg(windows)]
    forbidden.push(PathBuf::from("D:/Crew/target/releases/fixture.json"));
    for key in [
        "CREWDESK_HOME",
        "CREWDESK_CONFIG",
        "CREWDESK_STATE",
        "CREWDESK_PLUGIN_HOME",
        "CREWDESK_INBOX_STORE",
        "CREWDESK_MACHINES",
        "CREWDESK_LOG",
    ] {
        for path in &forbidden {
            let output = fixture
                .command()
                .env(key, path)
                .arg("--version")
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2), "{key}: {}", path.display());
            let error: Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(error["error"]["code"], "invalid_argument");
        }
    }
}

#[test]
fn original_settings_are_ignored_and_never_opened_as_product_data() {
    let fixture = Fixture::new();
    let poison = fixture.root.join("poison.toml");
    std::fs::write(&poison, "not valid TOML = [").unwrap();
    let output = fixture
        .command()
        .env("CREW_CONFIG", &poison)
        .env("CREW_STATE", &poison)
        .env("CREW_PLUGIN_HOME", &poison)
        .env("TMUXLIKE_CONFIG", &poison)
        .args(["plugin", "list", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(poison).unwrap(),
        "not valid TOML = ["
    );
    assert!(!fixture.root.join("forbidden-state.json").exists());
}

#[test]
fn packaged_guard_wins_plugin_and_pane_lookup_and_fake_legacy_observes_guard() {
    const NAME: &str = "packaged_guard_wins_plugin_and_pane_lookup_and_fake_legacy_observes_guard";
    // Re-enter only this test as a private native argv fixture. The legacy branch records
    // simulated connect/listen requests; it contains no IPC implementation at all.
    if let Some(role) = std::env::var_os("CREWDESK_FIXTURE_ROLE") {
        let root = PathBuf::from(std::env::var_os("CREWDESK_FIXTURE_ROOT").unwrap());
        if role == "legacy" {
            let socket =
                std::env::var("CREW_SOCKET").unwrap_or_else(|_| "crew-fake-fallback.sock".into());
            let record = json!({"fake_connects":[socket],"fake_listens":[],"real_ipc_calls":0});
            std::fs::write(
                root.join("legacy.json"),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
            return;
        }
        assert_eq!(role, "probe");
        let legacy = root.join("legacy.json");
        let _ = std::fs::remove_file(&legacy);
        let bare = Command::new("crew").arg("--help").output().unwrap();
        assert!(!bare.status.success());
        assert!(String::from_utf8_lossy(&bare.stderr).contains("crewdesk-cli"));
        assert!(
            !legacy.exists(),
            "normal PATH lookup must not invoke the fake original"
        );
        assert!(std::env::vars_os().all(|(key, _)| {
            let key = key.to_string_lossy().to_ascii_uppercase();
            (!key.starts_with("CREW_") || key == "CREW_SOCKET")
                && key != "CREW"
                && key != "TMUXLIKE"
                && !key.starts_with("TMUXLIKE_")
        }));
        let fake =
            root.join("fake-original-bin")
                .join(if cfg!(windows) { "crew.exe" } else { "crew" });
        let direct = Command::new(fake)
            .args(["--exact", NAME, "--nocapture"])
            .env("CREWDESK_FIXTURE_ROLE", "legacy")
            .output()
            .unwrap();
        assert!(
            direct.status.success(),
            "{}",
            String::from_utf8_lossy(&direct.stderr)
        );
        let observed: Value = serde_json::from_slice(&std::fs::read(&legacy).unwrap()).unwrap();
        let socket = observed["fake_connects"][0].as_str().unwrap();
        assert!(
            socket.starts_with("crewdesk-guard-") && socket.ends_with(".sock"),
            "{observed}"
        );
        assert_eq!(observed["fake_listens"], json!([]));
        assert_eq!(observed["real_ipc_calls"], 0);
        std::fs::write(
            root.join("probe.json"),
            serde_json::to_vec(&observed).unwrap(),
        )
        .unwrap();
        return;
    }

    let mut fixture = Fixture::new();
    let fake = fixture
        .root
        .join("fake-original-bin")
        .join(if cfg!(windows) { "crew.exe" } else { "crew" });
    std::fs::copy(std::env::current_exe().unwrap(), &fake).unwrap();
    let plugin = fixture.root.join("plugin");
    std::fs::create_dir_all(&plugin).unwrap();
    let runner = std::env::current_exe().unwrap();
    let argv = vec![
        runner.to_string_lossy().into_owned(),
        "--exact".into(),
        NAME.into(),
        "--nocapture".into(),
    ];
    let manifest = json!({"id":"fixture.namespace","name":"Namespace fixture","version":"1.0.0",
        "min_crew_version":env!("CARGO_PKG_VERSION"),"platforms":["windows","linux","macos"],
        "actions":[{"id":"probe","title":"Probe","command":argv.clone()}]});
    std::fs::write(
        plugin.join("crew-plugin.toml"),
        toml::to_string(&manifest).unwrap(),
    )
    .unwrap();
    let linked = fixture.run(&["plugin", "link", plugin.to_str().unwrap(), "--yes"]);
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let output = fixture.run(&[
        "plugin",
        "action",
        "invoke",
        "fixture.namespace.probe",
        "--timeout-ms",
        "15000",
    ]);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(fixture.root.join("probe.json").is_file());
    std::fs::remove_file(fixture.root.join("probe.json")).unwrap();

    let quote = |arg: &str| format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""));
    let shell = argv
        .iter()
        .map(|arg| quote(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let config = json!({"persist":false,"pane_utf8":false,"agent_detection":false,"shell":shell});
    std::fs::write(
        fixture.root.join("config.toml"),
        toml::to_string(&config).unwrap(),
    )
    .unwrap();
    fixture.daemon_started = true;
    let created = fixture.run(&["workspace", "create", "private-namespace-fixture"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while !fixture.root.join("probe.json").exists() {
        assert!(
            Instant::now() < deadline,
            "private pane did not complete its guard probe"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!fixture.root.join("forbidden-state.json").exists());
}

#[test]
fn compatibility_binary_only_refuses_and_names_the_new_cli() {
    let fixture = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_crew"))
        .env("CREWDESK_HOME", &fixture.root)
        .env("CREW_SOCKET", "crew-fake-original.sock")
        .args(["new", "-d"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("crewdesk-cli"));
    assert_eq!(std::fs::read_dir(&fixture.root).unwrap().count(), 1);
}
