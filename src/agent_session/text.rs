//! Sanitizing and bounding of agent-provided strings. Every string that reaches a viewer goes
//! through one of these, so a snapshot can only carry plain, bounded text.
use crewdesk_proto::agent_session::MAX_FIELD_BYTES;

const CUT: char = '…';

/// Multi-line text: escape sequences, control characters (except `\n` and `\t`) and
/// text-direction overrides removed; at most `max_bytes`, cut at a char boundary and marked.
pub(super) fn text(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_escape(&mut chars),
            '\n' | '\t' => out.push(c),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
        if out.len() > max_bytes {
            break;
        }
    }
    cap_bytes(out, max_bytes)
}

/// One display line of at most `max_chars` chars: the first non-empty line, cleaned and
/// trimmed; marked with `…` when anything was left out.
pub(super) fn line(raw: &str, max_chars: usize) -> String {
    let cleaned = text(raw, raw.len());
    let mut lines = cleaned
        .split('\n')
        .map(|l| l.trim())
        .filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("").replace('\t', " ");
    let more = lines.next().is_some();
    let count = first.chars().count();
    if count <= max_chars && !more {
        return first;
    }
    let keep = if count < max_chars {
        count
    } else {
        max_chars.saturating_sub(1)
    };
    let mut out: String = first.chars().take(keep).collect();
    out.push(CUT);
    out
}

/// One line of at most `MAX_FIELD_BYTES` bytes (model names, ids, paths, error lines).
pub(super) fn field(raw: &str) -> String {
    let one = line(raw, MAX_FIELD_BYTES);
    cap_bytes(one, MAX_FIELD_BYTES)
}

/// `s` itself when it fits, else its longest prefix (on a char boundary) plus `…` within
/// `max_bytes`.
pub(super) fn cap_bytes(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes.saturating_sub(CUT.len_utf8());
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    if s.len() + CUT.len_utf8() <= max_bytes {
        s.push(CUT);
    }
    s
}

/// Append as much of `add` as fits in `max_bytes` (on a char boundary).
pub(super) fn append_capped(s: &mut String, add: &str, max_bytes: usize) {
    let room = max_bytes.saturating_sub(s.len());
    if add.len() <= room {
        s.push_str(add);
        return;
    }
    let mut cut = room;
    while !add.is_char_boundary(cut) {
        cut -= 1;
    }
    s.push_str(&add[..cut]);
}

fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.peek() {
        Some('[') => {
            chars.next();
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']') => {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '\u{7}' {
                    break;
                }
                if c == '\u{1b}' {
                    chars.next();
                    break;
                }
            }
        }
        Some(_) => {
            chars.next();
        }
        None => {}
    }
}
