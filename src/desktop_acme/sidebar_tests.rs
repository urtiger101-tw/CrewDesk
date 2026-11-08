//! Tests for `sidebar.rs`.
use super::super::canvas::{Hit, Pointer};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use acme_core::Scene;

const SIDEBAR: [f32; 4] = [10.0, 64.0, 280.0, 680.0];

/// Draws with a fresh canvas and returns the scene and the registered hits.
fn run(zh: bool, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(zh));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh,
        hits: Vec::new(),
    };
    draw(&mut canvas);
    let hits = std::mem::take(&mut canvas.hits);
    (scene, hits)
}

fn actions(hits: &[Hit]) -> Vec<UiAction> {
    hits.iter().map(|h| h.action.clone()).collect()
}

fn recent(id: &str, pending: bool) -> RecentModel {
    RecentModel {
        id: id.into(),
        title: format!("title {id}"),
        detail: "agent · project".into(),
        pending,
    }
}

fn agent(pane_id: u64, tab_id: u64, state: PaneState) -> AgentModel {
    AgentModel {
        pane_id,
        tab_id,
        title: format!("agent {pane_id}"),
        state,
    }
}

#[test]
fn sidebar_registers_layout_refresh_and_agents() {
    let model = ChromeModel {
        agents: vec![
            agent(10, 1, PaneState::Blocked),
            agent(11, 2, PaneState::Done),
        ],
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| sidebar(c, SIDEBAR, &model));
    let got = actions(&hits);
    for mode in ["even-horizontal", "even-vertical", "tiled"] {
        assert!(
            got.contains(&UiAction::Layout(mode)),
            "missing layout {mode}"
        );
    }
    assert!(got.contains(&UiAction::RefreshSessions));
    assert!(got.contains(&UiAction::FocusAgent {
        tab_id: 1,
        pane_id: 10
    }));
    assert!(got.contains(&UiAction::FocusAgent {
        tab_id: 2,
        pane_id: 11
    }));
    assert!(scene.validate().is_ok());
}

#[test]
fn sidebar_skips_pending_and_scrolled_out_recent_rows() {
    let recents: Vec<RecentModel> = (0..12).map(|i| recent(&format!("r{i}"), i == 1)).collect();
    let model = ChromeModel {
        recent: recents,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| sidebar(c, SIDEBAR, &model));
    let got = actions(&hits);
    assert!(got.contains(&UiAction::Resume("r0".into())));
    assert!(
        !got.contains(&UiAction::Resume("r1".into())),
        "pending row is not clickable"
    );
    assert!(
        !got.contains(&UiAction::Resume("r11".into())),
        "row below the clip"
    );

    let scrolled = ChromeModel {
        recent_scroll: 10_000.0,
        ..model
    };
    let (_, hits) = run(false, |c| sidebar(c, SIDEBAR, &scrolled));
    let resumes = actions(&hits)
        .iter()
        .filter(|a| matches!(a, UiAction::Resume(_)))
        .count();
    assert_eq!(resumes, 0, "every row scrolled out of the clip");
}
