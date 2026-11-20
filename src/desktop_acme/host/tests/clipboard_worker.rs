//! The clipboard worker: slow clipboards never block the UI thread, and copies and pastes
//! keep their order.
use super::*;
use crate::desktop_acme::host::clipboard::{ClipboardIo, ClipboardWorker, TextSink};

type Sent = Arc<Mutex<Vec<GuiAction>>>;

/// A clipboard that takes `delay` for every access, like one held by Win+V history.
struct SlowClipboard {
    text: Arc<Mutex<String>>,
    delay: Duration,
}

impl ClipboardIo for SlowClipboard {
    fn set_text(&mut self, text: &str) -> Result<(), String> {
        std::thread::sleep(self.delay);
        *self.text.lock().unwrap() = text.to_owned();
        Ok(())
    }
    fn get_text(&mut self) -> Result<String, String> {
        std::thread::sleep(self.delay);
        Ok(self.text.lock().unwrap().clone())
    }
}

fn slow_host(initial: &str, delay: Duration) -> (Host, Sent, Arc<Mutex<String>>) {
    let (mut host, sent) = host();
    let text = Arc::new(Mutex::new(initial.to_owned()));
    let shared = text.clone();
    host.clipboard = ClipboardWorker::new(Arc::new(move || {
        Ok(Box::new(SlowClipboard {
            text: shared.clone(),
            delay,
        }) as Box<dyn ClipboardIo>)
    }));
    host.app.clipboard_probe = || crate::clipboard::ClipboardKind::Text;
    (host, sent, text)
}

fn target(host: &Host, pane_id: u64) -> GridTarget {
    host.app.pane(pane_id).expect("sample pane").0
}

/// Wake the host as the worker's waker would, until every queued read has finished.
fn settle(host: &mut Host) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.clipboard.pending_reads() > 0 {
        assert!(Instant::now() < deadline, "clipboard worker never answered");
        std::thread::sleep(Duration::from_millis(10));
        host.wake();
    }
    // A copy finished after the last read can still be in the channel.
    host.wake();
}

fn pastes(sent: &Sent) -> Vec<(u64, String)> {
    sent.lock()
        .unwrap()
        .iter()
        .filter_map(|action| match action {
            GuiAction::Paste { target, text } => Some((target.pane_id, text.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_slow_clipboard_never_blocks_event_handling() {
    let (mut host, sent, clipboard) = slow_host("old", Duration::from_millis(500));
    host.app.copy_request = Some("copied".into());
    let pane = target(&host, 1);
    host.app.request_paste(pane);
    let start = Instant::now();
    host.event(key_release());
    host.wake();
    let took = start.elapsed();
    assert!(
        took < Duration::from_millis(250),
        "event and wake must return at once, took {took:?}"
    );
    assert!(host.app.copy_request.is_none() && host.app.paste_request.is_none());
    assert!(
        pastes(&sent).is_empty(),
        "nothing is pasted before the read finishes"
    );
    settle(&mut host);
    assert_eq!(pastes(&sent), vec![(1, "copied".to_owned())]);
    assert_eq!(*clipboard.lock().unwrap(), "copied");
    assert_eq!(host.app.local_notice, None);
}

#[test]
fn copies_and_pastes_reach_the_clipboard_in_order() {
    let (mut host, sent, _) = slow_host("old", Duration::from_millis(30));
    for (text, pane) in [("one", 1), ("two", 2)] {
        host.app.copy_request = Some(text.into());
        let target = target(&host, pane);
        host.app.request_paste(target);
        host.event(key_release());
    }
    // A plain repeat paste reads the latest copy too, after both copies.
    let target = target(&host, 1);
    host.app.request_paste(target);
    host.event(key_release());
    settle(&mut host);
    assert_eq!(
        pastes(&sent),
        vec![
            (1, "one".to_owned()),
            (2, "two".to_owned()),
            (1, "two".to_owned())
        ]
    );
}

#[test]
fn a_late_paste_for_a_closed_pane_is_dropped_quietly() {
    let (mut host, sent, _) = slow_host("text", Duration::from_millis(100));
    let target = target(&host, 2);
    host.app.request_paste(target);
    host.event(key_release());
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    frame.panes.retain(|pane| pane.pane_id != 2);
    settle(&mut host);
    assert!(pastes(&sent).is_empty());
    assert_eq!(host.app.local_notice, None);
}

#[test]
fn an_empty_clipboard_still_reports_after_the_read() {
    let (mut host, sent, _) = slow_host("", Duration::from_millis(10));
    let target = target(&host, 1);
    host.app.request_paste(target);
    host.event(key_release());
    assert_eq!(host.app.local_notice, None, "no verdict before the read");
    settle(&mut host);
    assert!(pastes(&sent).is_empty());
    assert!(host.app.local_notice.is_some());
}

#[test]
fn stale_and_unknown_reads_are_dropped() {
    let (mut host, _) = host();
    let pane = target(&host, 1);
    let (tx, _rx) = channel();
    let remote = Remote::default();
    for _ in 0..3 {
        host.clipboard
            .read(TextSink::Pane(pane.clone()), &tx, &remote)
            .unwrap();
    }
    // Reads finish in order; an older one still queued was lost and is dropped.
    assert!(matches!(host.clipboard.finish(1), Some(TextSink::Pane(t)) if t == pane));
    assert_eq!(host.clipboard.pending_reads(), 1);
    assert!(host.clipboard.finish(1).is_none(), "a read finishes once");
    assert!(host.clipboard.finish(7).is_none(), "an id never issued");
    assert_eq!(host.clipboard.pending_reads(), 0);
}

#[test]
fn dialog_paste_is_read_off_thread_and_lands_in_the_same_dialog() {
    let (mut host, _, _) = slow_host("joined-code\nsecond line", Duration::from_millis(50));
    host.set_dialog(Dialog::Launch(Default::default()));
    let start = Instant::now();
    host.dialog_key(PlatformKey::Other, Some("\u{16}"), Some("v"), true);
    assert!(start.elapsed() < Duration::from_millis(40));
    settle(&mut host);
    let Dialog::Launch(state) = &host.dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(
        state.field.text, "joined-code",
        "a one-line field takes the first line"
    );

    // A read that resolves after its dialog closed does not reach the next one.
    host.dialog_key(PlatformKey::Other, Some("\u{16}"), Some("v"), true);
    host.set_dialog(Dialog::None);
    host.set_dialog(Dialog::Machines(Default::default()));
    settle(&mut host);
    let Dialog::Machines(state) = &host.dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field.text, "");

    // Nor does it reach a reopened dialog of the same kind.
    host.set_dialog(Dialog::Launch(Default::default()));
    host.dialog_key(PlatformKey::Other, Some("\u{16}"), Some("v"), true);
    host.set_dialog(Dialog::None);
    host.set_dialog(Dialog::Launch(Default::default()));
    settle(&mut host);
    let Dialog::Launch(state) = &host.dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field.text, "", "a late read skips a reopened dialog");
}

#[test]
fn typing_while_the_clipboard_is_busy_is_not_sent_as_a_paste() {
    let (mut host, sent, _) = slow_host("clip", Duration::from_millis(200));
    let pane = target(&host, 1);
    host.app.request_paste(pane);
    host.event(key_release());
    assert!(host.app.paste_request.is_none(), "the read is queued");
    host.event(ime_commit("x"));
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::TextCommit { text, .. }] if text == "x"),
        "typed text stays typing: {:?}",
        sent.lock().unwrap()
    );
    settle(&mut host);
    assert_eq!(pastes(&sent), vec![(1, "clip".to_owned())]);
}

