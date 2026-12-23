//! Opt-in release benchmarks of the hub's screen-update path.
//!
//! `repeated_desktop_capture_timing` times single operations. `replay_timing` replays timed
//! terminal output at 160x50 against the real attach worker over a private pipe, with a
//! client that assembles and acknowledges as the desktop does (ACK before painting).
use super::*;
use std::hint::black_box;

#[test]
#[ignore = "opt-in release timing; use --release --ignored --nocapture"]
fn repeated_desktop_capture_timing() {
    let (mut state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    let (rows, cols) = (50, 160);
    let session = &mut state.sessions[0];
    session.rows = rows;
    session.cols = cols;
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser.screen_mut().set_size(rows, cols);
    let fill = format!(
        "{}\x1b[1;31m{}界a\u{301}\x1b[0m",
        "text ".repeat(17),
        "中".repeat(5)
    );
    for _ in 0..250 {
        pane.parser.process(fill.as_bytes());
        pane.parser.process(b"\r\n");
    }
    state.desktop.pane_changed(9, (rows, cols), false, false);
    let id = state.desktop.insert_test_client(&[]);
    let shared = Arc::new(Mutex::new(state));
    let limits = GridLimits::default();
    let first = prepare_frame(&shared, id, &limits, None)
        .unwrap()
        .grid
        .unwrap();
    let first_frame = first.frame.clone();
    let first_encoded = first.encoded_bytes;
    let baseline = Baseline::acknowledge(1, 1, first);

    sample("idle-check", 100, || {
        shared.lock().unwrap().desktop.invalidate();
        let prepared = prepare_frame(black_box(&shared), id, &limits, Some(&baseline)).unwrap();
        assert!(black_box(prepared).grid.is_none());
    });

    {
        let mut state = shared.lock().unwrap();
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.process(b"\x1b[24;15Htyped!");
        state.desktop.pane_changed(9, (rows, cols), false, false);
    }
    let next = prepare_frame(&shared, id, &limits, Some(&baseline))
        .unwrap()
        .grid
        .unwrap()
        .frame;
    let patch_inputs = (0..100).map(|_| first_frame.clone()).collect::<Vec<_>>();
    sample_batched("first-patch-after-ack", &patch_inputs, |frame| {
        let baseline = Baseline {
            frame,
            stream: 1,
            seq: 1,
            pane_views: Vec::new(),
            encoded_bytes: first_encoded,
        };
        let mut stream = 1;
        let tx = next_transaction(
            Some(&baseline),
            black_box(&next),
            true,
            &mut stream,
            &limits,
        )
        .unwrap();
        assert_eq!(black_box(tx).seq, 2);
        baseline
    });

    let state = shared.lock().unwrap();
    let screen = state.panes[&9].parser.screen();
    let version = state.desktop.panes[&9];
    for (label, scroll) in [("live-export", 0), ("history-export", 85)] {
        sample(label, 200, || {
            black_box(
                super::super::export::export_pane(black_box(screen), 9, version, scroll).unwrap(),
            );
        });
    }
}

fn sample(label: &str, iterations: usize, mut run: impl FnMut()) {
    let mut samples = Vec::with_capacity(7);
    for round in 0..8 {
        let start = Instant::now();
        for _ in 0..iterations {
            run();
        }
        let elapsed = start.elapsed().as_secs_f64() * 1e6 / iterations as f64;
        if round > 0 {
            samples.push(elapsed);
        }
    }
    report(label, samples);
}

fn sample_batched(label: &str, inputs: &[GridFrame], mut run: impl FnMut(GridFrame) -> Baseline) {
    let mut samples = Vec::with_capacity(7);
    for round in 0..8 {
        let fresh = inputs.to_vec();
        let mut outputs = Vec::with_capacity(inputs.len());
        let start = Instant::now();
        for input in fresh {
            outputs.push(black_box(run(black_box(input))));
        }
        let elapsed = start.elapsed().as_secs_f64() * 1e6 / inputs.len() as f64;
        if round > 0 {
            samples.push(elapsed);
        }
    }
    report(label, samples);
}

fn report(label: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "{label}: median {:.2} us/op, samples {samples:.2?}",
        samples[samples.len() / 2]
    );
}

