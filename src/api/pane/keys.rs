//! Key specs and terminal input: herdr key syntax and legacy tmux names to bytes, sending keys,
//! and `submit` (paste, short delay, Enter).
use super::ensure_pane;
use crate::api::{ApiError, lock, pane_id_str};
use crate::keys::encode;
use crate::server::input_writer::Receipt;
use crate::server::{Shared, State};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::Duration;

/// Map a key spec (herdr syntax or legacy tmux names) to the bytes a pane should receive.
pub fn key_bytes(spec: &str, app_cursor: bool) -> Result<Vec<u8>, String> {
    let unknown = || format!("unknown key: {spec}");
    let (mods, base) = split_modifiers(spec);
    let (code, mods) = base_key(base, mods).ok_or_else(unknown)?;
    let ctrl_unmapped = matches!(
        code,
        KeyCode::Char(c) if mods.contains(KeyModifiers::CONTROL) && !ctrl_maps(c)
    );
    if ctrl_unmapped {
        return Err(unknown());
    }
    let bytes = encode(&KeyEvent::new(code, mods), app_cursor);
    if bytes.is_empty() {
        return Err(unknown());
    }
    Ok(bytes)
}

const MODIFIER_PREFIXES: &[(&str, KeyModifiers)] = &[
    ("ctrl+", KeyModifiers::CONTROL),
    ("control+", KeyModifiers::CONTROL),
    ("alt+", KeyModifiers::ALT),
    ("shift+", KeyModifiers::SHIFT),
    ("c-", KeyModifiers::CONTROL),
    ("m-", KeyModifiers::ALT),
    ("s-", KeyModifiers::SHIFT),
    ("^", KeyModifiers::CONTROL),
];

/// Strip any stacked modifier prefixes (case-insensitive). A prefix is only taken when
/// something follows it, so a lone "-" or "^" stays a plain key.
fn split_modifiers(spec: &str) -> (KeyModifiers, &str) {
    let mut mods = KeyModifiers::NONE;
    let mut rest = spec;
    loop {
        let lower = rest.to_ascii_lowercase();
        let hit = MODIFIER_PREFIXES
            .iter()
            .find(|(p, _)| lower.starts_with(p) && rest.len() > p.len());
        match hit {
            Some((p, m)) => {
                mods |= *m;
                rest = &rest[p.len()..];
            }
            None => return (mods, rest),
        }
    }
}

/// Characters that `encode` turns into control bytes when Ctrl is held.
fn ctrl_maps(c: char) -> bool {
    matches!(
        c.to_ascii_lowercase(),
        'a'..='z'
            | '@'
            | ' '
            | '2'
            | '['
            | '3'
            | '\\'
            | '4'
            | ']'
            | '5'
            | '^'
            | '6'
            | '_'
            | '7'
            | '/'
            | '-'
            | '8'
            | '?'
    )
}

fn named_key(name: &str) -> Option<KeyCode> {
    Some(match name {
        "enter" | "return" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "btab" => KeyCode::BackTab,
        "esc" | "escape" => KeyCode::Esc,
        "backspace" | "bspace" => KeyCode::Backspace,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" | "ppage" => KeyCode::PageUp,
        "pagedown" | "pgdn" | "npage" => KeyCode::PageDown,
        "insert" | "ic" => KeyCode::Insert,
        "delete" | "dc" => KeyCode::Delete,
        "minus" => KeyCode::Char('-'),
        "plus" => KeyCode::Char('+'),
        "backtick" => KeyCode::Char('`'),
        "equals" => KeyCode::Char('='),
        "comma" => KeyCode::Char(','),
        "period" => KeyCode::Char('.'),
        "slash" => KeyCode::Char('/'),
        "backslash" => KeyCode::Char('\\'),
        "semicolon" => KeyCode::Char(';'),
        "quote" => KeyCode::Char('\''),
        "lbracket" => KeyCode::Char('['),
        "rbracket" => KeyCode::Char(']'),
        f => return function_key(f),
    })
}

fn function_key(name: &str) -> Option<KeyCode> {
    let n: u8 = name.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&n).then_some(KeyCode::F(n))
}

