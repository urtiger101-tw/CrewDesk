use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn url(s: &str) -> ImageLink {
    ImageLink::Url(s.to_string())
}

fn path(s: &str) -> ImageLink {
    ImageLink::Path(s.to_string())
}

/// Identify every link without touching the file system: a path is a file of length 1.
fn fake_identify(link: &ImageLink) -> Option<(Identity, Source)> {
    Some(match link {
        ImageLink::Url(u) => (
            Identity::Url(u.clone()),
            Source::Url {
                url: u.clone(),
                title: None,
            },
        ),
        ImageLink::Path(p) => (
            Identity::File {
                path: PathBuf::from(p),
                len: 1,
                modified: None,
            },
            Source::File {
                path: PathBuf::from(p),
                title: None,
            },
        ),
    })
}

fn names(sources: &[Source]) -> Vec<String> {
    sources
        .iter()
        .map(|s| match s {
            Source::Url { url, .. } => url.clone(),
            Source::File { path, .. } => path.display().to_string(),
        })
        .collect()
}

fn unique_dir(tag: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-autolink-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_png(path: &Path, w: u32, h: u32) {
    let rgba = vec![200u8; (w * h * 4) as usize];
    let png = crate::image_preview::encode_rgba8_to_png(w, h, &rgba).unwrap();
    std::fs::write(path, png).unwrap();
}

fn prepared(source: &str) -> PreparedPreview {
    let rgba = vec![10u8; 4 * 4 * 4];
    let png = crate::image_preview::encode_rgba8_to_png(4, 4, &rgba).unwrap();
    crate::image_preview::prepare_preview_bytes(source, &png, Some("t"), MAX_PREVIEW_DIMENSION)
        .unwrap()
}

// ---- selection and remembering ----

#[test]
fn select_takes_at_most_two_new_links_lowest_on_screen_first() {
    let links = [
        url("https://h/1.png"),
        path("/a/2.png"),
        url("https://h/3.png"),
        path("/a/4.png"),
    ];
    let mut handled = Handled::default();
    let first = select(&links, ImageLinks::All, fake_identify, |id| {
        handled.claim(id)
    });
    assert_eq!(names(&first), vec!["/a/4.png", "https://h/3.png"]);
    // The next scan of the same screen takes the next two; then nothing is left.
    let second = select(&links, ImageLinks::All, fake_identify, |id| {
        handled.claim(id)
    });
    assert_eq!(names(&second), vec!["/a/2.png", "https://h/1.png"]);
    let third = select(&links, ImageLinks::All, fake_identify, |id| {
        handled.claim(id)
    });
    assert!(third.is_empty());
}

#[test]
fn select_skips_unidentified_links_without_remembering_them() {
    let links = [url("https://h/1.png"), path("missing.png")];
    let mut handled = Handled::default();
    let picked = select(
        &links,
        ImageLinks::All,
        |link| match link {
            ImageLink::Path(_) => None,
            other => fake_identify(other),
        },
        |id| handled.claim(id),
    );
    assert_eq!(names(&picked), vec!["https://h/1.png"]);
    assert_eq!(handled.len(), 1);
    // Once the file exists it is picked up.
    let picked = select(&links, ImageLinks::All, fake_identify, |id| {
        handled.claim(id)
    });
    assert_eq!(names(&picked), vec!["missing.png"]);
}

#[test]
fn select_applies_the_config_mode() {
    let links = [path("/a/1.png"), url("https://h/2.png")];
    let all = select(&links, ImageLinks::All, fake_identify, |_| true);
    assert_eq!(names(&all), vec!["https://h/2.png", "/a/1.png"]);
    let mut identified = Vec::new();
    let local = select(
        &links,
        ImageLinks::Local,
        |link| {
            identified.push(link.clone());
            fake_identify(link)
        },
        |_| true,
    );
    assert_eq!(names(&local), vec!["/a/1.png"]);
    assert_eq!(
        identified,
        vec![path("/a/1.png")],
        "a URL is never looked at"
    );
    let off = select(&links, ImageLinks::Off, |_| panic!("off"), |_| true);
    assert!(off.is_empty());
}

#[test]
fn select_examines_only_the_bottom_candidates() {
    let links: Vec<ImageLink> = (0..500).map(|i| path(&format!("/a/{i}.png"))).collect();
    let mut looked = 0;
    let picked = select(
        &links,
        ImageLinks::All,
        |link| {
            looked += 1;
            fake_identify(link)
        },
        |_| false,
    );
    assert!(picked.is_empty());
    assert_eq!(looked, MAX_CANDIDATES_PER_SCAN);
}

#[test]
fn handled_set_is_bounded_and_evicts_the_oldest() {
    let mut handled = Handled::default();
    let id = |i: usize| Identity::Url(format!("https://h/{i}.png"));
    for i in 0..HANDLED_PER_PANE {
        assert!(handled.claim(&id(i)));
    }
    assert!(!handled.claim(&id(0)));
    assert!(handled.claim(&id(HANDLED_PER_PANE)));
    assert_eq!(handled.len(), HANDLED_PER_PANE);
    // 0 was the oldest and is forgotten; 1 is still remembered.
    assert!(!handled.claim(&id(1)));
    assert!(handled.claim(&id(0)));
    assert_eq!(handled.len(), HANDLED_PER_PANE);
}

#[test]
fn a_regenerated_file_is_a_new_identity() {
    let dir = unique_dir("regen");
    let file = dir.join("chart.png");
    write_png(&file, 2, 2);
    let deps = Deps {
        find: |_| Vec::new(),
        resolve: |p, _| Some(PathBuf::from(p)),
        load: Box::new(|_| Err("unused".into())),
    };
    let link = path(file.to_str().unwrap());
    let mut handled = Handled::default();
    let (first, source) = identify(&link, None, &deps).unwrap();
    assert_eq!(
        source,
        Source::File {
            path: file.clone(),
            title: Some("chart.png".into())
        }
    );
    assert!(handled.claim(&first));
    let (same, _) = identify(&link, None, &deps).unwrap();
    assert!(!handled.claim(&same));
    write_png(&file, 9, 7);
    let (regenerated, _) = identify(&link, None, &deps).unwrap();
    assert_ne!(first, regenerated);
    assert!(handled.claim(&regenerated));
    // A directory or a missing file is not identified (and so not remembered).
    assert!(identify(&path(dir.to_str().unwrap()), None, &deps).is_none());
    assert!(identify(&path(dir.join("no.png").to_str().unwrap()), None, &deps).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn relative_paths_resolve_against_the_pane_cwd() {
    let dir = unique_dir("cwd");
    write_png(&dir.join("rel.png"), 2, 2);
    let deps = Deps {
        find: |_| Vec::new(),
        resolve: |p, cwd| cwd.map(|c| c.join(p)),
        load: Box::new(|_| Err("unused".into())),
    };
    assert!(identify(&path("rel.png"), Some(&dir), &deps).is_some());
    assert!(identify(&path("rel.png"), None, &deps).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn network_paths_are_never_touched() {
    for p in [r"\\server\share\a.png", "//server/share/a.png"] {
        assert!(remote_path(Path::new(p)), "{p}");
    }
    #[cfg(windows)]
    for p in [r"\\?\UNC\server\share\a.png", r"\\.\pipe\a.png"] {
        assert!(remote_path(Path::new(p)), "{p}");
    }
    #[cfg(windows)]
    assert!(!remote_path(Path::new(r"C:\a\b.png")));
    assert!(!remote_path(Path::new("/tmp/a.png")));
    assert!(!remote_path(Path::new("rel/a.png")));
    // Even if the resolver returned one, it is skipped before any file system call.
    let deps = Deps {
        find: |_| Vec::new(),
        resolve: |p, _| Some(PathBuf::from(p)),
        load: Box::new(|_| Err("unused".into())),
    };
    assert!(identify(&path(r"\\server\share\a.png"), None, &deps).is_none());
}

#[test]
fn url_titles_are_the_file_name() {
    assert_eq!(url_title("https://h/a/b/c.png"), Some("c.png".into()));
    assert_eq!(
        url_title("https://h/c.jpg?token=secret#x"),
        Some("c.jpg".into())
    );
    assert_eq!(url_title("https://h"), None);
    assert_eq!(url_title("https://h/"), None);
    let source = Source::Url {
        url: "https://h/c.png?sig=secret".into(),
        title: None,
    };
    assert_eq!(source.describe(), "https://h/c.png");
}

#[test]
fn mode_parses_and_displays() {
    for (raw, mode) in [
        ("all", ImageLinks::All),
        (" LOCAL ", ImageLinks::Local),
        ("Off", ImageLinks::Off),
    ] {
        assert_eq!(raw.parse::<ImageLinks>(), Ok(mode));
        assert_eq!(mode.to_string().parse::<ImageLinks>(), Ok(mode));
    }
    assert!("on".parse::<ImageLinks>().is_err());
    assert_eq!(ImageLinks::default(), ImageLinks::All);
}

// ---- screen text ----

fn parser(rows: u16, cols: u16) -> PaneParser {
    PaneParser::new_with_callbacks(rows, cols, 100, Default::default())
}

#[test]
fn a_soft_wrapped_url_is_one_line() {
    let mut vt = parser(6, 20);
    let long = "https://example.com/some/deep/path/picture.png";
    vt.process(format!("see {long} ok\r\nnext\r\n").as_bytes());
    let text = screen_text(&mut vt);
    assert!(text.contains(&format!("see {long} ok\n")), "{text:?}");
    assert!(text.contains("next\n"));
}

#[test]
fn a_repainted_wrapped_line_is_joined_by_its_full_last_column() {
    // ConPTY repaints with cursor moves: the rows carry no wrap flag.
    let mut vt = parser(4, 10);
    vt.process(b"\x1b[1;1Hhttps://h/\x1b[2;1Hpic/a.png \x1b[3;1Hdone");
    assert!(!vt.screen().row_wrapped(0));
    let text = screen_text(&mut vt);
    // Row 2 ends in a blank cell, so it is not joined to row 3.
    assert_eq!(text, "https://h/pic/a.png \ndone\n\n");
}

#[test]
fn screen_text_reads_the_live_screen_and_keeps_the_scroll_offset() {
    let mut vt = parser(3, 30);
    for i in 0..10 {
        vt.process(format!("old{i}.png\r\n").as_bytes());
    }
    vt.process(b"live.png");
    vt.screen_mut().set_scrollback(5);
    let text = screen_text(&mut vt);
    assert!(text.contains("live.png"), "{text:?}");
    assert!(!text.contains("old0.png"));
    assert_eq!(vt.screen().scrollback(), 5);
    // The alternate screen is read while it is shown.
    vt.screen_mut().set_scrollback(0);
    vt.process(b"\x1b[?1049h\x1b[Halt/screen.png");
    let text = screen_text(&mut vt);
    assert!(text.contains("alt/screen.png") && !text.contains("live.png"));
}

// ---- worker ----

struct Rig {
    shared: Shared,
    worker: Worker,
    loads: Arc<AtomicUsize>,
}

/// A hub state with panes 9, 3 and 7, and a worker whose finder returns the lines of the text
/// as links (`u:` URL, anything else a path) and whose loader is `load`.
fn rig(load: impl Fn(&Source) -> Result<PreparedPreview, String> + Send + Sync + 'static) -> Rig {
    let (st, _, _) = crate::server::mock_pane_state();
    let shared: Shared = Arc::new(Mutex::new(st));
    let loads = Arc::new(AtomicUsize::new(0));
    let counted = loads.clone();
    let deps = Deps {
        find: |text| {
            text.lines()
                .map(|l| match l.strip_prefix("u:") {
                    Some(u) => url(u),
                    None => path(l),
                })
                .collect()
        },
        resolve: |p, _| Some(PathBuf::from(p)),
        load: Box::new(move |source| {
            counted.fetch_add(1, Ordering::SeqCst);
            load(source)
        }),
    };
    let worker = Worker {
        state: Arc::downgrade(&shared),
        memory: Arc::default(),
        deps: Arc::new(deps),
    };
    Rig {
        shared,
        worker,
        loads,
    }
}

fn job(pane: usize, text: &str) -> ScanJob {
    ScanJob {
        pane,
        text: text.into(),
        cwd: None,
        mode: ImageLinks::All,
    }
}

fn preview_count(shared: &Shared, pane: usize) -> usize {
    let st = shared.lock().unwrap();
    st.image_previews
        .snapshot("e", usize::MAX)
        .previews
        .iter()
        .filter(|p| p.pane_id == pane as u64)
        .count()
}

#[test]
fn worker_stores_the_result_for_a_live_pane() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    let revision = rig.shared.lock().unwrap().image_previews.revision();
    rig.worker
        .scan(job(9, "u:https://h/a.png\nu:https://h/b.png"));
    assert_eq!(preview_count(&rig.shared, 9), 2);
    assert!(rig.shared.lock().unwrap().image_previews.revision() > revision);
    // The same screen again is already handled: nothing is loaded.
    rig.worker
        .scan(job(9, "u:https://h/a.png\nu:https://h/b.png"));
    assert_eq!(rig.loads.load(Ordering::SeqCst), 2);
    // Another pane showing the same link gets its own card.
    rig.worker.scan(job(3, "u:https://h/a.png"));
    assert_eq!(preview_count(&rig.shared, 3), 1);
}

#[test]
fn worker_stores_nothing_for_a_closed_pane() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    rig.worker.scan(job(42, "u:https://h/a.png"));
    assert_eq!(rig.loads.load(Ordering::SeqCst), 1);
    assert!(rig.shared.lock().unwrap().image_previews.is_empty());
    assert!(
        !lock_memory(&rig.worker.memory).handled.contains_key(&42),
        "memory of a closed pane is dropped"
    );
}

#[test]
fn a_failing_or_panicking_load_stores_nothing_and_is_handled_once() {
    let dir = unique_dir("fail");
    let file = dir.join("b.png");
    std::fs::write(&file, b"not an image").unwrap();
    let rig = rig(|source| match source {
        Source::Url { .. } => Err("refused".into()),
        Source::File { .. } => panic!("decoder bug"),
    });
    let text = format!("u:https://h/a.png\n{}", file.display());
    rig.worker.scan(job(9, &text));
    assert_eq!(rig.loads.load(Ordering::SeqCst), 2);
    assert!(rig.shared.lock().unwrap().image_previews.is_empty());
    assert!(lock_memory(&rig.worker.memory).inflight.is_empty());
    // Not retried while the links stay on screen.
    rig.worker.scan(job(9, &text));
    assert_eq!(rig.loads.load(Ordering::SeqCst), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_panic_outside_the_loader_does_not_end_the_worker() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    let worker = Worker {
        state: rig.worker.state.clone(),
        memory: rig.worker.memory.clone(),
        deps: Arc::new(Deps {
            find: |text| {
                assert!(text != "boom", "finder bug");
                vec![url(text)]
            },
            resolve: |_, _| None,
            load: Box::new(|source| Ok(prepared(&source.key()))),
        }),
    };
    let (tx, rx) = mpsc::sync_channel(4);
    tx.send(job(9, "boom")).unwrap();
    tx.send(job(9, "https://h/after.png")).unwrap();
    drop(tx);
    worker.run(&Mutex::new(rx));
    assert_eq!(preview_count(&rig.shared, 9), 1);
}

#[test]
fn a_link_already_in_flight_is_not_prepared_twice() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    let source = Source::Url {
        url: "https://h/a.png".into(),
        title: None,
    };
    lock_memory(&rig.worker.memory)
        .inflight
        .insert(source.key(), vec![3]);
    rig.worker.show(9, source.clone());
    assert_eq!(rig.loads.load(Ordering::SeqCst), 0);
    assert_eq!(
        lock_memory(&rig.worker.memory).inflight.get(&source.key()),
        Some(&vec![3, 9])
    );
    // When the first preparation finishes, every waiting pane gets the card.
    lock_memory(&rig.worker.memory).inflight.clear();
    rig.worker.show(3, source);
    assert_eq!(preview_count(&rig.shared, 3), 1);
}

#[test]
fn local_mode_set_after_queueing_stops_a_download() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    rig.shared.lock().unwrap().cfg.image_links = ImageLinks::Local;
    rig.worker.scan(job(9, "u:https://h/a.png"));
    assert_eq!(rig.loads.load(Ordering::SeqCst), 0);
    assert!(rig.shared.lock().unwrap().image_previews.is_empty());
}

#[test]
fn a_worker_of_a_dropped_hub_loads_nothing() {
    let rig = rig(|source| Ok(prepared(&source.key())));
    let state = rig.worker.state.clone();
    drop(rig.shared);
    assert!(state.upgrade().is_none());
    rig.worker.scan(job(9, "u:https://h/a.png"));
    // No hub: `mode` reads off, nothing is loaded.
    assert_eq!(rig.loads.load(Ordering::SeqCst), 0);
}

// ---- hub side ----

fn fake_deps() -> Deps {
    Deps {
        find: |_| Vec::new(),
        resolve: |_, _| None,
        load: Box::new(|_| Err("unused".into())),
    }
}

/// Hub state with panes 9, 3 and 7 whose output went quiet a second ago.
fn quiet_hub(auto: Auto, client: bool) -> Shared {
    let (mut st, _, _) = crate::server::mock_pane_state();
    st.image_links = auto;
    if client {
        st.desktop.insert_test_client(&["full", "image_previews"]);
    }
    let quiet = Instant::now() - Duration::from_secs(1);
    for pane in st.panes.values_mut() {
        pane.last_output = quiet;
    }
    Arc::new(Mutex::new(st))
}

fn run_scan(shared: &Shared) -> (u64, u64) {
    let mut st = shared.lock().unwrap();
    scan(shared, &mut st, Instant::now());
    (st.image_links.submitted, st.image_links.dropped)
}

#[test]
fn each_quiet_burst_is_scanned_once() {
    let shared = quiet_hub(Auto::with(fake_deps(), 0), true);
    assert_eq!(run_scan(&shared), (3, 0));
    assert_eq!(run_scan(&shared), (3, 0), "nothing new since the last scan");
    // New output that is still arriving is not scanned...
    shared
        .lock()
        .unwrap()
        .panes
        .get_mut(&9)
        .unwrap()
        .last_output = Instant::now();
    assert_eq!(run_scan(&shared), (3, 0));
    // ...until it has been quiet for QUIET.
    shared
        .lock()
        .unwrap()
        .panes
        .get_mut(&9)
        .unwrap()
        .last_output = Instant::now() - QUIET;
    assert_eq!(run_scan(&shared), (4, 0));
}

#[test]
fn nothing_is_scanned_without_a_local_desktop_client_or_when_off() {
    let shared = quiet_hub(Auto::with(fake_deps(), 0), false);
    assert_eq!(run_scan(&shared), (0, 0));
    shared.lock().unwrap().desktop.insert_test_client(&["full"]);
    assert_eq!(run_scan(&shared), (0, 0), "a client without previews");
    shared.lock().unwrap().cfg.image_links = ImageLinks::Off;
    shared
        .lock()
        .unwrap()
        .desktop
        .insert_test_client(&["full", "image_previews"]);
    assert_eq!(run_scan(&shared), (0, 0));
    // Turned back on, the screens that were skipped are scanned.
    shared.lock().unwrap().cfg.image_links = ImageLinks::Local;
    assert_eq!(run_scan(&shared), (3, 0));
}

#[test]
fn a_full_queue_drops_the_new_job() {
    // No worker drains the queue.
    let shared = quiet_hub(Auto::with(fake_deps(), 0), true);
    for round in 0..4 {
        {
            let mut st = shared.lock().unwrap();
            let mark = Instant::now() - Duration::from_secs(2) + Duration::from_millis(round);
            for pane in st.panes.values_mut() {
                pane.last_output = mark;
            }
        }
        run_scan(&shared);
    }
    let (submitted, dropped) = run_scan(&shared);
    assert_eq!(submitted, QUEUE_CAPACITY as u64);
    assert_eq!(dropped, 12 - QUEUE_CAPACITY as u64);
}

#[test]
fn pane_removal_forgets_the_pane() {
    let shared = quiet_hub(Auto::with(fake_deps(), 0), true);
    let mut st = shared.lock().unwrap();
    st.image_links.marks.insert(9, Instant::now());
    lock_memory(&st.image_links.memory)
        .handled
        .entry(9)
        .or_default()
        .claim(&Identity::Url("u".into()));
    lock_memory(&st.image_links.memory)
        .inflight
        .insert("k".into(), vec![9, 3]);
    assert!(st.kill_pane(9));
    assert!(!st.image_links.marks.contains_key(&9));
    let memory = lock_memory(&st.image_links.memory);
    assert!(!memory.handled.contains_key(&9));
    assert_eq!(memory.inflight.get("k"), Some(&vec![3]));
}

/// End to end with the real link finder, file check and decoder: a PNG path printed on a pane
/// (long enough to wrap) ends up as a preview of that pane.
#[test]
fn a_png_path_printed_on_a_pane_becomes_its_preview() {
    let dir = unique_dir("hub");
    let file = dir.join("generated-chart-for-the-hub-level-test.png");
    write_png(&file, 32, 16);
    let shared = quiet_hub(Auto::default(), true);
    {
        let mut st = shared.lock().unwrap();
        let pane = st.panes.get_mut(&9).unwrap();
        pane.parser
            .process(format!("\r\nwrote {}\r\n$ ", file.display()).as_bytes());
        pane.last_output = Instant::now() - Duration::from_secs(1);
        let text = screen_text(&mut pane.parser);
        assert!(text.contains(&file.display().to_string()), "{text:?}");
    }
    run_scan(&shared);
    let deadline = Instant::now() + Duration::from_secs(20);
    while preview_count(&shared, 9) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    {
        let st = shared.lock().unwrap();
        let snapshot = st.image_previews.snapshot("e", usize::MAX);
        assert_eq!(snapshot.previews.len(), 1, "no preview stored");
        let preview = &snapshot.previews[0];
        assert_eq!(preview.pane_id, 9);
        assert_eq!((preview.width, preview.height), (32, 16));
        assert_eq!(
            crate::image_preview::png_title(&preview.png).as_deref(),
            Some("generated-chart-for-the-hub-level-test.png")
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
