use super::*;
use crate::subagent::{ChildState, ChildView, Snapshot};

fn with_child() -> (Host, Arc<Mutex<Vec<GuiAction>>>) {
    let (mut host, sent) = host();
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    host.app.state.subagents = Some(Arc::new(Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        children: vec![ChildView {
            pane_id: 1,
            source: "claude:s".into(),
            child: "worker".into(),
            agent: Some("claude".into()),
            label: "Implementer".into(),
            state: ChildState::Running,
            message: None,
            content: (0..40).map(|n| format!("Read: file-{n}.rs\n")).collect(),
            truncated: false,
            stop_reported: false,
        }],
    }));
    host.size = (1800.0, 1200.0);
    host.paint(1800.0, 1200.0);
    sent.lock().unwrap().clear();
    (host, sent)
}

fn card_rect(host: &Host) -> [f32; 4] {
    host.hits
        .iter()
        .find_map(|h| matches!(h.action, UiAction::SubagentCard { .. }).then_some(h.rect))
        .unwrap()
}

#[test]
fn subagent_header_drag_moves_only_the_card_and_survives_a_snapshot() {
    let (mut host, sent) = with_child();
    let before = card_rect(&host);
    let point = (before[0] + 30.0, before[1] + 12.0);
    let destination = (point.0 + 300.0, point.1 + 180.0);
    let focused = host.active_pane();
    host.pointer_button(true, point, 0);
    host.pointer_moved(destination);
    host.pointer_button(false, destination, 0);
    host.paint(1800.0, 1200.0);
    let after = card_rect(&host);
    assert_eq!((after[0], after[1]), (before[0] + 300.0, before[1] + 180.0));
    let snapshot = Arc::make_mut(host.app.state.subagents.as_mut().unwrap());
    snapshot.revision += 1;
    snapshot.children[0].content.push_str("Write: fixed.rs\n");
    host.paint(1800.0, 1200.0);
    assert_eq!(card_rect(&host), after);
    assert_eq!(host.active_pane(), focused);
    assert!(
        sent.lock().unwrap().is_empty(),
        "drag must never send terminal input"
    );
}

fn scrollbar(host: &Host) -> terminal::Scrollbar {
    host.hits
        .iter()
        .find_map(|hit| {
            if let UiAction::SubagentScrollbar {
                rows, max, offset, ..
            } = hit.action
            {
                Some(terminal::Scrollbar::new(
                    hit.rect,
                    rows as u16,
                    max as u32,
                    offset as u32,
                ))
            } else {
                None
            }
        })
        .unwrap()
}

#[test]
fn subagent_scrollbar_drag_and_wheel_reach_history_without_terminal_input() {
    let (mut host, sent) = with_child();
    let card = card_rect(&host);
    let bar = scrollbar(&host);
    assert!(bar.max > 0);
    let from = (bar.thumb[0] + 6.0, bar.thumb[1] + bar.thumb[3] / 2.0);
    let to = (from.0, bar.track[1] + bar.thumb[3] / 2.0);
    host.pointer_button(true, from, 0);
    host.pointer_moved(to);
    host.pointer_button(false, to, 0);
    host.paint(1800.0, 1200.0);
    assert_eq!(
        scrollbar(&host).thumb[1],
        bar.track[1],
        "thumb reaches oldest output"
    );
    assert_eq!(card_rect(&host), card, "scrolling does not move the card");

    // A track click near the bottom returns to current activity.
    let bottom = (from.0, bar.track[1] + bar.track[3] - 1.0);
    host.pointer_button(true, bottom, 0);
    host.pointer_button(false, bottom, 0);
    host.paint(1800.0, 1200.0);
    assert_eq!(scrollbar(&host).thumb, bar.thumb);
    host.scroll(bottom, 32.0);
    host.paint(1800.0, 1200.0);
    assert!(scrollbar(&host).thumb[1] < bar.thumb[1]);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn subagent_drag_cancels_on_escape_and_cannot_move_a_different_hub() {
    let (mut host, sent) = with_child();
    let before = card_rect(&host);
    let point = (before[0] + 30.0, before[1] + 12.0);
    host.pointer_button(true, point, 0);
    host.event(key_event(PlatformKey::Escape));
    assert!(host.press.is_none());
    host.pointer_moved((point.0 + 300.0, point.1 + 180.0));
    host.paint(1800.0, 1200.0);
    assert_eq!(card_rect(&host), before);
    host.pointer_button(true, point, 0);
    host.app.state.active_hub = "another".into();
    host.pointer_moved((point.0 + 300.0, point.1 + 180.0));
    assert!(host.press.is_none());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn done_parent_with_running_child_is_modelled_as_working() {
    let (mut host, _sent) = with_child();
    host.app.state.agents[0].state = PaneState::Done;
    let model = host.chrome_model(false);
    assert_eq!(model.agents[0].state, PaneState::Working);
    assert_eq!(model.agents[0].subagents_running, 1);
    Arc::make_mut(host.app.state.subagents.as_mut().unwrap()).children[0].stop_reported = true;
    let model = host.chrome_model(false);
    assert_eq!(model.agents[0].state, PaneState::Done);
    assert_eq!(model.agents[0].subagents_running, 0);
}
