//! Map platform key events to terminal keys. Printable text without Ctrl/Alt is left to
//! the IME path (`App::text`), so composition and commits follow the platform IME.
use crate::desktop_protocol::{KeyModifiers, TerminalKey};

/// A key identity, independent of the windowing toolkit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyInput<'a> {
    /// The key produced this text (a letter, a digit, or a control character).
    Text(&'a str),
    /// A key without text: arrows, F-keys, Home/End, Insert, …
    Named(TerminalKey),
}

pub struct KeyEvent<'a> {
    pub key: KeyInput<'a>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Control characters some platforms deliver as key text.
fn control(c: char, shift: bool) -> Option<TerminalKey> {
    Some(match c {
        '\n' | '\r' => TerminalKey::Enter,
        '\t' if shift => TerminalKey::BackTab,
        '\t' => TerminalKey::Tab,
        '\u{8}' => TerminalKey::Backspace,
        '\u{1b}' => TerminalKey::Escape,
        '\u{7f}' => TerminalKey::Delete,
        _ => return None,
    })
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Clipboard shortcuts the shell handles itself instead of sending them to the PTY.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    /// Ctrl+Shift+C: copy the selection; never reaches the PTY.
    Copy,
    /// Ctrl+C: copy when text is selected, otherwise it stays an interrupt.
    CopyOrInterrupt,
    /// Ctrl+V, Ctrl+Shift+V and Shift+Insert: paste an image path or text.
    Paste,
}

pub fn clip(event: &KeyEvent<'_>) -> Option<Clip> {
    if event.alt {
        return None;
    }
    let c = match event.key {
        KeyInput::Named(TerminalKey::Insert) if event.shift && !event.ctrl => {
            return Some(Clip::Paste);
        }
        KeyInput::Named(_) => return None,
        KeyInput::Text(text) => single(text)?,
    };
    if !event.ctrl {
        return None;
    }
    match c.to_ascii_lowercase() {
        'c' if event.shift => Some(Clip::Copy),
        'c' => Some(Clip::CopyOrInterrupt),
        'v' => Some(Clip::Paste),
        _ => None,
    }
}

/// `None` means "not a terminal chord": let the IME text path take it.
pub fn map(event: &KeyEvent<'_>) -> Option<(TerminalKey, KeyModifiers)> {
    let modifiers = KeyModifiers {
        shift: event.shift,
        alt: event.alt,
        control: event.ctrl,
    };
    let c = match event.key {
        KeyInput::Named(TerminalKey::Tab) if event.shift => {
            return Some((TerminalKey::BackTab, modifiers));
        }
        KeyInput::Named(key) => return Some((key, modifiers)),
        KeyInput::Text(text) => single(text)?,
    };
    if let Some(key) = control(c, event.shift) {
        return Some((key, modifiers));
    }
    // Ctrl+V and Ctrl+Shift+V are clipboard chords (see [`clip`]), never PTY input.
    if event.ctrl && !event.alt && c.eq_ignore_ascii_case(&'v') {
        return None;
    }
    if (event.ctrl || event.alt) && !c.is_control() {
        return Some((TerminalKey::Character(c), modifiers));
    }
    None
}

/// A single control character arriving as committed text is a key, not text to paste.
pub fn control_key(text: &str) -> Option<TerminalKey> {
    single(text).and_then(|c| control(c, false))
}

fn shifted_char(c: char) -> char {
    match c {
        '`' => '~',
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        _ => c.to_uppercase().next().unwrap_or(c),
    }
}

