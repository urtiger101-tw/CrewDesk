use super::*;
use crate::desktop_model::{AgentRow, DesktopBackend};
mod chrome_menu;
mod clipboard_worker;
mod keys_rename;
mod pointer_buttons;
mod render_bench;
mod resize_gestures;
mod scrollbar;
mod subagent_gestures;
use self::keys_rename::{ime_commit, key_event};

struct FakeBackend(Arc<Mutex<Vec<GuiAction>>>);

impl DesktopBackend for FakeBackend {
    fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
        None
    }
    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        self.0.lock().unwrap().push(action);
        Ok(())
    }
}

fn host() -> (Host, Arc<Mutex<Vec<GuiAction>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let mut app = App::new(Box::new(FakeBackend(sent.clone())), false);
    app.state.frame = Some(Arc::new(super::super::snapshot::sample_frame()));
    app.state.agents = vec![AgentRow {
        pane_id: 1,
        tab_id: 1,
        title: "Review changes".into(),
        state: PaneState::Working,
    }];
    (
        Host::new(app, Remote::default(), WindowConfig::default()),
        sent,
    )
}

thread_local! {
    static FLASHES: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
    static MINIMIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn flashes() -> Vec<bool> {
    FLASHES.with_borrow_mut(std::mem::take)
}

fn focus_event(gained: bool) -> PlatformEvent {
    PlatformEvent::FocusChanged {
        window: WindowId(1),
        gained,
        node_id: 0,
    }
}

#[test]
fn a_waiting_agent_flashes_the_taskbar_only_while_the_window_is_out_of_sight() {
    let (mut host, _) = host();
    host.taskbar = taskbar::Taskbar {
        minimized: || MINIMIZED.get(),
        flash: |on| FLASHES.with_borrow_mut(|log| log.push(on)),
    };
    host.app.state.connection = ConnectionState::Connected;
    let set = |host: &mut Host, state: PaneState| {
        host.app.state.agents[0].state = state;
        // Keep the tab's combined state out of it: this drives the pane alone.
        for tab in &mut Arc::make_mut(host.app.state.frame.as_mut().unwrap()).tabs {
            tab.state = None;
        }
        host.wake();
    };
    set(&mut host, PaneState::Working);
    set(&mut host, PaneState::Blocked);
    assert!(flashes().is_empty(), "the window has focus");
    set(&mut host, PaneState::Working);
    host.event(focus_event(false));
    set(&mut host, PaneState::Blocked);
    assert_eq!(flashes(), [true]);
    host.event(focus_event(true));
    assert_eq!(flashes(), [false], "stops on focus");

    // Minimised counts as unfocused even when focus is reported.
    let (mut host2, _) = host_fixture_with(host.taskbar);
    MINIMIZED.set(true);
    set(&mut host2, PaneState::Working);
    set(&mut host2, PaneState::Done);
    host2.event(focus_event(true));
    assert_eq!(flashes(), [true], "still minimised, still flashing");
    MINIMIZED.set(false);
    host2.event(focus_event(true));
    assert_eq!(flashes(), [false]);

    // A dropped connection takes a new baseline.
    host2.event(focus_event(false));
    set(&mut host2, PaneState::Working);
    host2.app.state.connection = ConnectionState::Disconnected;
    host2.wake();
    host2.app.state.connection = ConnectionState::Connected;
    set(&mut host2, PaneState::Blocked);
    assert!(flashes().is_empty());
}

#[test]
fn a_tab_in_the_background_flashes_through_its_combined_state() {
    let (mut host, _) = host();
    host.taskbar = taskbar::Taskbar {
        minimized: || false,
        flash: |on| FLASHES.with_borrow_mut(|log| log.push(on)),
    };
    host.app.state.connection = ConnectionState::Connected;
    let set = |host: &mut Host, state| {
        let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
        let active = frame.active_tab;
        let tab = frame
            .tabs
            .iter_mut()
            .find(|tab| Some(tab.tab_id) != active)
            .expect("the sample has a background tab");
        tab.state = state;
        host.wake();
    };
    set(&mut host, Some(PaneState::Working));
    host.event(focus_event(false));
    set(&mut host, Some(PaneState::Blocked));
    assert_eq!(flashes(), [true]);
}

fn host_fixture_with(taskbar: taskbar::Taskbar) -> (Host, Arc<Mutex<Vec<GuiAction>>>) {
    let (mut host, sent) = host();
    host.taskbar = taskbar;
    host.app.state.connection = ConnectionState::Connected;
    (host, sent)
}

#[test]
fn a_clicked_notice_shows_in_full_scrolls_and_can_be_dismissed() {
    let long = "the pane could not be resized because the daemon refused it ".repeat(40);
    for source in ["local", "daemon"] {
        let (mut host, _) = host();
        host.size = (900.0, 420.0);
        host.app.state.connection = ConnectionState::Connected;
        if source == "local" {
            host.app.local_notice = Some(long.clone());
        } else {
            host.app.state.notice = Some(long.clone());
        }
        host.run_action(UiAction::ShowNotice);
        assert_eq!(host.dialog, Dialog::Notice(long.clone()), "{source}");
        let shown: String = super::super::dialogs::dialog_parts(false, &host.dialog)
            .iter()
            .filter_map(|part| match part {
                super::super::dialogs::DialogPart::Line(
                    line,
                    super::super::dialogs::Tone::Body,
                ) => Some(format!("{line} ")),
                _ => None,
            })
            .collect();
        assert_eq!(
            shown.split_whitespace().collect::<Vec<_>>(),
            long.split_whitespace().collect::<Vec<_>>(),
            "every word is there"
        );
        assert!(host.scroll((10.0, 100.0), -60.0), "taller than the window");
        assert_eq!(host.dialog_scroll, 60.0);
        host.dialog_key(PlatformKey::Home, None, None, false);
        assert_eq!(host.dialog_scroll, 0.0);
        host.run_action(UiAction::DismissNotice);
        assert_eq!(host.dialog, Dialog::None);
        assert_eq!(host.chrome_model(false).notice, "", "{source}");
    }
}

#[test]
fn a_narrow_window_folds_the_sidebar_without_changing_the_saved_choice() {
    let (mut host, _) = host();
    let shown = |host: &mut Host, width| {
        host.size = (width, 700.0); // `frame` normally sets this before painting.
        host.paint(width, 700.0);
        (host.chrome_model(false).sidebar_mode, host.sidebar_mode)
    };
    use SidebarMode::{Expanded, Rail};
    assert_eq!(shown(&mut host, 1280.0), (Expanded, Expanded));
    let wide = host.bodies.first().map(|(_, rect)| rect[0]).unwrap();
    assert_eq!(
        shown(&mut host, 800.0),
        (Rail, Expanded),
        "folded, not saved"
    );
    assert!(
        host.bodies.first().unwrap().1[0] < wide,
        "the panes get the room"
    );
    assert_eq!(shown(&mut host, 1280.0), (Expanded, Expanded), "comes back");
    // In a narrow window the toggle opens and folds it for now.
    assert_eq!(shown(&mut host, 800.0), (Rail, Expanded));
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(shown(&mut host, 800.0), (Expanded, Expanded));
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(shown(&mut host, 800.0), (Rail, Expanded));
    // A rail the user chose stays a rail.
    assert_eq!(shown(&mut host, 1280.0), (Expanded, Expanded));
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(shown(&mut host, 800.0), (Rail, Rail));
    assert_eq!(shown(&mut host, 1280.0), (Rail, Rail));
}

#[test]
fn clicking_a_recent_session_opens_that_session_in_a_pane() {
    let (mut host, sent) = host();
    let id = "a".repeat(64);
    host.app.state.recent = vec![crate::desktop_model::RecentRow {
        id: id.clone(),
        title: "修復左側工作階段".into(),
        agent: "Codex".into(),
        project: "CrewDesk".into(),
        activity: String::new(),
        activity_at: None,
        activity_source: crate::desktop_sessions::ActivitySource::Unknown,
        message_count: None,
        resume_unavailable: None,
        stale: false,
        generic_title: false,
    }];
    host.paint(1280.0, 800.0);
    let hit = host
        .hits
        .iter()
        .find(|hit| hit.action == UiAction::Resume(id.clone()))
        .unwrap();
    let point = (
        hit.rect[0] + hit.rect[2] / 2.0,
        hit.rect[1] + hit.rect[3] / 2.0,
    );
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
    let sent = sent.lock().unwrap();
    assert!(
        matches!(sent.as_slice(), [GuiAction::Resume { id: key, new_tab: false }] if key == &id)
    );
}

fn resize_host(snap: bool) -> (Host, Arc<Mutex<Vec<GuiAction>>>, (f32, f32)) {
    let (mut host, sent) = host();
    host.app.snap = snap;
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    host.app.state.pane_resize = true;
    host.size = (1800.0, 1200.0); // `frame` normally sets this before painting.
    host.paint(1800.0, 1200.0);
    let frame = |id| {
        host.hits
            .iter()
            .find_map(|h| (h.action == UiAction::FocusPane(id)).then_some(h.rect))
            .expect("painted pane frame")
    };
    let left = frame(1);
    let right = frame(2);
    let gap = right[0] - (left[0] + left[2]);
    if snap {
        assert!(gap.abs() < 0.01, "snap fixture must use touching frames");
    } else {
        assert!(gap > 0.0, "plain fixture must have a gap");
    }
    let point = ((left[0] + left[2] + right[0]) / 2.0, left[1] + 50.0);
    sent.lock().unwrap().clear(); // Ignore the viewport request from initial paint.
    (host, sent, point)
}

struct QueueBackend {
    outgoing: std::sync::mpsc::SyncSender<GuiAction>,
    next: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
    switch_to: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
}

impl DesktopBackend for QueueBackend {
    fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
        self.next.lock().unwrap().take()
    }
    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        if let GuiAction::SwitchHub { hub } = &action {
            let next = self.switch_to.lock().unwrap().take().ok_or("Unknown hub")?;
            if next.active_hub != *hub {
                return Err("Unknown hub".into());
            }
            *self.next.lock().unwrap() = Some(next);
            return Ok(());
        }
        let resize = matches!(action, GuiAction::ResizePane { .. });
        self.outgoing.try_send(action).map_err(|error| match error {
            std::sync::mpsc::TrySendError::Full(_) if resize => {
                crate::desktop_model::RESIZE_QUEUE_FULL.into()
            }
            _ => "Desktop action queue unavailable".into(),
        })
    }
}

