//! `pane ports` on a real private hub: a process started in a pane opens a listener, and the
//! command reports it under that pane with its pid, as one entry for IPv4 and IPv6.
#![cfg(any(windows, target_os = "linux"))]
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::{Value, json};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const LISTEN_FILE: &str = "PANE_PORTS_LISTEN_FILE";

/// Does nothing unless run inside the pane of the test below: listen on the same IPv4 and
/// IPv6 loopback port, say where, and wait to be told to stop.
#[test]
fn listener_in_a_pane() {
    let Some(file) = std::env::var_os(LISTEN_FILE).map(PathBuf::from) else {
        return;
    };
    let (v4, v6, port) = loop {
        let v4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = v4.local_addr().unwrap().port();
        if let Ok(v6) = TcpListener::bind(("::1", port)) {
            break (v4, v6, port);
        }
    };
    let draft = file.with_extension("tmp");
    std::fs::write(&draft, format!("{} {port}", std::process::id())).unwrap();
    std::fs::rename(&draft, &file).unwrap();
    let stop = file.with_extension("stop");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !stop.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop((v4, v6));
}

struct Server {
    root: PathBuf,
    socket: String,
}

impl Server {
    fn new() -> Self {
        let root = unique_temp::create("crewdesk-ports");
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

    fn output(&self, args: &[&str]) -> Output {
        let mut command: Command = common::command(&self.root);
        command
            .env("CREWDESK_SOCKET", &self.socket)
            .env("CREWDESK_CONFIG", self.root.join("config.toml"))
            .env("CREWDESK_STATE", self.root.join("state.json"))
            .env("CREWDESK_LOG", self.root.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .stdin(Stdio::null());
        command.args(args).output().unwrap()
    }

    fn api(&self, args: &[&str]) -> Value {
        let output = self.output(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].clone()
    }

    fn prompt(&self, pane: &str) {
        let prompt = r"[>$#%]\s*$";
        self.api(&[
            "pane",
            "wait-output",
            pane,
            "--regex",
            prompt,
            "--timeout",
            "20000",
        ]);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::write(self.root.join("listener.stop"), "");
        std::thread::sleep(Duration::from_millis(300));
        let _ = self.output(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn pane_ports_names_the_pane_and_process_that_listen() {
    let server = Server::new();
    server.api(&["workspace", "create", "ports"]);
    server.api(&["pane", "split", "p1", "--direction", "right"]);
    server.prompt("p1");
    server.prompt("p2");
    // A listener that belongs to no pane must not be listed.
    let outside = TcpListener::bind("127.0.0.1:0").unwrap();
    let outside = outside.local_addr().unwrap().port();

    let file = server.root.join("listener");
    let exe = std::env::current_exe().unwrap();
    let (exe, file_text) = (exe.display(), file.display());
    let arguments = "--exact listener_in_a_pane --test-threads=1";
    let command = if cfg!(windows) {
        format!("set \"{LISTEN_FILE}={file_text}\" && \"{exe}\" {arguments}")
    } else {
        format!("{LISTEN_FILE}='{file_text}' '{exe}' {arguments}")
    };
    server.api(&["pane", "run", "p2", &command]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !file.exists() {
        assert!(
            Instant::now() < deadline,
            "the listener did not start: {}",
            String::from_utf8_lossy(&server.output(&["pane", "read", "p2"]).stdout)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let report = std::fs::read_to_string(&file).unwrap();
    let (pid, port) = report.split_once(' ').unwrap();
    let (pid, port): (u32, u16) = (pid.parse().unwrap(), port.parse().unwrap());

    let all = server.api(&["pane", "ports"]);
    let panes = all["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2, "{all}");
    assert_eq!(panes[0], json!({"pane_id": "p1", "ports": []}), "{all}");
    assert_eq!(panes[1]["pane_id"], "p2");
    let ports = panes[1]["ports"].as_array().unwrap();
    assert_eq!(ports.len(), 1, "{all}");
    let entry = &ports[0];
    assert_eq!(entry["pid"], pid);
    assert_eq!(entry["port"], port);
    assert_eq!(entry["address"], "127.0.0.1");
    assert_eq!(entry["addresses"], json!(["127.0.0.1", "::1"]));
    assert!(
        entry["process"].as_str().unwrap().starts_with("pane_ports"),
        "{entry}"
    );
    assert!(panes.iter().all(|pane| {
        let ports = pane["ports"].as_array().unwrap();
        ports.iter().all(|entry| entry["port"] != outside)
    }));

    let one = server.api(&["pane", "ports", "p2"]);
    assert_eq!(one["panes"], json!([panes[1]]));
    let missing = server.output(&["pane", "ports", "p99"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("pane_not_found"));
}
