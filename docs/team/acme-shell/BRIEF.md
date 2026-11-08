# CrewDesk AcmeUI shell — shared brief

Goal: replace the Slint desktop shell (`src/desktop_slint/`, `ui/*.slint`) with an
AcmeUI-Native shell in `src/desktop_acme/`. Visual reference (read-only): the Slint
components in `ui/components/*.slint` and `ui/theme.slint`. Match their layout, sizes,
labels (English + 繁中) and behaviour; colours come from `theme.rs` semantic tokens.

## Contract (lead-owned, read-only for workers)

- `src/desktop_acme/canvas.rs` — `Canvas` (scene + painter + theme + pointer + hits),
  `UiAction`, `Hit`, `ButtonKind`, `button/label/label_centered/chip/panel/fill`, size
  constants (`UI_SIZE`, `SMALL_SIZE`, `TINY_SIZE`, `MONO_SIZE`).
- `src/desktop_acme/paint.rs` — `Painter` (`measure`, `text`, `text_elided`), `TextSpec`,
  `Face`, `quad/framed/push_clip/pop_clip`. Text origin is the layout TOP-LEFT.
- `src/desktop_acme/model.rs` — `ChromeModel` and friends (plain data per frame).
- `src/desktop_acme/view.rs` — `PaneView` (one visible pane, pixel frame, runs, caret).
- `src/desktop_acme/theme.rs` — `theme()`, `state_color`, `terminal_bg`, `rgb`, `to_color`.
- `src/desktop_acme/geometry.rs` — `PAD_X`/`PAD_Y`/`GAP` (pane body insets).

Rects are `[x, y, w, h]` in logical pixels. Never hardcode colours: use `theme.colors.*`
(or `theme::rgb` for terminal cell colours that come from the PTY).

## Hard rules

- Edit only the file you own. Do not touch `mod.rs`, `Cargo.toml`, `lib.rs` or the
  contract files; write contract gaps in your report instead.
- Do NOT `git add/commit/stash/checkout/push`.
- No new dependencies. No `unwrap()`/`expect()` outside tests.
- Functions < 50 lines, file < 800 lines. Both languages via `canvas.t(en, zh)`.
- Test only your module: `cargo test --lib --features desktop-acme desktop_acme::<module>`.
  Do not run the full suite (it needs the Crew daemon). Do not run `cargo clean`.

## Report

Write `docs/team/acme-shell/REPORT-<module>.md`: public fns, test names with the real
result line, contract gaps, anything not done.
