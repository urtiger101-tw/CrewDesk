//! Shared native workbench colors, typography and installed-font fallbacks.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, TextStyle};

pub(crate) const FONT_SEMIBOLD: &str = "crewdesk-semibold";
pub(crate) const FONT_ICONS: &str = "crewdesk-icons";

/// Opaque surfaces increase in elevation from terminal through selected chrome.
/// All three text colors remain readable on every surface, including small captions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DesktopTokens {
    pub(crate) bg0: Color32,
    pub(crate) bg1: Color32,
    pub(crate) bg2: Color32,
    pub(crate) bg3: Color32,
    pub(crate) border: Color32,
    pub(crate) text: Color32,
    pub(crate) text2: Color32,
    pub(crate) muted: Color32,
    pub(crate) accent: Color32,
}

impl DesktopTokens {
    /// Keep the Studio/Aurora family while separating readable chrome from VT colors.
    pub(crate) fn resolve(theme: &crate::theme::Theme, light: bool) -> Self {
        let mut tokens = if light {
            Self {
                bg0: Color32::from_rgb(0xff, 0xff, 0xff),
                bg1: Color32::from_rgb(0xf5, 0xf6, 0xf8),
                bg2: Color32::from_rgb(0xec, 0xee, 0xf2),
                bg3: Color32::from_rgb(0xe1, 0xe5, 0xeb),
                border: Color32::from_rgb(0xd5, 0xd9, 0xe0),
                text: Color32::from_rgb(0x1f, 0x29, 0x37),
                text2: Color32::from_rgb(0x4b, 0x55, 0x63),
                muted: Color32::from_rgb(0x56, 0x61, 0x71),
                accent: Color32::from_rgb(0x0e, 0x74, 0x90),
            }
        } else {
            Self {
                bg0: Color32::from_rgb(0x11, 0x13, 0x17),
                bg1: Color32::from_rgb(0x16, 0x19, 0x1e),
                bg2: Color32::from_rgb(0x1d, 0x21, 0x28),
                bg3: Color32::from_rgb(0x25, 0x2a, 0x34),
                border: Color32::from_rgb(0x2a, 0x2f, 0x3a),
                text: Color32::from_rgb(0xe6, 0xe8, 0xec),
                text2: Color32::from_rgb(0xa3, 0xa9, 0xb5),
                muted: Color32::from_rgb(0x8f, 0x98, 0xa5),
                accent: Color32::from_rgb(0x8a, 0xb4, 0xf8),
            }
        };
        let accent = if theme.mono {
            tokens.text2
        } else {
            theme_color(theme.accent, tokens.accent)
        };
        if [tokens.bg0, tokens.bg1, tokens.bg2, tokens.bg3]
            .into_iter()
            .all(|surface| contrast_ratio(accent, surface) >= 3.0)
        {
            tokens.accent = accent;
        }
        tokens
    }
}