/// Resolve the base key name (after modifiers) to a code, folding Shift into the code where
/// `encode` would otherwise lose it.
fn base_key(base: &str, mods: KeyModifiers) -> Option<(KeyCode, KeyModifiers)> {
    let mut chars = base.chars();
    let code = match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => KeyCode::Char(c),
        _ => named_key(&base.to_ascii_lowercase())?,
    };
    Some(match code {
        KeyCode::Tab if mods.contains(KeyModifiers::SHIFT) => {
            (KeyCode::BackTab, mods - KeyModifiers::SHIFT)
        }
        KeyCode::Char(c) if mods.contains(KeyModifiers::SHIFT) => {
            (KeyCode::Char(c.to_ascii_uppercase()), mods)
        }
        code => (code, mods),
    })
}

fn keys_to_bytes(keys: &[String], app_cursor: bool) -> Result<Vec<u8>, ApiError> {
    let mut out = Vec::new();
    for k in keys {
        out.extend(key_bytes(k, app_cursor).map_err(ApiError::invalid)?);
    }
    Ok(out)
}

/// How long an API input waits for its PTY write. The wait never holds the hub lock.
const INPUT_LIMIT: Duration = Duration::from_secs(2);

/// Input queued for a pane. A reply may claim delivery only after [`PendingInput::confirm`].
#[must_use]
pub struct PendingInput {
    pane: usize,
    /// `None` when there were no bytes to write.
    receipt: Option<Receipt>,
}

impl std::fmt::Debug for PendingInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PendingInput({})", pane_id_str(self.pane))
    }
}

impl PendingInput {
    pub(crate) fn write(st: &mut State, pane: usize, bytes: &[u8]) -> Result<Self, ApiError> {
        let receipt = if bytes.is_empty() {
            st.write_pane(pane, bytes);
            None
        } else {
            Some(
                st.write_pane_checked(pane, bytes)
                    .map_err(|error| input_failed(pane, &error))?,
            )
        };
        Ok(Self { pane, receipt })
    }

    /// Bracketed-paste aware, like a paste from a terminal.
    pub(crate) fn paste(st: &mut State, pane: usize, text: &str) -> Result<Self, ApiError> {
        let receipt = st
            .paste_checked(pane, text)
            .map_err(|error| input_failed(pane, &error))?;
        Ok(Self {
            pane,
            receipt: Some(receipt),
        })
    }

    /// Wait for the write. Call without the hub lock: a pane that stopped reading blocks here
    /// for up to [`INPUT_LIMIT`], after which the queued or blocked write is withdrawn.
    pub(crate) fn confirm(self) -> Result<(), ApiError> {
        match self.receipt {
            Some(receipt) => receipt
                .wait_timeout(INPUT_LIMIT)
                .map_err(|error| input_failed(self.pane, &error)),
            None => Ok(()),
        }
    }
}

fn input_failed(pane: usize, error: &std::io::Error) -> ApiError {
    ApiError::new(
        "pane_input_failed",
        format!(
            "{}: input was not confirmed and may be missing or partial ({error}); read the pane before resending",
            pane_id_str(pane)
        ),
    )
}

/// Validate every key first, then queue all bytes in one go. Nothing is sent if any key is bad.
/// The caller confirms the returned write after releasing the lock.
pub fn send_keys(st: &mut State, pid: usize, keys: &[String]) -> Result<PendingInput, ApiError> {
    ensure_pane(st, pid)?;
    // Write-time guard check under the caller's lock: admission at `api::handle` cannot cover
    // a hold that arrives afterwards.
    st.guard.refuse(pid)?;
    let app_cursor = st.panes[&pid].parser.screen().application_cursor();
    let bytes = keys_to_bytes(keys, app_cursor)?;
    PendingInput::write(st, pid, &bytes)
}

/// Paste `text` (bracketed-paste aware), wait `enter_delay_ms` without holding the lock, then Enter.
///
/// Both writes check guard state under the lock that performs them, so a hold or pause that
/// arrives during the delay stops the Enter instead of submitting the pasted text.
pub fn submit(
    shared: &Shared,
    pid: usize,
    text: &str,
    enter_delay_ms: u64,
) -> Result<(), ApiError> {
    submit_inner(shared, pid, text, enter_delay_ms, true)
}