const COLS: u16 = 160;
const ROWS: u16 = 50;
const END_MARK: &str = "__BENCH_END__";

/// What the local desktop asks for (`src/desktop_backend.rs`).
const HELLO_CAPABILITIES: &[&str] = &[
    "text",
    "key",
    "paste",
    "pointer",
    "focus",
    "resize",
    "history",
    "scroll",
    "composition",
    "new_pane",
    "new_tab",
    "profile",
    "account",
    "rename",
    "layout",
    "autofocus",
    "resume",
    "quit_all",
    "controls",
    "close_pane",
    "close_tab",
    "move_pane",
    "pane_resize",
    "clipboard",
    "subagents",
    "patch",
    "image_previews",
    "agent_sessions",
    "compact",
];

struct Step {
    at: Duration,
    pane: usize,
    bytes: Vec<u8>,
}

struct Scenario {
    name: &'static str,
    /// Four visible panes instead of one.
    split: bool,
    steps: Vec<Step>,
}

fn every(period: Duration, pane: usize, chunks: impl Iterator<Item = String>) -> Vec<Step> {
    chunks
        .enumerate()
        .map(|(index, chunk)| Step {
            at: period * index as u32,
            pane,
            bytes: chunk.into_bytes(),
        })
        .collect()
}

/// A typed line echoed one key at a time: one changed cell and the cursor.
fn typing() -> Vec<Step> {
    let text = "refactor the capture path so hidden output costs nothing";
    every(
        Duration::from_millis(80),
        9,
        std::iter::once(format!("\x1b[{};3H", ROWS - 1))
            .chain(text.chars().take(50).map(String::from)),
    )
}

/// An agent CLI's spinner and status line, redrawn ten times a second.
fn spinner(width: u16, row: u16) -> Vec<Step> {
    const GLYPHS: [char; 6] = [
        '\u{b7}', '\u{2722}', '\u{2733}', '\u{2736}', '\u{273b}', '\u{273d}',
    ];
    let word = "Germinating\u{2026}";
    every(
        Duration::from_millis(100),
        9,
        (0..40).map(move |frame: usize| {
            let lit = frame % word.chars().count();
            let shimmer: String = word
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    let color = if i.abs_diff(lit) <= 1 {
                        "38;2;235;159;127"
                    } else {
                        "38;2;215;119;87"
                    };
                    format!("\x1b[{color}m{c}")
                })
                .collect();
            let tail = format!(
                "({}s \u{b7} \u{2191} {}.{}k tokens \u{b7} esc to interrupt)",
                frame / 10,
                1 + frame / 20,
                frame % 10
            );
            let tail: String = tail.chars().take(usize::from(width) - 20).collect();
            format!(
                "\x1b[?2026h\x1b7\x1b[{row};1H\x1b[2K\x1b[38;2;215;119;87m{} {shimmer}\x1b[39m \x1b[2m{tail}\x1b[22m\x1b8\x1b[?2026l",
                GLYPHS[frame % GLYPHS.len()],
            )
        }),
    )
}

fn log_line(index: usize, width: u16) -> String {
    let line = match index % 5 {
        0 => format!(
            "\x1b[1;32m   Compiling\x1b[0m crewdesk-proto v0.22.0 (F:/CrewDesk/crates/{index})"
        ),
        1 => format!(
            "\x1b[38;5;244m{index:5} \x1b[38;5;81mfn\x1b[0m export_pane(screen: &vt100::Screen, id: usize) -> Result<PaneGrid> {{"
        ),
        2 => format!("test server::desktop::tests::case_{index:04} ... \x1b[32mok\x1b[0m"),
        3 => format!(
            "\x1b[33mwarning\x1b[0m: unused variable `value_{index}` \u{4e2d}\u{6587}\u{8a0a}\u{606f}"
        ),
        _ => format!(
            "      {{\"id\": {index}, \"status\": \"working\", \"elapsed_ms\": {}}}",
            index * 37 % 9000
        ),
    };
    debug_assert!(width >= 80);
    line
}

