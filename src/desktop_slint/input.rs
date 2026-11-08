//! Map Slint key events to terminal keys. Printable text without Ctrl/Alt is left to
//! the hidden IME `TextInput`, so composition and commits follow the platform IME.
use crate::desktop_protocol::{KeyModifiers, TerminalKey};
use slint::platform::Key;

pub struct KeyEvent<'a> {
    pub text: &'a str,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

fn special(c: char, shift: bool) -> Option<TerminalKey> {
    let is = |k: Key| char::from(k) == c;
    Some(match c {
        '\n' | '\r' => TerminalKey::Enter,
        '\t' if shift => TerminalKey::BackTab,
        '\t' => TerminalKey::Tab,
        '\u{8}' => TerminalKey::Backspace,
        '\u{1b}' => TerminalKey::Escape,
        '\u{7f}' => TerminalKey::Delete,
        _ if is(Key::Backtab) => TerminalKey::BackTab,
        _ if is(Key::UpArrow) => TerminalKey::Up,
        _ if is(Key::DownArrow) => TerminalKey::Down,
        _ if is(Key::LeftArrow) => TerminalKey::Left,
        _ if is(Key::RightArrow) => TerminalKey::Right,
        _ if is(Key::Home) => TerminalKey::Home,
        _ if is(Key::End) => TerminalKey::End,
        _ if is(Key::Insert) => TerminalKey::Insert,
        _ if is(Key::PageUp) => TerminalKey::PageUp,
        _ if is(Key::PageDown) => TerminalKey::PageDown,
        _ => {
            const F: [Key; 12] = [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
            ];
            let n = F.iter().position(|k| char::from(*k) == c)?;
            TerminalKey::Function(n as u8 + 1)
        }
    })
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
    let mut chars = event.text.chars();
    let c = chars.next()?;
    if chars.next().is_some() || event.alt {
        return None;
    }
    if event.shift && !event.ctrl && char::from(Key::Insert) == c {
        return Some(Clip::Paste);
    }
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

/// `None` means "not a terminal chord": let the IME text field take it.
pub fn map(event: &KeyEvent<'_>) -> Option<(TerminalKey, KeyModifiers)> {
    let mut chars = event.text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let modifiers = KeyModifiers {
        shift: event.shift,
        alt: event.alt,
        control: event.ctrl,
    };
    if let Some(key) = special(c, event.shift) {
        return Some((key, modifiers));
    }
    // Ctrl+V and Ctrl+Shift+V are clipboard chords (see [`clip`]), never PTY input.
    if event.ctrl && !event.alt && c.eq_ignore_ascii_case(&'v') {
        return None;
    }
    if (event.ctrl || event.alt) && !c.is_control() && !is_private_use(c) {
        return Some((TerminalKey::Character(c), modifiers));
    }
    None
}

/// Slint encodes keys that have no character (arrows, F-keys, …) as private-use chars.
pub fn is_private_use(c: char) -> bool {
    ('\u{e000}'..='\u{f8ff}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(text: &str, ctrl: bool, alt: bool, shift: bool) -> Option<(TerminalKey, KeyModifiers)> {
        map(&KeyEvent {
            text,
            ctrl,
            alt,
            shift,
        })
    }

    #[test]
    fn special_keys_and_chords() {
        assert_eq!(ev("\n", false, false, false).unwrap().0, TerminalKey::Enter);
        assert_eq!(
            ev("\t", false, false, true).unwrap().0,
            TerminalKey::BackTab
        );
        let up: String = char::from(Key::UpArrow).into();
        assert_eq!(ev(&up, false, false, false).unwrap().0, TerminalKey::Up);
        let f5: String = char::from(Key::F5).into();
        assert_eq!(
            ev(&f5, false, false, false).unwrap().0,
            TerminalKey::Function(5)
        );
        let (key, m) = ev("c", true, false, false).unwrap();
        assert_eq!(key, TerminalKey::Character('c'));
        assert!(m.control);
    }

    #[test]
    fn clipboard_chords() {
        let k = |text: &str, ctrl, shift| {
            clip(&KeyEvent {
                text,
                ctrl,
                alt: false,
                shift,
            })
        };
        assert_eq!(k("c", true, false), Some(Clip::CopyOrInterrupt));
        assert_eq!(k("C", true, true), Some(Clip::Copy));
        assert_eq!(k("v", true, false), Some(Clip::Paste));
        assert_eq!(k("V", true, true), Some(Clip::Paste));
        let insert: String = char::from(Key::Insert).into();
        assert_eq!(k(&insert, false, true), Some(Clip::Paste));
        assert_eq!(k(&insert, false, false), None);
        assert_eq!(k("c", false, false), None);
        assert_eq!(k("x", true, false), None);
    }

    #[test]
    fn plain_text_and_paste_go_to_the_ime_field() {
        assert!(ev("a", false, false, false).is_none());
        assert!(ev("注", false, false, false).is_none());
        assert!(ev("v", true, false, false).is_none());
        assert!(ev("", true, false, false).is_none());
        let shift: String = char::from(Key::Shift).into();
        assert!(ev(&shift, false, false, true).is_none());
    }
}