/// [`submit`] for a command line a human asked for directly.
///
/// The one caller is the typed startup command of a human `:` `new-window` / `split-window`
/// (`server::split::submit_startup` with `StartupSource::Human`). The guard exists to stop
/// API-shaped input — an agent or a script — from driving a pane a person took over or paused;
/// a person typing the same line
/// at the `:` prompt keeps the human exemption that direct `write_pane` typing already has. The
/// pane must still exist, and nothing else is relaxed: the JSON API, `pane run`/`send-text` and
/// the socket CLI all go through the guarded [`submit`].
pub fn submit_human(
    shared: &Shared,
    pid: usize,
    text: &str,
    enter_delay_ms: u64,
) -> Result<(), ApiError> {
    submit_inner(shared, pid, text, enter_delay_ms, false)
}

/// `guarded = false` skips only the hold / pause-all check; see [`submit_human`].
fn submit_inner(
    shared: &Shared,
    pid: usize,
    text: &str,
    enter_delay_ms: u64,
    guarded: bool,
) -> Result<(), ApiError> {
    let pasted = {
        let mut st = lock(shared);
        ensure_pane(&st, pid)?;
        if guarded {
            st.guard.refuse(pid)?;
        }
        let pasted = PendingInput::paste(&mut st, pid, text)?;
        st.mark_dirty();
        pasted
    };
    // Enter follows only a paste the pane accepted.
    pasted.confirm()?;
    std::thread::sleep(Duration::from_millis(enter_delay_ms));
    let entered = {
        let mut st = lock(shared);
        ensure_pane(&st, pid)?;
        if guarded {
            st.guard.refuse(pid)?;
        }
        let entered = PendingInput::write(&mut st, pid, b"\r")?;
        st.mark_dirty();
        entered
    };
    entered.confirm()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(spec: &str) -> Vec<u8> {
        key_bytes(spec, false).unwrap_or_else(|e| panic!("{spec}: {e}"))
    }

    #[test]
    fn key_bytes_named_and_modified_keys() {
        assert_eq!(bytes("enter"), b"\r");
        assert_eq!(bytes("ctrl+c"), b"\x03");
        assert_eq!(bytes("alt+x"), b"\x1bx");
        assert_eq!(bytes("ctrl+alt+x"), b"\x1b\x18");
        assert_eq!(bytes("shift+tab"), b"\x1b[Z");
        assert_eq!(bytes("f5"), b"\x1b[15~");
        assert_eq!(bytes("minus"), b"-");
        assert_eq!(bytes("BSpace"), b"\x7f");
        assert_eq!(bytes("ctrl+space"), b"\x00");
        assert_eq!(bytes("ctrl+minus"), b"\x1f");
        assert_eq!(bytes("shift+a"), b"A");
        assert_eq!(bytes("x"), b"x");
    }

    #[test]
    fn key_bytes_legacy_tmux_names() {
        assert_eq!(bytes("C-c"), b"\x03");
        assert_eq!(bytes("c-c"), b"\x03");
        assert_eq!(bytes("M-x"), b"\x1bx");
        assert_eq!(bytes("Enter"), b"\r");
        assert_eq!(bytes("^A"), b"\x01");
        assert_eq!(bytes("C--"), b"\x1f");
    }

    #[test]
    fn key_bytes_cursor_mode_and_arrows() {
        assert_eq!(key_bytes("up", false).unwrap(), b"\x1b[A");
        assert_eq!(key_bytes("up", true).unwrap(), b"\x1bOA");
        assert_eq!(bytes("shift+up"), b"\x1b[1;2A");
    }

    #[test]
    fn key_bytes_rejects_unknown_keys() {
        for bad in ["bogus", "", "ctrl+", "ctrl+1", "f13", "C-"] {
            let err = key_bytes(bad, false).unwrap_err();
            assert!(err.starts_with("unknown key: "), "{bad}: {err}");
        }
    }
}
