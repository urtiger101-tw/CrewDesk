#![cfg(windows)]

#[path = "../src/process_tree.rs"]
mod process_tree;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

struct Process {
    pid: u32,
    parent: u32,
    name: String,
    identity: Option<process_tree::Identity>,
    _handle: Option<process_tree::Handle>,
}

fn snapshot() -> Vec<Process> {
    // SAFETY: A process-only snapshot is read using a correctly sized entry and closed below.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        assert_ne!(snapshot, INVALID_HANDLE_VALUE, "process snapshot failed");
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = Vec::new();
        let mut ok = Process32FirstW(snapshot, &mut entry);
        while ok != 0 {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap();
            found.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                identity: None,
                _handle: None,
            });
            ok = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        assert!(!found.is_empty(), "process snapshot returned no processes");
        found
    }
}

fn processes() -> Vec<Process> {
    let mut pinned = std::collections::BTreeMap::new();
    for process in snapshot() {
        if let Some((identity, handle)) = process_tree::pin(process.pid) {
            pinned.insert(process.pid, (identity, handle));
        }
    }
    let mut fresh = snapshot();
    for process in &mut fresh {
        if let Some((identity, handle)) = pinned.remove(&process.pid) {
            process.identity = Some(identity);
            process._handle = Some(handle);
        }
    }
    fresh
}

fn terminate(identity: &process_tree::Identity) {
    process_tree::terminate(identity).expect("could not terminate verified test process");
}

struct IsolatedServer {
    root: PathBuf,
    socket: String,
    daemon: Option<std::process::Child>,
    config: PathBuf,
    state: PathBuf,
    ping: Option<process_tree::Identity>,
    shell: Option<process_tree::Identity>,
}

