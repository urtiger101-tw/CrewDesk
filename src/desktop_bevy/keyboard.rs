//! Keyboard and IME input → controller. Rename dialog captures typing while open.
use super::actions::{self, Action};
use super::input::{self, Mapped, Mods};
use super::state::{Controller, ShellUi, ViewDirty};
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::window::Ime;

fn mods(keys: &ButtonInput<KeyCode>) -> Mods {
    Mods {
        ctrl: keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]),
        alt: keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]),
        shift: keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
    }
}

fn rename_key(ev: &KeyboardInput, ctrl: &Controller, ui: &mut ShellUi) {
    let Some(buf) = ui.rename.as_mut() else {
        return;
    };
    match &ev.logical_key {
        Key::Enter => {
            actions::apply(&Action::SubmitRename, ctrl, ui);
        }
        Key::Escape => {
            actions::apply(&Action::CloseDialog, ctrl, ui);
        }
        Key::Backspace => {
            buf.pop();
        }
        _ => {
            if let Some(t) = &ev.text
                && !t.chars().any(char::is_control)
            {
                buf.push_str(t);
            }
        }
    }
}

pub fn keys(
    mut events: MessageReader<KeyboardInput>,
    mut ime: MessageReader<Ime>,
    pressed: Res<ButtonInput<KeyCode>>,
    ctrl: Res<Controller>,
    mut ui: ResMut<ShellUi>,
    mut dirty: ResMut<ViewDirty>,
) {
    let m = mods(&pressed);
    let mut key_text = Vec::new();
    let mut commits = Vec::new();
    for ev in ime.read() {
        match ev {
            Ime::Preedit { value, .. } => {
                ui.preedit.clone_from(value);
                dirty.0 = true;
            }
            Ime::Commit { value, .. } => {
                ui.preedit.clear();
                commits.push(value.clone());
                dirty.0 = true;
            }
            _ => {}
        }
    }
    for ev in events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        if ui.rename.is_some() {
            rename_key(ev, &ctrl, &mut ui);
            dirty.0 = true;
            continue;
        }
        if !ui.preedit.is_empty() {
            continue; // the IME owns keys while composing
        }
        match input::map(&ev.logical_key, ev.text.as_deref(), m) {
            Some(Mapped::Key(key, modifiers)) => {
                ctrl.get().forward_key(key, modifiers, ev.repeat);
            }
            Some(Mapped::Text(t)) => key_text.push(t),
            None => {}
        }
    }
    if ui.rename.is_some() {
        if let (Some(buf), false) = (ui.rename.as_mut(), commits.is_empty()) {
            buf.push_str(&commits.concat());
        }
        return;
    }
    if let Some(text) = input::frame_text(&key_text, &commits) {
        ctrl.get().text(&text);
    }
}