/// A build log appending forty lines a second: every visible row moves.
fn scrolling(pane: usize) -> Vec<Step> {
    every(
        Duration::from_millis(25),
        pane,
        (0..160).map(|index| format!("\x1b[{ROWS};1H\r\n{}", log_line(index, COLS))),
    )
}

/// Two thousand lines arriving as fast as a pipe delivers them.
fn burst() -> Vec<Step> {
    every(
        Duration::from_micros(500),
        9,
        (0..500).map(|chunk| {
            (0..4)
                .map(|line| format!("\r\n{}", log_line(chunk * 4 + line, COLS)))
                .collect()
        }),
    )
}

fn scenarios() -> Vec<Scenario> {
    let scenario = |name, split, steps| Scenario { name, split, steps };
    vec![
        scenario("typing", false, typing()),
        scenario("spinner", false, spinner(COLS, ROWS - 3)),
        scenario("scroll", false, scrolling(9)),
        scenario("burst", false, burst()),
        scenario("hidden-tab", false, scrolling(3)),
        scenario("split-spinner", true, spinner(COLS / 2, ROWS / 2 - 3)),
    ]
}

/// Two workspaces and four tabs, with agent-sized titles, as a working session has.
fn bench_state(split: bool) -> crate::server::State {
    use crate::layout::{Preset, Rect};
    let (mut state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    let (mut more, _, _) = crate::server::arrangements::tests::mock_pane_state();
    for (from, to) in [(9, 11), (3, 12)] {
        let pane = more.panes.remove(&from).unwrap();
        state.panes.insert(to, pane);
    }
    state.cfg.toolbar = true;
    let place = |state: &mut crate::server::State, id: usize, x, y, w, h| {
        let pane = state.panes.get_mut(&id).unwrap();
        pane.parser.screen_mut().set_size(h, w);
        pane.rect = Rect { x, y, w, h };
        pane.label = Some(format!("claude {id}"));
    };
    for id in [9, 3, 7, 11, 12] {
        place(&mut state, id, 0, 0, COLS, ROWS);
    }
    let visible: &[usize] = if split { &[9, 7, 11, 12] } else { &[9] };
    if split {
        let (w, h) = (COLS / 2, ROWS / 2);
        for (id, x, y) in [(9, 0, 0), (7, w, 0), (11, 0, h), (12, w, h)] {
            place(&mut state, id, x, y, w, h);
        }
    }
    let window = |id: usize, name: &str, panes: &[usize]| crate::server::Window {
        id,
        name: name.into(),
        manual_name: true,
        layout: if panes.len() == 1 {
            crate::layout::Node::Leaf(panes[0])
        } else {
            Preset::Tiled.build(panes).unwrap()
        },
        active: panes[0],
        zoomed: false,
        layout_preset: None,
    };
    let first = &mut state.sessions[0];
    (first.cols, first.rows) = (COLS, ROWS);
    first.name = "CrewDesk".into();
    first.windows = vec![
        window(1, "claude - hub performance", visible),
        window(2, "cargo build and test logs", &[3]),
    ];
    let mut second = crate::server::test_session("odin-code-intelligence", COLS, ROWS, 7);
    second.id = 2;
    second.windows = vec![window(3, "codex review", &[if split { 3 } else { 7 }])];
    second
        .windows
        .push(window(4, "agy implementer", &[if split { 3 } else { 11 }]));
    second.last_used = Instant::now() - Duration::from_secs(60);
    state.sessions.push(second);
    for id in [9, 3, 7, 11, 12] {
        let pane = state.panes.get_mut(&id).unwrap();
        let (rows, cols) = pane.parser.screen().size();
        for index in 0..300 {
            let line = log_line(index + id, COLS);
            pane.parser.process(format!("\r\n{line}").as_bytes());
        }
        state.desktop.pane_changed(id, (rows, cols), false, false);
    }
    state
}

struct Delivery {
    message: GridServerMessage,
    bytes: usize,
}

#[derive(Default)]
struct ClientLog {
    recording: bool,
    deliveries: Vec<Delivery>,
    applied: u64,
    applied_at: Option<Instant>,
    latest: Option<GridFrame>,
}

/// A private listener; never the configured hub socket.
fn socket_pair() -> (Arc<Stream>, Stream) {
    use interprocess::local_socket::{
        GenericFilePath, GenericNamespaced, ListenerOptions, prelude::*,
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!("crewdesk-bench-{}-{stamp}.sock", std::process::id());
    let name = if GenericNamespaced::is_supported() {
        base.to_ns_name::<GenericNamespaced>().unwrap()
    } else {
        std::env::temp_dir()
            .join(base)
            .to_fs_name::<GenericFilePath>()
            .unwrap()
    };
    let listener = ListenerOptions::new()
        .name(name.clone())
        .create_sync()
        .unwrap();
    let peer = Stream::connect(name).unwrap();
    (Arc::new(listener.accept().unwrap()), peer)
}

#[cfg(windows)]
fn thread_cycles(thread: std::os::windows::io::RawHandle) -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: the handle belongs to a live thread this test owns and `cycles` is writable.
    assert_ne!(
        unsafe { QueryThreadCycleTime(thread.cast(), &mut cycles) },
        0
    );
    cycles
}

#[cfg(windows)]
fn cycles_per_ms() -> f64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
    }
    // SAFETY: the pseudo handle of the calling thread is always valid.
    let current = unsafe { GetCurrentThread() }.cast();
    let (start, before) = (Instant::now(), thread_cycles(current));
    while start.elapsed() < Duration::from_millis(200) {
        black_box(0);
    }
    (thread_cycles(current) - before) as f64 / (start.elapsed().as_secs_f64() * 1e3)
}

