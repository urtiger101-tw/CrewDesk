//! Agent and recent-session rows for the sidebar.
use super::actions::Action;
use super::theme;
use super::widgets;
use crate::desktop_model::GuiState;
use crate::desktop_view::panes::state_name;
use bevy::prelude::*;

fn row(action: Action) -> impl Bundle {
    (
        Button,
        action,
        Node {
            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
            border_radius: BorderRadius::all(Val::Px(theme::RADIUS_SM)),
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            ..default()
        },
        BackgroundColor(theme::GLASS_FILL),
    )
}

pub fn agents(list: &mut ChildSpawnerCommands, state: &GuiState, zh: bool) {
    if state.agents.is_empty() {
        list.spawn(widgets::label(
            if zh { "尚無代理" } else { "No agents yet" },
            12.0,
            theme::TEXT_MUTED,
        ));
    }
    for a in &state.agents {
        let name = state_name(a.state);
        list.spawn(row(Action::FocusAgent {
            pane_id: a.pane_id,
            tab_id: a.tab_id,
        }))
        .with_children(|r| {
            r.spawn(widgets::dot(theme::state_color(name)));
            r.spawn(widgets::label(a.title.clone(), 12.0, theme::TEXT));
        });
    }
}

pub fn recent(list: &mut ChildSpawnerCommands, state: &GuiState) {
    for r in state.recent.iter().take(12) {
        let pending = state.pending_resumes.contains(&r.id) || r.resume_unavailable.is_some();
        list.spawn(row(Action::Resume(r.id.clone())))
            .insert(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Start,
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                border_radius: BorderRadius::all(Val::Px(theme::RADIUS_SM)),
                ..default()
            })
            .with_children(|c| {
                let color = if pending {
                    theme::TEXT_MUTED
                } else {
                    theme::TEXT
                };
                c.spawn(widgets::label(r.title.clone(), 12.0, color));
                c.spawn(widgets::label(
                    format!("{} · {}", r.agent, r.project),
                    10.0,
                    theme::TEXT_MUTED,
                ));
            });
    }
}