struct QueueFixture {
    host: Host,
    sender: std::sync::mpsc::SyncSender<GuiAction>,
    receiver: Receiver<GuiAction>,
    next: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
    switch_to: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
    point: (f32, f32),
    cell: f32,
}

impl QueueFixture {
    fn new() -> Self {
        let (mut host, _, point) = resize_host(false);
        let cell = host.app.cell.unwrap().0;
        let state = std::mem::take(&mut host.app.state);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let next = Arc::new(Mutex::new(None));
        let switch_to = Arc::new(Mutex::new(None));
        let mut app = App::new(
            Box::new(QueueBackend {
                outgoing: sender.clone(),
                next: next.clone(),
                switch_to: switch_to.clone(),
            }),
            false,
        );
        app.state = state;
        host.app = app;
        Self {
            host,
            sender,
            receiver,
            next,
            switch_to,
            point,
            cell,
        }
    }

    fn release(&mut self, cells: f32) {
        self.host.pointer_button(true, self.point, 0);
        assert!(matches!(self.host.press, Some(Press::Resize(_))));
        self.host
            .pointer_button(false, (self.point.0 + cells * self.cell, self.point.1), 0);
        assert!(self.host.pane_resize.has_pending());
    }

    fn fill(&mut self) {
        self.sender.try_send(GuiAction::NewPane).unwrap();
    }
}

fn key_release() -> PlatformEvent {
    let mut event = key_event(PlatformKey::ArrowRight);
    if let PlatformEvent::Key { pressed, .. } = &mut event {
        *pressed = false;
    }
    event
}