/// Install the theme at startup or on a theme transition; native caption is caller-owned.
pub(crate) fn apply_style(ctx: &egui::Context, tokens: &DesktopTokens) {
    let dark = tokens.bg0.r() < tokens.text.r();
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let mut style = (*ctx.style()).clone();
    style.text_styles.extend([
        (
            TextStyle::Heading,
            FontId::new(11.5, FontFamily::Name(FONT_SEMIBOLD.into())),
        ),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Monospace, FontId::monospace(14.5)),
    ]);
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.window_margin = egui::Margin::same(8);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.indent = 16.0;
    style.spacing.interact_size.y = 28.0;
    style.spacing.icon_spacing = 8.0;
    style.animation_time = 0.0;
    style.scroll_animation = egui::style::ScrollAnimation::none();
    style.compact_menu_style = true;

    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(tokens.text);
    visuals.weak_text_color = Some(tokens.text2);
    visuals.panel_fill = tokens.bg1;
    visuals.window_fill = tokens.bg1;
    visuals.extreme_bg_color = tokens.bg0;
    visuals.text_edit_bg_color = Some(tokens.bg0);
    visuals.code_bg_color = tokens.bg2;
    visuals.faint_bg_color = tokens.bg2;
    // Readable selected text stays on a raised surface; accent marks focus/selection edges.
    visuals.selection.bg_fill = tokens.bg3;
    visuals.selection.stroke = Stroke::new(1.0, tokens.text);
    visuals.hyperlink_color = tokens.text2;
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0, tokens.border);
    visuals.window_shadow = egui::epaint::Shadow::NONE;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;
    visuals.text_cursor.stroke = Stroke::new(1.0, tokens.accent);
    visuals.warn_fg_color = if dark {
        Color32::from_rgb(0xe8, 0xd2, 0x7a)
    } else {
        Color32::from_rgb(0x8a, 0x4b, 0x08)
    };
    visuals.error_fg_color = if dark {
        Color32::from_rgb(0xf2, 0xa7, 0xc3)
    } else {
        Color32::from_rgb(0xb9, 0x1c, 0x1c)
    };
    for (widget, fill, stroke) in [
        (
            &mut visuals.widgets.noninteractive,
            tokens.bg1,
            Stroke::new(1.0, tokens.border),
        ),
        (&mut visuals.widgets.inactive, tokens.bg1, Stroke::NONE),
        (
            &mut visuals.widgets.hovered,
            tokens.bg2,
            Stroke::new(1.0, tokens.border),
        ),
        (
            &mut visuals.widgets.active,
            tokens.bg3,
            Stroke::new(1.0, tokens.accent),
        ),
        (
            &mut visuals.widgets.open,
            tokens.bg3,
            Stroke::new(1.0, tokens.border),
        ),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = stroke;
        widget.fg_stroke = Stroke::new(1.0, tokens.text);
        widget.corner_radius = egui::CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    style.visuals = visuals;
    ctx.set_style(style);
}

/// Read installed faces once; no font files are copied or registered with Windows.
/// The return value gates MDL2 private-use glyphs in the caller.
pub(crate) fn install_fonts(ctx: &egui::Context) -> bool {
    let mut fonts = egui::FontDefinitions::default();
    let mut directories = vec![
        std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("Fonts"),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        directories.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }
    for (name, filenames, index) in [
        ("crewdesk-segoe-ui", &["segoeui.ttf"][..], 0),
        (
            "crewdesk-segoe-semibold",
            &["seguisb.ttf", "segoeuisb.ttf"][..],
            0,
        ),
        // The installed collection's second face is Microsoft JhengHei UI.
        ("crewdesk-jhenghei-ui", &["msjh.ttc"][..], 1),
        (
            "crewdesk-cascadia-mono",
            &["CascadiaMono.ttf", "CascadiaMono-Regular.ttf"][..],
            0,
        ),
        ("crewdesk-consolas", &["consola.ttf"][..], 0),
        ("crewdesk-mdl2", &["segmdl2.ttf"][..], 0),
    ] {
        let font = filenames.iter().find_map(|filename| {
            directories
                .iter()
                .find_map(|directory| read_installed_font(&directory.join(filename), index))
        });
        if let Some(font) = font {
            fonts.font_data.insert(name.into(), Arc::new(font));
        }
    }
    configure_font_families(&mut fonts);
    let icons_available = fonts.font_data.contains_key("crewdesk-mdl2");
    ctx.set_fonts(fonts);
    icons_available
}

fn read_installed_font(path: &Path, index: u32) -> Option<egui::FontData> {
    const MAX_FONT_BYTES: u64 = 32 * 1024 * 1024;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FONT_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_FONT_BYTES as usize {
        return None;
    }
    Some(egui::FontData {
        index,
        ..egui::FontData::from_owned(bytes)
    })
}

