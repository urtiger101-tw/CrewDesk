use super::*;
use crate::subagent::Store;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crew-launch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Recording {
    requests: Mutex<Vec<Request>>,
    refuse_start: bool,
    parent_gone: AtomicBool,
}

impl Sink for Recording {
    fn send(&self, request: Request) -> Result<(), String> {
        if self.refuse_start
            && matches!(
                request,
                Request::Event {
                    event: Event::Start { .. },
                    ..
                }
            )
        {
            return Err("limit_exceeded".into());
        }
        if self.parent_gone.load(Ordering::Acquire) {
            return Err(PARENT_GONE.into());
        }
        self.requests.lock().unwrap().push(request);
        Ok(())
    }
}

impl Recording {
    fn events(&self) -> Vec<Event> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter_map(|request| match request {
                Request::Event { event, .. } => Some(event.clone()),
                Request::Stamped { .. } | Request::List { .. } => None,
            })
            .collect()
    }

    fn text(&self) -> String {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Output { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn outcome(&self) -> Option<Outcome> {
        self.events().into_iter().find_map(|event| match event {
            Event::Complete { outcome } => Some(outcome),
            _ => None,
        })
    }
}

/// Applies events to a real store, as the daemon would.
#[derive(Default)]
struct StoreSink(Mutex<Store>);

impl Sink for StoreSink {
    fn send(&self, request: Request) -> Result<(), String> {
        let Request::Event { key, event } = request else {
            return Ok(());
        };
        self.0
            .lock()
            .unwrap()
            .apply(&key, event)
            .map(|_| ())
            .map_err(|error| error.message)
    }
}

fn no_setup(_: &mut Command) -> Result<(), String> {
    Ok(())
}

fn key(child: &str) -> ChildKey {
    ChildKey {
        pane: 1,
        source: "launch:test".into(),
        child: child.into(),
    }
}

fn spec(child: &str, argv: Vec<String>) -> Spec {
    Spec {
        key: key(child),
        agent: Some("agy".into()),
        label: None,
        argv,
        cwd: None,
    }
}

#[cfg(windows)]
fn shell(windows: &str, _unix: &str) -> Vec<String> {
    [
        "powershell.exe",
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        windows,
    ]
    .map(str::to_owned)
    .to_vec()
}

#[cfg(unix)]
fn shell(_windows: &str, unix: &str) -> Vec<String> {
    ["sh", "-c", unix].map(str::to_owned).to_vec()
}

fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn output_is_streamed_before_the_child_exits_and_completion_comes_last() {
    let temp = Temp::new();
    let gate = temp.0.join("go");
    let gate_text = gate.display().to_string();
    let argv = shell(
        &format!(
            "[Console]::Out.WriteLine('first'); [Console]::Out.Flush(); \
             while (-not (Test-Path -LiteralPath '{gate_text}')) {{ Start-Sleep -Milliseconds 20 }}; \
             [Console]::Out.WriteLine('second'); [Console]::Out.Flush()"
        ),
        &format!("echo first; while [ ! -e '{gate_text}' ]; do sleep 0.02; done; echo second"),
    );
    let sink = Recording::default();
    let cancel = AtomicBool::new(false);
    let launch = spec("streamer", argv);
    std::thread::scope(|scope| {
        let running = scope.spawn(|| run(&launch, &sink, &cancel, &no_setup).unwrap());
        wait_until("first output", || sink.text().contains("first"));
        assert_eq!(sink.outcome(), None, "the child has not exited yet");
        assert!(!sink.text().contains("second"));
        std::fs::write(&gate, b"go").unwrap();
        let report = running.join().unwrap();
        assert_eq!(report.exit, Exit::Success);
        assert!(report.closed);
    });
    assert!(sink.text().contains("second"));
    let events = sink.events();
    assert!(matches!(events[0], Event::Start { .. }));
    assert_eq!(
        events.last(),
        Some(&Event::Complete {
            outcome: Outcome::Completed
        })
    );
}

/// What the daemon would show for `events`, leaving out the completion that closes the view.
fn shown(events: Vec<Event>) -> String {
    let mut store = Store::default();
    let child = key("shown");
    for event in events {
        if !matches!(event, Event::Complete { .. }) {
            store.apply(&child, event).unwrap();
        }
    }
    let mut views = store.snapshot("e", 1 << 20).children;
    views.pop().map(|view| view.content).unwrap_or_default()
}

#[test]
fn a_line_written_across_two_flushes_stays_one_line() {
    // Each pause is several flush intervals long.
    let argv = shell(
        "[Console]::Out.Write('hel'); [Console]::Out.Flush(); Start-Sleep -Milliseconds 600; \
         [Console]::Out.Write('lo' + [char]10 + [char]10 + 'wor'); [Console]::Out.Flush(); \
         Start-Sleep -Milliseconds 600; [Console]::Out.WriteLine('ld')",
        "printf hel; sleep 0.6; printf 'lo\\n\\nwor'; sleep 0.6; echo ld",
    );
    let sink = Recording::default();
    run(
        &spec("lines", argv),
        &sink,
        &AtomicBool::new(false),
        &no_setup,
    )
    .unwrap();
    assert_eq!(shown(sink.events()), "hello\n\nworld");
}

#[test]
fn a_nonzero_exit_is_reported_as_failure_with_its_code() {
    let sink = Recording::default();
    let argv = shell("exit 7", "exit 7");
    let report = run(
        &spec("fails", argv),
        &sink,
        &AtomicBool::new(false),
        &no_setup,
    )
    .unwrap();
    assert_eq!(report.exit, Exit::Failed(Some(7)));
    assert_eq!(report.exit.code(), 7);
    assert_eq!(sink.outcome(), Some(Outcome::Failed));
}

#[test]
fn a_missing_program_is_reported_and_closes_its_view() {
    let sink = Recording::default();
    let argv = vec!["crew-no-such-program-for-launch-test".to_owned()];
    let report = run(
        &spec("missing", argv),
        &sink,
        &AtomicBool::new(false),
        &no_setup,
    )
    .unwrap();
    assert!(matches!(report.exit, Exit::NotStarted(_)));
    assert_eq!(report.exit.code(), 127);
    assert!(sink.text().contains("Could not start"));
    assert_eq!(sink.outcome(), Some(Outcome::Failed));
}

#[test]
fn cancel_ends_the_owned_child_and_reports_cancelled() {
    let argv = shell(
        "[Console]::Out.WriteLine('up'); [Console]::Out.Flush(); Start-Sleep -Seconds 60",
        "echo up; sleep 60",
    );
    let sink = Recording::default();
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let launch = spec("cancelled", argv);
    std::thread::scope(|scope| {
        let running = scope.spawn(|| run(&launch, &sink, &cancel, &no_setup).unwrap());
        wait_until("child output", || sink.text().contains("up"));
        cancel.store(true, Ordering::Release);
        assert_eq!(running.join().unwrap().exit, Exit::Cancelled);
    });
    assert_eq!(sink.outcome(), Some(Outcome::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_refused_view_never_starts_the_program() {
    let temp = Temp::new();
    let marker = temp.0.join("ran");
    let marker_text = marker.display().to_string();
    let argv = shell(
        &format!("New-Item -ItemType File -Path '{marker_text}'"),
        &format!("touch '{marker_text}'"),
    );
    let sink = Recording {
        refuse_start: true,
        ..Recording::default()
    };
    let error = run(
        &spec("refused", argv),
        &sink,
        &AtomicBool::new(false),
        &no_setup,
    )
    .unwrap_err();
    assert_eq!(error, "limit_exceeded");
    assert!(!marker.exists());
}

#[test]
fn parallel_launches_stay_isolated_and_each_closes_only_itself() {
    let sink = StoreSink::default();
    let temp = Temp::new();
    let gate = temp.0.join("second-may-exit");
    let gate_text = gate.display().to_string();
    let quick = shell(
        "[Console]::Out.WriteLine('from-quick'); [Console]::Out.Flush()",
        "echo from-quick",
    );
    let slow = shell(
        &format!(
            "[Console]::Out.WriteLine('from-slow'); [Console]::Out.Flush(); \
             while (-not (Test-Path -LiteralPath '{gate_text}')) {{ Start-Sleep -Milliseconds 20 }}"
        ),
        &format!("echo from-slow; while [ ! -e '{gate_text}' ]; do sleep 0.02; done"),
    );
    let cancel = AtomicBool::new(false);
    let views = || sink.0.lock().unwrap().snapshot("e", 1 << 20).children;
    let slow_spec = spec("slow", slow);
    std::thread::scope(|scope| {
        let running = scope.spawn(|| run(&slow_spec, &sink, &cancel, &no_setup).unwrap());
        wait_until("slow output", || {
            views().iter().any(|v| v.content.contains("from-slow"))
        });
        let report = run(&spec("quick", quick), &sink, &cancel, &no_setup).unwrap();
        assert_eq!(report.exit, Exit::Success);
        let left = views();
        assert_eq!(left.len(), 1, "only the finished launch closed");
        assert_eq!(left[0].child, "slow");
        assert!(!left[0].content.contains("from-quick"));
        std::fs::write(&gate, b"go").unwrap();
        assert_eq!(running.join().unwrap().exit, Exit::Success);
    });
    assert!(views().is_empty());
}

#[test]
fn a_program_argument_is_passed_literally_without_a_shell() {
    let temp = Temp::new();
    let marker = temp.0.join("injected");
    let hostile = format!("x & echo owned > \"{}\"", marker.display());
    let mut argv = shell("[Console]::Out.WriteLine($args.Count)", "echo \"$#\"");
    argv.push(hostile);
    let sink = Recording::default();
    run(
        &spec("literal", argv),
        &sink,
        &AtomicBool::new(false),
        &no_setup,
    )
    .unwrap();
    assert!(!marker.exists());
}

#[test]
fn utf8_split_across_reads_is_kept_whole() {
    let mut stream = Utf8Stream::default();
    let bytes = "界".as_bytes();
    assert_eq!(stream.push(&bytes[..1]), "");
    assert_eq!(stream.push(&bytes[1..]), "界");
    assert_eq!(stream.push(&[0xE7]), "");
    assert_eq!(stream.finish(), "\u{fffd}");
    assert_eq!(stream.push(&[0xFF, b'a']), "\u{fffd}a");
}

#[test]
fn large_output_is_split_into_bounded_events() {
    let sink = Recording::default();
    let child = key("big");
    let mut pump = Pump::new(&sink, &child);
    for _ in 0..10 {
        pump.push(0, &"x".repeat(MAX_CHUNK_BYTES / 2));
    }
    pump.finish();
    let events = sink.events();
    assert!(events.iter().all(|event| match event {
        Event::Output { text, .. } => text.len() <= MAX_CHUNK_BYTES,
        _ => false,
    }));
    let mut ids: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            Event::Output { event_id, .. } => Some(event_id.clone()),
            _ => None,
        })
        .collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count, "every event has its own id");
}

#[test]
fn lines_survive_any_read_boundary() {
    let sink = Recording::default();
    let child = key("lines");
    let mut pump = Pump::new(&sink, &child);
    for (stream, text) in [
        (0, "hel"),
        (1, "warn"),
        (0, "lo\r"),
        (0, "\n\r\nwor"),
        (1, "ing\n"),
        (0, "ld\r10%\r"),
        (0, "20%"),
    ] {
        pump.push(stream, text);
        // As the timer does between any two reads.
        pump.flush();
    }
    pump.finish();
    assert_eq!(shown(sink.events()), "hello\n\nwarning\nworld\n10%\n20%");
}

#[test]
fn an_endless_line_is_cut_into_bounded_events() {
    let sink = Recording::default();
    let child = key("long");
    let mut pump = Pump::new(&sink, &child);
    let long = "界".repeat(MAX_CHUNK_BYTES);
    for part in ["a", &long, "b"] {
        pump.push(0, part);
        assert!(pump.partial[0].len() <= MAX_CHUNK_BYTES);
    }
    pump.finish();
    let events = sink.events();
    assert!(events.iter().all(|event| match event {
        Event::Output { text, .. } => text.len() <= MAX_CHUNK_BYTES,
        _ => false,
    }));
    // Nothing is lost on the way; the view itself keeps only the newest of it.
    assert_eq!(sink.text().replace('\n', ""), format!("a{long}b"));
}

#[test]
fn child_ids_are_valid_and_distinct() {
    let first = child_id(r"C:\Program Files\My Tool\agy.exe", 1);
    assert_eq!(first, "agy-1");
    assert!(is_identifier(&child_id("bad name!.cmd", 2)));
    assert_ne!(child_id("agy", 1), child_id("agy", 2));
    assert!(is_identifier(&child_id("", 3)));
}

#[test]
fn a_closed_parent_pane_ends_a_quiet_child() {
    let argv = shell(
        "[Console]::Out.WriteLine('up'); [Console]::Out.Flush(); Start-Sleep -Seconds 60",
        "echo up; sleep 60",
    );
    let sink = Recording::default();
    let cancel = AtomicBool::new(false);
    let launch = spec("orphan", argv);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let running = scope.spawn(|| run(&launch, &sink, &cancel, &no_setup).unwrap());
        wait_until("child output", || sink.text().contains("up"));
        sink.parent_gone.store(true, Ordering::Release);
        let report = running.join().unwrap();
        assert_eq!(report.exit, Exit::Cancelled);
        assert!(report.closed, "no view remains to be closed");
    });
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(sink.outcome(), None, "the daemon has nothing to close");
}