/// Recover printable key text when the platform event lost `text` (for example on Windows
/// when `winit` processes `WM_KEYDOWN` while another keyboard message is already queued
/// ahead of `WM_CHAR`, leaving `text: None` while `key_without_modifiers` still provides
/// `character`).
///
/// Returns `None` for empty strings, control characters, or IME-handled keys (`VK_PROCESSKEY`
/// maps to `NamedKey::Process`, which has `character: None`).
pub fn fallback_text(text: Option<&str>, character: Option<&str>, shift: bool) -> Option<String> {
    if let Some(t) = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
        return Some(t.to_owned());
    }
    let raw = character.filter(|c| !c.is_empty() && !c.chars().any(char::is_control))?;
    if shift {
        Some(raw.chars().map(shifted_char).collect())
    } else {
        Some(raw.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A missing platform text event can be recovered without stealing
        /// committed text or promoting a control character (e8a885d).
        #[test]
        fn prop_desktop_keyboard_recovers_printable_missing_text(
            raw in "[a-z]{1,7}",
            committed in "[A-Z字]{1,7}",
            shift in any::<bool>(),
        ) {
            let expected = if shift { raw.to_uppercase() } else { raw.clone() };
            prop_assert_eq!(fallback_text(None, Some(&raw), shift), Some(expected));
            prop_assert_eq!(fallback_text(Some(&committed), Some(&raw), shift), Some(committed));
            prop_assert_eq!(fallback_text(None, Some("\u{1b}"), shift), None);
        }
    }

    fn ev(
        key: KeyInput<'_>,
        ctrl: bool,
        alt: bool,
        shift: bool,
    ) -> Option<(TerminalKey, KeyModifiers)> {
        map(&KeyEvent {
            key,
            ctrl,
            alt,
            shift,
        })
    }

    fn text(t: &str, ctrl: bool, alt: bool, shift: bool) -> Option<(TerminalKey, KeyModifiers)> {
        ev(KeyInput::Text(t), ctrl, alt, shift)
    }

    #[test]
    fn special_keys_and_chords() {
        assert_eq!(
            text("\n", false, false, false).unwrap().0,
            TerminalKey::Enter
        );
        assert_eq!(
            text("\t", false, false, true).unwrap().0,
            TerminalKey::BackTab
        );
        let up = ev(KeyInput::Named(TerminalKey::Up), false, false, false);
        assert_eq!(up.unwrap().0, TerminalKey::Up);
        let f5 = ev(
            KeyInput::Named(TerminalKey::Function(5)),
            false,
            false,
            false,
        );
        assert_eq!(f5.unwrap().0, TerminalKey::Function(5));
        let backtab = ev(KeyInput::Named(TerminalKey::Tab), false, false, true);
        assert_eq!(backtab.unwrap().0, TerminalKey::BackTab);
        let (key, m) = text("c", true, false, false).unwrap();
        assert_eq!(key, TerminalKey::Character('c'));
        assert!(m.control);
        let (key, m) = text("x", false, true, false).unwrap();
        assert_eq!(key, TerminalKey::Character('x'));
        assert!(m.alt);
    }

    #[test]
    fn clipboard_chords() {
        let k = |key: KeyInput<'_>, ctrl, shift| {
            clip(&KeyEvent {
                key,
                ctrl,
                alt: false,
                shift,
            })
        };
        let t = KeyInput::Text;
        assert_eq!(k(t("c"), true, false), Some(Clip::CopyOrInterrupt));
        assert_eq!(k(t("C"), true, true), Some(Clip::Copy));
        assert_eq!(k(t("v"), true, false), Some(Clip::Paste));
        assert_eq!(k(t("V"), true, true), Some(Clip::Paste));
        let insert = KeyInput::Named(TerminalKey::Insert);
        assert_eq!(k(insert, false, true), Some(Clip::Paste));
        assert_eq!(k(insert, false, false), None);
        assert_eq!(k(t("c"), false, false), None);
        assert_eq!(k(t("x"), true, false), None);
    }

    #[test]
    fn plain_text_and_paste_go_to_the_ime_path() {
        assert!(text("a", false, false, false).is_none());
        assert!(text("注", false, false, false).is_none());
        assert!(text("v", true, false, false).is_none());
        assert!(text("", true, false, false).is_none());
        assert!(text("ab", true, false, false).is_none());
    }

    #[test]
    fn committed_control_characters_are_keys() {
        assert_eq!(control_key("\t"), Some(TerminalKey::Tab));
        assert_eq!(control_key("\u{1b}"), Some(TerminalKey::Escape));
        assert_eq!(control_key("a"), None);
        assert_eq!(control_key("注音"), None);
    }

    #[test]
    fn fallback_text_recovers_missing_winit_text_without_leaking_ime_or_controls() {
        assert_eq!(
            fallback_text(Some("a"), Some("a"), false).as_deref(),
            Some("a")
        );
        assert_eq!(
            fallback_text(Some("A"), Some("a"), true).as_deref(),
            Some("A")
        );
        // When winit drops `text` (`None`) on Windows because `WM_KEYUP` or the next
        // `WM_KEYDOWN` raced ahead of `WM_CHAR`, `character` recovers the keystroke.
        assert_eq!(fallback_text(None, Some("a"), false).as_deref(), Some("a"));
        assert_eq!(fallback_text(None, Some("a"), true).as_deref(), Some("A"));
        assert_eq!(fallback_text(None, Some("1"), true).as_deref(), Some("!"));
        assert_eq!(fallback_text(None, Some("-"), true).as_deref(), Some("_"));
        assert_eq!(fallback_text(None, Some(" "), true).as_deref(), Some(" "));
        // IME `VK_PROCESSKEY` / modifier keys have `character: None`, and control chars are ignored.
        assert_eq!(fallback_text(None, None, false), None);
        assert_eq!(fallback_text(Some("\r"), Some("\r"), false), None);
        assert_eq!(fallback_text(Some(""), None, false), None);
    }
}
