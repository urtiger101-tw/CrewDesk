//! Small bundle builders: glass panels, metal buttons, status chips and labels.
use super::actions::Action;
use super::theme::{self, Metal};
use bevy::prelude::*;
use bevy::text::{FontSize, FontSource};

pub fn ui_font(size: f32) -> TextFont {
    TextFont {
        font: FontSource::SansSerif,
        font_size: FontSize::Px(size),
        ..default()
    }
}

pub fn mono_font() -> TextFont {
    TextFont {
        font: FontSource::Monospace,
        font_size: FontSize::Px(theme::MONO_SIZE),
        ..default()
    }
}

pub fn label(text: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(text), ui_font(size), TextColor(color))
}

/// Frosted panel: translucent fill, hairline light edge, top sheen and a drop shadow.
pub fn glass(node: Node, radius: f32) -> impl Bundle {
    (
        Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(radius)),
            ..node
        },
        BackgroundColor(theme::GLASS_FILL),
        theme::glass_sheen(),
        BorderColor::all(theme::GLASS_EDGE),
        theme::shadow(),
    )
}

/// Brushed-metal pill button bound to an `Action`.
pub fn metal_button(action: Action, kind: Metal) -> impl Bundle {
    (
        Button,
        action,
        kind,
        Node {
            padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(theme::RADIUS_SM)),
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            ..default()
        },
        theme::metal(kind),
        BorderColor::all(theme::METAL_EDGE),
    )
}

pub fn button_text_color(kind: Metal) -> Color {
    match kind {
        Metal::Silver | Metal::Accent => theme::TEXT_ON_METAL,
        Metal::Dark | Metal::Hover => theme::TEXT,
    }
}

/// Small rounded dot in the given colour.
pub fn dot(color: Color) -> impl Bundle {
    (
        Node {
            width: Val::Px(8.0),
            height: Val::Px(8.0),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            ..default()
        },
        BackgroundColor(color),
    )
}

/// Status chip: glass capsule with a coloured dot and a label.
pub fn chip() -> impl Bundle {
    (
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(3.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(999.0)),
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            ..default()
        },
        BackgroundColor(theme::GLASS_FILL_STRONG),
        BorderColor::all(theme::GLASS_EDGE_SOFT),
    )
}
