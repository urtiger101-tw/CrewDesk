# CD-UI-POLISH shared style handoff

Owner: `cd_polish_style`, GPT-6.1 Sol xhigh. Exclusive files: `src/desktop_style.rs` and this handoff. Based on the frozen plan SHA-256 `D93769342767E414A22791F349E8D56BBA671442A50AC7F690FE67ACA5076550` and advisory/owner authorization in original collaboration log 161. Other workers' files were preserved. No Cargo, tests, process/IPC changes, original Crew changes, Git mutations, dependency additions, redistributed fonts, or notice payload were made.

## Frozen API and integration

All exports are crate-visible:

```rust
DesktopTokens { bg0, bg1, bg2, bg3, border, text, text2, muted, accent: egui::Color32 }
DesktopTokens::resolve(theme: &crate::theme::Theme, light: bool) -> Self
apply_style(ctx: &egui::Context, tokens: &DesktopTokens)
install_fonts(ctx: &egui::Context) -> bool
const FONT_SEMIBOLD: &str = "crewdesk-semibold";
const FONT_ICONS: &str = "crewdesk-icons";
```

The lead adds the module behind the same `#[cfg(all(windows, feature = "desktop"))]` condition as `desktop_ui`; `eframe` is a Windows-only optional dependency in this checkout. The UI owner calls `install_fonts` once at startup and retains the returned MDL2 availability flag. MDL2 private-use characters must only be selected when that flag is true; retain text fallback labels otherwise. `FONT_SEMIBOLD` and `FONT_ICONS` are names for `FontFamily::Name(name.into())`. Both names remain bound to the ordinary fallback chain even when the optional installed face is missing.

Call `resolve`/`apply_style` at startup and on an explicit theme change. `apply_style` sets the egui content theme and current style; the UI owner separately sends native `ViewportCommand::SetTheme` on those transitions. No viewport commands, repaint loop, native calls or layout/input changes are introduced here.

## Tokens and typography

| Token | Dark | Light |
| --- | --- | --- |
| bg0 terminal | `#111317` | `#FFFFFF` |
| bg1 chrome | `#16191E` | `#F5F6F8` |
| bg2 hover/code | `#1D2128` | `#ECEEF2` |
| bg3 selected/active | `#252A34` | `#E1E5EB` |
| border | `#2A2F3A` | `#D5D9E0` |
| text | `#E6E8EC` | `#1F2937` |
| text2 | `#A3A9B5` | `#4B5563` |
| muted | `#8F98A5` | `#566171` |
| accent fallback | Aurora sky `#8AB4F8` | `#0E7490` |

The primary surfaces/text follow log 161's Studio/Aurora family. Muted differs from the advisory swatches to keep 11.5-DIP readable captions/headers at the same >=4.5:1 target as body and secondary text on every bg0..bg3 surface; this also satisfies decorative muted >=3:1. The UI author was notified of the final colors and continues to use `text2` for readable secondary labels. Contrast is computed with WCAG sRGB linearization, not a gamma-space brightness estimate.

The configured `theme.accent` is converted from its validated RGB/ANSI color and preserved only if it reaches >=3:1 on all four token surfaces. Otherwise the theme's fallback accent is used. Mono mode uses `text2` for the focus/selection accent. This affects chrome only; explicit VT colors remain caller-owned. Selected text uses opaque bg3 and `text`; accent belongs to focus/selection edges. Weak text and hyperlinks use readable `text2`, rather than alpha-dimmed text or an accent that is only required to meet nontext contrast.

Standard text styles: Heading 11.5 semibold, Body/Button 13, Small 11.5, Monospace 14.5 DIP. The caller handles uppercase section wording. egui 0.33.3 `Style::text_styles` stores `FontId` only, so this module retains the installed face's line metrics; it does not claim to enforce a universal 1.2 line-height or terminal cell geometry. Spacing is item `(8,6)`, button padding `(10,4)`, window/menu margin 8, indent 16, minimum interaction height 28, icon gap 8. Widget radius is 6, windows/menus 8, inactive stroke NONE, all expansions 0. Surfaces are opaque, window/popup shadows disabled, transition and scroll animation disabled. Text cursor blink/input behavior is preserved.

