# CD-UI-POLISH plan and ownership

Source request: owner ASG in original collaboration log 161, under CD-GATES/CD-AUTH from log 146. This continues the existing native work; no original Crew daemon, configuration, panes or repository push is authorized. Normal updates append log 147 without waking Claude. Only blockers require a peer wake. No real agent/account prompts, transcript copying, paid services, hosted minutes or release publication.

The approved visual direction is a dense native Windows workbench: industrial geometry, Studio/Aurora semantic color family, opaque stepped surfaces, one accent for focus/selection, and native caption/buttons. Log 161 is the design delta authorizing the compact chrome instead of twelve visible F-key buttons. Configured control order, binding semantics, confirmation and overflow access remain mandatory. No animation is needed for this pass; keep reactive repaint and measure four-pane idle CPU.

## Ordered work and acceptance

1. S: follow content theme in the native caption; diagnose B2 using actual client/DWM bounds and captured pixels before changing layout; load installed Segoe UI, JhengHei UI and terminal font fallbacks without redistributing Windows fonts.
2. S-M: consolidate semantic DesktopTokens, typography and spacing. Validate ordinary text >=4.5:1 and muted decoration >=3:1 on its actual surfaces in both themes. Adjust suggested swatches where those numeric requirements conflict.
3. M: full-width accessible agent rows with centered status glyph/dot, selected accent, one AF control, compact Recent search/refresh and splitter; merge tabs and essential actions into one chrome row. Preserve sidebar sizing, pending resume, privacy, focus and IME behavior.
4. M: flush terminal surface with 8-DIP padding, focused outline, subdued unfocused panes, physical-pixel-snapped cell geometry, correct focused/unfocused/IME cursors. Preserve explicit VT colors and mouse/grid coordinate contracts.
5. M-L: keyboard command palette (Ctrl+Shift+P), configured labels/keys and unavailable reasons, procedural box/block glyphs with focused geometry tests. Do not silently forward recognized core commands to PTY.

Windows each-wave gates: pinned Rust1.96.1 fmt, strict workspace/all-target clippy and complete locked tests including desktop. Linux ext4 build/tests retain the portable core gate; no Linux GUI claim. A non-author reviews the UI delta once, with affected rechecks. Actual screenshots: 1920x1080 and 1280x720 physical display configurations, dark/light x zh-TW/en, plus 125% DPI evidence. Record actual client bounds and scaling; a window resize alone is not a display-resolution proof. Actual Bopomofo input, four-pane idle <2%, and remaining lifecycle checks stay separate from headless tests. No new coverage threshold.

## Exclusive worktrees and interfaces

- `cd_polish_style`, Sol6.1 xhigh: D:/CrewDesk-polish-style; only `src/desktop_style.rs` and `docs/team/crewdesk/w3/ui-style-handoff.md`. Own tokens, fonts, shared egui style and contrast tests.
- `cd_toolbar_ui`, Terra6.1 xhigh: D:/CrewDesk-w3-toolbar-ui; only `src/desktop_ui.rs` and `docs/team/crewdesk/w3/ui-polish-handoff.md` (plus its existing toolbar-ui handoff). First close the pending confirmed-local-action and pane-focus findings, then perform the UI delta. No overlapping source author.
- `cd_polish_glyphs`, Sol6.1 xhigh: D:/CrewDesk-polish-glyphs; only `src/desktop_glyphs.rs` and `docs/team/crewdesk/w3/ui-glyph-handoff.md`. Own deterministic terminal box/block painting and geometry tests.
- Lead: integrates exact hashes, declares modules in lib.rs, diagnoses B2, owns all Cargo/runtime/GUI/performance evidence, documentation/report, authorized local commits/pushes. Source workers run rustfmt only; no Cargo, process, IPC or Git mutations. Every worker is not alone in the codebase and must preserve others' changes.

Frozen style API (all crate-visible): `DesktopTokens { bg0, bg1, bg2, bg3, border, text, text2, muted, accent: egui::Color32 }`; `DesktopTokens::resolve(theme: &crate::theme::Theme, light: bool) -> Self`; `apply_style(ctx: &egui::Context, tokens: &DesktopTokens)`; `install_fonts(ctx: &egui::Context) -> bool` returns whether the system MDL2 icon face loaded; constants `FONT_SEMIBOLD` and `FONT_ICONS` name font families. UI owner handles SetTheme only on initial application or a theme transition, and stores icon availability. Style owner may add private helpers/tests, no dependencies or redistributed fonts. Fonts prefer Segoe UI -> JhengHei UI -> built-ins, named Segoe semibold, and Cascadia Mono if installed in a known font directory -> Consolas -> JhengHei -> built-ins.

Frozen glyph API: `paint_terminal_glyph(painter: &egui::Painter, rect: egui::Rect, ch: char, color: egui::Color32) -> bool`. Return false for non-box/block characters. UI calls only for a single scalar in a width-one cell; combining/CJK and other text keep the existing font path. Geometry uses physical-pixel alignment and the caller's clip rectangle. No shared terminal state, input behavior or protocol change.

Both module authors send final hashes and source-only evidence. UI author integrates only those frozen APIs and requests additional ownership before editing another file. The lead records real failures and fixes without disabling tests or relaxing gates. Original toolbar unsupported prefix operations remain a separately inventoried compatibility gap; UI polish does not silently mark them complete. Original Crew copy-wrap updates in log 160 remain separate integration work.
