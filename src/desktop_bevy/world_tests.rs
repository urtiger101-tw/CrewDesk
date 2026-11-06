//! Headless ECS test: run the shell's systems on a bare Bevy app (no window, no GPU)
//! with the sample frame and check the built UI tree and the actions it sends.
use super::actions::Action;
use super::chrome::{StatusText, Workspace};
use super::panes::TerminalArea;
use crate::desktop_model::{DesktopBackend, GuiAction, GuiState};
use crate::desktop_view::controller::App as Controller;
use bevy::prelude::*;
use std::sync::{Arc, Mutex};

struct Fake {
    sent: Arc<Mutex<Vec<GuiAction>>>,
    next: Option<GuiState>,
}

impl DesktopBackend for Fake {
    fn poll(&mut self) -> Option<GuiState> {
        self.next.take()
    }
    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        self.sent.lock().unwrap().push(action);
        Ok(())
    }
}

pub fn sample_backend() -> (Box<dyn DesktopBackend>, Arc<Mutex<Vec<GuiAction>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let state = GuiState {
        frame: Some(Arc::new(crate::desktop_view::sample::sample_frame())),
        ..Default::default()
    };
    let backend = Fake {
        sent: sent.clone(),
        next: Some(state),
    };
    (Box::new(backend), sent)
}

fn headless() -> (bevy::app::App, Arc<Mutex<Vec<GuiAction>>>) {
    let (backend, sent) = sample_backend();
    let mut app = bevy::app::App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(bevy::input::InputPlugin)
        .add_message::<bevy::window::Ime>()
        .add_message::<AppExit>();
    super::install(&mut app, Controller::new(backend, false));
    app.update();
    (app, sent)
}

#[test]
fn sample_frame_builds_panes_tabs_and_status() {
    let (mut app, _) = headless();
    let world = app.world_mut();
    let areas: Vec<u64> = world
        .query::<&TerminalArea>()
        .iter(world)
        .map(|a| a.pane_id)
        .collect();
    assert_eq!(areas, vec![1, 2], "one terminal area per visible pane");
    assert_eq!(world.query::<&Workspace>().iter(world).count(), 1);
    let tabs = world
        .query::<&Action>()
        .iter(world)
        .filter(|a| matches!(a, Action::SwitchTab(_)))
        .count();
    assert_eq!(tabs, 2);
    let status = world
        .query_filtered::<&Text, With<StatusText>>()
        .single(world)
        .unwrap();
    assert!(status.0.contains("Bevy shell"), "{}", status.0);
    // Runs, not cells: pane 1 has 4 short rows; far fewer text nodes than 60x20 cells.
    let texts = world.query::<&Text>().iter(world).count();
    assert!(texts < 120, "{texts} text nodes");
}

#[test]
fn pressing_a_tab_button_switches_tabs() {
    let (mut app, sent) = headless();
    let world = app.world_mut();
    let tab = world
        .query::<(Entity, &Action)>()
        .iter(world)
        .find(|(_, a)| **a == Action::SwitchTab(2))
        .map(|(e, _)| e)
        .unwrap();
    world.entity_mut(tab).insert(Interaction::Pressed);
    app.update();
    assert!(
        sent.lock()
            .unwrap()
            .iter()
            .any(|a| matches!(a, GuiAction::SwitchTab { tab_id: 2 }))
    );
}