fn configure_font_families(fonts: &mut egui::FontDefinitions) {
    for (family, preferred) in [
        (
            FontFamily::Proportional,
            &["crewdesk-segoe-ui", "crewdesk-jhenghei-ui"][..],
        ),
        (
            FontFamily::Monospace,
            &[
                "crewdesk-cascadia-mono",
                "crewdesk-consolas",
                "crewdesk-jhenghei-ui",
            ][..],
        ),
    ] {
        let mut names: Vec<String> = preferred
            .iter()
            .filter(|name| fonts.font_data.contains_key(**name))
            .map(|name| (*name).into())
            .collect();
        names.extend(fonts.families.remove(&family).unwrap_or_default());
        fonts.families.insert(family, names);
    }
    let proportional = fonts.families[&FontFamily::Proportional].clone();
    for (family, preferred) in [
        (FONT_SEMIBOLD, "crewdesk-segoe-semibold"),
        (FONT_ICONS, "crewdesk-mdl2"),
    ] {
        let mut names = proportional.clone();
        if fonts.font_data.contains_key(preferred) {
            names.insert(0, preferred.into());
        }
        // Named families remain valid when optional installed faces are unavailable.
        fonts
            .families
            .insert(FontFamily::Name(family.into()), names);
    }
}

fn theme_color(color: crossterm::style::Color, fallback: Color32) -> Color32 {
    use crossterm::style::Color;
    let index = match color {
        Color::Reset => return fallback,
        Color::Rgb { r, g, b } => return Color32::from_rgb(r, g, b),
        Color::AnsiValue(index) => index,
        Color::Black => 0,
        Color::DarkRed => 1,
        Color::DarkGreen => 2,
        Color::DarkYellow => 3,
        Color::DarkBlue => 4,
        Color::DarkMagenta => 5,
        Color::DarkCyan => 6,
        Color::Grey => 7,
        Color::DarkGrey => 8,
        Color::Red => 9,
        Color::Green => 10,
        Color::Yellow => 11,
        Color::Blue => 12,
        Color::Magenta => 13,
        Color::Cyan => 14,
        Color::White => 15,
    };
    let [r, g, b] = match index {
        0..=15 => [
            [0, 0, 0],
            [128, 0, 0],
            [0, 128, 0],
            [128, 128, 0],
            [0, 0, 128],
            [128, 0, 128],
            [0, 128, 128],
            [192, 192, 192],
            [128, 128, 128],
            [255, 0, 0],
            [0, 255, 0],
            [255, 255, 0],
            [0, 0, 255],
            [255, 0, 255],
            [0, 255, 255],
            [255, 255, 255],
        ][usize::from(index)],
        16..=231 => {
            const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let n = usize::from(index - 16);
            [CUBE[n / 36], CUBE[(n / 6) % 6], CUBE[n % 6]]
        }
        232..=255 => [8 + (index - 232) * 10; 3],
    };
    Color32::from_rgb(r, g, b)
}

