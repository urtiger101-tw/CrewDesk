//! Glass + brushed-metal palette, a sibling of `ui/theme.slint`.
use bevy::prelude::*;

pub const fn hex(rgb: u32, alpha: u8) -> Color {
    Color::srgba_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha)
}

pub const TEXT: Color = hex(0xe8edf5, 0xff);
pub const TEXT_MUTED: Color = hex(0x9aa6b8, 0xff);
pub const TEXT_ON_METAL: Color = hex(0x121722, 0xff);
pub const ACCENT: Color = hex(0x6cc4ff, 0xff);
pub const DANGER: Color = hex(0xff6b7a, 0xff);
// Bevy blends in linear space, so a white 6% wash reads far brighter than in Slint;
// glass is a dark blue tint instead, with the light edge and sheen on top.
pub const GLASS_FILL: Color = hex(0x1a2436, 0xa8);
pub const GLASS_FILL_STRONG: Color = hex(0x2a3650, 0xc0);
pub const GLASS_EDGE: Color = hex(0xffffff, 0x1c);
pub const GLASS_EDGE_SOFT: Color = hex(0xffffff, 0x14);
pub const METAL_EDGE: Color = hex(0xffffff, 0x40);
pub const TERMINAL_BG: Color = hex(0x0d131d, 0xe6);

pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_LG: f32 = 16.0;

/// Terminal cell metrics in logical pixels for the monospace face at `MONO_SIZE`.
pub const MONO_SIZE: f32 = 14.0;
pub const CELL_W: f32 = 8.4;
pub const CELL_H: f32 = 18.0;
pub const PANE_HEADER: f32 = 26.0;

pub fn state_color(state: &str) -> Color {
    match state {
        "working" => hex(0x6cc4ff, 0xff),
        "blocked" => hex(0xffb45c, 0xff),
        "done" => hex(0x7ee2a8, 0xff),
        "idle" => hex(0x8b95a7, 0xff),
        _ => hex(0x5d6677, 0xff),
    }
}

pub fn connection_color(name: &str) -> Color {
    match name {
        "connected" => hex(0x7ee2a8, 0xff),
        "connecting" => hex(0xffb45c, 0xff),
        _ => DANGER,
    }
}

fn stops(colors: &[(u32, u8, f32)]) -> Vec<ColorStop> {
    colors
        .iter()
        .map(|&(rgb, a, pct)| ColorStop::new(hex(rgb, a), Val::Percent(pct)))
        .collect()
}

fn linear(angle: f32, colors: &[(u32, u8, f32)]) -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::new(angle, stops(colors)))
}

/// Deep navy backdrop (160deg in CSS terms).
pub fn backdrop() -> BackgroundGradient {
    linear(
        160f32.to_radians(),
        &[
            (0x0a0f17, 0xff, 0.0),
            (0x121a27, 0xff, 55.0),
            (0x1a2232, 0xff, 100.0),
        ],
    )
}

/// Top-lit sheen laid over glass panels.
pub fn glass_sheen() -> BackgroundGradient {
    linear(
        LinearGradient::TO_BOTTOM,
        &[
            (0xffffff, 0x0a, 0.0),
            (0xffffff, 0x02, 38.0),
            (0xffffff, 0x00, 100.0),
        ],
    )
}

/// Brushed metal with the hard mid-line highlight break.
pub fn metal(kind: Metal) -> BackgroundGradient {
    let c = match kind {
        Metal::Dark => [0x4a5262, 0x2b313c, 0x232832, 0x3a4150],
        Metal::Hover => [0x5a6476, 0x353d4b, 0x2c323e, 0x485164],
        Metal::Accent => [0x8fd3ff, 0x3d8fd1, 0x2f78b8, 0x6bb8f0],
        Metal::Silver => [0xd9dee6, 0x9aa3b0, 0x7b8493, 0xb9c0ca],
    };
    linear(
        LinearGradient::TO_BOTTOM,
        &[
            (c[0], 0xff, 0.0),
            (c[1], 0xff, 48.0),
            (c[2], 0xff, 52.0),
            (c[3], 0xff, 100.0),
        ],
    )
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metal {
    Dark,
    Hover,
    Accent,
    Silver,
}

/// Soft ambient glow blob behind the glass (radial falloff).
pub fn glow(rgb: u32) -> BackgroundGradient {
    BackgroundGradient::from(RadialGradient {
        stops: stops(&[(rgb, 0x38, 0.0), (rgb, 0x00, 100.0)]),
        ..default()
    })
}

pub fn shadow() -> BoxShadow {
    BoxShadow(vec![ShadowStyle {
        color: hex(0x000000, 0x66),
        x_offset: Val::Px(0.0),
        y_offset: Val::Px(8.0),
        spread_radius: Val::Px(0.0),
        blur_radius: Val::Px(24.0),
    }])
}

pub fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::srgb_u8(r, g, b)
}
