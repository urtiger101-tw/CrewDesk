//! Spec 6.2: shipping CLI, real private daemons and TLS on loopback only.
//! No Python, real agent account, inherited product controls or live daemon is used.
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::{Value, json};
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Fixture {
    root: PathBuf,
    socket: String,
    daemon: Option<Child>,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = unique_temp::create(&format!("crewdesk-loopback-{label}"));
        let socket = format!("{}.sock", root.file_name().unwrap().to_str().unwrap());
        for child in ["appdata", "localappdata", "xdg-config", "xdg-data", "tmp"] {
            std::fs::create_dir(root.join(child)).unwrap();
        }
        let config = json!({
            "persist": false, "agent_detection": false, "lang": "en", "scrollback": 1000,
            "shell": if cfg!(windows) {
                "powershell.exe -NoLogo -NoProfile"
            } else { "/bin/sh" }
        });
        std::fs::write(root.join("config.toml"), toml::to_string(&config).unwrap()).unwrap();
        Self {
            root,
            socket,
            daemon: None,
        }
    }

    fn configure(&self, command: &mut Command) {
        // Whitelisting also removes *all* inherited CREW*/TMUXLIKE* spellings.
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
            command.env("USERPROFILE", dirs::home_dir().expect("Windows OS profile"));
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        self.configure(&mut command);
        command
    }

    fn output(&self, args: &[&str], input: Option<&str>) -> Output {
        let mut command = self.command();
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut pending = Pending(command.spawn().expect("spawn private CLI"));
        if let Some(input) = input {
            let mut stdin = pending.0.stdin.take().unwrap();
            writeln!(stdin, "{input}").unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while pending.0.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "private CLI {} timed out",
                args[0]
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        pending.collect()
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.output(args, None);
        assert!(
            output.status.success(),
            "private CLI {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).expect("CLI JSON")
    }

    fn result(&self, args: &[&str]) -> Value {
        let envelope = self.json(args);
        assert!(
            envelope.get("result").is_some(),
            "CLI result envelope missing"
        );
        envelope["result"].clone()
    }

    fn start(&mut self) {
        self.daemon = Some(
            self.command()
                .arg("__server")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        until(
            Duration::from_secs(15),
            || self.output(&["doctor", "--json"], None).status.success(),
            "private daemon startup",
        );
        let doctor = self.result(&["doctor", "--json"]);
        assert_eq!(doctor["pid"], self.daemon.as_ref().unwrap().id());
        assert_eq!(doctor["socket"], self.socket);
    }

    fn enable(&mut self) -> SocketAddr {
        // The CLI does not support port 0; reserve an ephemeral loopback port first.
        let address = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        self.start();
        self.ok(&["lan", "enable", "--listen", &address.to_string()]);
        until(
            Duration::from_secs(4),
            || TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok(),
            "private loopback listener",
        );
        let status = self.json(&["lan", "status", "--json"]);
        assert_eq!(status["enabled"], true);
        assert_eq!(status["listen"], address.to_string());
        address
    }

    fn pairing(&self) -> Pairing {
        // This is the intentional local disclosure; never print it in test output.
        let output = self.output(&["lan", "pair"], None);
        assert!(output.status.success(), "private lan pair failed");
        let text = String::from_utf8(output.stdout).unwrap();
        let code = text
            .lines()
            .find_map(|line| line.strip_prefix("Pairing code: "))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        assert!(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()));
        let fingerprint = text
            .lines()
            .find_map(|line| line.strip_prefix("Hub fingerprint: "))
            .unwrap()
            .to_owned();
        assert!(fingerprint.len() == 71 && fingerprint.starts_with("sha256:"));
        assert_eq!(
            self.json(&["lan", "status", "--json"])["fingerprint"],
            fingerprint
        );
        Pairing { code, fingerprint }
    }

    fn add(&self, address: SocketAddr, label: &str, pairing: &Pairing) -> Output {
        self.output(
            &[
                "machine",
                "add",
                &format!("lan://{address}"),
                "--label",
                label,
                "--code",
                "-",
                "--fingerprint",
                &pairing.fingerprint,
            ],
            Some(&pairing.code),
        )
    }

    fn read_until(&self, machine: &str, pane: &str, expected: &str) -> String {
        let mut text = String::new();
        until(
            Duration::from_secs(15),
            || {
                text = self.ok(&[
                    "--machine",
                    machine,
                    "pane",
                    "read",
                    pane,
                    "--source",
                    "recent",
                    "--lines",
                    "120",
                ]);
                // Terminal soft wrapping may divide an absolute path across rows.
                text.split_whitespace()
                    .collect::<String>()
                    .contains(&expected.split_whitespace().collect::<String>())
            },
            "executed pane output",
        );
        text
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            // Always try the fixture's server stop before killing only its owned PID.
            let output = self.output(&["server", "stop"], None);
            if !output.status.success() {
                eprintln!("private server stop returned {}", output.status);
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while child.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("private fixture cleanup failed: {error}");
        }
    }
}

struct Pending(Child);

impl Pending {
    fn collect(&mut self) -> Output {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        use std::io::Read;
        if let Some(mut pipe) = self.0.stdout.take() {
            pipe.read_to_end(&mut stdout).unwrap();
        }
        if let Some(mut pipe) = self.0.stderr.take() {
            pipe.read_to_end(&mut stderr).unwrap();
        }
        Output {
            status: self.0.wait().unwrap(),
            stdout,
            stderr,
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

struct Pairing {
    code: String,
    fingerprint: String,
}

fn until(timeout: Duration, mut condition: impl FnMut() -> bool, label: &str) {
    let deadline = Instant::now() + timeout;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out: {label}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn assert_pairing_failed(output: &Output) {
    assert!(
        !output.status.success(),
        "invalid pairing unexpectedly succeeded"
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("PairingFailed"),
        "expected PairingFailed rejection"
    );
}

#[test]
fn two_loopback_hubs_execute_profiles_federate_and_revoke_independently() {
    let mut a = Fixture::new("a");
    let mut b = Fixture::new("b");
    let client = Fixture::new("client");
    let address_a = a.enable();
    let address_b = b.enable();
    let pairing_a = a.pairing();
    let pairing_b = b.pairing();
    assert_ne!(pairing_a.fingerprint, pairing_b.fingerprint);
    assert!(
        client.add(address_a, "A", &pairing_a).status.success(),
        "pair A failed"
    );
    assert!(
        client.add(address_b, "B", &pairing_b).status.success(),
        "pair B failed"
    );
    let machines = client.result(&["machine", "list", "--json"]);
    let machines = machines["machines"].as_array().unwrap();
    assert_eq!(machines.len(), 2);
    for label in ["A", "B"] {
        assert_eq!(
            machines.iter().find(|m| m["label"] == label).unwrap()["kind"],
            "lan"
        );
    }
    eprintln!("spec6.2: A/B enabled; exact pins and stdin codes paired two LAN machines");

    let mut panes = Vec::new();
    for (label, hub, expected, other) in [
        ("A", &a, "HELLO_A", "HELLO_B"),
        ("B", &b, "HELLO_B", "HELLO_A"),
    ] {
        let cwd = hub.root.to_str().unwrap();
        let created = client.result(&[
            "--machine",
            label,
            "workspace",
            "create",
            "w",
            "--cwd",
            cwd,
            "--focus",
        ]);
        let pane = created["workspace"]["tabs"][0]["active_pane"]
            .as_str()
            .unwrap()
            .to_owned();
        let list = client.result(&["--machine", label, "pane", "list"]);
        assert!(
            list["panes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["pane_id"] == pane)
        );
        // The sought marker does not occur in the input: terminal echo alone cannot pass.
        let command = if cfg!(windows) {
            format!("Write-Output ('HELLO_' + '{label}')")
        } else {
            format!("printf 'HELLO_%s\\n' {label}")
        };
        assert!(!command.contains(expected));
        client.result(&["--machine", label, "pane", "run", &pane, &command]);
        let text = client.read_until(label, &pane, expected);
        assert!(
            !text.contains(other),
            "hub output crossed isolation boundary"
        );
        panes.push(pane);
    }
    for command in [
        &["machine", "status", "--json"][..],
        &["federation", "--json"][..],
    ] {
        let status = client.result(command);
        for label in ["A", "B"] {
            assert_eq!(
                status["machines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|m| m["label"] == label)
                    .unwrap()["state"],
                "reachable"
            );
        }
    }
    eprintln!(
        "spec6.2: remote workspace/list/run/read produced isolated HELLO_A and HELLO_B; federation reachable"
    );

    let mut profile_values: Vec<String> = Vec::new();
    for name in ["cx1", "cx2"] {
        let home = a.root.join(format!("{name}-home"));
        std::fs::create_dir(&home).unwrap();
        let value = home.to_str().unwrap().to_owned();
        let environment = format!("CODEX_HOME={value}");
        let mut args = vec!["profile", "add", name, "--command"];
        if cfg!(windows) {
            args.extend([
                "powershell.exe",
                "--arg",
                "-NoLogo",
                "--arg",
                "-NoProfile",
                "--arg",
                "-Command",
                "--arg",
                "[Console]::WriteLine($env:CODEX_HOME)",
            ]);
        } else {
            args.extend([
                "/bin/sh",
                "--arg",
                "-c",
                "--arg",
                "printf '%s\\n' \"$CODEX_HOME\"",
            ]);
        }
        args.extend(["--env", &environment]);
        a.ok(&args);
        let created = client.result(&[
            "--machine",
            "A",
            "tab",
            "create",
            "--workspace",
            "w",
            "--profile",
            name,
        ]);
        let pane = created["tab"]["active_pane"].as_str().unwrap();
        let text = client.read_until("A", pane, &value);
        for previous in &profile_values {
            assert!(!text.contains(previous.as_str()));
        }
        let detail = client.result(&["--machine", "A", "pane", "get", pane]);
        assert!(
            detail["pane"]["display"]["title"]
                .as_str()
                .unwrap()
                .contains(&format!(" · {name}"))
        );
        profile_values.push(value);
    }
    assert_ne!(profile_values[0], profile_values[1]);
    let remote_profiles = client.result(&["--machine", "A", "profile", "list"]);
    let profiles = remote_profiles["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    for profile in profiles {
        assert_eq!(profile.as_object().unwrap().len(), 3);
        for key in ["name", "description", "command"] {
            assert!(profile.get(key).is_some());
        }
    }
    let local_profiles = a.ok(&["profile", "list", "--json"]);
    for value in &profile_values {
        // Compare escaped JSON fragments too, so Windows backslashes cannot hide a leak.
        let encoded = serde_json::to_string(value).unwrap();
        let fragment = &encoded[1..encoded.len() - 1];
        assert!(!local_profiles.contains(fragment));
        assert!(!remote_profiles.to_string().contains(fragment));
    }
    eprintln!(
        "spec6.2: cx1/cx2 executed distinct CODEX_HOME values, titles identify profiles; lists omit env values"
    );

    let devices = a.json(&["lan", "devices", "--json"]);
    let devices = devices["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    let id = devices[0]["device_id"].as_str().unwrap();
    let mut pending = Pending(
        client
            .command()
            .args([
                "--machine",
                "A",
                "--timeout-ms",
                "20000",
                "pane",
                "wait-output",
                &panes[0],
                "--match",
                "unproduced-revocation-probe",
                "--timeout",
                "20000",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    until(
        Duration::from_secs(4),
        || {
            assert!(
                pending.0.try_wait().unwrap().is_none(),
                "revocation probe exited before revoke"
            );
            a.json(&["lan", "status", "--json"])["connected"]
                .as_u64()
                .unwrap()
                >= 1
        },
        "authenticated long request",
    );
    let revoked = Instant::now();
    a.ok(&["lan", "revoke", id]);
    until(
        Duration::from_secs(3).saturating_sub(revoked.elapsed()),
        || pending.0.try_wait().unwrap().is_some(),
        "revoked existing connection must close within three seconds",
    );
    assert!(revoked.elapsed() <= Duration::from_secs(3));
    assert!(!pending.collect().status.success());
    let output = client.output(&["--machine", "A", "pane", "list"], None);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unauthorized"));
    assert!(
        !client.result(&["--machine", "B", "pane", "list"])["panes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        client
            .read_until("B", &panes[1], "HELLO_B")
            .contains("HELLO_B")
    );
    eprintln!(
        "spec6.2: revoke closed existing A request within 3 s; fresh A Unauthorized; B unaffected"
    );
}

#[test]
fn pairing_requires_pin_and_rejects_wrong_code_and_expired_record() {
    let mut hub = Fixture::new("pair-negatives");
    let client = Fixture::new("pair-client");
    let address = hub.enable();
    let mut pairing = hub.pairing();
    let no_pin = client.output(
        &["machine", "add", &format!("lan://{address}"), "--code", "-"],
        None,
    );
    assert!(
        !no_pin.status.success(),
        "noninteractive pairing requires a pin"
    );
    assert!(String::from_utf8_lossy(&no_pin.stderr).contains("fingerprint"));
    let original_pin = pairing.fingerprint.clone();
    pairing
        .fingerprint
        .replace_range(7..8, if &original_pin[7..8] == "0" { "1" } else { "0" });
    assert!(!client.add(address, "bad-pin", &pairing).status.success());
    pairing.fingerprint = original_pin;
    let original_code = pairing.code.clone();
    pairing.code = if original_code == "000000" {
        "000001"
    } else {
        "000000"
    }
    .into();
    assert_pairing_failed(&client.add(address, "bad-code", &pairing));
    let path = hub.root.join("lan/pairing.json");
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(record["attempts_left"], 4);
    // Only the owned test record is edited; no wall-clock sleep or five-minute wait.
    record["expires_unix"] = 0.into();
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    pairing.code = original_code;
    assert_pairing_failed(&client.add(address, "expired", &pairing));
    until(
        Duration::from_secs(3),
        || !path.exists(),
        "expired pairing removed",
    );
    assert!(
        client.result(&["machine", "list", "--json"])["machines"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        hub.json(&["lan", "devices", "--json"])["devices"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    eprintln!(
        "spec6.2: missing pin, changed pin, wrong code and expired record rejected; no credentials saved"
    );
}

#[test]
fn five_wrong_codes_exhaust_pairing_and_correct_code_still_fails() {
    // A separate server has its own per-IP rate limit; never reset a shared hub or wait 5 min.
    let mut hub = Fixture::new("exhaustion");
    let client = Fixture::new("exhaustion-client");
    let address = hub.enable();
    let mut pairing = hub.pairing();
    let original = pairing.code.clone();
    pairing.code = if original == "000000" {
        "000001"
    } else {
        "000000"
    }
    .into();
    let path = hub.root.join("lan/pairing.json");
    for attempt in 1..=5 {
        assert_pairing_failed(&client.add(address, "wrong-code", &pairing));
        if attempt < 5 {
            let record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(record["attempts_left"], 5 - attempt);
        }
    }
    assert!(!path.exists(), "exhausted pairing record must be removed");
    pairing.code = original;
    assert!(!client.add(address, "exhausted", &pairing).status.success());
    assert!(
        client.result(&["machine", "list", "--json"])["machines"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        hub.json(&["lan", "devices", "--json"])["devices"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    eprintln!(
        "spec6.2: five wrong proofs consumed five attempts; correct code rejected after exhaustion"
    );
}

#[test]
#[cfg(any(windows, target_os = "linux"))]
fn disabled_daemon_without_lan_config_owns_no_tcp_listener() {
    let mut hub = Fixture::new("disabled");
    hub.start();
    assert!(!hub.root.join("lan/lan.toml").exists());
    assert_eq!(hub.json(&["lan", "status", "--json"])["enabled"], false);
    let pid = hub.daemon.as_ref().unwrap().id();
    #[cfg(windows)]
    {
        let mut command = Command::new("netstat.exe");
        hub.configure(&mut command);
        let output = command.arg("-ano").output().unwrap();
        assert!(output.status.success(), "TCP listener inventory failed");
        let inventory = String::from_utf8_lossy(&output.stdout);
        let pid = pid.to_string();
        for line in inventory.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            assert!(
                !(fields.first() == Some(&"TCP")
                    && fields.last() == Some(&pid.as_str())
                    && fields
                        .iter()
                        .any(|word| word.eq_ignore_ascii_case("LISTENING"))),
                "disabled fixture daemon owns a TCP listener"
            );
        }
    }
    #[cfg(target_os = "linux")]
    {
        let descriptors = std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap();
        let sockets: Vec<_> = descriptors
            .map(|entry| std::fs::read_link(entry.unwrap().path()).unwrap())
            .filter_map(|link| {
                link.to_str()
                    .and_then(|s| s.strip_prefix("socket:["))
                    .and_then(|s| s.strip_suffix(']'))
                    .map(str::to_owned)
            })
            .collect();
        for table in ["tcp", "tcp6"] {
            let inventory = std::fs::read_to_string(format!("/proc/{pid}/net/{table}")).unwrap();
            for line in inventory.lines().skip(1) {
                let fields: Vec<_> = line.split_whitespace().collect();
                assert!(
                    !(fields[3] == "0A" && sockets.iter().any(|inode| inode == fields[9])),
                    "disabled fixture daemon owns a TCP listener"
                );
            }
        }
    }
    assert!(!hub.root.join("lan/lan.toml").exists());
    eprintln!("spec6.2: fresh disabled daemon has no lan.toml and owns no TCP listener");
}
