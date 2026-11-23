use super::*;
use crewdesk_proto::agent_session::{
    Entry, EntryKind, SNAPSHOT_BUDGET_BYTES, SessionState, SessionView, Snapshot,
};

fn at(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

#[test]
fn the_first_revision_is_published_at_once_and_a_repeat_is_idle() {
    let base = Instant::now();
    let mut throttle = Throttle::default();
    assert_eq!(throttle.step(5, base), Step::Publish);
    throttle.note(5, base);
    assert_eq!(throttle.step(5, at(base, 500)), Step::Idle);
}

#[test]
fn a_change_inside_the_interval_waits_for_its_end_and_is_then_published() {
    let base = Instant::now();
    let mut throttle = Throttle::default();
    throttle.note(1, base);
    assert_eq!(
        throttle.step(2, at(base, 30)),
        Step::Wait(Duration::from_millis(70))
    );
    assert_eq!(
        throttle.step(9, at(base, 99)),
        Step::Wait(Duration::from_millis(1)),
        "the latest revision, not each one, is what waits"
    );
    assert_eq!(throttle.step(9, at(base, 100)), Step::Publish);
    assert_eq!(throttle.step(2, at(base, 250)), Step::Publish);
}

#[test]
fn a_burst_sends_one_frame_per_interval() {
    let base = Instant::now();
    let mut throttle = Throttle::default();
    let mut sent = Vec::new();
    // A revision every 5 ms for one second; the worker looks at every revision change and
    // at every retry deadline it asked for.
    let mut next_look = 0u64;
    for ms in 0..1000u64 {
        let revision = ms / 5;
        if ms < next_look {
            continue;
        }
        let now = at(base, ms);
        match throttle.step(revision, now) {
            Step::Publish => {
                throttle.note(revision, now);
                sent.push(ms);
            }
            Step::Wait(after) => next_look = ms + after.as_millis() as u64,
            Step::Idle => {}
        }
    }
    assert!(sent.len() <= 11, "at most one frame per 100 ms: {sent:?}");
    assert!(
        sent.windows(2).all(|w| w[1] - w[0] >= 100),
        "frames are at least 100 ms apart: {sent:?}"
    );
    assert!(sent.len() >= 9, "the burst keeps being served: {sent:?}");
}

fn fixture() -> (Shared, GridLimits) {
    let shared: Shared = Arc::new(Mutex::new(crate::server::test_state()));
    (shared, GridLimits::default())
}

#[test]
fn update_publishes_the_daemon_epoch_and_then_nothing_until_the_revision_moves() {
    let (shared, limits) = fixture();
    let base = Instant::now();
    let mut throttle = Throttle::default();
    let first = agent_sessions_update(&shared, &mut throttle, base, &limits);
    let snapshot = first.snapshot.expect("the first update is a snapshot");
    let epoch = shared.lock().unwrap().events.epoch().to_owned();
    assert_eq!(snapshot.daemon_epoch, epoch);
    assert!(snapshot.validate());
    let again = agent_sessions_update(&shared, &mut throttle, at(base, 1000), &limits);
    assert!(again.snapshot.is_none() && again.retry_in.is_none());
}

#[test]
fn the_message_round_trips_over_the_wire() {
    let snapshot = Snapshot {
        daemon_epoch: "epoch".into(),
        revision: 7,
        sessions: vec![SessionView {
            id: "s1".into(),
            provider: "claude".into(),
            title: Some("T".into()),
            pane_id: Some(2),
            cwd: "C:/w".into(),
            state: SessionState::Working,
            session_id: None,
            model: Some("m".into()),
            enforces_read_only: true,
            approval: "ask".into(),
            can_steer: false,
            can_interrupt: true,
            entries: vec![Entry {
                seq: 1,
                kind: EntryKind::Assistant,
                ref_id: None,
                name: None,
                text: "hello".into(),
                status: None,
                partial: true,
            }],
            truncated: false,
            pending: vec![],
            usage: Some(crewdesk_proto::agent_session::UsageView {
                input_tokens: Some(1),
                output_tokens: None,
                cost_usd: Some(0.25),
            }),
            last_error: None,
        }],
    };
    let limits = GridLimits::default();
    let message = ServerMsg::Grid(Box::new(GridServerMessage::AgentSessions(snapshot.clone())));
    let mut wire = Vec::new();
    grid::write_frame(&mut wire, &message, limits.frame_bytes).unwrap();
    let read: ServerMsg = grid::read_frame(&mut wire.as_slice(), limits.frame_bytes).unwrap();
    let ServerMsg::Grid(read) = read else {
        panic!("expected a grid message");
    };
    assert_eq!(*read, GridServerMessage::AgentSessions(snapshot));
    let json = serde_json::to_value(GridServerMessage::AgentSessions(Snapshot::default())).unwrap();
    assert_eq!(json["type"], "agent_sessions");
}

#[test]
fn the_budget_snapshot_fits_the_smallest_frame_that_keeps_the_capability() {
    const { assert!(MIN_FRAME_BYTES <= SNAPSHOT_BUDGET_BYTES) };
    let empty = ServerMsg::Grid(Box::new(GridServerMessage::AgentSessions(
        Snapshot::default(),
    )));
    assert!(grid::fits_frame(&empty, MIN_FRAME_BYTES as u32));
}

#[test]
fn capability_is_negotiated_only_when_asked_and_withheld_below_the_frame_budget() {
    let welcome = |frame_bytes: u32, ask: bool| {
        let mut welcome = grid::negotiate(
            &GridHello {
                receive_limits: GridLimits {
                    frame_bytes,
                    ..GridLimits::default()
                },
                optional_capabilities: if ask {
                    vec!["agent_sessions".into()]
                } else {
                    vec![]
                },
                ..Default::default()
            },
            "epoch",
            1,
            CAPABILITIES,
        )
        .expect("a valid frame limit is accepted");
        withhold_unfit_agent_sessions(&mut welcome);
        welcome.enabled_capabilities
    };
    let has = |caps: Vec<String>| caps.iter().any(|c| c == "agent_sessions");
    assert!(
        !has(welcome(GridLimits::default().frame_bytes, false)),
        "an older GUI never asks, so never gets it"
    );
    assert!(!has(welcome(2048, true)));
    assert!(!has(welcome(MIN_FRAME_BYTES as u32 - 1, true)));
    assert!(has(welcome(MIN_FRAME_BYTES as u32, true)));
    assert!(has(welcome(GridLimits::default().frame_bytes, true)));
}

#[test]
fn hub_wake_rings_clients_without_marking_the_grid_dirty() {
    let mut hub = Hub::default();
    let (wake, receiver) = mpsc::sync_channel(1);
    let dirty = Arc::new(AtomicBool::new(false));
    let closed = Arc::new(AtomicBool::new(false));
    hub.clients.insert(
        1,
        Subscription {
            workspace: 1,
            viewport: Viewport { cols: 80, rows: 24 },
            limits: GridLimits::default(),
            capabilities: vec![],
            dirty: dirty.clone(),
            clipboard: Arc::new(Mutex::new(None)),
            closed: closed.clone(),
            wake,
            acknowledged: BTreeMap::new(),
            scroll: HashMap::new(),
            composition: None,
            input: InputSequence::default(),
            focus: ClientFocus::default(),
        },
    );
    let revision = hub.view_revision;
    hub.wake();
    assert!(matches!(receiver.try_recv(), Ok(Wake::Dirty)));
    assert!(!dirty.load(Ordering::Acquire), "no grid frame is prepared");
    assert_eq!(hub.view_revision, revision);
    closed.store(true, Ordering::Release);
    hub.wake();
    assert!(hub.clients.is_empty(), "a closed client is dropped");
}
