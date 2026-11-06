//! Static window chrome, spawned once: backdrop glows, title bar, tab strip, sidebar,
//! workspace and status bar. Dynamic content is rebuilt under the marker nodes.
use super::actions::Action;
use super::theme::{self, Metal};
use super::widgets;
use bevy::prelude::*;

#[derive(Component)]
pub struct TabStrip;
#[derive(Component)]
pub struct AgentList;
#[derive(Component)]
pub struct RecentList;
/// The area panes are laid out in; its size drives the daemon viewport.
#[derive(Component)]
pub struct Workspace;
#[derive(Component)]
pub struct StatusText;
#[derive(Component)]
pub struct ConnectionChip;
/// Modal dialogs (rename, about) are rebuilt under this full-window layer.
#[derive(Component)]
pub struct Overlay;
/// Labels whose text depends on the language toggle.
#[derive(Component, Clone, Copy)]
pub struct Caption {
    pub en: &'static str,
    pub zh: &'static str,
}

fn button(parent: &mut ChildSpawnerCommands, action: Action, kind: Metal, caption: Caption) {
    parent
        .spawn(widgets::metal_button(action, kind))
        .with_children(|b| {
            b.spawn((
                widgets::label(caption.en, 13.0, widgets::button_text_color(kind)),
                caption,
            ));
        });
}

fn glow(parent: &mut ChildSpawnerCommands, rgb: u32, left: f32, top: f32, size: f32) {
    parent.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left),
            top: Val::Percent(top),
            width: Val::Px(size),
            height: Val::Px(size),
            ..default()
        },
        theme::glow(rgb),
    ));
}

fn titlebar(root: &mut ChildSpawnerCommands) {
    root.spawn(widgets::glass(
        Node {
            height: Val::Px(48.0),
            padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            ..default()
        },
        theme::RADIUS_LG,
    ))
    .with_children(|bar| {
        // Brand: silver metal plate with dark lettering.
        bar.spawn((
            Node {
                padding: UiRect::axes(Val::Px(12.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(theme::RADIUS_MD)),
                ..default()
            },
            theme::metal(Metal::Silver),
            BorderColor::all(theme::METAL_EDGE),
        ))
        .with_children(|plate| {
            plate.spawn(widgets::label("CrewDesk", 16.0, theme::TEXT_ON_METAL));
        });
        bar.spawn(widgets::label("Bevy", 12.0, theme::TEXT_MUTED));
        bar.spawn((widgets::chip(), ConnectionChip))
            .with_children(|chip| {
                chip.spawn(widgets::dot(theme::connection_color("connecting")));
                chip.spawn(widgets::label("connecting", 12.0, theme::TEXT));
            });
        bar.spawn(Node {
            flex_grow: 1.0,
            ..default()
        });
        let cap = |en, zh| Caption { en, zh };
        button(bar, Action::NewTab, Metal::Accent, cap("+ Tab", "+ 分頁"));
        button(bar, Action::NewPane, Metal::Dark, cap("+ Pane", "+ 窗格"));
        button(
            bar,
            Action::Layout("tiled"),
            Metal::Dark,
            cap("Tile", "平鋪"),
        );
        button(
            bar,
            Action::ToggleAutofocus,
            Metal::Dark,
            cap("Autofocus", "自動聚焦"),
        );
        button(
            bar,
            Action::ToggleLanguage,
            Metal::Dark,
            cap("中/EN", "中/EN"),
        );
        button(bar, Action::About, Metal::Dark, cap("About", "關於"));
        button(
            bar,
            Action::QuitAll,
            Metal::Dark,
            cap("Quit all", "全部結束"),
        );
    });
}

fn section(parent: &mut ChildSpawnerCommands, caption: Caption) {
    parent.spawn((
        widgets::label(caption.en, 11.0, theme::TEXT_MUTED),
        caption,
        Node {
            margin: UiRect::top(Val::Px(6.0)),
            ..default()
        },
    ));
}

fn sidebar(body: &mut ChildSpawnerCommands) {
    body.spawn(widgets::glass(
        Node {
            width: Val::Px(240.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(12.0)),
            row_gap: Val::Px(6.0),
            overflow: Overflow::clip(),
            ..default()
        },
        theme::RADIUS_LG,
    ))
    .with_children(|side| {
        section(
            side,
            Caption {
                en: "AGENTS",
                zh: "代理",
            },
        );
        side.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
            AgentList,
        ));
        section(
            side,
            Caption {
                en: "RECENT SESSIONS",
                zh: "最近工作階段",
            },
        );
        side.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
            RecentList,
        ));
        button(
            side,
            Action::RefreshSessions,
            Metal::Dark,
            Caption {
                en: "Refresh",
                zh: "重新整理",
            },
        );
    });
}

/// Window camera (the snapshot test renders to an image instead).
pub fn camera(mut commands: Commands) {
    commands.spawn(Camera2d);
}

pub fn spawn(mut commands: Commands) {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(10.0)),
                row_gap: Val::Px(8.0),
                ..default()
            },
            theme::backdrop(),
        ))
        .with_children(|root| {
            glow(root, 0x3d8fd1, -10.0, -20.0, 720.0);
            glow(root, 0x8a5cf0, 60.0, 50.0, 640.0);
            titlebar(root);
            root.spawn((
                Node {
                    column_gap: Val::Px(6.0),
                    height: Val::Px(34.0),
                    align_items: AlignItems::Center,
                    ..default()
                },
                TabStrip,
            ));
            root.spawn(Node {
                flex_grow: 1.0,
                column_gap: Val::Px(8.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|body| {
                sidebar(body);
                body.spawn((
                    Node {
                        flex_grow: 1.0,
                        min_width: Val::Px(0.0),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    Workspace,
                ));
            });
            root.spawn(widgets::glass(
                Node {
                    height: Val::Px(28.0),
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(4.0)),
                    align_items: AlignItems::Center,
                    ..default()
                },
                theme::RADIUS_MD,
            ))
            .with_children(|bar| {
                bar.spawn((widgets::label("", 12.0, theme::TEXT_MUTED), StatusText));
            });
        });
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        GlobalZIndex(10),
        Overlay,
    ));
}
