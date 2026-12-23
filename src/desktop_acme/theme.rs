//! CrewDesk's semantic mapping onto AcmeUI theme tokens. Neutral workspace surfaces
//! and restrained focus accents are expressed as an `acme_theme::Theme`, so every widget reads
//! semantic fields instead of literal colours.
use crate::desktop_protocol::PaneState;
use acme_core::Color;
use acme_theme::{ColorTokens, RadiusTokens, Theme, ThemeColor, ThemeMode};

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
        background: hex(0x0b0d11),
        foreground: hex(0xe8edf5),
        surface: hex(0x111419),
        surface_foreground: hex(0xe8edf5),
        primary: hex(0x285f89),
        primary_foreground: hex(0xf4f7fb),
        secondary: hex(0x20242c),
        secondary_foreground: hex(0xe8edf5),
        accent: hex(0x6cc4ff),
        accent_foreground: hex(0x0b1018),
        selection_foreground: hex(0x0b1018),
        muted: hex(0x181c23),
        muted_foreground: hex(0xa7afbd),
        border: hex(0x252a33),
        input: hex(0x0c0f14),
        ring: hex(0x6cc4ff),
        success: hex(0x7ee2a8),
        warning: hex(0xffb45c),
        danger: hex(0xff6b7a),
        info: hex(0x6cc4ff),
        surface_elevated: hex(0x1c2129),
        surface_overlay: hex(0x1a1f27),
        primary_hover: hex(0x306c96),
        primary_pressed: hex(0x224e70),
        ghost_hover: hex(0x242a34),
        ghost_pressed: hex(0x1b2028),
        ..base
    }
}

pub fn theme() -> Theme {
    theme_for(ThemeMode::Dark)
}

pub fn theme_for(mode: ThemeMode) -> Theme {
    let base = if mode == ThemeMode::Light {
        Theme::light()
    } else {
        Theme::dark()
    };
    let colors = if mode == ThemeMode::Light {
        ColorTokens {
            muted_foreground: hex(0x596274),
            primary_hover: hex(0x1d4ed8),
            primary_pressed: hex(0x1e40af),
            accent: hex(0x1e66a5),
            accent_foreground: hex(0xffffff),
            selection_foreground: hex(0xffffff),
            info: hex(0x1e66a5),
            success: hex(0x1d6b45),
            warning: hex(0x8a530a),
            danger: hex(0xb42338),
            ..base.colors
        }
    } else {
        colors()
    };
    Theme {
        radii: RadiusTokens {
            sm: 6.0,
            md: 10.0,
            lg: 14.0,
            xl: 18.0,
            ..base.radii
        },
        ..Theme::from_colors(mode, colors, base.shadows)
    }
}

/// Terminal body background (the glass pane interior).
pub fn terminal_bg(theme: &Theme) -> ThemeColor {
    theme.colors.input
}

/// Stable identity accent, independent of the agent's current working state.
pub fn agent_color(theme: &Theme, name: Option<&str>) -> ThemeColor {
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return theme.colors.muted_foreground;
    };
    let name = name.to_ascii_lowercase();
    let index = match name.as_str() {
        "codex" => 0,
        "claude" => 1,
        "agy" | "antigravity" => 2,
        "sigma" => 3,
        "gemini" => 4,
        "opencode" => 5,
        _ => {
            name.bytes().fold(0usize, |hash, b| {
                hash.wrapping_mul(31).wrapping_add(usize::from(b))
            }) % 6
        }
    };
    let palette = if theme.mode == ThemeMode::Light {
        [0x176495, 0x954219, 0x6e42ac, 0x126b55, 0x9c315f, 0x725b08]
    } else {
        [0x7cc9ff, 0xffb580, 0xc4a0ff, 0x70dcb6, 0xff9cc5, 0xe6ce77]
    };
    hex(palette[index])
}

/// Agent state colour: working/info, blocked/warning, done/success, idle/muted.
pub fn state_color(theme: &Theme, state: PaneState) -> ThemeColor {
    let c = &theme.colors;
    match state {
        PaneState::Working => c.info,
        PaneState::Blocked => c.warning,
        PaneState::Done => c.success,
        PaneState::Idle => c.muted_foreground,
        PaneState::Unknown => c.muted_foreground,
    }
}

/// Working animation is repainted by the host's existing working-only clock.
pub fn state_glyph(state: PaneState) -> &'static str {
    match state {
        PaneState::Working => ["◐", "◓", "◑", "◒"][spin_phase() % 4],
        PaneState::Blocked => "!",
        PaneState::Done => "●",
        PaneState::Idle => "○",
        PaneState::Unknown => "?",
    }
}

#[cfg(test)]
thread_local! {
    /// A test's fixed working phase, so frames do not depend on the wall clock.
    pub(super) static PINNED_PHASE: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// The working glyph advances once a second.
fn spin_phase() -> usize {
    #[cfg(test)]
    if let Some(phase) = PINNED_PHASE.with(std::cell::Cell::get) {
        return phase;
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    (seconds % 4) as usize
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
    fn agent_identity_accents_are_distinct_and_readable_in_both_themes() {
        let names = ["codex", "claude", "agy", "sigma", "gemini", "opencode"];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let theme = theme_for(mode);
            for (i, name) in names.iter().enumerate() {
                let color = agent_color(&theme, Some(name));
                for background in [theme.colors.surface, theme.colors.ghost_hover] {
                    assert!(theme.contrast(color, background) >= 4.5, "{mode:?} {name}");
                }
                for other in &names[i + 1..] {
                    assert_ne!(color, agent_color(&theme, Some(other)));
                }
            }
            assert_eq!(
                agent_color(&theme, Some("Codex")),
                agent_color(&theme, Some("codex"))
            );
            assert_eq!(
                agent_color(&theme, Some("antigravity")),
                agent_color(&theme, Some("agy"))
            );
        }
    }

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
    fn dark_and_light_chrome_text_keeps_aa_contrast() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let theme = theme_for(mode);
            let c = theme.colors;
            assert!(theme.validate().is_ok());
            for (ink, surface) in [
                (c.foreground, c.background),
                (c.surface_foreground, c.surface),
                (c.muted_foreground, c.surface),
                (c.muted_foreground, c.muted),
                (c.muted_foreground, c.surface_elevated),
                (c.primary_foreground, c.primary),
                (c.primary_foreground, c.primary_hover),
                (c.primary_foreground, c.primary_pressed),
                (c.secondary_foreground, c.secondary),
                (c.foreground, c.ghost_hover),
                (c.foreground, c.ghost_pressed),
                (c.warning, c.surface),
                (state_color(&theme, PaneState::Unknown), c.surface),
            ] {
                let ratio = theme.contrast(ink, surface);
                assert!(ratio >= 4.5, "{mode:?}: contrast {ratio}");
            }
        }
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