fn client(stream: Stream, log: Arc<Mutex<ClientLog>>) {
    let mut reader = &stream;
    let Ok(ServerMsg::Grid(welcome)) = grid::read_frame(&mut reader, grid::MAX_FRAME_BYTES) else {
        panic!("no welcome");
    };
    let GridServerMessage::Welcome(welcome) = *welcome else {
        panic!("not a welcome");
    };
    let mut assembler =
        grid::TransactionAssembler::new(welcome.daemon_epoch, welcome.limits.clone()).unwrap();
    loop {
        let Ok((ServerMsg::Grid(message), payload)) =
            grid::read_frame_sized(&mut reader, welcome.limits.frame_bytes)
        else {
            break;
        };
        let bytes = payload + 4;
        let message = *message;
        let mut log = log.lock().unwrap();
        if log.recording {
            log.deliveries.push(Delivery {
                message: message.clone(),
                bytes,
            });
        }
        if !matches!(
            message,
            GridServerMessage::SnapshotBegin(_)
                | GridServerMessage::SnapshotChunk(_)
                | GridServerMessage::SnapshotEnd(_)
                | GridServerMessage::PackedBegin(_)
                | GridServerMessage::PackedChunk(_)
        ) {
            continue;
        }
        // Without the `{"Grid":...}` envelope.
        let Some(applied) = assembler.push_received(message, payload - 9).unwrap() else {
            continue;
        };
        let frame = assembler.current().unwrap().frame.clone();
        let ended = frame.panes.iter().any(|pane| {
            pane.row_data.iter().any(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
                    .contains(END_MARK)
            })
        });
        log.latest = Some(frame);
        log.applied += 1;
        log.applied_at = Some(Instant::now());
        drop(log);
        let ack = ClientMsg::Grid(GridClientMessage::Ack {
            request_id: 1,
            stream_id: applied.stream_id,
            applied_seq: applied.seq,
        });
        let mut writer = &stream;
        grid::write_frame(&mut writer, &ack, welcome.limits.frame_bytes).unwrap();
        if ended {
            let detach = ClientMsg::Grid(GridClientMessage::Detach { request_id: 2 });
            grid::write_frame(&mut writer, &detach, welcome.limits.frame_bytes).unwrap();
            // Drain until the hub closes, so its last write never blocks.
            while grid::read_frame::<ServerMsg>(&mut reader, welcome.limits.frame_bytes).is_ok() {}
            break;
        }
    }
}