impl IsolatedServer {
    fn new() -> Self {
        let suffix = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(format!("crewdesk-p5-{suffix}"));
        std::fs::create_dir(&root).unwrap();
        let config = root.join("config.toml");
        let shell = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let shell_command = format!(
            "\"{}\" -NoLogo -NoProfile",
            shell.to_string_lossy().replace('\\', "/")
        );
        std::fs::write(
            &config,
            format!(
                "persist = false\nshell = {}\n",
                serde_json::to_string(&shell_command).unwrap()
            ),
        )
        .unwrap();
        let mut server = Self {
            root: root.clone(),
            socket: format!("crewdesk-p5-test-{suffix}.sock"),
            daemon: None,
            config,
            state: root.join("state.json"),
            ping: None,
            shell: None,
        };
        server.daemon = Some(
            server
                .command()
                .arg("__server")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let output = server
                .command()
                .args(["doctor", "--json"])
                .output()
                .unwrap();
            if output.status.success() {
                let doctor: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(
                    doctor["result"]["pid"],
                    server.daemon.as_ref().unwrap().id()
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "private server startup failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        server
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_crewdesk-cli"));
        command
            .env_clear()
            .current_dir(&self.root)
            .env("HOME", &self.root)
            .env("CREWDESK_HOME", &self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", &self.config)
            .env("CREWDESK_STATE", &self.state);
        for key in ["PATH", "SystemRoot", "WINDIR", "TMP", "TEMP", "USERPROFILE"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
    }

    fn run(&self, args: &[&str]) -> serde_json::Value {
        let output = self.command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for IsolatedServer {
    fn drop(&mut self) {
        for identity in [self.ping.take(), self.shell.take()].into_iter().flatten() {
            if process_tree::capture(identity.pid).as_ref() == Some(&identity)
                && let Err(error) = process_tree::terminate(&identity)
            {
                eprintln!("fixture cleanup failed for {}: {error}", identity.pid);
            }
        }
        let _ = self.command().arg("kill-server").output();
        if let Some(mut daemon) = self.daemon.take() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while daemon.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            if daemon.try_wait().ok().flatten().is_none() {
                let _ = daemon.kill();
            }
            let _ = daemon.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct TestTree {
    host: process_tree::Identity,
    helper: process_tree::Identity,
    shell: process_tree::Identity,
    ping: process_tree::Identity,
}

fn start_test_pane(server: &mut IsolatedServer) -> TestTree {
    server.run(&["workspace", "create", "p5-test"]);
    server.run(&[
        "pane",
        "run",
        "p1",
        "Write-Output ('P5_TEST_' + 'SHELL=' + $PID)",
    ]);
    let marker = server.run(&[
        "pane",
        "wait-output",
        "p1",
        "--regex",
        "P5_TEST_SHELL=[0-9]+",
        "--timeout",
        "15000",
    ]);
    let line = marker["result"]["line"].as_str().unwrap();
    let shell: u32 = line
        .split("P5_TEST_SHELL=")
        .nth(1)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    server.run(&["pane", "run", "p1", "ping -t 127.0.0.1"]);
    server.run(&[
        "pane",
        "wait-output",
        "p1",
        "--match",
        "TTL=",
        "--timeout",
        "15000",
    ]);

    let table = processes();
    let shell_process = table.iter().find(|p| p.pid == shell).unwrap();
    assert!(shell_process.name.eq_ignore_ascii_case("powershell.exe"));
    let helper = table
        .iter()
        .find(|p| p.pid == shell_process.parent)
        .unwrap();
    assert!(helper.name.eq_ignore_ascii_case("crewdesk-cli.exe"));
    let daemon = helper.parent;
    assert_eq!(daemon, server.daemon.as_ref().unwrap().id());
    assert!(
        table
            .iter()
            .any(|p| p.pid == daemon && p.name.eq_ignore_ascii_case("crewdesk-cli.exe"))
    );
    let hosts: Vec<_> = table
        .iter()
        .filter(|p| {
            p.parent == daemon
                && (p.name.eq_ignore_ascii_case("conhost.exe")
                    || p.name.eq_ignore_ascii_case("OpenConsole.exe"))
        })
        .collect();
    assert_eq!(
        hosts.len(),
        1,
        "expected one system or packaged host in the isolated server"
    );
    eprintln!(
        "isolated console host: {} pid={}",
        hosts[0].name, hosts[0].pid
    );
    let ping = table
        .iter()
        .find(|p| p.parent == shell && p.name.eq_ignore_ascii_case("ping.exe"))
        .unwrap();
    let host = hosts[0]
        .identity
        .clone()
        .expect("host identity unavailable");
    let helper = helper
        .identity
        .clone()
        .expect("helper identity unavailable");
    let shell = shell_process
        .identity
        .clone()
        .expect("shell identity unavailable");
    let ping = ping.identity.clone().expect("ping identity unavailable");
    let daemon_identity = table
        .iter()
        .find(|p| p.pid == daemon)
        .unwrap()
        .identity
        .clone()
        .expect("daemon identity unavailable");
    assert!(
        host.created >= daemon_identity.created
            && helper.created >= daemon_identity.created
            && shell.created >= helper.created
            && ping.created >= shell.created
    );
    server.ping = Some(ping.clone());
    server.shell = Some(shell.clone());
    TestTree {
        host,
        helper,
        shell,
        ping,
    }
}

fn wait_for_host_lost(server: &IsolatedServer, ping: u32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let pane = server.run(&["pane", "get", "p1"]);
        let found = pane["result"]["pane"]["host_lost"]["processes"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["pid"] == ping));
        if found {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "host loss was not detected: {pane}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn host_lost_keeps_surviving_grandchild_after_intermediate_shell_exits() {
    let mut server = IsolatedServer::new();
    let tree = start_test_pane(&mut server);
    terminate(&tree.host);
    wait_for_host_lost(&server, tree.ping.pid);

    terminate(&tree.shell);
    std::thread::sleep(Duration::from_secs(2));
    let table = processes();
    assert!(
        !table
            .iter()
            .any(|p| p.pid == tree.shell.pid || p.pid == tree.helper.pid)
    );
    assert!(
        table.iter().any(|p| p.pid == tree.ping.pid),
        "surviving child was killed"
    );
    let pane = server.run(&["pane", "get", "p1"]);
    assert!(
        pane["result"]["pane"]["host_lost"]["processes"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["pid"] == tree.ping.pid)),
        "surviving child was not retained: {pane}"
    );

    // Keep the close reply separate from the daemon's final-session shutdown.
    server.run(&["workspace", "create", "keeper"]);
    server.run(&["pane", "close", "p1"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while processes().iter().any(|p| p.pid == tree.ping.pid) {
        assert!(Instant::now() < deadline, "pane close did not stop ping");
        std::thread::sleep(Duration::from_millis(50));
    }
    server.ping = None;
}

#[test]
fn host_lost_keeps_descendants_when_helper_exits_before_detection() {
    for _ in 0..3 {
        let mut server = IsolatedServer::new();
        let tree = start_test_pane(&mut server);
        terminate(&tree.host);
        terminate(&tree.helper);
        std::thread::sleep(Duration::from_secs(2));
        let table = processes();
        assert!(
            table.iter().any(|p| p.pid == tree.shell.pid),
            "shell was lost"
        );
        assert!(
            table.iter().any(|p| p.pid == tree.ping.pid),
            "ping was lost"
        );
        wait_for_host_lost(&server, tree.ping.pid);

        // Keep the close reply separate from the daemon's final-session shutdown.
        server.run(&["workspace", "create", "keeper"]);
        server.run(&["pane", "close", "p1"]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while processes()
            .iter()
            .any(|p| p.pid == tree.ping.pid || p.pid == tree.shell.pid)
        {
            assert!(
                Instant::now() < deadline,
                "pane close did not stop the surviving shell and ping"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        server.ping = None;
        server.shell = None;
    }
}

#[test]
fn live_host_is_not_reported_lost_when_helper_exits() {
    let mut server = IsolatedServer::new();
    let tree = start_test_pane(&mut server);
    // Keep the server alive while p1 closes so its reply cannot race server shutdown.
    server.run(&["workspace", "create", "keeper"]);
    terminate(&tree.helper);
    std::thread::sleep(Duration::from_secs(2));
    let table = processes();
    assert!(table.iter().any(|p| p.pid == tree.host.pid), "host exited");
    assert!(
        table.iter().any(|p| p.pid == tree.shell.pid),
        "shell exited"
    );
    let pane = server.run(&["pane", "get", "p1"]);
    assert!(
        pane["result"]["pane"]["host_lost"].is_null(),
        "live host was incorrectly reported lost: {pane}"
    );

    server.run(&["pane", "send-keys", "p1", "C-c"]);
    server.run(&[
        "pane",
        "wait-output",
        "p1",
        "--source",
        "visible",
        "--regex",
        "^PS .*>\\s*$",
        "--timeout",
        "10000",
    ]);
    server.run(&[
        "pane",
        "run",
        "p1",
        "Write-Output ('P5_TEST_' + 'STILL_ALIVE')",
    ]);
    server.run(&[
        "pane",
        "wait-output",
        "p1",
        "--match",
        "P5_TEST_STILL_ALIVE",
        "--timeout",
        "10000",
    ]);
    server.run(&["pane", "close", "p1"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while processes().iter().any(|p| p.pid == tree.shell.pid) {
        assert!(
            Instant::now() < deadline,
            "pane close did not stop the shell"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    server.ping = None;
    server.shell = None;
}

#[test]
#[ignore = "known boundary: host and shell die before the first survivor scan; see crl 29"]
fn host_and_shell_exiting_together_do_not_orphan_running_child() {
    let mut server = IsolatedServer::new();
    let tree = start_test_pane(&mut server);
    // Give a healthy pane time to observe its process tree before the simultaneous failure.
    std::thread::sleep(Duration::from_millis(1200));
    terminate(&tree.host);
    terminate(&tree.shell);
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        processes().iter().any(|p| p.pid == tree.ping.pid),
        "surviving child was killed"
    );
    wait_for_host_lost(&server, tree.ping.pid);
    server.run(&["pane", "close", "p1"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while processes().iter().any(|p| p.pid == tree.ping.pid) {
        assert!(Instant::now() < deadline, "pane close did not stop ping");
        std::thread::sleep(Duration::from_millis(50));
    }
    server.ping = None;
    server.shell = None;
}
