//! Translate crossterm key events into bytes for the child pty.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub fn encode(k: &KeyEvent, app_cursor: bool) -> Vec<u8> {
    let m = k.modifiers;
    let alt = m.contains(KeyModifiers::ALT);
    let ctrl = m.contains(KeyModifiers::CONTROL);
    let shift = m.contains(KeyModifiers::SHIFT);
    let modnum = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let mut out = Vec::new();
    let csi_mod = |out: &mut Vec<u8>, fin: char, app: bool| {
        if modnum > 1 {
            out.extend_from_slice(format!("\x1b[1;{modnum}{fin}").as_bytes());
        } else if app {
            out.extend_from_slice(format!("\x1bO{fin}").as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b[{fin}").as_bytes());
        }
    };
    let tilde = |out: &mut Vec<u8>, n: u8| {
        if modnum > 1 {
            out.extend_from_slice(format!("\x1b[{n};{modnum}~").as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b[{n}~").as_bytes());
        }
    };
    let mut alt_prefix = alt;
    match k.code {
        KeyCode::Char(c) => {
            if ctrl {
                let lc = c.to_ascii_lowercase();
                let b = match lc {
                    'a'..='z' => lc as u8 - b'a' + 1,
                    '@' | ' ' | '2' => 0,
                    '[' | '3' => 27,
                    '\\' | '4' => 28,
                    ']' | '5' => 29,
                    '^' | '6' => 30,
                    '_' | '7' | '/' | '-' => 31,
                    '8' | '?' => 127,
                    _ => {
                        let mut b = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                        return finish(out, alt_prefix);
                    }
                };
                out.push(b);
            } else {
                let mut b = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
        }
        KeyCode::Enter => out.push(b'\r'),
        KeyCode::Tab => out.push(b'\t'),
        KeyCode::BackTab => out.extend_from_slice(b"\x1b[Z"),
        KeyCode::Backspace => out.push(if ctrl { 0x08 } else { 0x7f }),
        KeyCode::Esc => out.push(0x1b),
        KeyCode::Up => {
            alt_prefix = false;
            csi_mod(&mut out, 'A', app_cursor)
        }
        KeyCode::Down => {
            alt_prefix = false;
            csi_mod(&mut out, 'B', app_cursor)
        }
        KeyCode::Right => {
            alt_prefix = false;
            csi_mod(&mut out, 'C', app_cursor)
        }
        KeyCode::Left => {
            alt_prefix = false;
            csi_mod(&mut out, 'D', app_cursor)
        }
        KeyCode::Home => {
            alt_prefix = false;
            csi_mod(&mut out, 'H', app_cursor)
        }
        KeyCode::End => {
            alt_prefix = false;
            csi_mod(&mut out, 'F', app_cursor)
        }
        KeyCode::Insert => {
            alt_prefix = false;
            tilde(&mut out, 2)
        }
        KeyCode::Delete => {
            alt_prefix = false;
            tilde(&mut out, 3)
        }
        KeyCode::PageUp => {
            alt_prefix = false;
            tilde(&mut out, 5)
        }
        KeyCode::PageDown => {
            alt_prefix = false;
            tilde(&mut out, 6)
        }
        KeyCode::F(n) => {
            alt_prefix = false;
            match n {
                1..=4 => {
                    let fin = [b'P', b'Q', b'R', b'S'][n as usize - 1] as char;
                    if modnum > 1 {
                        out.extend_from_slice(format!("\x1b[1;{modnum}{fin}").as_bytes());
                    } else {
                        out.extend_from_slice(format!("\x1bO{fin}").as_bytes());
                    }
                }
                5..=12 => {
                    let code = [15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5];
                    tilde(&mut out, code)
                }
                _ => {}
            }
        }
        _ => {}
    }
    finish(out, alt_prefix)
}

/// The start of a terminal query that a PTY read cut off, kept for the next read.
#[derive(Default)]
pub struct QueryTail {
    /// `ESC`, `[` and the parameters seen so far. The answered queries take at most two
    /// parameter bytes (`>0`), so a longer sequence is dropped rather than kept.
    bytes: [u8; 4],
    len: usize,
}

impl QueryTail {
    fn keep(&mut self, partial: &[u8]) {
        if let Some(room) = self.bytes.get_mut(..partial.len()) {
            room.copy_from_slice(partial);
            self.len = partial.len();
        }
    }
}

fn is_query_param(byte: u8) -> bool {
    byte.is_ascii_digit() || matches!(byte, b';' | b'>' | b'?')
}

fn answer_query(out: &mut Vec<u8>, params: &[u8], last: u8, cursor: (u16, u16)) {
    match (last, params) {
        (b'n', b"6") => {
            out.extend_from_slice(format!("\x1b[{};{}R", cursor.0 + 1, cursor.1 + 1).as_bytes())
        }
        (b'n', b"5") => out.extend_from_slice(b"\x1b[0n"),
        (b'c', b"") | (b'c', b"0") => out.extend_from_slice(b"\x1b[?62;22c"),
        (b'c', b">") | (b'c', b">0") => out.extend_from_slice(b"\x1b[>0;10;1c"),
        _ => {}
    }
}

/// Replies to terminal queries found in program output: DSR (5n/6n), DA1 (c / 0c), DA2 (>c).
/// `tail` carries a query split between two reads of the same stream.
pub fn query_replies(data: &[u8], cursor: (u16, u16), tail: &mut QueryTail) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    // Finish the sequence the previous read left open.
    while tail.len > 0 && i < data.len() {
        let byte = data[i];
        if tail.len == 1 {
            if byte != b'[' {
                tail.len = 0;
                break;
            }
        } else if !is_query_param(byte) {
            answer_query(&mut out, &tail.bytes[2..tail.len], byte, cursor);
            // The final byte is scanned again below: it may start the next query.
            tail.len = 0;
            break;
        }
        if tail.len == tail.bytes.len() {
            tail.len = 0;
            break;
        }
        tail.bytes[tail.len] = byte;
        tail.len += 1;
        i += 1;
    }
    while i < data.len() {
        if data[i] != 0x1b {
            i += 1;
            continue;
        }
        match data.get(i + 1) {
            None => {
                tail.keep(&data[i..]);
                break;
            }
            Some(b'[') => {}
            Some(_) => {
                i += 1;
                continue;
            }
        }
        let mut j = i + 2;
        while j < data.len() && is_query_param(data[j]) {
            j += 1;
        }
        if j == data.len() {
            tail.keep(&data[i..]);
            break;
        }
        answer_query(&mut out, &data[i + 2..j], data[j], cursor);
        i = j;
    }
    out
}

fn finish(mut out: Vec<u8>, alt: bool) -> Vec<u8> {
    if alt && !out.is_empty() {
        out.insert(0, 0x1b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn k(code: KeyCode, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, m)
    }
    /// Replies to one read with nothing cut off before it.
    fn replies(data: &[u8], cursor: (u16, u16)) -> Vec<u8> {
        query_replies(data, cursor, &mut QueryTail::default())
    }
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Cursor position reports use one-based coordinates and survive
        /// surrounding terminal output (67f4c7b).
        #[test]
        fn prop_terminal_dsr_replies_report_one_based_positions(
            row in 0u16..256,
            col in 0u16..512,
            prefix in "[a-z]{0,24}",
            suffix in "[a-z]{0,24}",
        ) {
            let data = format!("{prefix}\x1b[5n\x1b[6n{suffix}");
            let reply = format!("\x1b[0n\x1b[{};{}R", row + 1, col + 1);
            prop_assert_eq!(replies(data.as_bytes(), (row, col)), reply.into_bytes());
        }
    }

    #[test]
    fn queries() {
        assert_eq!(replies(b"abc\x1b[6n", (2, 4)), b"\x1b[3;5R");
        assert_eq!(
            replies(b"\x1b[c\x1b[>c", (0, 0)),
            b"\x1b[?62;22c\x1b[>0;10;1c"
        );
        assert!(replies(b"\x1b[?25h\x1b[2J\x1b[1;1H", (0, 0)).is_empty());
    }

    #[test]
    fn a_query_cut_off_by_a_read_is_completed_by_the_next() {
        let mut tail = QueryTail::default();
        for part in [b"text\x1b".as_slice(), b"[", b"", b"6"] {
            assert!(query_replies(part, (0, 0), &mut tail).is_empty());
        }
        assert_eq!(query_replies(b"n", (2, 4), &mut tail), b"\x1b[3;5R");
        assert!(query_replies(b"n", (2, 4), &mut tail).is_empty());
    }

    #[test]
    fn basic() {
        assert_eq!(
            encode(&k(KeyCode::Char('a'), KeyModifiers::NONE), false),
            b"a"
        );
        assert_eq!(
            encode(&k(KeyCode::Char('c'), KeyModifiers::CONTROL), false),
            vec![3]
        );
        assert_eq!(
            encode(&k(KeyCode::Char('x'), KeyModifiers::ALT), false),
            b"\x1bx"
        );
        assert_eq!(
            encode(&k(KeyCode::Up, KeyModifiers::NONE), false),
            b"\x1b[A"
        );
        assert_eq!(encode(&k(KeyCode::Up, KeyModifiers::NONE), true), b"\x1bOA");
        assert_eq!(
            encode(&k(KeyCode::Left, KeyModifiers::CONTROL), false),
            b"\x1b[1;5D"
        );
        assert_eq!(encode(&k(KeyCode::Enter, KeyModifiers::NONE), false), b"\r");
        assert_eq!(
            encode(&k(KeyCode::F(5), KeyModifiers::NONE), false),
            b"\x1b[15~"
        );
        assert_eq!(
            encode(&k(KeyCode::Char('é'), KeyModifiers::NONE), false),
            "é".as_bytes()
        );
    }
}
