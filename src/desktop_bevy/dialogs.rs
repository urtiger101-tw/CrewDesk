//! Rename and About dialogs: glass cards on a dimmed layer.
use super::actions::Action;
use super::theme::{self, Metal};
use super::widgets;
use bevy::prelude::*;

fn card(layer: &mut ChildSpawnerCommands, body: impl FnOnce(&mut ChildSpawnerCommands)) {
    layer
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme::hex(0x000000, 0x80)),
        ))
        .with_children(|dim| {
            dim.spawn(widgets::glass(
                Node {
                    width: Val::Px(420.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(18.0)),
                    row_gap: Val::Px(10.0),
                    ..default()
                },
                theme::RADIUS_LG,
            ))
            .insert(BackgroundColor(theme::hex(0x121a27, 0xe8)))
            .with_children(body);
        });
}

fn buttons(c: &mut ChildSpawnerCommands, items: &[(Action, Metal, &str)]) {
    c.spawn(Node {
        column_gap: Val::Px(8.0),
        justify_content: JustifyContent::End,
        ..default()
    })
    .with_children(|row| {
        for (action, kind, text) in items {
            row.spawn(widgets::metal_button(action.clone(), *kind))
                .with_children(|b| {
                    b.spawn(widgets::label(
                        *text,
                        13.0,
                        widgets::button_text_color(*kind),
                    ));
                });
        }
    });
}

pub fn rename(layer: &mut ChildSpawnerCommands, text: &str, error: &str, zh: bool) {
    card(layer, |c| {
        c.spawn(widgets::label(
            if zh {
                "重新命名分頁"
            } else {
                "Rename tab"
            },
            15.0,
            theme::TEXT,
        ));
        c.spawn((
            Node {
                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(theme::RADIUS_SM)),
                ..default()
            },
            BackgroundColor(theme::TERMINAL_BG),
            BorderColor::all(theme::ACCENT),
        ))
        .with_children(|field| {
            field.spawn(widgets::label(format!("{text}▏"), 14.0, theme::TEXT));
        });
        if !error.is_empty() {
            c.spawn(widgets::label(error, 12.0, theme::DANGER));
        }
        let (cancel, ok) = if zh {
            ("取消", "確定")
        } else {
            ("Cancel", "Rename")
        };
        buttons(
            c,
            &[
                (Action::CloseDialog, Metal::Dark, cancel),
                (Action::SubmitRename, Metal::Accent, ok),
            ],
        );
    });
}

pub fn about(layer: &mut ChildSpawnerCommands, zh: bool) {
    card(layer, |c| {
        c.spawn(widgets::label("CrewDesk · Bevy shell", 16.0, theme::TEXT));
        c.spawn(widgets::label(
            format!(
                "v{} · Bevy 0.19 (MIT OR Apache-2.0)",
                env!("CARGO_PKG_VERSION")
            ),
            12.0,
            theme::TEXT_MUTED,
        ));
        c.spawn(widgets::label(
            if zh {
                "與 Slint 版共用同一個 daemon 與 crewdesk-grid 協定。"
            } else {
                "Shares the daemon and crewdesk-grid protocol with the Slint shell."
            },
            12.0,
            theme::TEXT_MUTED,
        ));
        buttons(
            c,
            &[(
                Action::CloseDialog,
                Metal::Accent,
                if zh { "關閉" } else { "Close" },
            )],
        );
    });
}
