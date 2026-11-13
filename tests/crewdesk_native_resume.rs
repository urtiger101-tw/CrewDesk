#![cfg(all(windows, target_arch = "x86_64"))]

mod common;

use crew::desktop_protocol::{
    self as grid, DeliveryStatus, GridClientMessage, GridError, GridHello, GridServerMessage,
};
use crew::desktop_sessions::{
    InstalledNativeResolver, NativeArchitecture, NeverCancel, RefreshRequest, SessionConfig,
    SessionRoot, SessionService, SystemClock,
};
use crewdesk_sessions::{Agent, Profile};
use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
    socket: String,
    roots: Vec<PathBuf>,
    bin: PathBuf,
    started: bool,
}

impl Fixture {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "crewdesk-native-resume-{}-{stamp}",
            std::process::id()
        ));
        let socket = format!("crewdesk-native-resume-{}-{stamp}.sock", std::process::id());
        let roots = vec![root.join("store-live"), root.join("store-deleted")];
        let bin = root.join("fake-npm-bin");
        for path in roots.iter().chain([&bin, &root.join("records")]) {
            fs::create_dir_all(path).unwrap();
        }
        Self {
            root,
            socket,
            roots,
            bin,
            started: false,
        }
    }

    fn command(&self) -> Command {
        let mut command = common::command(&self.root);
        let roots: Vec<Value> = self
            .roots
            .iter()
            .map(|p| json!({"agent":"codex", "path":p}))
            .collect();
        command
            .current_dir(&self.root)
            .env("CREWDESK_SOCKET", &self.socket)
            .env(
                "CREWDESK_SESSION_ROOTS",
                serde_json::to_string(&roots).unwrap(),
            )
            .env(
                "CREWDESK_NATIVE_NPM_BINS",
                serde_json::to_string(&[&self.bin]).unwrap(),
            )
            .env("RESUME_PROBE_ROOT", self.root.join("records"))
            .env("CREW_SOCKET", "crew-fake-original.sock")
            .env("CREW_STATE", self.root.join("forbidden-state.json"))
            .env("TMUXLIKE_SOCKET", "tmuxlike-fake-original.sock");
        command
    }

    fn install_probe(&self) {
        let package = self.bin.join("node_modules/@openai/codex");
        let platform = self.bin.join("node_modules/@openai/codex-win32-x64");
        let exe = platform.join("vendor/x86_64-pc-windows-msvc/bin/codex.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::create_dir_all(&package).unwrap();
        fs::write(package.join("package.json"), json!({"name":"@openai/codex","version":"0.168.0","optionalDependencies":{"@openai/codex-win32-x64":"npm:@openai/codex@0.168.0-win32-x64"}}).to_string()).unwrap();
        fs::write(platform.join("package.json"), json!({"name":"@openai/codex","version":"0.168.0-win32-x64","os":["win32"],"cpu":["x64"]}).to_string()).unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
        let output = Command::new(rustc)
            .args(["--edition=2024", "--target", "x86_64-pc-windows-msvc"])
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_resume_probe.rs"),
            )
            .arg("-o")
            .arg(exe)
            .output()
            .expect("the pinned Cargo toolchain must provide rustc");
        assert!(
            output.status.success(),
            "fixture compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn start(&mut self) {
        fs::write(self.root.join("config.toml"), "persist = false\npane_utf8 = false\nagent_detection = false\nshell = 'powershell.exe -NoLogo -NoProfile -NonInteractive'\n").unwrap();
        self.started = true;
        let output = self
            .command()
            .args(["workspace", "create", "native-resume-fixture"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn records(&self) -> Vec<PathBuf> {
        fs::read_dir(self.root.join("records"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.extension().is_some_and(|v| v == "done"))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Release only the fixture probes before stopping their private daemon.
        if let Err(error) = fs::write(self.root.join("records/release"), b"done") {
            eprintln!("private probe release failed: {error}");
        }
        if self.started {
            let stopped = self.command().args(["server", "stop"]).output();
            if !stopped.is_ok_and(|output| output.status.success()) {
                eprintln!(
                    "private daemon cleanup failed; retaining {}",
                    self.root.display()
                );
                return;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match fs::remove_dir_all(&self.root) {
                Ok(()) => break,
                Err(error)
                    if matches!(error.raw_os_error(), Some(5 | 32 | 145))
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => {
                    eprintln!(
                        "private fixture cleanup failed for {}: {error}",
                        self.root.display()
                    );
                    break;
                }
            }
        }
    }
}

fn write_session(root: &Path, cwd: &Path, id: &str) {
    let meta = json!({"type":"session_meta","timestamp":"2026-01-01T00:00:00Z","payload":{"id":id,"cwd":cwd}});
    let user = json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Synthetic fixture"}]}});
    fs::write(
        root.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")),
        format!("{meta}\n{user}\n"),
    )
    .unwrap();
}

fn session_key(root: &Path) -> String {
    let config = SessionConfig::explicit(vec![SessionRoot {
        agent: Agent::Codex,
        profile: Profile::CodexRollout,
        path: root.to_owned(),
    }])
    .unwrap();
    let resolver = InstalledNativeResolver::explicit(vec![], vec![], NativeArchitecture::X64);
    let mut service = SessionService::with_resolver(config, Box::new(resolver));
    let clock = SystemClock::default();
    for _ in 0..16 {
        let snapshot = service.refresh(
            RefreshRequest {
                force: true,
                privacy: true,
            },
            &clock,
            &NeverCancel,
        );
        if !snapshot.scanning {
            assert_eq!(snapshot.rows.len(), 1);
            return snapshot.rows[0].id.clone();
        }
    }
    panic!("synthetic session scan did not finish");
}

fn send(stream: &mut Stream, message: GridClientMessage) {
    grid::write_frame(stream, &json!({"Grid": message}), grid::MAX_FRAME_BYTES).unwrap();
}

fn receive(stream: &mut Stream) -> GridServerMessage {
    let envelope: Value = grid::read_frame(stream, grid::MAX_FRAME_BYTES).unwrap();
    serde_json::from_value(envelope["Grid"].clone()).unwrap()
}

fn reply(stream: &mut Stream, request_id: u64) -> grid::GridReply {
    loop {
        match receive(stream) {
            GridServerMessage::SnapshotEnd(end) => send(
                stream,
                GridClientMessage::Ack {
                    request_id: 10_000 + end.stream_id,
                    stream_id: end.stream_id,
                    applied_seq: end.seq,
                },
            ),
            GridServerMessage::Reply(reply) if reply.request_id == request_id => return reply,
            GridServerMessage::ResyncRequired(error) => panic!("unexpected resync: {error:?}"),
            _ => {}
        }
    }
}

fn snapshot(stream: &mut Stream) -> grid::FrameHeader {
    let mut frame = None;
    loop {
        match receive(stream) {
            GridServerMessage::SnapshotBegin(begin) => frame = Some(begin.frame),
            GridServerMessage::SnapshotEnd(end) => {
                send(
                    stream,
                    GridClientMessage::Ack {
                        request_id: 10_000 + end.stream_id,
                        stream_id: end.stream_id,
                        applied_seq: end.seq,
                    },
                );
                return frame.expect("snapshot must have a beginning");
            }
            GridServerMessage::ResyncRequired(error) => panic!("unexpected resync: {error:?}"),
            _ => {}
        }
    }
}

fn attach(socket: &str) -> (Stream, String, grid::FrameHeader) {
    let name = socket.to_owned().to_ns_name::<GenericNamespaced>().unwrap();
    let mut stream = Stream::connect(name).unwrap();
    let hello = GridHello {
        required_capabilities: vec!["full".into(), "resume".into(), "resize".into()],
        ..GridHello::default()
    };
    grid::write_frame(
        &mut stream,
        &json!({"Hello":{"AttachGrid":hello}}),
        grid::MAX_FRAME_BYTES,
    )
    .unwrap();
    let epoch = match receive(&mut stream) {
        GridServerMessage::Welcome(w) => w.daemon_epoch,
        other => panic!("expected welcome: {other:?}"),
    };
    let frame = snapshot(&mut stream);
    (stream, epoch, frame)
}

fn decoded(path: &Path) -> Vec<OsString> {
    let bytes = fs::read(path).unwrap();
    let mut cursor = io::Cursor::new(bytes);
    use std::io::Read;
    let read_u32 = |cursor: &mut io::Cursor<Vec<u8>>| {
        let mut n = [0; 4];
        cursor.read_exact(&mut n).unwrap();
        u32::from_le_bytes(n) as usize
    };
    let count = read_u32(&mut cursor);
    let mut values = Vec::new();
    for _ in 0..count {
        let length = read_u32(&mut cursor);
        let mut data = vec![0; length * 2];
        cursor.read_exact(&mut data).unwrap();
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        values.push(OsString::from_wide(&units));
    }
    assert_eq!(cursor.position() as usize, cursor.get_ref().len());
    values
}

#[test]
fn native_resume_preserves_arguments_directory_guard_and_nonce() {
    let mut fixture = Fixture::new();
    fixture.install_probe();
    let cwd = fixture.root.join("space '& $(New-Item sentinel) 中文");
    let deleted = fixture.root.join("deleted-project");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&deleted).unwrap();
    let id = "00000000-0000-4000-8000-000000000010";
    write_session(&fixture.roots[0], &cwd, id);
    write_session(
        &fixture.roots[1],
        &deleted,
        "00000000-0000-4000-8000-000000000011",
    );
    let live_key = session_key(&fixture.roots[0]);
    let deleted_key = session_key(&fixture.roots[1]);
    fs::remove_dir(&deleted).unwrap();
    fixture.start();
    let (mut stream, epoch, initial) = attach(&fixture.socket);
    let original_pane = initial.active_pane.expect("fixture has an active pane");
    let original_tab = initial.active_tab.expect("fixture has an active tab");
    let request = |request_id, key: &str, nonce| GridClientMessage::Resume {
        request_id,
        daemon_epoch: epoch.clone(),
        session_key: key.into(),
        activation_nonce: nonce,
        new_tab: false,
    };
    send(&mut stream, request(2, &deleted_key, 1));
    let rejected = reply(&mut stream, 2);
    assert_eq!(rejected.error, Some(GridError::ResumeUnavailable));
    assert_eq!(rejected.status, DeliveryStatus::Rejected);
    assert!(fixture.records().is_empty());
    send(&mut stream, request(3, &live_key, 2));
    send(&mut stream, request(4, &live_key, 2));
    send(&mut stream, request(5, &live_key, 3));
    let first = reply(&mut stream, 3);
    let duplicate = reply(&mut stream, 4);
    let fresh = reply(&mut stream, 5);
    assert_eq!(first.status, DeliveryStatus::Delivered);
    assert_eq!(duplicate.status, DeliveryStatus::Delivered);
    assert_eq!(duplicate.pane_id, first.pane_id);
    assert_eq!(fresh.status, DeliveryStatus::Delivered);
    assert_ne!(fresh.pane_id, first.pane_id);
    let (mut observer, _, after) = attach(&fixture.socket);
    assert_eq!(after.active_tab, Some(original_tab));
    assert_eq!(after.active_pane, fresh.pane_id);
    for pane in [Some(original_pane), first.pane_id, fresh.pane_id] {
        assert!(
            after
                .layouts
                .iter()
                .any(|rect| Some(rect.pane_id) == pane && rect.tab_id == original_tab)
        );
    }
    send(
        &mut observer,
        GridClientMessage::ResizeViewport {
            request_id: 6,
            daemon_epoch: epoch.clone(),
            viewport: grid::Viewport {
                cols: 100,
                rows: 30,
            },
            foreground: true,
        },
    );
    assert_eq!(reply(&mut observer, 6).status, DeliveryStatus::Delivered);
    let (_resized_observer, _, resized) = attach(&fixture.socket);
    assert_eq!(resized.active_tab, Some(original_tab));
    assert_eq!(resized.active_pane, fresh.pane_id);
    assert!(
        resized
            .layouts
            .iter()
            .any(|rect| rect.pane_id == original_pane)
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while fixture.records().len() < 2 {
        assert!(Instant::now() < deadline, "native probes did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Allow any wrongly duplicated launch to publish its completed record.
    std::thread::sleep(Duration::from_millis(500));
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    let canonical = fs::canonicalize(&cwd).unwrap();
    for path in records {
        let values = decoded(&path);
        assert_eq!(values.len(), 10);
        assert_eq!(
            fs::canonicalize(PathBuf::from(&values[0])).unwrap(),
            canonical
        );
        assert_eq!(values[1], "resume");
        assert_eq!(values[2], id);
        assert_eq!(values[3], "-C");
        assert_eq!(values[4], canonical.as_os_str());
        let guard = values[5].to_string_lossy();
        assert!(guard.starts_with("crewdesk-guard-") && guard.ends_with(".sock"));
        assert_eq!(values[6], fixture.socket.as_str());
        assert_eq!(
            fs::canonicalize(PathBuf::from(&values[7])).unwrap(),
            fs::canonicalize(&fixture.root).unwrap()
        );
        assert!(values[8].is_empty());
        assert!(values[9].is_empty());
    }
    assert!(!fixture.root.join("sentinel").exists());
    assert!(!cwd.join("sentinel").exists());
    assert!(!fixture.root.join("forbidden-state.json").exists());
    fs::write(fixture.root.join("records/release"), b"done").unwrap();
}
