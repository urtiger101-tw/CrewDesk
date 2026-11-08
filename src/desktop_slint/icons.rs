//! Regression guard for the chrome icons. Slint resolves one family per text element and
//! falls back only through the platform list, so an icon codepoint the chosen families do
//! not cover renders as a tofu box `▯`. These checks keep every icon inside the codepoints
//! that `Segoe UI Symbol` (and the CJK/legacy symbol blocks the other platforms ship) really
//! have, and keep the icon buttons using the symbol family.
#![cfg(test)]

use std::path::{Path, PathBuf};

/// Codepoint ranges that the Windows symbol families cover. Anything outside them needs a
/// different glyph, which is exactly the bug the user reported.
const COVERED: &[(u32, u32)] = &[
    (0x2000, 0x206f), // General Punctuation (… )
    (0x2190, 0x21ff), // Arrows (↻ ↺ ⏏ is not here; it is 0x23CF)
    (0x2200, 0x22ff), // Mathematical Operators
    (0x2300, 0x23ff), // Miscellaneous Technical (⏏ ⏻)
    (0x2460, 0x24ff), // Enclosed Alphanumerics (ⓘ)
    (0x25a0, 0x25ff), // Geometric Shapes (▥ ▤ ▦ ◎ ◧)
    (0x2600, 0x26ff), // Miscellaneous Symbols (☰)
    (0x2700, 0x27bf), // Dingbats (✕ ✓)
];

fn covered(c: char) -> bool {
    let c = c as u32;
    COVERED.iter().any(|(lo, hi)| (*lo..=*hi).contains(&c))
}

fn ui_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("ui")
}

fn slint_sources() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut stack = vec![ui_dir()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "slint") {
                out.push((
                    path.clone(),
                    std::fs::read_to_string(&path).unwrap_or_default(),
                ));
            }
        }
    }
    out.sort();
    out
}

/// Every icon button must use the symbol family, or its glyph is drawn with a family that
/// has no coverage for it.
#[test]
fn icon_buttons_use_the_symbol_family() {
    let sources = slint_sources();
    assert!(sources.len() > 5, "the UI sources were not found");
    let mut missing = Vec::new();
    for (path, text) in &sources {
        let lines: Vec<&str> = text.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            // A `MetalButton`/`Text` whose label is a single non-ASCII codepoint is an icon.
            let Some(label) = line.split_once("text: \"").map(|(_, rest)| rest) else {
                continue;
            };
            let Some(end) = label.find('"') else { continue };
            let value = &label[..end];
            let mut chars = value.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if c.is_ascii() {
                continue;
            }
            // The property may sit on any of the element's own lines.
            let block = lines[idx..(idx + 4).min(lines.len())].join("\n");
            if block.contains("icon: true") || block.contains("font-family: Theme.icon-font") {
                continue;
            }
            missing.push(format!("{}:{} {c:?}", path.display(), idx + 1));
        }
    }
    assert!(
        missing.is_empty(),
        "icon labels without the symbol family: {missing:?}"
    );
}

/// The glyphs the chrome uses must exist in the symbol block, so they are not tofu.
#[test]
fn chrome_icons_stay_inside_covered_blocks() {
    let mut outside = Vec::new();
    for (path, text) in slint_sources() {
        for (idx, line) in text.lines().enumerate() {
            let Some(label) = line.split_once("text: \"").map(|(_, rest)| rest) else {
                continue;
            };
            let Some(end) = label.find('"') else { continue };
            for c in label[..end].chars() {
                if !c.is_ascii() && !covered(c) {
                    outside.push(format!("{}:{} U+{:04X}", path.display(), idx + 1, c as u32));
                }
            }
        }
    }
    assert!(
        outside.is_empty(),
        "icons outside the symbol blocks would render as tofu: {outside:?}"
    );
}

/// Setting `icon: true` is useless unless `MetalButton` actually switches its label to the
/// symbol family. It once declared the property and ignored it, so every icon stayed tofu.
#[test]
fn metal_button_honours_the_icon_flag() {
    let src = std::fs::read_to_string(ui_dir().join("components").join("metal-button.slint"))
        .expect("metal-button.slint");
    assert!(
        src.contains("font-family: root.icon ? Theme.icon-font : Theme.ui-font"),
        "MetalButton must draw its label with Theme.icon-font when `icon` is set"
    );
}

/// Terminal cells with symbols the mono family lacks must be drawn in the symbol family.
#[test]
fn terminal_symbol_runs_use_the_symbol_family() {
    let src = std::fs::read_to_string(ui_dir().join("components").join("terminal-view.slint"))
        .expect("terminal-view.slint");
    assert!(
        src.contains("font-family: run.symbol ? Theme.icon-font : Theme.mono-font"),
        "TerminalView must switch symbol runs to Theme.icon-font"
    );
}

/// A dedicated icon family must exist in the theme, otherwise the icon buttons would again
/// fall back to a family without the glyphs.
#[test]
fn the_theme_declares_an_icon_family() {
    let theme = std::fs::read_to_string(ui_dir().join("theme.slint")).expect("theme.slint");
    assert!(
        theme.contains("icon-font"),
        "Theme must declare icon-font; without it every icon falls back to the UI family"
    );
}
