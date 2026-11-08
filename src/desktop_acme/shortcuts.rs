//! App-level keyboard shortcuts. Only chords a terminal program never needs are taken
//! (Ctrl+Shift+…, Alt+Shift+…, Ctrl+=/-/0, Ctrl+Tab), following Windows Terminal defaults,
//! so everything else still reaches the focused pane. Owner: wave-3 worker (see
//! docs/team/acme-shell/TASK-ux-wave3.md).
use super::canvas::{Direction, UiAction};
use acme_platform::PlatformKey;

/// The shell action a key chord triggers, or `None` to send the key to the terminal.
/// `character` is the unshifted key character when the platform knows it.
pub fn shortcut(
    _key: PlatformKey,
    _character: Option<&str>,
    _ctrl: bool,
    _alt: bool,
    _shift: bool,
) -> Option<UiAction> {
    None
}

/// The pane next to `from` in `dir`, from pane frames `(pane_id, [x, y, w, h])`.
pub fn neighbor(_frames: &[(u64, [f32; 4])], _from: u64, _dir: Direction) -> Option<u64> {
    None
}

/// One line per shortcut for help surfaces: `(keys, english, chinese)`.
pub const HELP: &[(&str, &str, &str)] = &[];