/// JSON bytes of `value` in compact form.
fn json_len(value: &serde_json::Value) -> usize {
    value.to_string().len()
}

/// Bytes of one `"key":value,` member.
fn member(object: &serde_json::Value, key: &str) -> usize {
    object
        .get(key)
        .map_or(0, |value| key.len() + 4 + json_len(value))
}

/// Attribute one message's wire bytes to the fields that carry them.
fn breakdown(delivery: &Delivery, out: &mut BTreeMap<String, usize>) {
    let value = serde_json::to_value(&delivery.message).unwrap();
    let kind = value["type"].as_str().unwrap().to_owned();
    let data = &value["data"];
    let mut add = |name: String, bytes: usize| *out.entry(name).or_default() += bytes;
    let mut rest = delivery.bytes;
    if kind == "snapshot_begin" || kind == "packed_begin" {
        let frame = data.get("frame").unwrap_or(data);
        for key in ["workspaces", "tabs", "pane_metadata", "layouts", "panes"] {
            let bytes = member(frame, key);
            add(format!("header.{key}"), bytes);
            rest = rest.saturating_sub(bytes);
        }
        add("header.other".into(), rest);
        return;
    }
    if let Some(spans) = data.get("spans").and_then(|spans| spans.as_array()) {
        for span in spans {
            for cell in span
                .get("cells")
                .and_then(|cells| cells.as_array())
                .into_iter()
                .flatten()
            {
                for key in ["text", "width", "fg", "bg", "attrs"] {
                    let bytes = member(cell, key);
                    add(format!("cell.{key}"), bytes);
                    rest = rest.saturating_sub(bytes);
                }
                // Braces and the comma between cells.
                add("cell.punctuation".into(), 2);
                rest = rest.saturating_sub(2);
            }
            // Packed cells: runs of one style.
            for run in span
                .get("x")
                .and_then(|runs| runs.as_array())
                .into_iter()
                .flatten()
            {
                let bytes = json_len(run) + 1;
                add("runs".into(), bytes);
                rest = rest.saturating_sub(bytes);
            }
        }
        add(format!("{kind}.span_and_envelope"), rest);
        return;
    }
    add(kind, rest);
}

/// One attached client over a private pipe, fed the way the hub's output threads feed panes.
struct Session {
    shared: Shared,
    log: Arc<Mutex<ClientLog>>,
    worker: std::thread::JoinHandle<()>,
    reader: std::thread::JoinHandle<()>,
}

impl Session {
    /// Attach at the bench viewport and wait for the first frame.
    fn start(shared: &Shared) -> Self {
        Self::start_sized(
            shared,
            Viewport {
                cols: COLS,
                rows: ROWS,
            },
        )
    }

    fn start_sized(shared: &Shared, viewport: Viewport) -> Self {
        let (server, peer) = socket_pair();
        let log = Arc::new(Mutex::new(ClientLog::default()));
        let client_log = log.clone();
        let reader = std::thread::spawn(move || client(peer, client_log));
        let worker_shared = shared.clone();
        let hello = GridHello {
            optional_capabilities: HELLO_CAPABILITIES.iter().map(|c| (*c).into()).collect(),
            viewport,
            ..Default::default()
        };
        let worker = std::thread::spawn(move || attach(hello, server, worker_shared, true));
        let start = Instant::now();
        while log.lock().unwrap().applied < 1 {
            assert!(start.elapsed() < Duration::from_secs(5), "no frame");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(100));
        log.lock().unwrap().recording = true;
        Self {
            shared: shared.clone(),
            log,
            worker,
            reader,
        }
    }

