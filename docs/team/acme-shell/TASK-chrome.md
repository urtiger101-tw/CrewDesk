# Task: `src/desktop_acme/chrome.rs` (owner: worker A)

Create `src/desktop_acme/chrome.rs` (the lead already declared `mod chrome;`). Read
`BRIEF.md` first.

## API (implement exactly)

```rust
pub struct ShellLayout {
    pub titlebar: [f32; 4],
    pub sidebar: Option<[f32; 4]>,
    /// Where pane frames go; `PaneView::frame` is relative to its origin.
    pub panes: [f32; 4],
    pub statusbar: [f32; 4],
}
/// Window padding 10, spacing 8, titlebar height 46, statusbar 30, sidebar width 280
/// (only when open). Never negative sizes, even for tiny windows.
pub fn layout(width: f32, height: f32, sidebar_open: bool) -> ShellLayout;
pub fn titlebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel);
pub fn sidebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel);
pub fn statusbar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel);
/// "No panes in this tab"/"此分頁沒有窗格" when connected, else
/// "Connecting to the CrewDesk daemon…"/"正在連線 CrewDesk 常駐程式…", centred.
pub fn empty_panes(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel);
/// Modal: full-window dim backdrop (hit = CloseDialog), centred card (hit = Swallow,
/// registered after the backdrop), title, body, buttons (registered after the card).
/// Rename shows the field text, the preedit drawn underlined at the caret, a caret bar,
/// and the error in danger colour. Returns the IME caret rect `[x, y, w, h]` for the
/// rename field, else None. Draws nothing and returns None for `Dialog::None`.
pub fn dialog(canvas: &mut Canvas<'_>, window: [f32; 4], model: &ChromeModel) -> Option<[f32; 4]>;
```

Behaviour per `ui/components/titlebar.slint`, `tab-strip.slint`, `sidebar.slint`,
`agent-list.slint`, `recent-list.slint`, `statusbar.slint`, `dialogs.slint`:

- Panels: titlebar/sidebar/statusbar are `canvas.panel` with `surface` fill and `border`
  edge (radius lg for titlebar, md for others).
- Titlebar, left to right: `ToggleSidebar` (Icon kind, "◧" when open, "☰" when closed),
  brand "CrewDesk" bold 15, tabs (28 high capsules, 6px state dot via `state_color`,
  active = `primary` fill; hit `SwitchTab(id)` — the host turns a double click into
  rename), then right-aligned: `NewTab` ("+ Tab"/"+ 分頁"), `NewPane` ("+ Pane"/"+ 窗格"),
  `ToggleAutofocus` ("AutoFocus: <mode>"/"自動焦點：<mode>", Accent kind when mode != "off"),
  `ToggleLanguage` ("EN" when zh, else "中"), `OpenAbout` ("ⓘ" Icon), `OpenQuit` ("⏏" Icon).
  Tabs take the remaining width; elide titles; drop tabs that do not fit.
- Sidebar (padding 12, section spacing 14): WORKSPACES/工作區 rows (30 high);
  LAYOUT/版面 three Icon buttons `Layout("even-horizontal" | "even-vertical" | "tiled")`
  ("▥","▤","▦"); AGENTS/代理 rows (34 high, title + state chip; hit `FocusAgent`), empty
  text "No agents reported yet"/"尚無代理回報"; RECENT SESSIONS/最近工作階段 header with "↻"
  Icon `RefreshSessions`, then rows (title 12 + detail 10, 40 high, spacing 6, hit
  `Resume(id)` unless pending; pending drawn with muted colours) clipped to the remaining
  height and shifted up by `recent_scroll` (push_clip/pop_clip; no hits for rows fully
  outside the clip).
- Statusbar: connection chip (connected=success, connecting=info, else warning), AutoFocus
  chip (info unless "off" → muted_foreground), "Agents: N"/"代理：N" (muted), notice
  right-aligned in warning colour (elided), "Built with AcmeUI" (muted).
- Dialogs: Quit ("Quit all sessions?"/"結束全部工作階段？", body "This stops the daemon and
  every pane."/"這會停止常駐程式和所有窗格。", Cancel/取消 → CloseDialog, "Quit all"/"全部結束"
  Accent → QuitAll). About ("About CrewDesk"/"關於 CrewDesk", "Native desktop workspaces for
  coding agent teams."/"為程式代理團隊打造的原生桌面工作區。", "Built with AcmeUI-Native",
  Close/關閉 → CloseDialog). Rename ("Rename tab"/"重新命名分頁", 32 high field with `input`
  fill and `ring` edge, Cancel → CloseDialog, "Rename"/"重新命名" Accent → SubmitRename).
  Card width min(420, window - 40), `surface_overlay` fill, backdrop = `background`
  with alpha 0.7. Caret positions are char indices (`RenameField::caret`), never bytes.

## Tests (in the file, `#[cfg(test)] mod tests`)

Build a `Canvas` like `canvas.rs` tests do. Cover at least: layout with/without sidebar
and a 200x120 window (no negative sizes, panes area between titlebar and statusbar);
titlebar registers every action above and one `SwitchTab` per tab; sidebar registers
`Layout` x3, `FocusAgent` per agent, no `Resume` for a pending row and none for rows
scrolled fully out; statusbar registers no hits and its scene validates; each dialog
registers CloseDialog first then Swallow, then its buttons; rename returns an IME rect
inside the card; `Dialog::None` draws nothing; zh labels are used when `model.zh`.
