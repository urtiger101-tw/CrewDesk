//! Clickable intents. Buttons carry an `Action`; one system turns presses into
//! controller calls so no widget talks to the backend directly.
use super::state::{Controller, ShellUi, ViewDirty};
use super::theme::{self, Metal};
use crate::desktop_model::GuiAction;
use bevy::app::AppExit;
use bevy::prelude::*;

#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    NewTab,
    NewPane,
    ToggleAutofocus,
    Layout(&'static str),
    SwitchTab(u64),
    RenameTab(u64),
    FocusPane(u64),
    FocusAgent { pane_id: u64, tab_id: u64 },
    Resume(String),
    RefreshSessions,
    ToggleLanguage,
    About,
    CloseDialog,
    SubmitRename,
    QuitAll,
}

/// Controller calls for one action. Returns true when shell-local state changed.
pub fn apply(action: &Action, ctrl: &Controller, ui: &mut ShellUi) -> bool {
    let mut app = ctrl.get();
    match action {
        Action::NewTab => app.send(GuiAction::NewTab),
        Action::NewPane => app.send(GuiAction::NewPane),
        Action::ToggleAutofocus => app.send(GuiAction::ToggleAutofocus),
        Action::Layout(name) => app.send(GuiAction::Layout {
            name: (*name).into(),
        }),
        Action::SwitchTab(tab_id) => app.send(GuiAction::SwitchTab { tab_id: *tab_id }),
        Action::FocusPane(pane_id) => app.send(GuiAction::FocusPane { pane_id: *pane_id }),
        Action::FocusAgent { pane_id, tab_id } => {
            app.send(GuiAction::SwitchTab { tab_id: *tab_id });
            app.send(GuiAction::FocusPane { pane_id: *pane_id });
        }
        Action::Resume(id) => app.send(GuiAction::Resume {
            id: id.clone(),
            new_tab: true,
        }),
        Action::RefreshSessions => app.send(GuiAction::RefreshSessions),
        Action::RenameTab(tab_id) => {
            ui.rename = app.begin_rename(*tab_id);
            return true;
        }
        Action::SubmitRename => {
            if let Some(name) = ui.rename.clone() {
                app.submit_rename(&name);
                if app.rename_error.is_empty() {
                    ui.rename = None;
                }
            }
            return true;
        }
        Action::ToggleLanguage => {
            app.zh = !app.zh;
            return true;
        }
        Action::About => {
            ui.about_open = true;
            return true;
        }
        Action::CloseDialog => {
            ui.about_open = false;
            ui.rename = None;
            app.rename_tab = None;
            return true;
        }
        Action::QuitAll => app.send(GuiAction::QuitAll),
    }
    false
}

pub fn on_press(
    buttons: Query<(&Interaction, &Action), Changed<Interaction>>,
    ctrl: Res<Controller>,
    mut ui: ResMut<ShellUi>,
    mut dirty: ResMut<ViewDirty>,
    mut exit: MessageWriter<AppExit>,
) {
    for (interaction, action) in &buttons {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if apply(action, &ctrl, &mut ui) {
            dirty.0 = true;
        }
        if *action == Action::QuitAll {
            exit.write(AppExit::Success);
        }
    }
}

/// Hover/press feedback: swap the dark metal for a lighter brush.
pub fn hover(
    mut buttons: Query<(&Interaction, &Metal, &mut BackgroundGradient), Changed<Interaction>>,
) {
    for (interaction, kind, mut brush) in &mut buttons {
        let shown = match (interaction, kind) {
            (Interaction::Hovered | Interaction::Pressed, Metal::Dark) => Metal::Hover,
            (_, k) => *k,
        };
        *brush = theme::metal(shown);
    }
}