    fn feed(&self, pane: usize, bytes: &[u8]) {
        let mut state = self.shared.lock().unwrap();
        let state = &mut *state;
        let parser = &mut state.panes.get_mut(&pane).unwrap().parser;
        parser.process(bytes);
        let screen = parser.screen();
        state
            .desktop
            .pane_changed(pane, screen.size(), screen.alternate_screen(), false);
    }

    /// Let deliveries finish. Returns the transactions since `start`, the time from `start`
    /// to the last of them, and the frame the client holds.
    fn settle(&self, start: Instant) -> (u64, Duration, GridFrame) {
        std::thread::sleep(Duration::from_millis(300));
        let log = self.log.lock().unwrap();
        (
            log.applied - 1,
            log.applied_at.unwrap().saturating_duration_since(start),
            log.latest.clone().unwrap(),
        )
    }

    /// Print the end mark, which makes the client detach, and join both ends.
    fn finish(self) {
        self.log.lock().unwrap().recording = false;
        self.feed(9, format!("\x1b[1;1H{END_MARK}").as_bytes());
        self.reader.join().unwrap();
        self.worker.join().unwrap();
    }
}

/// The frame a new client would be sent now.
fn exported(shared: &Shared) -> GridFrame {
    let observer = shared
        .lock()
        .unwrap()
        .desktop
        .insert_test_client(&["controls"]);
    let frame = capture(shared, observer, None).unwrap().grid.unwrap().0;
    shared.lock().unwrap().desktop.clients.remove(&observer);
    frame
}

/// Cursor and cells of every pane: what the viewer sees.
fn shown(frame: &GridFrame) -> Vec<(u64, GridCursor, Vec<GridRow>)> {
    frame
        .panes
        .iter()
        .map(|pane| (pane.pane_id, pane.cursor, pane.row_data.clone()))
        .collect()
}

#[cfg(windows)]
fn replay(scenario: &Scenario, cycles_per_ms: f64) {
    use std::os::windows::io::AsRawHandle;
    let shared = Arc::new(Mutex::new(bench_state(scenario.split)));
    let session = Session::start(&shared);
    let cpu = |thread: &std::thread::JoinHandle<()>| thread_cycles(thread.as_raw_handle());
    let (cpu_start, client_cpu_start) = (cpu(&session.worker), cpu(&session.reader));
    let start = Instant::now();
    for step in &scenario.steps {
        if let Some(wait) = step.at.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
        session.feed(step.pane, &step.bytes);
    }
    let fed = start.elapsed();
    let (transactions, last_applied, latest) = session.settle(start);
    let client_cpu = (cpu(&session.reader) - client_cpu_start) as f64 / cycles_per_ms;
    let cpu = (cpu(&session.worker) - cpu_start) as f64 / cycles_per_ms;
    let deliveries = std::mem::take(&mut session.log.lock().unwrap().deliveries);
    // The final state always arrives: what the client holds equals a fresh export.
    assert_eq!(
        shown(&latest),
        shown(&exported(&shared)),
        "{}: stale",
        scenario.name
    );
    session.finish();

    let wire: usize = deliveries.iter().map(|d| d.bytes).sum();
    let mut sizes = Vec::new();
    let mut fields = BTreeMap::new();
    let mut size = 0;
    for delivery in &deliveries {
        breakdown(delivery, &mut fields);
        size += delivery.bytes;
        if matches!(delivery.message, GridServerMessage::SnapshotEnd(_)) {
            sizes.push(std::mem::take(&mut size));
        }
    }
    sizes.sort_unstable();
    let seconds = fed.as_secs_f64();
    let per = |value: f64| value / transactions.max(1) as f64;
    eprintln!(
        "== {}: {} chunks in {:.2} s, {} transactions ({:.1}/s), {:.1} KB/s",
        scenario.name,
        scenario.steps.len(),
        seconds,
        transactions,
        transactions as f64 / seconds,
        wire as f64 / 1e3 / seconds,
    );
    eprintln!(
        "   bytes/transaction mean {:.0} median {} max {}",
        per(wire as f64),
        sizes.get(sizes.len() / 2).copied().unwrap_or(0),
        sizes.last().copied().unwrap_or(0),
    );
    eprintln!(
        "   hub CPU {cpu:.1} ms total, {:.0} us/transaction, {:.0} us/chunk; client CPU {client_cpu:.1} ms; last frame {:.0} ms after start",
        per(cpu * 1e3),
        cpu * 1e3 / scenario.steps.len() as f64,
        last_applied.as_secs_f64() * 1e3,
    );
    let fields: Vec<_> = fields
        .iter()
        .map(|(name, bytes)| format!("{name} {:.0}", per(*bytes as f64)))
        .collect();
    eprintln!("   bytes/transaction by field: {}", fields.join(", "));
}