## Installed font reads

Only direct, known basenames in `%WINDIR%/Fonts` (fallback `C:/Windows/Fonts`) and `%LOCALAPPDATA%/Microsoft/Windows/Fonts` are read. No directory traversal or WindowsApps probing occurs in the loader. Each file read is bounded to 32 MiB plus one byte to detect an oversized file. Missing/unreadable optional faces fall through to the next face; no font is copied, registered, downloaded, or written into a system/user font cache.

- Proportional: installed `segoeui.ttf` -> installed `msjh.ttc` face 1 (Microsoft JhengHei UI) -> egui built-ins.
- Named semibold: installed `seguisb.ttf` (`segoeuisb.ttf` alternate advisory filename) -> full Proportional chain.
- Monospace: installed `CascadiaMono.ttf` / `CascadiaMono-Regular.ttf` -> installed `consola.ttf` -> installed JhengHei UI -> egui built-ins.
- Named icons: installed `segmdl2.ttf` -> full Proportional chain. MDL2 is never added to the ordinary text fallback chains.

Read-only local inventory confirmed `segoeui.ttf`, `seguisb.ttf`, `msjh.ttc`, `CascadiaMono.ttf`, `consola.ttf`, and `segmdl2.ttf` in `C:/Windows/Fonts`; the advisory spelling `segoeuisb.ttf` was absent. Raw TTC name-table inspection confirmed `msjh.ttc` face 0 is Microsoft JhengHei and face 1 is Microsoft JhengHei UI. These observations are source/installed-file evidence, not proof that the final app rendered any face or glyph.

## Exact local API references and native-caption caveat

Primary API references were read from `C:/Users/eda/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`:

- `egui-0.33.3/src/style.rs`: `Style`, `Spacing`, `Visuals`, `WidgetVisuals`, `ScrollAnimation::none`.
- `egui-0.33.3/src/context.rs`: `set_theme`, `style`, `set_style`, `set_fonts`; font definitions become active on the next pass.
- `epaint-0.33.3/src/text/fonts.rs`: named family keys, ordered fallback names, `Arc<FontData>`, `FontData::index` for TTC faces.
- `epaint-0.33.3/src/shadow.rs`: `Shadow::NONE`.
- `egui-winit-0.33.3/src/lib.rs:1550`: `ViewportCommand::SetTheme` maps to `window.set_theme`.
- `winit-0.30.13/src/platform_impl/windows/dark_mode.rs:46-80`: Windows dark mode is gated at build 17763 or later. `try_theme` returns Light when the native theme/composition calls fail; its implementation uses undocumented `SetWindowCompositionAttribute` (`:83-123`). Win10 build 19045 passes the source version gate, but this does not prove a dark native caption. The UI owner and lead were notified; actual caption pixels remain a runtime gate.

## Evidence and pending gates

- PASS: frozen plan SHA-256 matched the assigned value.
- PASS: `rustfmt +1.96.1 --edition 2024 src/desktop_style.rs` exited 0, with source formatted successfully.
- Authored, NOT_RUN: both-theme text/muted/accent contrast across every token surface; focus-accent fallback and mono behavior; actual shared-style foreground/background pairings; installed-font priority and missing-face named-family fallbacks. The font-order unit test inspects definitions only and never sends its dummy byte data to the renderer.
- NOT_RUN by source-worker scope: Cargo check/clippy/tests/build, non-author review, final app font/glyph rendering, native caption, screenshots/resolution/DPI matrix, IME, terminal metrics, four-pane idle CPU, lifecycle and other runtime acceptance.

The lead owns integration, compiler/test failure repair, one non-author review, and all runtime evidence. Do not treat rustfmt or installed-file presence as those gates passing.
