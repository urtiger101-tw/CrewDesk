//! Map Bevy keyboard events to terminal keys. Committed text (plain typing and IME
//! commits) goes through `TextCommit`; only chords and special keys become `Key`.
use crate::desktop_protocol::{KeyModifiers, TerminalKey};
use bevy::input::keyboard::Key;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Mods {
    fn protocol(self) -> KeyModifiers {
        KeyModifiers {
            shift: self.shift,
            alt: self.alt,
            control: self.ctrl,
        }
    }
}

fn special(key: &Key, shift: bool) -> Option<TerminalKey> {
    Some(match key {
        Key::Enter => TerminalKey::Enter,
        Key::Tab if shift => TerminalKey::BackTab,
        Key::Tab => TerminalKey::Tab,
        Key::Backspace => TerminalKey::Backspace,
        Key::Escape => TerminalKey::Escape,
        Key::Delete => TerminalKey::Delete,
        Key::ArrowUp => TerminalKey::Up,
        Key::ArrowDown => TerminalKey::Down,
        Key::ArrowLeft => TerminalKey::Left,
        Key::ArrowRight => TerminalKey::Right,
        Key::Home => TerminalKey::Home,
        Key::End => TerminalKey::End,
        Key::Insert => TerminalKey::Insert,
        Key::PageUp => TerminalKey::PageUp,
        Key::PageDown => TerminalKey::PageDown,
        Key::F1 => TerminalKey::Function(1),
        Key::F2 => TerminalKey::Function(2),
        Key::F3 => TerminalKey::Function(3),
        Key::F4 => TerminalKey::Function(4),
        Key::F5 => TerminalKey::Function(5),
        Key::F6 => TerminalKey::Function(6),
        Key::F7 => TerminalKey::Function(7),
        Key::F8 => TerminalKey::Function(8),
        Key::F9 => TerminalKey::Function(9),
        Key::F10 => TerminalKey::Function(10),
        Key::F11 => TerminalKey::Function(11),
        Key::F12 => TerminalKey::Function(12),
        _ => return None,
    })
}

/// What one key press means for the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mapped {
    Key(TerminalKey, KeyModifiers),
    /// Printable text with no Ctrl/Alt: sent as a text commit.
    Text(String),
}

/// `None` means the press carries nothing for the terminal (bare modifiers, etc.).
pub fn map(key: &Key, text: Option<&str>, mods: Mods) -> Option<Mapped> {
    if let Some(k) = special(key, mods.shift) {
        return Some(Mapped::Key(k, mods.protocol()));
    }
    let Key::Character(chars) = key else {
        return None;
    };
    let mut it = chars.chars();
    let c = it.next()?;
    if (mods.ctrl || mods.alt) && it.next().is_none() && !c.is_control() {
        return Some(Mapped::Key(TerminalKey::Character(c), mods.protocol()));
    }
    let text = text.unwrap_or(chars.as_str());
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| Mapped::Text(text.into()))
}

/// Text for one frame: when the IME committed anything, its commits win and the raw
/// key text of the same frame is dropped, so a composed character is sent once.
pub fn frame_text(key_text: &[String], ime_commits: &[String]) -> Option<String> {
    let source = if ime_commits.is_empty() {
        key_text
    } else {
        ime_commits
    };
    let joined: String = source.concat();
    (!joined.is_empty()).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn special_keys_and_chords() {
        let none = Mods::default();
        let shift = Mods {
            shift: true,
            ..none
        };
        let ctrl = Mods { ctrl: true, ..none };
        assert!(matches!(
            map(&Key::Enter, None, none),
            Some(Mapped::Key(TerminalKey::Enter, _))
        ));
        assert!(matches!(
            map(&Key::Tab, None, shift),
            Some(Mapped::Key(TerminalKey::BackTab, _))
        ));
        assert!(matches!(
            map(&Key::F5, None, none),
            Some(Mapped::Key(TerminalKey::Function(5), _))
        ));
        let Some(Mapped::Key(TerminalKey::Character('c'), m)) = map(&ch("c"), None, ctrl) else {
            panic!("ctrl+c is a chord");
        };
        assert!(m.control && !m.alt);
    }

    #[test]
    fn plain_text_is_committed_and_modifiers_alone_are_dropped() {
        let none = Mods::default();
        assert_eq!(
            map(&ch("a"), Some("a"), none),
            Some(Mapped::Text("a".into()))
        );
        assert_eq!(
            map(&ch("注"), Some("注"), none),
            Some(Mapped::Text("注".into()))
        );
        assert_eq!(map(&Key::Shift, None, none), None);
        assert_eq!(map(&Key::Control, None, none), None);
    }

    #[test]
    fn ime_commits_replace_raw_key_text() {
        let keys = vec!["n".to_string(), "i".to_string()];
        assert_eq!(frame_text(&keys, &[]), Some("ni".into()));
        assert_eq!(frame_text(&keys, &["你".to_string()]), Some("你".into()));
        assert_eq!(frame_text(&[], &[]), None);
    }
}
