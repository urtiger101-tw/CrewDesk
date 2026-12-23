//! A panicking CrewDesk process leaves a local record that `doctor` reports. The children are
//! this test binary run again (no production command is needed to make it panic) and, for the
//! entry points, the debug-only `__panic` command. No daemon is started.
mod common;
#[path = "common/unique_temp.rs"]
mod unique_temp;

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

const SCENARIO: &str = "CRASH_TEST_SCENARIO";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        Self(unique_temp::create("crewdesk-crash"))
    }

    /// `program` isolated like every other CLI test: private home and endpoint.
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        let template = common::command(&self.0);
        for (key, value) in template.get_envs() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        let name = self.0.file_name().unwrap().to_string_lossy();
        command
            .env("CREWDESK_SOCKET", format!("{name}.sock"))
            .env("CREWDESK_LANG", "en")
            .env("CLAUDE_CONFIG_DIR", self.0.join("no-claude"))
            .env("CODEX_HOME", self.0.join("no-codex"))
            .stdin(Stdio::null());
        command
    }

    fn scenario(&self, scenario: &str) -> Command {
        let mut command = self.command(std::env::current_exe().unwrap());
        command
            .args(["--exact", "child", "--test-threads=1"])
            .env(SCENARIO, scenario);
        command
    }

    /// (file name, record) of every stored record whose name starts with `prefix`.
    fn records(&self, prefix: &str) -> Vec<(String, Value)> {
        let Ok(entries) = std::fs::read_dir(self.0.join("crashes")) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().unwrap();
                if !name.starts_with(prefix) {
                    return None;
                }
                let size = entry.metadata().unwrap().len();
                assert!(size <= crew::crash::MAX_RECORD_BYTES, "{name}: {size}");
                let bytes = std::fs::read(entry.path()).unwrap();
                Some((name, serde_json::from_slice(&bytes).unwrap()))
            })
            .collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Does nothing unless started by one of the tests below.
#[test]
fn child() {
    let Ok(scenario) = std::env::var(SCENARIO) else {
        return;
    };
    // A hook that was installed first must still run.
    let marker = PathBuf::from(std::env::var_os("CREWDESK_HOME").unwrap()).join("previous-hook");
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::write(&marker, "ran");
        previous(info);
    }));
    crew::crash::install("test");
    match scenario.as_str() {
        "one" => {
            let worker = std::thread::Builder::new().name("crash-worker".into());
            let worker = worker.spawn(|| panic!("boom from the worker")).unwrap();
            assert!(worker.join().is_err());
            assert!(crew::crash::catch_expected(|| panic!("expected parser failure")).is_err());
            assert!(crew::crash::catch_handled(|| panic!("survived request failure")).is_err());
        }
        "storm" => {
            const THREADS: usize = 48;
            let barrier = Arc::new(Barrier::new(THREADS));
            let workers: Vec<_> = (0..THREADS)
                .map(|n| {
                    let barrier = barrier.clone();
                    std::thread::spawn(move || {
                        barrier.wait();
                        panic!("storm {n} {}", "\\".repeat(10_000));
                    })
                })
                .collect();
            for worker in workers {
                assert!(worker.join().is_err());
            }
        }
        other => panic!("unknown scenario {other}"),
    }
}

#[test]
fn a_panicking_child_leaves_a_record_that_doctor_reports() {
    let home = Home::new();
    let output = home.scenario("one").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(home.0.join("previous-hook").is_file());

    let crashes = home.records("crash-");
    assert_eq!(crashes.len(), 1, "{crashes:?}");
    let (name, record) = &crashes[0];
    assert_eq!(record["message"], "boom from the worker");
    assert_eq!(record["thread"], "crash-worker");
    assert_eq!(record["role"], "test");
    assert_eq!(record["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(record["handled"], false);
    assert!(
        record["location"]
            .as_str()
            .unwrap()
            .contains("crash_records.rs")
    );
    assert!(!record["backtrace"].as_str().unwrap().is_empty());
    assert!(record["time"].as_str().unwrap().ends_with('Z'));
    assert!(record["time_unix_ms"].as_u64().unwrap() > 0);
    // Exactly these fields: in particular no environment or arguments.
    let mut keys: Vec<_> = record.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "backtrace",
            "handled",
            "location",
            "message",
            "pid",
            "role",
            "thread",
            "time",
            "time_unix_ms",
            "version"
        ]
    );
    let handled = home.records("handled-");
    assert_eq!(handled.len(), 1, "{handled:?}");
    assert_eq!(handled[0].1["message"], "survived request failure");

    let hub = env!("CARGO_BIN_EXE_crewdesk-hub");
    let output = home
        .command(hub)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let check = report["result"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == "crashes")
        .unwrap()
        .clone();
    assert_eq!(check["status"], "warn", "{check}");
    assert!(
        check["summary"]
            .as_str()
            .unwrap()
            .starts_with("1 crash record(s) in the last 7 days, 1 handled panic(s)"),
        "{check}"
    );
    assert_eq!(check["records"].as_array().unwrap().len(), 2);
    let listed = check["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["handled"] == false)
        .unwrap();
    assert!(Path::new(listed["path"].as_str().unwrap()).is_file());
    assert!(listed["path"].as_str().unwrap().ends_with(name.as_str()));
    assert!(!check.to_string().contains("expected parser failure"));

    let output = home.command(hub).arg("doctor").output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains(name.as_str()), "{text}");
    assert!(text.contains("boom from the worker"), "{text}");
}

#[test]
fn simultaneous_panics_finish_and_stay_within_the_limits() {
    let home = Home::new();
    let mut child = home
        .scenario("storm")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("simultaneous panics hung the process");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
    let crashes = home.records("crash-");
    assert_eq!(crashes.len(), crew::crash::MAX_CRASHES);
    for (_, record) in crashes {
        assert!(record["message"].as_str().unwrap().starts_with("storm "));
    }
}

#[cfg(debug_assertions)]
#[test]
fn every_binary_installs_the_hook() {
    let binaries = [
        env!("CARGO_BIN_EXE_crewdesk-hub"),
        env!("CARGO_BIN_EXE_crewdesk-cli"),
        #[cfg(feature = "desktop")]
        env!("CARGO_BIN_EXE_crewdesk"),
    ];
    for binary in binaries {
        let home = Home::new();
        let output = home.command(binary).arg("__panic").output().unwrap();
        assert_eq!(output.status.code(), Some(101), "{binary}");
        let crashes = home.records("crash-");
        assert_eq!(crashes.len(), 1, "{binary}: {crashes:?}");
        assert_eq!(crashes[0].1["message"], "requested by __panic");
        assert_eq!(crashes[0].1["role"], "cli");
        assert_eq!(crashes[0].1["thread"], "main");
    }
}

#[test]
fn a_reader_that_left_the_output_pipe_is_not_recorded_as_a_crash() {
    let home = Home::new();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = home
        .command(env!("CARGO_BIN_EXE_crewdesk-hub"))
        .arg("version")
        .stdout(writer)
        .stderr(Stdio::null())
        .status()
        .unwrap();
    // std still ends the process with a panic; it is just not a crash of the program.
    assert_eq!(status.code(), Some(101));
    assert!(home.records("").is_empty());
}
