# Wave 3 — human-first, agent-friendly UX (AcmeUI shell)

Lead: Claude (Opus). Read `BRIEF.md` in this folder first; its hard rules still apply.

References used for the direction:
- Windows Terminal default bindings: Alt+Shift+D split, Ctrl+Shift+W close pane,
  Ctrl+=/Ctrl+-/Ctrl+0 font size, Ctrl+Tab tabs, Alt+Arrow pane focus.
- cmux (terminal for AI coding agents): when an agent needs input, the pane glows and the
  sidebar says why; a notification surface collects "needs you" events.

Principle: the human sees at a glance which agent needs them and can act with one key;
agents keep every ordinary key (no shortcut steals a chord a terminal program uses).

## Contract (committed by the lead — read, do not change)

- `canvas.rs`: `Direction { Left, Right, Up, Down }`; `UiAction::{NextAttention,
  FontZoom(i8), FocusDirection(Direction), CloseFocusedPane, CycleTab(bool)}`.
- `model.rs`: `ChromeModel::attention: usize` (blocked tabs + panes), `font_size: f32`.
- Stubs with fixed signatures: `shortcuts.rs`, `prefs.rs`. The lead wires them in `host.rs`.

## Task S — `shortcuts.rs` (owner: Haiku S)

File: `src/desktop_acme/shortcuts.rs` only (tests inside it).

1. `shortcut(key, character, ctrl, alt, shift) -> Option<UiAction>`:
   - Ctrl+Shift+T → `NewTab`; Alt+Shift+D and Alt+Shift+`+`/`=` → `NewPane`;
     Ctrl+Shift+W → `CloseFocusedPane`; Ctrl+Tab → `CycleTab(true)`,
     Ctrl+Shift+Tab → `CycleTab(false)`; Alt+Arrow → `FocusDirection(..)`;
     Ctrl+`=` (also Ctrl+`+`) → `FontZoom(1)`, Ctrl+`-` → `FontZoom(-1)`, Ctrl+`0` →
     `FontZoom(0)`; Ctrl+Shift+B → `ToggleSidebar`; Ctrl+Shift+A → `NextAttention`;
     Ctrl+Shift+L → `ToggleLanguage`.
   - Letters compare case-insensitively against `character` (shift may uppercase it);
     use `PlatformKey` for Tab and arrows (`PlatformKey::Tab`, `ArrowLeft`, …).
   - Everything else returns `None`, in particular Ctrl+C/V/D/Z, Ctrl+letter without
     Shift, Alt+letter, plain arrows, Ctrl+Arrow, Shift+Arrow.
2. `neighbor(frames, from, dir)`: choose the pane whose frame lies in `dir` from `from`'s
   frame (its near edge beyond `from`'s edge), overlapping on the perpendicular axis if
   any does, nearest by edge distance then by centre distance. `None` when nothing is
   there or `from` is unknown.
3. `HELP`: one entry per shortcut (keys, English, Traditional Chinese), in the order a
   newcomer needs them.

Tests: every binding above, a table of chords that must stay `None`, neighbour choice in
a 2×2 grid and an uneven 3-pane layout, unknown pane.

## Task C — chrome attention, tooltips, hints (owner: Haiku C)

Files: `src/desktop_acme/chrome.rs`, `src/desktop_acme/chrome_tests.rs` only.

1. Titlebar: when `model.attention > 0`, draw a warning-coloured chip right after the tab
   strip area (before the action buttons) reading "● Needs you N" / "● 需要你 N" with hit
   `UiAction::NextAttention`. Make it visibly urgent (warning fill at ~0.2 alpha, warning
   edge, bold text) but not animated. Nothing drawn when 0. Tabs must still shrink to fit.
2. Tooltips: when the pointer hovers an icon-only titlebar button (sidebar toggle, ⓘ, ⏏,
   EN/中) or the "+ tab", "+ pane", autofocus buttons, draw a small tooltip card below it
   with the action name and its shortcut from the wave-3 list (e.g. "New pane  Alt+Shift+D",
   "新窗格  Alt+Shift+D"). Draw it last in `titlebar` so it sits on top; no hit region.
3. Status bar: on the right, replace the static "Built with AcmeUI" with a short hint
   "Ctrl+Shift+A next agent · Alt+Shift+D split · Ctrl+= zoom" (zh: "Ctrl+Shift+A 下一位代理
   · Alt+Shift+D 分割 · Ctrl+= 放大"), elided when space is short; when
   `model.font_size` differs from 14.0 add a chip "Font 16" / "字級 16".
4. Close-pane dialog copy stays; keep every label bilingual via `pick`/`canvas.t`; colours
   only from `canvas.theme.colors`.

Tests: chip present/absent and its hit; tooltip appears only on hover (set
`Pointer.pos`) and registers no hit; hint text present; font chip only when not 14;
scene validates; tabs still fit with the chip at 800 px width.

## Task P — `prefs.rs` (owner: Haiku P)

File: `src/desktop_acme/prefs.rs` only (tests inside it).

- `Prefs::load`/`save` as JSON (serde derive is available in the crate; keep fields
  `#[serde(default)]` so older/newer files load). Clamp `font_size` into
  `[FONT_MIN, FONT_MAX]` on load; reject non-finite. Unknown fields ignored.
- `save`: create the parent dir, write `<path>.tmp`, then rename over `path`.
- `path()`: `crate::brand::paths().ok().map(|p| p.state.join("desktop-prefs.json"))`.
- `zoom(size, step)`: +1/-1 change by 1.0 and clamp; 0 returns `FONT_DEFAULT`.
- Tests with a temp dir under `std::env::temp_dir()` (unique name, removed at the end):
  round trip, missing file, corrupt file, clamping, partial JSON with only one field.

## Rules for all

- Only edit your own files. No git add/commit/stash/checkout. No `cargo clean`.
- Own target dirs: S `CARGO_TARGET_DIR=D:/crewdesk-wt-target-s`, C `…-c`, P `…-p`
  (the lead removes them afterwards).
- Run only `cargo test --features desktop --lib desktop_acme::<module>` and
  `cargo clippy --features desktop --lib --tests -- -D warnings` (ignore warnings that are
  only in other owners' files while they work). `rustfmt --edition 2024 <your files>`.
- If the crate fails to compile because another owner is mid-edit, wait and retry.
- Final message = report: files, behaviour, test/clippy result lines, anything not done.
