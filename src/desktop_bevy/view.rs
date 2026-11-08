//! Rebuild the dynamic parts of the window from the controller when it changed.
//! Static chrome stays; children of the marker nodes are replaced wholesale, which is
//! cheap because the terminal is drawn as coalesced runs, not cells.
use super::actions::Action;
use super::chrome::{
    AgentList, Caption, ConnectionChip, Overlay, RecentList, StatusText, TabStrip, Workspace,
};
use super::state::{Controller, ShellUi, ViewDirty};
use super::theme::{self, Metal};
use super::{dialogs, panes, sidebar, widgets};
use crate::desktop_protocol::PaneState;
use crate::desktop_view::controller::App;
use crate::desktop_view::panes::{connection_name, panes as pane_views, state_name};
use bevy::prelude::*;

/// Status bar line: notices win, otherwise connection + autofocus.
pub fn status_line(app: &App) -> String {
    if let Some(n) = app
        .local_notice
        .clone()
        .or_else(|| app.state.notice.clone())
    {
        return n;
    }
    let autofocus = if app.state.autofocus.is_empty() {
        "off"
    } else {
        app.state.autofocus.as_str()
    };
    let conn = connection_name(app.state.connection);
    if app.zh {
        format!("連線：{conn} · 自動聚焦：{autofocus} · Bevy 介面")
    } else {
        format!("{conn} · autofocus: {autofocus} · Bevy shell")
    }
}

fn tabs(strip: &mut ChildSpawnerCommands, app: &App) {
    let Some(frame) = app.state.frame.as_deref() else {
        return;
    };
    for ws in &frame.workspaces {
        if frame.active_workspace == Some(ws.workspace_id) {
            strip.spawn(widgets::label(
                format!("{} ›", ws.name),
                12.0,
                theme::TEXT_MUTED,
            ));
        }
    }
    for t in frame
        .tabs
        .iter()
        .filter(|t| frame.active_workspace.is_none_or(|w| t.workspace_id == w))
    {
        let active = frame.active_tab == Some(t.tab_id);
        let kind = if active { Metal::Accent } else { Metal::Dark };
        let state = state_name(t.state.unwrap_or(PaneState::Unknown));
        strip
            .spawn(widgets::metal_button(Action::SwitchTab(t.tab_id), kind))
            .with_children(|b| {
                b.spawn(widgets::dot(theme::state_color(state)));
                b.spawn(widgets::label(
                    t.title.clone(),
                    13.0,
                    widgets::button_text_color(kind),
                ));
            });
        if active {
            strip
                .spawn(widgets::metal_button(
                    Action::RenameTab(t.tab_id),
                    Metal::Dark,
                ))
                .with_children(|b| {
                    b.spawn(widgets::label("✎", 12.0, theme::TEXT));
                });
        }
    }
}

pub fn rebuild(
    mut commands: Commands,
    ctrl: Res<Controller>,
    ui: Res<ShellUi>,
    mut dirty: ResMut<ViewDirty>,
    slots: Query<(
        Entity,
        Has<TabStrip>,
        Has<AgentList>,
        Has<RecentList>,
        Has<Workspace>,
        Has<Overlay>,
    )>,
    mut status: Query<&mut Text, (With<StatusText>, Without<Caption>)>,
    chip: Query<&Children, With<ConnectionChip>>,
    mut captions: Query<(&Caption, &mut Text), Without<StatusText>>,
    mut chip_parts: Query<
        (Option<&mut BackgroundColor>, Option<&mut Text>),
        (Without<StatusText>, Without<Caption>),
    >,
) {
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    let app = ctrl.get();
    let zh = app.zh;
    for (entity, tab, agent, recent, ws, overlay) in &slots {
        if !(tab || agent || recent || ws || overlay) {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|c| {
            if tab {
                tabs(c, &app);
            } else if agent {
                sidebar::agents(c, &app.state, zh);
            } else if recent {
                sidebar::recent(c, &app.state);
            } else if ws {
                if let Some(frame) = app.state.frame.as_deref() {
                    let vp = (frame.viewport.cols, frame.viewport.rows);
                    for p in pane_views(frame) {
                        panes::spawn(c, &p, vp, &ui.preedit, zh);
                    }
                }
            } else if let Some(text) = &ui.rename {
                dialogs::rename(c, text, &app.rename_error, zh);
            } else if ui.about_open {
                dialogs::about(c, zh);
            }
        });
    }
    for mut t in &mut status {
        t.0 = status_line(&app);
    }
    for (caption, mut t) in &mut captions {
        t.0 = (if zh { caption.zh } else { caption.en }).into();
    }
    let conn = connection_name(app.state.connection);
    for children in &chip {
        for child in children.iter() {
            if let Ok((bg, text)) = chip_parts.get_mut(child) {
                if let Some(mut text) = text {
                    text.0 = conn.into();
                } else if let Some(mut bg) = bg {
                    bg.0 = theme::connection_color(conn);
                }
            }
        }
    }
}
