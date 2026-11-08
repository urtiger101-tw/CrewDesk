# REPORT P1 (Sigma) — GUI terminal input, layout and caret

Worktree `D:\CrewDesk-gui-input`, branch `fix/gui-terminal-input` (base `origin/main` 32fc357).
User screenshot: `docs/team/gui-terminal-input/report.png` (Slint desktop GUI `crewdesk.exe`,
1920x1030 window, codex pane).
Nothing was staged, committed, stashed or checked out. No new dependency was added.

## 1. Root causes (found before any fix)

### 1.1 Text cannot be typed into the terminal

`desktop_slint::input::map` deliberately returns `None` for printable text (and for Ctrl+V),
so **every** character depends on the hidden 1x1 `TextInput` inside
`ui/components/terminal-input.slint`; Enter, arrows and Ctrl chords depend on that same
`FocusScope`'s `capture-key-pressed`. The whole keyboard path therefore works only while that
hidden field really holds keyboard focus.
Nothing ever put focus there. `MainWindow.forward-focus: input` is only a hint, Slint installs
initial focus itself (`i-slint-compiler` `passes/focus_handling.rs`) and leaves it unset until
the scene has a layout pass and the window reports itself active; clicking a pane
(`TerminalView.TouchArea`) only sent the daemon-side `AppLogic.focus-pane` and never re-focused
the field; the `changed modal` re-focus only ran when a dialog closed. Once focus was lost the
keys were dropped — exactly "clicking the pane and typing does nothing". Reproduced in the
headless harness: `AppState.keyboard-focus` reported `false` right after `Shell::new` + `show`,
and stayed false across clicks.

### 1.2 The bottom of the terminal is cut off

`ui/components/workspace-view.slint` **derived the PTY viewport on one scale and painted the
panes on another**:

```
fit-rows = floor((height - 36px) / cell-height)      // what the PTY was told
sy       = height / viewport-rows                     // how a row was painted
```