/// `BENCH_SCENARIO` limits the run to one scenario by name.
#[cfg(windows)]
#[test]
#[ignore = "opt-in release timing; use --release --ignored --nocapture"]
fn replay_timing() {
    let only = std::env::var("BENCH_SCENARIO").ok();
    let cycles_per_ms = cycles_per_ms();
    for scenario in scenarios() {
        if only.as_deref().is_none_or(|name| name == scenario.name) {
            replay(&scenario, cycles_per_ms);
        }
    }
}

#[test]
fn only_a_frame_close_behind_another_waits() {
    let now = Instant::now();
    assert_eq!(frame_wait(None, now), None);
    assert_eq!(
        frame_wait(Some(now - Duration::from_millis(3)), now),
        Some(Duration::from_millis(5))
    );
    for idle in [8, 80, 5_000] {
        assert_eq!(
            frame_wait(Some(now - Duration::from_millis(idle)), now),
            None
        );
    }
}

/// Each change lands as soon as the previous frame was applied, so each is held back. The
/// panes are small: preparing and applying one takes far less than the spacing.
#[test]
fn a_change_right_behind_a_frame_waits_for_the_spacing() {
    let (state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    let shared = Arc::new(Mutex::new(state));
    let session = Session::start_sized(&shared, Viewport { cols: 40, rows: 11 });
    let applied = || session.log.lock().unwrap().applied;
    let start = Instant::now();
    for index in 0..25 {
        let before = applied();
        session.feed(9, format!("\r{index}").as_bytes());
        while applied() == before {
            assert!(start.elapsed() < Duration::from_secs(5), "no frame");
            std::thread::sleep(Duration::from_micros(100));
        }
    }
    // The first goes at once; each later one follows its predecessor by the spacing.
    assert!(
        start.elapsed() >= FRAME_SPACING * 24,
        "{:?}",
        start.elapsed()
    );
    session.finish();
}

/// Output faster than the spacing is coalesced, and the client still ends on the last screen.
#[test]
fn frames_of_a_burst_are_spaced_and_the_final_screen_arrives() {
    let shared = Arc::new(Mutex::new(bench_state(false)));
    let session = Session::start(&shared);
    let start = Instant::now();
    for index in 0..150 {
        session.feed(9, format!("\r\nburst line {index}").as_bytes());
        std::thread::sleep(Duration::from_millis(1));
    }
    session.feed(9, b"\r\nlast");
    let (frames, elapsed, latest) = session.settle(start);
    let most = elapsed.as_millis() / FRAME_SPACING.as_millis() + 2;
    assert!(
        frames > 0 && u128::from(frames) <= most,
        "{frames} frames in {elapsed:?}"
    );
    assert_eq!(shown(&latest), shown(&exported(&shared)));
    session.finish();
}

#[test]
fn a_held_frame_still_takes_events_as_they_arrive() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let start = Instant::now();
    let window = Duration::from_millis(8);
    assert_eq!(receive_within::<u8>(&receiver, window), Ok(None));
    assert!(start.elapsed() >= window);
    let other = sender.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2));
        other.send(7u8).unwrap();
    });
    let start = Instant::now();
    assert_eq!(
        receive_within(&receiver, Duration::from_secs(5)),
        Ok(Some(7))
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    writer.join().unwrap();
    drop(sender);
    assert_eq!(
        receive_within(&receiver, window),
        Err(mpsc::TryRecvError::Disconnected)
    );
}
