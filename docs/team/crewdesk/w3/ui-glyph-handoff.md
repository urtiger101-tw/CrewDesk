# CD-UI-POLISH glyph handoff

Owner: `cd_polish_glyphs`, GPT-6.1 Sol xhigh. Worktree: `D:/CrewDesk-polish-glyphs`. Exclusive source ownership: `src/desktop_glyphs.rs`; this handoff is the only other authored file. Other workers' changes were preserved. No module declarations, UI, dependencies, fonts, terminal protocol, shared state, input behavior, processes, IPC or Git operations were changed.

Read `AGENTS.md`, the frozen `ui-polish-plan.md` with SHA256 `D93769342767E414A22791F349E8D56BBA671442A50AC7F690FE67ACA5076550`, and the exact UI-TERMINAL/UI-PRIORITY/UI-ACCEPT excerpt of original owner log 161 supplied by the lead. Scope follows its requirement for procedural graphics and physical pixel alignment at 125% DPI.

## Integration contract

Frozen crate-visible function:

```rust
paint_terminal_glyph(
    painter: &egui::Painter,
    rect: egui::Rect,
    ch: char,
    color: egui::Color32,
) -> bool
```

The lead declares the Windows desktop module. The UI owner calls it only for a width-one cell containing exactly one scalar; `false` retains the existing text path. Combining sequences, CJK and all other glyphs keep their existing path. This API was coordinated with `cd_toolbar_ui`.

The function returns `true` for every U+2500..U+259F scalar, including a cell that collapses after pixel snapping. It returns `false` without painting for every scalar outside those ranges. It obtains scale from the painter, rounds both cell boundaries to physical pixels, then intersects the snapped cell with the caller's clip via `with_clip_rect`. It never expands the caller's clip. Adjacent callers must share cell boundaries; the UI retains responsibility for snapping the terminal grid and preserving mouse/grid coordinates.

## Exact coverage and rendering choices

| Scalars | Coverage |
| --- | --- |
| U+2500..U+2503 | Solid light/heavy horizontal and vertical lines. |
| U+2504..U+250B | Three- and four-dash light/heavy lines, in both axes. |
| U+250C..U+254B | Every light/heavy corner, T and cross, including asymmetric mixed weights. |
| U+254C..U+254F | Two-dash light/heavy lines in both axes. |
| U+2550..U+256C | Double lines and every single/double corner, T and cross. Double elbows join inner/outer rails separately; T branches stop at the appropriate rail. |
| U+256D..U+2570 | All four rounded light corners; a quarter circle uses twelve line segments and straight legs. |
| U+2571..U+2573 | Both diagonals and diagonal cross. |
| U+2574..U+257F | Light/heavy half lines and asymmetric straight transitions. |
| U+2580..U+2590 | Full/half blocks, every lower and left eighth fraction, right half. |
| U+2591..U+2593 | Physical 2x2 pixel dithering at 25%, 50%, 75%; globally aligned phase; one mesh per cell. |
| U+2594..U+2595 | Upper and right one-eighth blocks. |
| U+2596..U+259F | All ten named quadrant combinations. |

The scalar/side/weight mapping was checked against the authoritative Unicode [Box Drawing chart](https://www.unicode.org/charts/PDF/U2500.pdf) and [Block Elements chart](https://www.unicode.org/charts/PDF/U2580.pdf). No chart glyphs or fonts were copied.

Solid lines, blocks and fraction boundaries use integer physical edges. Light width is the rounded pixels-per-point value with a one-pixel minimum; heavy width is rounded twice that scale and at least one pixel heavier when the cell permits. Rectangular fills explicitly request pixel rounding. Rounded/diagonal interiors retain egui antialiasing, with pixel-centered straight endpoints and cell clipping. Shade pixels retain the supplied foreground color; no background assumptions or alpha substitution are required. Odd pixel dimensions quantize fractions and shade density to available pixels. At extremely small cells, line/gap/rail distinctions can collapse because fewer physical pixels are available.

## Evidence and remaining gates

- PASS: `rustfmt +1.96.1 --edition 2024 src/desktop_glyphs.rs`.
- PASS: `rustfmt +1.96.1 --check --edition 2024 src/desktop_glyphs.rs`; formatter reports `rustfmt 1.9.0-stable (31fca3adb2 2026-06-26)`.
- Added five focused tests: 125% adjacent light/heavy/double joins with double-rail gaps; Unicode mixed sides and weights; complementary block/quadrant coverage and shade density; repertoire bounds plus dash/arc/diagonal geometry and fallback; painter clip intersection at 125%.
- NOT_RUN: every test, Cargo compilation, clippy, full workspace validation, actual Windows rendering/screenshots, 125% display acceptance and CPU measurement. Worker authorization permits rustfmt only. The tests are authored source, not passing test evidence.
- NOT_RUN: independent non-author review. The lead owns the required single scoped review and all validation/integration fixes.

Source SHA256: `3B7AECD2BEB18B6467172750EFBAE8BF8D1C909749DA7B0D67C4AB5800AD4FE5`.
