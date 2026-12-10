//! Account CLI, real private PTYs and name-based persistence. No live endpoint: every hub here
//! runs on a private socket with a private CREWDESK_HOME.
mod common;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Fixture {
    root: PathBuf,
    socket: String,
    child: Option<Child>,
    probes: std::cell::Cell<u32>,
    /// Extra environment for the hub process only, as if it were launched from a pane.
    hub_env: Vec<(String, String)>,
}

/// The path as a child process sees it (no `\\?\` verbatim prefix).
fn plain(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    text.strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or(text)
}

/// Tool homes one pane reported. Unset variables are `None`.
#[derive(Debug, Default, PartialEq)]
struct Seen {
    claude: Option<String>,
    codex: Option<String>,
    gh: Option<String>,
    gemini: Option<String>,
    gcm: Option<String>,
    marker: Option<String>,
}

impl Fixture {
    fn new() -> Self {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("crewdesk-account-test-{suffix}"));
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for name in ["appdata", "localappdata", "tmp", "xdg-config", "xdg-data"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        let config = json!({"persist":true,"agent_detection":false,"lang":"en","scrollback":1000,"shell":if cfg!(windows) {"powershell.exe -NoLogo -NoProfile"} else {"/bin/sh"}});
        std::fs::write(root.join("config.toml"), toml::to_string(&config).unwrap()).unwrap();
        Self {
            root,
            socket: format!("crewdesk-account-test-{suffix}.sock"),
            child: None,
            probes: std::cell::Cell::new(0),
            hub_env: Vec::new(),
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
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
    /// The command fails; returns its stderr.
    fn fails(&self, args: &[&str]) -> String {
        let output = self.output(args);
        assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
        String::from_utf8_lossy(&output.stderr).into_owned()
    }
    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str::<Value>(&self.ok(args)).unwrap()["result"].clone()
    }
    fn start(&mut self) {
        assert!(self.child.is_none());
        self.child = Some(
            self.command()
                .envs(self.hub_env.iter().map(|(k, v)| (k, v)))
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
                "private account daemon did not start"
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
    fn account_root(&self, name: &str) -> String {
        plain(&self.root.join("accounts").join(name))
    }
    /// The account environment the server should derive for `name`.
    fn expected(&self, name: &str) -> Seen {
        let root = self.account_root(name);
        let sep = std::path::MAIN_SEPARATOR;
        Seen {
            claude: Some(format!("{root}{sep}claude")),
            codex: Some(format!("{root}{sep}codex")),
            gh: Some(format!("{root}{sep}gh")),
            gemini: Some(format!("{root}{sep}gemini")),
            gcm: Some(format!("crewdesk-{name}")),
            marker: Some(name.to_owned()),
        }
    }
    /// Ask `pane` for its tool homes. The values go through a file, so long paths never
    /// depend on terminal wrapping.
    fn probe(&self, pane: &str) -> Seen {
        let n = self.probes.get() + 1;
        self.probes.set(n);
        let file = plain(&self.root.join(format!("probe-{n}.json")));
        let tag = format!("{n}_{}", pane.trim_start_matches('p'));
        let command = if cfg!(windows) {
            format!(
                "@{{c=$env:CLAUDE_CONFIG_DIR;x=$env:CODEX_HOME;g=$env:GH_CONFIG_DIR;h=$env:GEMINI_CLI_HOME;n=$env:GCM_NAMESPACE;m=$env:CREWDESK_ACCOUNT}} | ConvertTo-Json -Compress | Set-Content -Encoding utf8 -LiteralPath '{file}'; echo ('PRO' + 'BE_' + '{tag}')"
            )
        } else {
            format!(
                "printf '{{\"c\":\"%s\",\"x\":\"%s\",\"g\":\"%s\",\"h\":\"%s\",\"n\":\"%s\",\"m\":\"%s\"}}' \"$CLAUDE_CONFIG_DIR\" \"$CODEX_HOME\" \"$GH_CONFIG_DIR\" \"$GEMINI_CLI_HOME\" \"$GCM_NAMESPACE\" \"$CREWDESK_ACCOUNT\" > '{file}'; printf 'PRO''BE_%s\\n' '{tag}'"
            )
        };
        self.ok(&["pane", "run", pane, &command]);
        self.wait(pane, &format!("PROBE_{tag}"));
        let text = std::fs::read_to_string(&file).unwrap();
        let value: Value =
            serde_json::from_str(text.trim_start_matches('\u{feff}').trim()).unwrap();
        let get = |key: &str| {
            value[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Seen {
            claude: get("c"),
            codex: get("x"),
            gh: get("g"),
            gemini: get("h"),
            gcm: get("n"),
            marker: get("m"),
        }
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
                .starts_with("crewdesk-account-test-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn pane_of(reply: &Value, kind: &str) -> String {
    match kind {
        "workspace" => reply["workspace"]["tabs"][0]["active_pane"].as_str(),
        "tab" => reply["tab"]["active_pane"].as_str(),
        _ => reply["pane"]["pane_id"].as_str(),
    }
    .unwrap()
    .to_owned()
}

/// Every pane in an `api snapshot` reply.
fn snapshot_panes(snapshot: &Value) -> Vec<Value> {
    snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|workspace| workspace["windows"].as_array().unwrap())
        .flat_map(|tab| tab["panes"].as_array().unwrap())
        .cloned()
        .collect()
}

fn tab(fixture: &Fixture, name: &str, extra: &[&str]) -> String {
    let mut words = vec!["tab", "create", name, "--workspace", "acc"];
    words.extend_from_slice(extra);
    pane_of(&fixture.json(&words), "tab")
}

fn split(fixture: &Fixture, source: &str, extra: &[&str]) -> String {
    let mut words = vec!["pane", "split", source, "--direction", "right"];
    words.extend_from_slice(extra);
    pane_of(&fixture.json(&words), "pane")
}

fn labelled(panes: &[Value], label: &str) -> Value {
    panes
        .iter()
        .find(|pane| {
            pane["label"]
                .as_str()
                .is_some_and(|l| l == label || l.starts_with(&format!("{label} ")))
        })
        .unwrap_or_else(|| panic!("no pane labelled {label}"))
        .clone()
}

#[test]
fn account_cli_crud_reports_login_presence_only_and_purges_on_request() {
    let fixture = Fixture::new();
    assert!(fixture.ok(&["account", "list"]).contains("No accounts"));
    let added = fixture.ok(&["account", "add", "work", "--description", "Work seat"]);
    assert!(added.contains(&fixture.account_root("work")));
    assert!(
        fixture
            .fails(&["account", "add", "work"])
            .contains("already exists")
    );
    for bad in ["Work", "../x", "a b", "-x"] {
        fixture.fails(&["account", "add", bad]);
    }
    fixture.fails(&["account", "add", "x", "--env", "A=B"]);
    let root = fixture.root.join("accounts").join("work");
    for tool in ["claude", "codex", "gh", "gemini"] {
        assert!(root.join(tool).is_dir(), "{tool}");
    }
    let seed = root.join("codex").join("config.toml");
    assert!(
        std::fs::read_to_string(&seed)
            .unwrap()
            .contains("cli_auth_credentials_store = \"file\"")
    );
    let list = fixture.json_list();
    assert_eq!(list["accounts"][0]["name"], "work");
    assert_eq!(list["accounts"][0]["description"], "Work seat");
    assert_eq!(
        list["accounts"][0]["logins"],
        json!({"claude": false, "codex": false, "gh": false})
    );
    std::fs::write(
        root.join("claude").join(".credentials.json"),
        "LOGIN_SECRET_SENTINEL",
    )
    .unwrap();
    std::fs::write(root.join("gh").join("hosts.yml"), "LOGIN_SECRET_SENTINEL").unwrap();
    let raw = fixture.ok(&["account", "list", "--json"]);
    assert!(!raw.contains("LOGIN_SECRET_SENTINEL"));
    assert!(
        !fixture
            .ok(&["account", "list"])
            .contains("LOGIN_SECRET_SENTINEL")
    );
    let list = fixture.json_list();
    assert_eq!(
        list["accounts"][0]["logins"],
        json!({"claude": true, "codex": false, "gh": true})
    );
    // remove keeps the data and says where; a fresh add reuses it without overwriting.
    std::fs::write(&seed, "model = \"mine\"\n").unwrap();
    let removed = fixture.ok(&["account", "remove", "work"]);
    assert!(removed.contains(&fixture.account_root("work")));
    assert!(removed.contains("--purge"));
    assert!(root.join("claude").join(".credentials.json").is_file());
    assert!(
        fixture.json_list()["accounts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    fixture.ok(&["account", "add", "work"]);
    assert_eq!(
        std::fs::read_to_string(&seed).unwrap(),
        "model = \"mine\"\n"
    );
    assert!(root.join("claude").join(".credentials.json").is_file());
    // --purge deletes the data; no hub is running, so no live pane can use it.
    fixture.ok(&["account", "add", "keep"]);
    fixture.ok(&["account", "remove", "work", "--purge"]);
    assert!(!root.exists());
    assert!(fixture.root.join("accounts").join("keep").is_dir());
    fixture.fails(&["account", "remove", "work"]);
    fixture.fails(&["account", "remove", "work", "--purge"]);
    fixture.fails(&["account", "remove", "keep", "--force"]);
    let names: Vec<_> = fixture.json_list()["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["keep"]);
    // Device names are refused before anything is created.
    assert!(
        fixture
            .fails(&["account", "add", "con"])
            .contains("[a-z0-9]")
    );
    assert!(!fixture.root.join("accounts").join("con").exists());

    // A deletion that fails part-way says the account is already unregistered and where the
    // partly deleted folder is.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        fixture.ok(&["account", "add", "busy"]);
        let busy = fixture.root.join("accounts").join("busy");
        std::fs::write(busy.join("gh").join("hosts.yml"), "x").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(busy.join("gh").join("hosts.yml"))
            .unwrap();
        let error = fixture.fails(&["account", "remove", "busy", "--purge"]);
        drop(held);
        for needle in ["was unregistered", "may be partly deleted", &plain(&busy)] {
            assert!(error.contains(needle), "{needle}: {error}");
        }
        assert_eq!(fixture.json_list()["accounts"].as_array().unwrap().len(), 1);
        // The leftover folder can still be purged once nothing holds it.
        fixture.ok(&["account", "remove", "busy", "--purge"]);
        assert!(!busy.exists());
    }
}

impl Fixture {
    fn json_list(&self) -> Value {
        serde_json::from_str(&self.ok(&["account", "list", "--json"])).unwrap()
    }
}

#[test]
fn accounts_isolate_panes_inherit_on_split_and_restore_by_name() {
    let mut fixture = Fixture::new();
    fixture.ok(&["account", "add", "a"]);
    fixture.ok(&["account", "add", "b"]);
    let (command, args) = if cfg!(windows) {
        ("cmd.exe", vec!["/C", "echo PROFILE_READY"])
    } else {
        ("/bin/sh", vec!["-c", "echo PROFILE_READY"])
    };
    let mut words = vec!["profile", "add", "tool", "--command", command];
    for arg in &args {
        words.extend(["--arg", arg]);
    }
    words.extend([
        "--env",
        "CODEX_HOME=PROFILE_CODEX_LOSES",
        "--env",
        "GH_CONFIG_DIR=PROFILE_GH_LOSES",
    ]);
    fixture.ok(&words);
    fixture.start();

    let workspace = fixture.json(&["workspace", "create", "acc", "--account", "a"]);
    let pa = pane_of(&workspace, "workspace");
    let pb = tab(&fixture, "second", &["--account", "b"]);
    let pn = tab(&fixture, "plain", &[]);
    let pe = tab(
        &fixture,
        "explicit",
        &[
            "--account",
            "a",
            "--env",
            "CODEX_HOME=EXPLICIT_CODEX_LOSES",
            "--env",
            "CLAUDE_CONFIG_DIR=EXPLICIT_CLAUDE_LOSES",
        ],
    );
    let pp = tab(
        &fixture,
        "profiled",
        &["--account", "b", "--profile", "tool"],
    );
    fixture.wait(&pp, "PROFILE_READY");
    let ps = split(&fixture, &pa, &[]);
    let pnoa = split(&fixture, &pa, &["--no-account"]);
    let psb = split(&fixture, &pa, &["--account", "b"]);

    let a = fixture.expected("a");
    let b = fixture.expected("b");
    assert_ne!(a.claude, b.claude);
    assert_ne!(a.codex, b.codex);
    assert_eq!(fixture.probe(&pa), a);
    assert_eq!(fixture.probe(&pb), b);
    let none = fixture.probe(&pn);
    assert_eq!(none.marker, None);
    for (seen, account) in [(&none.claude, &a.claude), (&none.claude, &b.claude)] {
        assert_ne!(seen, account);
    }
    for (seen, account) in [(&none.codex, &a.codex), (&none.codex, &b.codex)] {
        assert_ne!(seen, account);
    }
    assert_eq!(fixture.probe(&pe), a, "explicit --env loses to the account");
    assert_eq!(fixture.probe(&pp), b, "profile env loses to the account");
    assert_eq!(fixture.probe(&ps), a, "split inherits the account");
    let dropped = fixture.probe(&pnoa);
    assert_eq!(dropped.marker, None, "--no-account drops the account");
    assert_ne!(dropped.claude, a.claude);
    assert_eq!(
        fixture.probe(&psb),
        b,
        "--account overrides the inherited one"
    );

    let shown = fixture.json(&["pane", "get", &pa]);
    assert_eq!(shown["pane"]["account"], "a");
    assert!(
        shown["pane"]["display"]["title"]
            .as_str()
            .unwrap()
            .ends_with(" · @a")
    );
    let shown = fixture.json(&["pane", "get", &pp]);
    assert!(
        shown["pane"]["display"]["title"]
            .as_str()
            .unwrap()
            .ends_with(" · tool · @b")
    );
    assert!(fixture.json(&["pane", "get", &pn])["pane"]["account"].is_null());

    // Unknown accounts are refused with the command that registers them; nothing is created.
    let before = snapshot_panes(&fixture.json(&["api", "snapshot"])).len();
    for words in [
        vec!["tab", "create", "--workspace", "acc", "--account", "nope"],
        vec!["workspace", "create", "nope-ws", "--account", "nope"],
        vec![
            "pane",
            "split",
            pa.as_str(),
            "--direction",
            "right",
            "--account",
            "nope",
        ],
    ] {
        let error = fixture.fails(&words);
        assert!(error.contains("account_not_found"), "{error}");
        assert!(error.contains("crewdesk-hub account add nope"), "{error}");
    }
    assert!(
        fixture
            .fails(&[
                "tab",
                "create",
                "--workspace",
                "acc",
                "--env",
                "CREWDESK_ACCOUNT=a"
            ])
            .contains("reserved")
    );
    assert_eq!(
        snapshot_panes(&fixture.json(&["api", "snapshot"])).len(),
        before
    );

    // Purge is refused while a live pane uses the account; the registration stays.
    let refused = fixture.fails(&["account", "remove", "a", "--purge"]);
    assert!(refused.contains("live pane"), "{refused}");
    assert!(fixture.root.join("accounts").join("a").is_dir());
    assert_eq!(fixture.json_list()["accounts"][0]["name"], "a");

    for (pane, label) in [
        (&pa, "LA"),
        (&pb, "LB"),
        (&pn, "LN"),
        (&pp, "LP"),
        (&ps, "LS"),
        (&psb, "LSB"),
    ] {
        fixture.ok(&["pane", "rename", pane, label]);
    }
    fixture.stop();
    let state = std::fs::read_to_string(fixture.root.join("state.json")).unwrap();
    assert!(state.contains("\"account\": \"a\""), "{state}");
    assert!(state.contains("\"account\": \"b\""), "{state}");
    // Names only: no derived account path, namespace or marker reaches the state file.
    for derived in [
        fixture.account_root("a").replace('\\', "\\\\").to_string(),
        fixture.account_root("b").replace('\\', "\\\\"),
        "accounts/a".into(),
        "GCM_NAMESPACE".into(),
        "GEMINI_CLI_HOME".into(),
        "CREWDESK_ACCOUNT".into(),
        "\"crewdesk-a\"".into(),
        "PROFILE_CODEX_LOSES".into(),
    ] {
        assert!(!state.contains(&derived), "{derived} in state file");
    }

    // b is unregistered (its data kept): its panes come back as bare shells without it.
    fixture.ok(&["account", "remove", "b"]);
    fixture.start();
    let panes = snapshot_panes(&fixture.json(&["api", "snapshot"]));
    let restored_a = labelled(&panes, "LA");
    assert_eq!(restored_a["account"], "a");
    let restored_a = restored_a["pane_id"].as_str().unwrap().to_owned();
    assert_eq!(fixture.probe(&restored_a), a, "a restores with its env");
    let restored_s = labelled(&panes, "LS")["pane_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(fixture.probe(&restored_s), a);
    for label in ["LB", "LP", "LSB"] {
        let pane = labelled(&panes, label);
        assert!(pane["account"].is_null(), "{label}");
        assert_eq!(pane["label"], format!("{label} [account unavailable]"));
        assert!(
            pane["display"]["title"]
                .as_str()
                .unwrap()
                .contains("account unavailable")
        );
        let seen = fixture.probe(pane["pane_id"].as_str().unwrap());
        assert_eq!(seen.marker, None, "{label} fell back to an account");
        assert_ne!(seen.claude, b.claude, "{label} kept b's directory");
        assert_ne!(seen.claude, a.claude);
    }
    let plain_pane = labelled(&panes, "LN");
    assert!(plain_pane["account"].is_null());
    assert_eq!(plain_pane["label"], "LN");
    // A split of a restored account pane inherits the account again.
    let again = split(&fixture, &restored_a, &[]);
    assert_eq!(fixture.probe(&again), a);
    // Unregistering keeps a live pane running, but its account is never silently dropped:
    // an inheriting split is refused until --no-account is asked for.
    fixture.ok(&["account", "remove", "a"]);
    let error = fixture.fails(&["pane", "split", &again, "--direction", "right"]);
    assert!(error.contains("crewdesk-hub account add a"), "{error}");
    let unbound = split(&fixture, &again, &["--no-account"]);
    let seen = fixture.probe(&unbound);
    assert_eq!(seen.marker, None);
    assert_ne!(seen.claude, a.claude);
}

#[test]
fn a_hub_started_in_an_account_pane_and_a_corrupt_registry_never_leak_or_cost_the_layout() {
    let mut fixture = Fixture::new();
    fixture.ok(&["account", "add", "a"]);
    let a = fixture.expected("a");
    // The hub itself runs inside account x's pane: it inherits x's homes and marker.
    let inherited = |marker: bool| {
        let mut env: Vec<(String, String)> = [
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "GH_CONFIG_DIR",
            "GEMINI_CLI_HOME",
            "GCM_NAMESPACE",
        ]
        .iter()
        .map(|key| ((*key).to_owned(), format!("HUB_{key}")))
        .collect();
        if marker {
            env.push(("CREWDESK_ACCOUNT".into(), "x".into()));
        }
        env
    };
    fixture.hub_env = inherited(true);
    fixture.start();
    let workspace = fixture.json(&["workspace", "create", "acc"]);
    let plain_pane = pane_of(&workspace, "workspace");
    assert_eq!(fixture.probe(&plain_pane), Seen::default(), "x leaked");
    // User layers still apply on top of the cleared inherited layer.
    let user = tab(&fixture, "user", &["--env", "CODEX_HOME=USER_CODEX"]);
    assert_eq!(
        fixture.probe(&user),
        Seen {
            codex: Some("USER_CODEX".into()),
            ..Seen::default()
        }
    );
    let pa = tab(&fixture, "a", &["--account", "a"]);
    assert_eq!(fixture.probe(&pa), a);
    fixture.ok(&["pane", "rename", &plain_pane, "LN"]);
    fixture.ok(&["pane", "rename", &pa, "LA"]);
    let before = snapshot_panes(&fixture.json(&["api", "snapshot"])).len();
    fixture.stop();

    // Without a marker the hub's globally set homes pass through to plain panes, as before.
    // The registry is unreadable now: the layout still restores, the account pane as a
    // bare shell marked unavailable.
    std::fs::write(
        fixture.root.join("accounts.toml"),
        "[[accounts
not toml",
    )
    .unwrap();
    fixture.hub_env = inherited(false);
    fixture.start();
    let panes = snapshot_panes(&fixture.json(&["api", "snapshot"]));
    assert_eq!(panes.len(), before, "layout lost");
    assert!(
        !fixture.root.read_dir().unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".bad")),
        "state file quarantined"
    );
    let restored = labelled(&panes, "LA");
    assert!(restored["account"].is_null());
    assert_eq!(restored["label"], "LA [account unavailable]");
    let seen = fixture.probe(restored["pane_id"].as_str().unwrap());
    assert_eq!(seen.marker, None);
    assert_ne!(seen.claude, a.claude);
    let global = fixture.probe(labelled(&panes, "LN")["pane_id"].as_str().unwrap());
    assert_eq!(global.claude.as_deref(), Some("HUB_CLAUDE_CONFIG_DIR"));
    assert_eq!(global.gcm.as_deref(), Some("HUB_GCM_NAMESPACE"));
    assert_eq!(global.marker, None);
}