/// WCAG relative luminance for the opaque token colors and resolved theme accent.
fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let luminance = |color: Color32| {
        let linear = |channel: u8| {
            let channel = f64::from(channel) / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    };
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_themes_keep_small_text_and_decoration_readable_on_every_surface() {
        for preset in ["studio", "aurora", "light", "mono", "terminal"] {
            let theme = crate::theme::Theme::resolve(
                &crate::theme::ThemeCfg {
                    preset: preset.into(),
                    ..Default::default()
                },
                &crate::theme::ClientEnv::default(),
            );
            for light in [false, true] {
                let tokens = DesktopTokens::resolve(&theme, light);
                for surface in [tokens.bg0, tokens.bg1, tokens.bg2, tokens.bg3] {
                    assert_eq!(surface.a(), 255);
                    for text in [tokens.text, tokens.text2, tokens.muted] {
                        let ratio = contrast_ratio(text, surface);
                        assert!(ratio >= 4.5, "{preset} light={light}: {text:?} {ratio}");
                    }
                    assert!(contrast_ratio(tokens.muted, surface) >= 3.0);
                    assert!(contrast_ratio(tokens.accent, surface) >= 3.0);
                }
            }
        }
    }

    #[test]
    fn configured_accent_is_preserved_or_replaced_by_a_visible_focus_color() {
        let mut theme = crate::theme::Theme::terminal();
        theme.accent = crossterm::style::Color::Rgb {
            r: 0x8a,
            g: 0xb4,
            b: 0xf8,
        };
        assert_eq!(
            DesktopTokens::resolve(&theme, false).accent,
            Color32::from_rgb(0x8a, 0xb4, 0xf8)
        );
        for light in [false, true] {
            let tokens = DesktopTokens::resolve(&theme, light);
            theme.accent = crossterm::style::Color::Rgb {
                r: tokens.bg1.r(),
                g: tokens.bg1.g(),
                b: tokens.bg1.b(),
            };
            let adjusted = DesktopTokens::resolve(&theme, light);
            assert_ne!(adjusted.accent, tokens.bg1);
            assert!(contrast_ratio(adjusted.accent, adjusted.bg1) >= 3.0);
        }
        theme.mono = true;
        let tokens = DesktopTokens::resolve(&theme, false);
        assert_eq!(tokens.accent, tokens.text2);
    }

    #[test]
    fn shared_style_uses_readable_opaque_surfaces_in_both_themes() {
        let ctx = egui::Context::default();
        for light in [false, true] {
            let tokens = DesktopTokens::resolve(&crate::theme::Theme::terminal(), light);
            apply_style(&ctx, &tokens);
            let style = ctx.style();
            let visuals = &style.visuals;
            assert_eq!(visuals.dark_mode, !light);
            assert_eq!(visuals.override_text_color, Some(tokens.text));
            assert_eq!(visuals.weak_text_color, Some(tokens.text2));
            assert_eq!(visuals.selection.bg_fill, tokens.bg3);
            assert!(
                contrast_ratio(visuals.selection.stroke.color, visuals.selection.bg_fill) >= 4.5
            );
            for widget in [
                visuals.widgets.noninteractive,
                visuals.widgets.inactive,
                visuals.widgets.hovered,
                visuals.widgets.active,
                visuals.widgets.open,
            ] {
                assert_eq!(widget.bg_fill.a(), 255);
                assert!(contrast_ratio(widget.fg_stroke.color, widget.bg_fill) >= 4.5);
                assert_eq!(widget.expansion, 0.0);
            }
            for surface in [
                visuals.window_fill,
                visuals.panel_fill,
                visuals.code_bg_color,
            ] {
                for foreground in [
                    visuals.weak_text_color(),
                    visuals.hyperlink_color,
                    visuals.warn_fg_color,
                    visuals.error_fg_color,
                ] {
                    assert!(contrast_ratio(foreground, surface) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn installed_font_priority_retains_builtins_and_valid_named_fallbacks() {
        let mut fonts = egui::FontDefinitions::default();
        let builtin_proportional = fonts.families[&FontFamily::Proportional].clone();
        let builtin_mono = fonts.families[&FontFamily::Monospace].clone();
        for name in [
            "crewdesk-segoe-ui",
            "crewdesk-segoe-semibold",
            "crewdesk-jhenghei-ui",
            "crewdesk-cascadia-mono",
            "crewdesk-consolas",
            "crewdesk-mdl2",
        ] {
            fonts
                .font_data
                .insert(name.into(), Arc::new(egui::FontData::from_static(&[])));
        }
        configure_font_families(&mut fonts);
        let proportional = &fonts.families[&FontFamily::Proportional];
        assert_eq!(
            &proportional[..2],
            ["crewdesk-segoe-ui", "crewdesk-jhenghei-ui"]
        );
        assert_eq!(&proportional[2..], builtin_proportional);
        let mono = &fonts.families[&FontFamily::Monospace];
        assert_eq!(
            &mono[..3],
            [
                "crewdesk-cascadia-mono",
                "crewdesk-consolas",
                "crewdesk-jhenghei-ui"
            ]
        );
        assert_eq!(&mono[3..], builtin_mono);
        assert_eq!(
            fonts.families[&FontFamily::Name(FONT_SEMIBOLD.into())][0],
            "crewdesk-segoe-semibold"
        );
        assert_eq!(
            fonts.families[&FontFamily::Name(FONT_ICONS.into())][0],
            "crewdesk-mdl2"
        );

        let mut fallback = egui::FontDefinitions::default();
        configure_font_families(&mut fallback);
        for family in [FONT_SEMIBOLD, FONT_ICONS] {
            assert_eq!(
                fallback.families[&FontFamily::Name(family.into())],
                builtin_proportional
            );
        }
    }
}
