//! CrewDesk's semantic mapping onto AcmeUI theme tokens. The dark workspace with glass
//! panels and metal chrome is expressed as an `acme_theme::Theme`, so every widget reads
//! semantic fields instead of literal colours.
use acme_core::Color;
use acme_theme::{ColorTokens, Theme, ThemeColor, ThemeMode};
use crate::desktop_protocol::PaneState;

const fn hex(rgb: u32) -> ThemeColor {
    ThemeColor {
        red: ((rgb >> 16) & 0xff) as f32 / 255.0,
        green: ((rgb >> 8) & 0xff) as f32 / 255.0,
        blue: (rgb & 0xff) as f32 / 255.0,
        alpha: 1.0,
    }
}

/// CrewDesk palette as AcmeUI semantic colour tokens.
pub fn colors() -> ColorTokens {
    let base = Theme::dark().colors;
    ColorTokens {
        background: hex(0x0a0f17),
        foreground: hex(0xe8edf5),
        surface: hex(0x141b27),
        surface_foreground: hex(0xe8edf5),
        primary: hex(0x3d8fd1),
        primary_foreground: hex(0x0b1018),
        secondary: hex(0x2b313c),
        secondary_foreground: hex(0xe8edf5),
        accent: hex(0x6cc4ff),
        accent_foreground: hex(0x0b1018),
        muted: hex(0x1b2330),
        muted_foreground: hex(0x9aa6b8),
        border: hex(0x2c3442),
        input: hex(0x0d131d),
        ring: hex(0x6cc4ff),
        success: hex(0x7ee2a8),
        warning: hex(0xffb45c),
        danger: hex(0xff6b7a),
        info: hex(0x6cc4ff),
        surface_elevated: hex(0x1d2532),
        surface_overlay: hex(0x1a2232),
        primary_hover: hex(0x4a9ee0),
        primary_pressed: hex(0x2f78b8),
        ghost_hover: hex(0x252e3c),
        ghost_pressed: hex(0x1a212c),
        ..base
    }
}

pub fn theme() -> Theme {
    Theme::from_colors(ThemeMode::Dark, colors(), Theme::dark().shadows)
}

/// Terminal body background (the glass pane interior).
pub fn terminal_bg(theme: &Theme) -> ThemeColor {
    theme.colors.input
}

/// Agent state colour: working/info, blocked/warning, done/success, idle/muted.
pub fn state_color(theme: &Theme, state: PaneState) -> ThemeColor {
    let c = &theme.colors;
    match state {
        PaneState::Working => c.info,
        PaneState::Blocked => c.warning,
        PaneState::Done => c.success,
        PaneState::Idle => c.muted_foreground,
        PaneState::Unknown => c.border,
    }
}

pub fn to_color(c: ThemeColor) -> Color {
    Color::rgba(c.red, c.green, c.blue, c.alpha)
}

pub fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::rgba(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crewdesk_theme_is_valid_and_readable() {
        let theme = theme();
        assert!(theme.validate().is_ok(), "{:?}", theme.validate());
        let ratio = theme.contrast(theme.colors.foreground, theme.colors.background);
        assert!(ratio >= 7.0, "foreground/background contrast {ratio}");
        let muted = theme.contrast(theme.colors.muted_foreground, theme.colors.surface);
        assert!(muted >= 4.5, "muted text contrast {muted}");
    }

    #[test]
    fn every_state_has_a_distinct_colour() {
        let theme = theme();
        let states = [
            PaneState::Working,
            PaneState::Blocked,
            PaneState::Done,
            PaneState::Idle,
        ];
        for (i, a) in states.iter().enumerate() {
            for b in &states[i + 1..] {
                assert_ne!(state_color(&theme, *a), state_color(&theme, *b));
            }
        }
    }
}