#[test]
fn a_paste_lost_with_a_dead_worker_reports_like_a_failed_read() {
    let (mut host, sent) = host();
    let pane = target(&host, 1);
    let (tx, _rx) = channel();
    let remote = Remote::default();
    for _ in 0..2 {
        host.clipboard
            .read(TextSink::Pane(pane.clone()), &tx, &remote)
            .unwrap();
    }
    // Read 0 never answers (its worker died); read 1 does.
    host.clipboard_text_ready(1, Ok("later".into()));
    assert!(host.clipboard.take_lost().is_empty(), "reported once");
    assert!(host.app.local_notice.is_some(), "the lost paste is visible");
    assert_eq!(pastes(&sent), vec![(1, "later".to_owned())]);
}

#[test]
fn drag_select_repaints_are_coalesced_but_never_lost() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneBody(1))
        .unwrap()
        .rect;
    let start = (rect[0] + 5.0, rect[1] + 5.0);
    host.pointer_button(true, start, 0);
    assert!(host.app.selecting());
    let moved = |host: &mut Host, dx: f32| {
        host.event(PlatformEvent::PointerMoved {
            window: WindowId(1),
            x: start.0 + dx,
            y: start.1,
        })
    };
    host.last_frame = Some(Instant::now() - Duration::from_secs(1));
    assert!(
        moved(&mut host, 40.0),
        "the first motion after a frame paints"
    );
    host.last_frame = Some(Instant::now());
    let head = host.app.selection.as_ref().unwrap().head;
    assert!(
        !moved(&mut host, 80.0),
        "motion inside one frame interval waits"
    );
    assert_ne!(
        host.app.selection.as_ref().unwrap().head,
        head,
        "but still selects"
    );
    assert!(host.redraw_deferred);
    assert!(host.wake(), "the pacer's wake paints the deferred motion");
    assert!(!host.redraw_deferred);
    assert!(!host.wake(), "only once");

    // Without a selection drag, motion is never deferred.
    host.pointer_button(false, (start.0 + 80.0, start.1), 0);
    host.last_frame = Some(Instant::now());
    moved(&mut host, 120.0);
    assert!(!host.redraw_deferred);
}

#[test]
fn only_a_long_absence_resets_the_glyph_atlas_on_focus() {
    assert!(atlas_stale(None), "first focus");
    assert!(!atlas_stale(Some(Instant::now())), "rapid focus toggle");
    let long_ago = Instant::now()
        .checked_sub(ATLAS_STALE_AFTER + Duration::from_millis(10))
        .unwrap();
    assert!(atlas_stale(Some(long_ago)));
}