A pane really consumes 42px of chrome (6px gap + 26px header + 4px body inset + 4px terminal
inset + margins), and every *stacked* pane repeats the 26px header, while `fit-rows` reserved
36px once for the whole viewport. So `rows * sy - 42px < rows * cell-height` as soon as a pane
did not span the full viewport height, and the last row(s) plus the pane's bottom border were
painted below the window. The columns had the same defect with a flat `- 16px`.
Reproduced numerically in `geometry::tests::the_old_formula_cut_the_bottom_off_a_split_layout`
and end-to-end in `ui_tests::the_pty_grid_fits_inside_the_painted_panes` (RED: "pane 2 bottom
727 exceeds the 688px pane area").

### 1.3 No blinking caret

`ui/components/terminal-view.slint` painted a **single static filled block** gated on
`pane.cursor-visible && pane.focused`. There was no blink state anywhere in the program: no
timer, no phase in `AppState`/`PaneVm`, no unfocused variant, and the caret disappeared
entirely as soon as focus or the program's DECTCEM state flipped. A caret could therefore only
ever be one non-blinking rectangle, which is what the user describes as "no blinking caret".

### 1.4 Icon buttons render as tofu (lower priority, fixed)

`ui/theme.slint` pins one family per slot (`Segoe UI` / `Consolas`) and the femtovg renderer
has no extra fallback list. Reading the `cmap` tables of the installed fonts shows the cause
precisely: `segoeui.ttf` and `consola.ttf` contain **none** of
`◧ ☰ ▥ ▤ ▦ ↻ ◎ ⓘ ⏻`, `seguisym.ttf` (Segoe UI Symbol) contains all of them **except `⏻`
U+23FB**, which no installed Windows font has. Hence tofu boxes.

## 2. Files changed

New (Rust, all under `src/desktop_slint/`):

| file | purpose |
| --- | --- |
| `geometry.rs` | toolkit-free pane geometry: `PAD_X/PAD_Y/GAP/MIN_COLS/MIN_ROWS`, `lanes()`, `deepest()`, `fit()`, `pane_box()` — one source of truth for the PTY viewport and the painted box |
| `caret.rs` | caret model: `CaretState` (PTY cursor, visibility, focus), `CaretCell` (clamped cell), `Caret{Hidden,Solid,Off,Unfocused}`, `Blink` phase |
| `icons.rs` | regression guard: every single-codepoint icon label must use the symbol family and stay inside blocks the symbol fonts cover |
| `test_support.rs` | shared headless Slint platform on one dedicated UI thread, serialized, with panic relay |
| `ui_tests.rs` | end-to-end tests driving the real `ui/main.slint` scene with synthetic window events |

Modified (Rust): `app.rs` (cell/area metrics, `refit`, caret tick/wake, key-identity routing in
`text`), `bridge.rs` (pane pixel boxes, `viewport()`, caret variant and clamped cell),
`input.rs` (`is_private_use` made public), `mod.rs` (new modules, `sync_metrics`, caret wiring),
`wiring.rs` (`cell-changed`, `area-changed`, `caret-tick`, `caret-wake`), `snapshot.rs` (uses
the shared test platform, no longer installs its own).

Modified (Slint): `ui/models.slint` (pane pixel box + caret, `keyboard-focus`, `caret-on`,
`focus-epoch`, `area-*`, new callbacks), `ui/main.slint` (cell probe publishes metrics, caret
timer), `ui/components/terminal-input.slint` (focus claim + watchdog + fallback delivery + IME
gated by modal), `ui/components/terminal-view.slint` (caret variants, click re-claims focus and
wakes the caret), `ui/components/workspace-view.slint` (uses host pixel boxes, reports the pane
area), `ui/components/{metal-button,titlebar,sidebar,recent-list,pane-frame}.slint` (icon family,
`⏻`→`⏏`), `ui/theme.slint` (`icon-font`).

## 3. Tests added, with RED then GREEN evidence

All new tests are Rust and run headless (software renderer, synthetic `WindowEvent`s).

### 1.1 input — RED before the fix

`ui_tests::clicks_keep_the_keyboard_on_the_terminal`

```
RED   (original terminal-input.slint restored)
      thread '<unnamed>' panicked at src\desktop_slint\ui_tests.rs:300:
      startup focus is the terminal
GREEN 1 passed
```

`ui_tests::dialogs_take_and_return_the_keyboard`, `ui_tests::clicked_chrome_still_acts_and_typing_still_reaches_the_pty`
also cover: a dialog must not leak typing into the PTY, chrome buttons must still fire, and
typing after a chrome click must reach the PTY.
`app::tests::fallback_text_encodes_key_identities_as_keys` covers the fallback path: an arrow or
Tab arriving as text becomes a `TerminalKey`, while composed text still commits as text.

### 1.2 geometry — RED before the fix

`geometry::tests::the_old_formula_cut_the_bottom_off_a_split_layout` keeps the pre-fix
arithmetic as the reproduction (it asserts the old formula overflows). `geometry` totals 7 tests
(also: stacked lanes, single pane fills the area, side-by-side right column, every body ≥ its
cell grid, lane offsets, daemon minimum).

`ui_tests::the_pty_grid_fits_inside_the_painted_panes`

```
RED   (both halves reverted: old fit formula + proportional placement)
      thread '<unnamed>' panicked at src\desktop_slint\ui_tests.rs:254:
      pane 2 bottom 727 exceeds the 688px pane area
GREEN 1 passed
```

`ui_tests::the_grid_follows_the_window_size` proves a taller window yields more rows and that
the viewport stops changing once the layout settles (no resize ping-pong with the daemon).

### 1.3 caret — RED before the fix

`ui_tests::the_caret_blinks_while_focused_and_is_steady_when_not`

```
RED   (caret timer removed from ui/main.slint)
      thread '<unnamed>' panicked at src\desktop_slint\ui_tests.rs:386:
      the caret phase must oscillate, saw {true}
GREEN 1 passed
```

`caret` unit tests (7): focused blinks / unfocused steady, a DECTCEM-hidden cursor is never
drawn, the cell is clamped (deferred wrap), the phase runs only while focused, first tick turns
the caret off then on, user activity restarts the "on" phase, and the view really drives the
timer. `ui_tests::the_caret_sits_on_the_pty_cursor` checks row 3 / col 2 of the sample frame.

### 1.4 icons — RED before the fix

`icons::icon_buttons_use_the_symbol_family`

```
RED   ("icon: true" removed from the ⓘ button)
      icon labels without the symbol family: [...titlebar.slint:56 'ⓘ']
GREEN 3 passed  (also chrome_icons_stay_inside_covered_blocks, the_theme_declares_an_icon_family)
```

Pixel evidence from the headless render (before vs after, 1280x800): the `ⓘ` button region at
x≈1220,y 24-38 went from empty to a drawn circled "i", and the quit button at x≈1240-1260 went
from empty to a drawn glyph. The pane bottom border and the status bar are inside the window
(last ink at y≈789 of 800).

## 4. Commands run and results

| command | result |
| --- | --- |
| `cargo fmt --all --check` | PASS (clean) |
| `cargo clippy --locked --workspace --all-targets --features desktop -- -D warnings` | PASS (no warnings) |
| `cargo build --locked --workspace --bins --features desktop` | PASS |
| `cargo test --locked --workspace --features desktop` (CI-style env, `--test-threads=4`) | PASS — 854 passed, 0 failed, 4 ignored in the lib target; every integration target PASS |
| targeted RED/GREEN runs listed in §3 | as quoted |

CI parity: `.github/workflows/crewdesk_ci.py` runs fmt/clippy/build/test/release with
`CREWDESK_TEST_PACKAGE_BIN` and a private `CREWDESK_HOME`. Without that environment,
`brand::tests::child_boundary_*` fails with `missing packaged CrewDesk CLI …\deps\crewdesk-cli.exe`
— a pre-existing environment requirement, not a regression; it passes once the variable is set.

Two flaky observations, both pre-existing and unrelated: with default full parallelism
`api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted`
occasionally fails on PTY fixture timing (it passes 3/3 in isolation at `--test-threads=16` and
in the `--test-threads=4` CI-style run). `cargo test` without `--features desktop` disables the
whole shell (`default = ["desktop"]` is on, so this only affects explicit `--no-default-features`).

## 5. What was not verified

- **Real IME composition (Zhuyin/Pinyin/Japanese) in the running GUI.** The hidden field still
  owns composition and `text-commit` is unchanged, and the modal case is now explicitly gated,
  but I could not commit text through a real IME — the headless backend has no IME. Needs a
  manual check on Windows with the Microsoft Bopomofo IME.
- **A live GUI session against a real daemon.** Per the task I did not start or kill the user's
  `D:\CrewDesk\target\release` instance and did not launch a second live window; all UI
  verification is through the headless software renderer plus `report.png`. The resize path was
  verified against a fake backend that re-lays-out like the daemon, not against the real daemon.
- **Fractional DPI / font metrics.** The cell probe is honoured but only measured at the
  headless default (7.7 x 19.0 px). Different DPI scaling or a CJK-mono font could change the
  fitted rows; the arithmetic is unit-tested for arbitrary cell sizes, but not at other scales
  in a real window.
- **Blink appearance in motion.** The phase is proven to oscillate and the views are proven to
  paint `solid`/`off`/`unfocused`, but the 530 ms visual rhythm was not observed on a real
  display.
- **Left/right keyboard-focus arbitration between panes.** Focus is per-pane (`focused`) and the
  blink follows `active_pane`; clicking a pane still sends `FocusPane` to the daemon. The
  keyboard itself is a single shell-wide target, which is the pre-existing design and was not
  redesigned.
- Not run: `cargo build --release --bins` with `RUSTFLAGS=-C target-feature=+crt-static` and the
  non-Windows targets from the CI matrix.