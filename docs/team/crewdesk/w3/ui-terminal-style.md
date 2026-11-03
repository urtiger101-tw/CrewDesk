# CrewDesk terminal-style UI handoff

Date: 2026-11-03  
Owner: `src/desktop_ui.rs` and this handoff only.

## Source and change

- Input `desktop_ui.rs` SHA-256: `7334F7B9B899520149B7B26F8B5AB0E16FBB35A9D2F2D3D045F32730435D0D46`.
- Output `desktop_ui.rs` SHA-256: `9911CDDDA9AF679A484456A6B3638C66E27061C2F6DC6886E6167ABED9C4D8E8`.
- Existing palette focus restoration, CJK block-cursor lead selection, accent-text contrast handling, and log161 interaction requirements were retained.

## Visual edits

- Applied the existing monospace family to tab labels, connection/status hints, command-palette title/search/actions, menu action labels, and agent title/state/pane metadata.
- Control labels now show the configured key in restrained brackets, for example `[F2] Split`; localized names, configured ordering, unavailable reasons, direct actions, and prefix bindings still come from the same model data.
- Kept the 36-DIP chrome row and terminal grid/cell layout. Tabs use a 1px token border with the existing 2px accent underline for the active tab. Added 1px token separators along the existing top and bottom panel edges without adding widgets or panel height.
- Continued to resolve colors through `DesktopTokens`, preserving light/dark switching, readable text colors, semantic state glyphs, explicit VT colors, and the existing Studio/Aurora palette.

## Preserved behavior

The change does not alter configured actions, overflow access, focus restoration, keyboard routing, composition/IME handling, accessible widget names, reactive backend repaint, terminal pointer mapping, or physical-pixel cell snapping. The original full-width selectable agent row, centered status glyph, pane ID and focus outline remain.

## Evidence and limits

- PASS: `rustfmt +1.96.1 --edition 2024 src\desktop_ui.rs` (exit 0).
- PASS: targeted source inspection and SHA-256 calculation.
- NOT_RUN by the assigned source-only scope: Cargo, tests, runtime, IPC, native GUI/screenshots, screen-reader behavior, Bopomofo input, and actual 125% DPI rendering. Lead integration and final acceptance remain pending.
