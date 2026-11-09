# Round 11 規格：Windows Terminal 式標題列（AcmeUI 無框視窗 ＋ CrewDesk 重繪）

作者：互動設計師（唯讀碼，僅寫本檔）　日期：2026-11-09　依據：`plan.md` 第一節　版本：v1.0（待主控定案）
引用格式 `檔:行` 以 CrewDesk `feat/r11-hub-titlebar`（HEAD 5fb168f）與 AcmeUI rev `99e8b16` 為準。

## 0. 前置查證（已讀碼）
- **AcmeUI 無 API 漂移**：`git diff 99e8b16 origin/master(8b2566e) -- crates/acme-platform Cargo.toml` 為空；`lib.rs` 的 `process_window_requests`（1593–1610）、`resumed`（~635）行號兩版相同。bump 到 8b2566e 對 CrewDesk 無 platform 層影響（差異皆在 acme-ui／gallery／docs）。本機 `D:\AcmeUI-Native` 工作樹停在 1adbfb5（落後 22），A 須先 `git fetch && git switch -c feat/frameless-window origin/master`。
- 現況：`WindowConfig{title,width,height,min_width,min_height,position}`（lib.rs:40–）；`WindowRequest` 僅 SetTitle/Focus/Minimize/Close/SetImeAllowed/SetCursor（waker.rs:79–86）；`CursorIcon` 無對角箭頭（waker.rs:49–60）；`PlatformEvent` 無最大化狀態（lib.rs:133–）。視窗屬性只設 title/inner_size/resizable/min/position（lib.rs:~640）。
- **winit 0.30.13（Windows）已讀**（`~/.cargo/registry/src/*/winit-0.30.13`）：`with_decorations(false)` 不移除 `WS_CAPTION/WS_BORDER`，而是在 `WM_NCCALCSIZE` 把非客戶區吃掉（event_loop.rs:1162–）；`WS_SIZEBOX/WS_MAXIMIZEBOX/WS_SYSMENU` 保留（window_state.rs:258–）→ **Aero Snap（拖到邊緣／Win+方向鍵）、Alt+F4、Alt+Space 系統選單仍可用**；最大化時 client 被限制在 `rcWork`（不蓋工作列，1171–）。無框後客戶區蓋滿整窗，`WM_NCHITTEST` 預設全為 HTCLIENT，故**邊緣縮放須由應用呼叫 `drag_resize_window`**；`drag_window()` 以 `WM_NCLBUTTONDOWN(HTCAPTION)` 進入 OS 模態迴圈，**放開鈕事件不會回到應用**（window.rs:523–560）。`with_undecorated_shadow(true)`（platform/windows.rs:506）給陰影，代價是頂端 1px 線。

## A. AcmeUI-Native 變更（獨立 PR，repo `stevenke1981/AcmeUI-Native`，分支自 origin/master）

### A1. 方案裁決
| 方案 | 優 | 劣 | 裁決 |
|---|---|---|---|
| **A（採用）** winit `with_decorations(false)` ＋ `drag_window` ＋ `drag_resize_window` ＋ `set_maximized` | 全 safe Rust、平台中立、無新依賴；Win10 19045 Snap／雙擊／Alt+F4 皆可 | Win11 最大化鈕「貼齊版面」飛出視窗無（需 HTMAXBUTTON）；拖曳進模態迴圈，release 被吞（以閾值手勢規避，見 B5） | v1 |
| B Win32 子類別（`SetWindowSubclass` 攔 `WM_NCHITTEST` 回 HTCAPTION/HTLEFT…/HTMAXBUTTON） | 原生縮放游標、Snap Layouts、原生雙擊 | 需 `windows-sys` ＋ unsafe ＋ 每幀回傳 caption／按鈕矩形（`WindowRequest::SetCaptionRegions`），與 winit 自己的 wndproc 交錯，風險高 | v2（Win11 Snap Layouts 要求時再做；A 須保持 API 可加性：不要把 v1 型別做成封閉） |

### A2. 確切 API（`crates/acme-platform`）
```rust
// lib.rs — WindowConfig 新增兩欄（Default: decorations=true, undecorated_shadow=true，行為不變）
pub struct WindowConfig { /* 既有欄位 */
    /// false = 無原生標題列／邊框；Windows 保留 Aero Snap、Alt+F4、系統選單。
    pub decorations: bool,
    /// 僅 Windows 且 decorations=false 時有效：DWM 陰影（頂端會有 1px 線）。
    pub undecorated_shadow: bool,
}
// resumed()（lib.rs:~640）：attrs = attrs.with_decorations(config.decorations);
// #[cfg(windows)] { use winit::platform::windows::WindowAttributesExtWindows;
//                   attrs = attrs.with_undecorated_shadow(config.undecorated_shadow); }

// waker.rs — 平台中立型別（不洩漏 winit）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizeEdge { North, South, East, West, NorthEast, NorthWest, SouthEast, SouthWest }

pub enum WindowRequest { /* 既有 6 個 */
    ToggleMaximize,                 // set_maximized(!is_maximized())
    SetMaximized(bool),
    DragMove,                       // window.drag_window()，Err 只 tracing::warn
    DragResize(ResizeEdge),         // window.drag_resize_window(map_resize_edge(e))
    ShowSystemMenu { x: f32, y: f32 }, // 邏輯 client 座標 → show_window_menu(LogicalPosition)
}
pub(crate) fn map_resize_edge(e: ResizeEdge) -> winit::window::ResizeDirection;

pub enum CursorIcon { /* 既有 */ ResizeNwSe, ResizeNeSw }   // → winit NwseResize / NeswResize

// lib.rs — PlatformEvent 新增（Application::event 預設 false，既有實作加 `_ =>` 者不受影響）
MaximizedChanged { window: WindowId, maximized: bool },
```
- `WindowState` 加 `maximized: Option<bool>`；`handle_resize`（lib.rs:1310）在送 `Resized` **之前**比較 `window.is_maximized()`，改變（或 `None`＝首幀）才送 `MaximizedChanged`。Win+↑、拖至頂緣、雙擊皆經 `WM_SIZE` → `Resized`，故單一路徑涵蓋。
- `process_window_requests`（lib.rs:1593–1610）補 5 個 match arm；非 Windows：`DragMove/DragResize` 回 `NotSupported` 時只記錄，不 panic；`ShowSystemMenu` 於不支援平台為 no-op。
- **全專案編譯修補**：`WindowConfig` 為全欄位字面量者共 7 處須改 `..Default::default()`：lib.rs:854/862/898（測試）、278–279（doc 例）、`examples/sdk-consumer/src/main.rs:85–86`、`apps/playground/src/main.rs:610–611`、`apps/gallery/src/main.rs:259/268`。`cargo check --workspace --all-targets` 必過。
- **非 Windows 後備**：CrewDesk 只在 `cfg!(windows)` 設 `decorations:false`；其他平台維持原生標題列，CrewDesk 自繪 caption 按鈕與邊緣縮放整組停用（`ChromeModel.custom_caption=false`）。
- **A 測試（純函式，無視窗）**：(1) `map_resize_edge` 8 向對映；(2) `map_cursor_icon` 含兩新對角；(3) `WindowConfig::default()` 的 `decorations==true && undecorated_shadow==true`；(4) `drain_window_requests`（waker.rs:~150）含新變體且保序；(5) 抽出 `fn maximized_transition(prev: Option<bool>, now: bool) -> Option<bool>` 測 None→首送、不變不送、翻轉送；(6) 既有全部測試與 `cargo fmt/clippy -D warnings` 通過。手動：gallery 加 `--frameless` 旗標驗證拖曳／縮放／最大化（證據截圖）。
- 驗收（A）：Win10 19045 無框視窗可 ① 自頂緣拖到螢幕上緣吸附最大化 ② 最大化後拖回自動還原於游標下 ③ Win+←/→ 半屏 ④ 八向縮放且 min 尺寸仍生效 ⑤ 最大化不蓋工作列 ⑥ Alt+F4／Alt+Space 可用 ⑦ `MaximizedChanged` 在上述每一路徑皆送出。

## B. CrewDesk 標題列

### B1. 版面常數與 ASCII（邏輯 px，1280 寬、側欄關閉）
改 `chrome.rs:11–27`（舊值→新值）：`TITLEBAR_H 46→32`、`TAB_H 26→28`、`TAB_GAP 4→2`、`TAB_PAD 56→74`、`TAB_MIN_W 72→88`、`TAB_MAX_W 240→220`；刪 `TITLEBAR_LEFT/RIGHT`。新增：
`TAB_TOP=4`（頁籤底對齊 bar 底，頂留 4px 作拖曳／縮放）、`TAB_RADIUS=8`、`CLOSE_BTN=20`、`NEWTAB_W=28`、`DROPDOWN_W=20`、`OVERFLOW_W=32`、`CAPTION_W=46`、`CAPTION_H=32`、`EDGE=6`、`CORNER=10`、`DRAG_THRESHOLD=4`、`BRAND_MIN_W=900`、`MENU_W=260`、`MENU_ROW_H=28`、`MENU_HEADER_H=22`、`MENU_PAD=4`、`CLOSE_HOVER=#C42B1C`、`CLOSE_PRESSED=#B02619`。
```
x=0                                                                                         x=1280
┌──┬────────┬───────────────────────┬───────────────────────┬─┬─┬────────────────┬───┬────┬────┬────┐ y=0
│4 │☰ 34×28 │ ╭─▌─────────────────╮  │  ╭──────────────────╮ │+│▾│  (拖曳空白區)  │chip│ ⋯  │ ─  │ □  │ ✕  │
│  │        │ │ C Claude   ● ×  │  │  │ > pwsh        ●  │ │ │ │                │   │32  │46  │46  │46  │ │ y=4..32 tabs
└──┴────────┴─┘ active 28 tall ──└──┴──────────────────┴───┴─┴─┴────────────────┴───┴────┴────┴────┴────┘ y=32 (=TITLEBAR_H)
   toggle 34   tab: [8][glyph16][6][title…][4][state14][2][× 20][4]    +28 ▾20     右群：chip→⋯32→caption 3×46×32
   ▌=2px 主機色條(遠端)   active 與 y=32 以下 body 同色相連；其餘底線 1px c.border（active 區段斷開）
```
- `layout()`（chrome.rs:71）：`titlebar=[0,0,width,TITLEBAR_H.min(height)]`（貼齊視窗，**不再縮 PAD、不畫圓角外框**）；`body_top=(TITLEBAR_H+SPACING).min(status_y)`；sidebar／panes／statusbar 仍用 `PAD`。內容區因此多出 24px 高。`inner_h` 公式只保留給 body。
- 寬度預算（min 720）：toggle 38 + 右群（⋯32+caption138+間距≈190）→ 頁籤區 ≥ 490，扣 `+▾` 52 後仍可放 4 個最小頁籤。品牌字 `CrewDesk` 僅 `width ≥ BRAND_MIN_W` 才畫（現 chrome.rs:196–205 的品牌段改為條件式）。

### B2. 色彩（皆取自 `theme.rs`／`ColorTokens`，深淺自動；不新增調色盤，唯 `CLOSE_*` 兩常數）
| 元素 | 深色（theme.rs:18–48） | 淺色（Theme::light） | token |
|---|---|---|---|
| bar 底 | #181c23 | 淺灰 | `muted` |
| active 頁籤＝body 底 | #0b0d11 | #FAFBFC | `background`（必須等於 `Scene::with_clear` 色，host.rs:~378，才「相連」） |
| inactive／hover 頁籤 | 透明／`ghost_hover` #242a34 | 同 token | `ghost_hover` |
| 邊線 | #252a33 | token | `border`（active 的上／左／右 1px；底不畫） |
| caption hover／pressed | `ghost_hover`／`ghost_pressed` | 同 | — |
| close hover／pressed／字 | #C42B1C／#B02619／#FFFFFF | 同 | 白字對 #C42B1C 對比約 5.7:1（≥4.5） |
| 視窗失焦 | 頁籤字、caption 字改 `muted_foreground` | 同 | `ChromeModel.window_focused` |
| 主機色條 | `[info,success,warning,danger,accent,primary][fnv1a(name)%6]` | 同 | 本機無色條 |
- 圓角頁籤：`paint` 僅有均勻圓角 quad（canvas.rs `panel`），故「**push_clip(tab 矩形) → panel([x,y,w,h+TAB_RADIUS], …, TAB_RADIUS) → pop_clip**」使下緣被裁平＝上圓下平。hover 頁籤同法、無邊線。

### B3. 元件行為
- **頁籤**：點＝`SwitchTab`（保留 host.rs:681 雙擊改名）；× 僅在「active 或 hover 該頁籤」且 `model.can_close_tab` 時繪製與註冊（點 ×＝`CloseTab(id)`，**不**觸發 SwitchTab）；中鍵點頁籤＝`CloseTab`。**待依賴**：daemon 目前無關閉分頁（`grep CloseTab src` 全空；desktop_model.rs:90–135 無對應 `GuiAction`）→ 主控於 Wave 0 加 `GuiAction::CloseTab{tab_id,confirmed}`＋`GridAction::CloseTab`，未完成前 `can_close_tab=false`，× 不顯示（B 的測試用 model 直接設 true）。關閉含執行中程序，沿用 `ClosePane` 式確認對話框（新 `Dialog::CloseTab{tab_id,title}`，由主控在 model.rs 定義）。
- **遠端徽章**：`TabModel.host: Option<HostBadge{name,hue}>`；`None`＝本機不顯示。有值＝頁籤頂 2px 色條；寬 ≥160 時標題尾加 muted `· name`；tooltip 顯示 `name › title`。
- **`+`**＝`NewTab`（沿用，host.rs:445）；**`▾`**＝`ToggleNewTabMenu`；`+` 與 `▾` 緊接最後一個頁籤（WT 式），頁籤區預留其 52px 再分配寬度；`tab_widths`（chrome.rs:330）邏輯保留，僅改常數。
- **新分頁選單 `NewTabMenu`**（model.rs，主控定義）：
```rust
pub struct NewTabMenu { pub entries: Vec<NewTabEntry> }
pub struct NewTabEntry {
    pub id: String,                 // "local:default" | "<machine_id>\u{1f}<profile>"（hub 階段）
    pub machine: String, pub machine_is_local: bool,
    pub profile: String, pub agent: Option<String>,   // 顯示用 glyph（C/X/A/>）
    pub enabled: bool,              // false＝灰、點擊 no-op、tooltip「Coming with hub」
}
impl NewTabMenu { pub fn placeholder() -> Self }  // Local › Default shell(enabled) / claude / codex / agy（皆 enabled=false）
```
  呈現：浮層 `MENU_W=260`，錨定 `▾` 左下，超出右緣則右對齊視窗；依 `machine` 分組（組頭 `MENU_HEADER_H`，11px muted；列高 28，列 = `[glyph] profile` + 右側快捷鍵）；底部分隔後固定列「Settings…」`OpenSettings`、「Machines…」`OpenMachines`。選列＝`NewTabFrom(id)`（host：`"local:default"`→`GuiAction::NewTab`，其餘 enabled=false 不可達）。
- **⋯ 溢出選單**（裁決：**收進選單**，不留文字鈕——`+ Tab`/`+ Pane`/`AutoFocus: tabs`/`EN`/`ⓘ`/`⏏` 六鈕合計約 380px，在 720 寬會擠壓頁籤）。常駐於右群的只有：需要你 chip（`NextAttention`，保留 chrome.rs:248）、`⋯`（`ToggleOverflowMenu`）、caption×3。左端 `☰`（`ToggleSidebar`）保留。選單項（`MENU_W`，列高 28）：`New pane  Alt+Shift+D`(`NewPane`)、`AutoFocus: {mode}`(`ToggleAutofocus`，非 off 者前置 ✓)、`Switch language  Ctrl+Shift+L`(`ToggleLanguage`)、分隔、`Settings…`、`Machines…`、`About`(`OpenAbout`)、分隔、`Quit all sessions`(`OpenQuit`，`danger` 色)。`titlebar_actions()`（chrome.rs:159）改名 `overflow_items(zh, autofocus) -> Vec<MenuItem>`，原測試（chrome_tests.rs:147–161）隨之改寫。
- **彈出選單通則**：同時僅一個（`ChromeModel.menu: Option<MenuState{kind:MenuKind{NewTab,Overflow}, selected:usize}>`）；開啟時註冊全窗 `CloseMenu` 隱形底（範圍 `[0,TITLEBAR_H,w,h-TITLEBAR_H]`，不蓋標題列），其上才是浮層；任何非「同選單切換／選單項」之 `run_action` 先關選單；`Esc` 關閉；點外部關閉且**該次點擊不穿透**。
- **Caption 鈕**（僅 `custom_caption`）：三鈕 46×32 緊貼右緣（x=w-138/-92/-46，y=0），無圓角、無邊線。字型：新增 `Face::Icon`＋`Fonts.icon: Option<String>`（paint.rs:18、58–）；Windows 依序偵測 `%WINDIR%\Fonts\SegoeIcons.ttf`→"Segoe Fluent Icons"，否則 `segmdl2.ttf`→"Segoe MDL2 Assets"，皆無→None。字碼 `E921`最小化／`E922`最大化／`E923`還原／`E8BB`關閉，字級 10px、`label_centered`。**後備（icon=None）**：最小化＝10×1 quad；最大化＝10×10 透明填滿＋1px 邊框 `framed`；還原＝兩個 8×8 框（後框以兩條 1px quad 畫 L 形）；關閉＝UI 面字元 `×` 18px（Scene 無斜線圖元，故不畫對角線）。最大化鈕字碼隨 `ChromeModel.maximized` 切換。
- **拖曳區**：標題列矩形先註冊 `UiAction::TitleDrag`（最底層）；之後任何控制項在其上，故「**任何不屬於互動元件的標題列像素**」＝拖曳區（含頁籤頂 4px 間隙、頁籤右側空白、品牌字、最大化時亦同）。
- **邊緣縮放**（`custom_caption && !maximized`）：視窗四邊 `EDGE=6`，四角 `CORNER=10×10` 為對角；頂邊 6px 會蓋住頁籤頂 2px 與 caption 鈕頂 4px（與 WT 一致，接受）。游標：南北＝`ResizeVertical`、東西＝`ResizeHorizontal`、NW/SE＝`ResizeNwSe`、NE/SW＝`ResizeNeSw`。**判斷先於 `hit_at`**（見 B5），對話框開啟時仍有效。
- **Dialog 與標題列**：`chrome::dialog` 的 window 參數改傳 `[0,TITLEBAR_H,w,h-TITLEBAR_H]`（host.rs:~414），標題列不被遮暗；`titlebar()` 在 `model.dialog != None` 時**只註冊 `TitleDrag` 與 caption 三鈕**，頁籤／`+`／`▾`／`⋯`／chip／`☰` 僅繪製（降低對比 alpha 0.5）不註冊 hit。
- **視窗外框**：新 `chrome::window_frame(canvas, rect, maximized)`，未最大化時沿視窗外緣畫 1px `border`（遮掉 DWM 陰影頂端 1px 線，Win10 無圓角），最大化不畫；host.paint 最後呼叫、不註冊 hit。
- **Tooltip**（`tooltip_text`，chrome.rs:261，沿用「下方、不註冊 hit、dialog 時隱藏」）新增：`WindowMinimize` Minimize／最小化、`WindowToggleMaximize` Maximize|Restore Down／最大化|還原（隨狀態）、`WindowClose` Close／關閉（Alt+F4）、`CloseTab` Close tab／關閉分頁、`ToggleNewTabMenu` New tab menu／新分頁選單（Ctrl+Shift+Space）、`ToggleOverflowMenu` More／更多、`SwitchTab(id)` 需 model 取標題與主機 → 簽章改 `tooltip_text(zh, action, model)`。

### B4. 新增 `UiAction`（`canvas.rs:11`，**主控 Wave 0 先 commit**；derive 已含 Eq，`String` 可用）與處理位置
| 變體 | 觸發 | 處理（檔） |
|---|---|---|
| `WindowMinimize` | caption 鈕 | host.rs `run_action` → `requests.push(WindowRequest::Minimize)` |
| `WindowToggleMaximize` | caption 鈕／標題列雙擊 | 同 → `WindowRequest::ToggleMaximize` |
| `WindowClose` | caption 鈕 | 同 → `WindowRequest::Close`（等同今日原生 ✕：`CloseRequested`，守護程序續跑；**不**另加對話框，與 host.rs:465 `QuitAll` 區分） |
| `TitleDrag` | 標題列空白 | **不進 `run_action`**；`press_at` 特判開 `Press::Caption`（B5）；`run_action` 列入 no-op 臂（host.rs:557 與 `PaneBody|Swallow` 並列） |
| `CloseTab(u64)` | 頁籤 ×／中鍵 | host.rs：`can_close_tab` 為真才 `set_dialog(Dialog::CloseTab)`；確認後 `GuiAction::CloseTab` |
| `ToggleNewTabMenu` / `ToggleOverflowMenu` | `▾`／`⋯`／Ctrl+Shift+Space | host.rs：切換 `self.menu` |
| `CloseMenu` | 點選單外 | host.rs：`self.menu=None` |
| `NewTabFrom(String)` | 新分頁選單列 | host.rs：`"local:default"`→`GuiAction::NewTab`，關選單 |
| `SelectMenuItem(usize)` | 溢出選單列／鍵盤 Enter | host.rs：取 `chrome::menu_items(kind,model)[i].action` 遞迴 `run_action`，關選單 |
繪製與 hit 註冊皆在 chrome.rs（`titlebar`、新 `caption_buttons`、新 `menu`）。

### B5. 指標與命中順序（host.rs；新純邏輯放 **新檔 `frame.rs`**，由 B 獨有）
`frame.rs` 提供（皆純函式／小狀態，可單測，不碰視窗）：
```rust
pub const EDGE: f32 = 6.0; pub const CORNER: f32 = 10.0; pub const DRAG_THRESHOLD: f32 = 4.0;
pub fn edge_at(w: f32, h: f32, p: (f32,f32), maximized: bool) -> Option<acme_platform::ResizeEdge>;
pub fn edge_cursor(e: ResizeEdge) -> CursorIcon;
pub struct TitlePress { pub origin: (f32,f32) }                   // 按下於 TitleDrag
pub fn exceeds_threshold(origin:(f32,f32), now:(f32,f32)) -> bool; // 距離 > 4
pub struct TitleClicks { /* last: Option<(Instant,(f32,f32))> */ }
impl TitleClicks { pub fn click(&mut self, now: Instant, p:(f32,f32), window: Duration) -> bool } // 第二擊≤DOUBLE_CLICK 且≤4px → true
```
命中順序（`press_at`，host.rs:778，**依序，先中先止**）：① `Press::Header` 進行中→維持既有（取消拖曳）；② `custom_caption && edge_at(...)` 有值→`requests.push(DragResize(edge))`，`self.press=None`，`pointer.pressed=false`（模態迴圈會吞 release）；③ `hit_at`：`TitleDrag`＋左鍵→`self.press=Some(Press::Caption(TitlePress{origin}))`（**不立即 DragMove**）；其餘動作走既有 `Press::Chrome`。
`pointer_moved`（host.rs:822）：若 `Press::Caption` 且 `pointer.pressed` 仍真且 `exceeds_threshold`→`requests.push(DragMove)`，`press=None`，`pointer.pressed=false`（拖離最大化由 OS 還原於游標下）；`pointer.pressed` 已假則丟棄，避免模態迴圈在鈕已放開時啟動。
`pointer_button` 放開（host.rs:732）：`Press::Caption` 未超閾值＝一次點擊→`TitleClicks.click()` 為真則 `run_action(WindowToggleMaximize)`。右鍵於 `TitleDrag`→`ShowSystemMenu{x,y}`。
`sync_cursor`（host.rs:855）：先 `edge_at`→`edge_cursor`，否則原邏輯。事件：`PlatformEvent::MaximizedChanged{maximized,..}` 新 arm（host.rs:~1178 `event()`）→`self.maximized=…; true`（重繪）。`FocusChanged{gained:false}` 既有路徑（host.rs:~1236）再清 `Press::Caption`。
**為何用閾值**：`drag_window` 的 OS 模態迴圈吞掉放開事件，若按下即呼叫，雙擊與一般點擊都會失去 release，`Press`／`pointer.pressed` 殘留。

### B6. 鍵盤與復原路徑
- 既有（shortcuts.rs:162–181 HELP、`ctrl_shift` 56–68）：Ctrl+Shift+T 新分頁、Ctrl+Tab／Ctrl+Shift+Tab 切換、Ctrl+Shift+W 關**窗格**（同 WT）、Ctrl+Shift+B 側欄、Ctrl+Shift+L 語言、Alt+Shift+D 分割。
- 新增（shortcuts.rs，主控）：**Ctrl+Shift+Space＝`ToggleNewTabMenu`**（WT 同鍵；`ctrl_shift` 匹配 `' '`，加進 HELP 與 shortcuts 測試，並確認 Ctrl+Space（無 Shift）仍直通終端——現有「未綁定組合」表 shortcuts.rs:330–353 補一列）。不綁 Ctrl+Alt+數字（Windows 上 AltGr＝Ctrl+Alt，會吃字元）、不綁 Alt+數字（readline 使用）。
- **選單開啟時**（host.rs `event()` Key 分支，在 `shortcut` 判斷之前插 `if let Some(menu)=&mut self.menu {…}`）：↑／↓ 移動（略過 disabled、環繞）、Home／End、Enter＝`SelectMenuItem(selected)`、Esc 關閉並**不**送到終端、其他鍵吞掉（與 `dialog_key` 同風格）；滑鼠 hover 同步 `selected`。關閉後焦點回到終端窗格（無額外焦點環；標題列控制項**不進 Tab 序**，維持現有「滑鼠＋快捷鍵」模型，列為已知限制，Alt+Space 系統選單可作鍵盤 min/max/close 後備）。
- 失敗／回復：DragMove 失敗（`NotSupported`）僅 log，雙擊仍可最大化；`MaximizedChanged` 未到前 glyph 以 `maximized=false` 起算，首幀 Resized 後即校正；選單開啟時失焦→關閉選單；對話框開啟時 caption／拖曳／縮放照常。

## C. 檔案所有權與整合

### C1. 實作者 A（AcmeUI repo，另一 worktree）：`crates/acme-platform/src/{lib.rs,waker.rs}`，及 7 處 `WindowConfig` 字面量（見 A2）、gallery `--frameless`（可選）。**不得**動 CrewDesk。產出 PR；merge 後 bump rev。
### C2. 實作者 B（CrewDesk）— 名下檔案
`src/desktop_acme/chrome.rs`、`chrome_tests.rs`、**新增** `frame.rs`（含其 `#[cfg(test)]`）、`paint.rs`（僅加 `Face::Icon` ＋ `Fonts.icon` 偵測＋ `has_icon_font()`，約 25 行）、`host.rs`（僅下列行）：
| host.rs 位置 | 修改 |
|---|---|
| :22 import | 加 `ResizeEdge`、`WindowRequest` 新變體（須 A 合併後方可編譯；合併前 B 於本機以 `[patch]` 指向 A 的分支開發，不入 commit，見 C4） |
| :68–74 `enum Press` | 加 `Caption(frame::TitlePress)` |
| :76–115 `struct Host` ＋ :120 `new` | 加 `maximized: bool`、`menu: Option<MenuState>`、`title_clicks: frame::TitleClicks` |
| :239 `chrome_model` | 填 `maximized`、`window_focused: self.app.window_focused`、`custom_caption: cfg!(windows)`、`can_close_tab: false`、`menu`、`new_tab_menu: NewTabMenu::placeholder()`；`TabModel.host=None` |
| :366 `paint` | 順序：panes→statusbar→`titlebar`→`caption_buttons`→（有選單）`menu`→`dialog(rect 自 TITLEBAR_H 起)`→`window_frame`；caption 在 dialog 之後註冊以保最上層 |
| :439 `run_action` | 新 8 臂（B4）；頂端「非選單動作先關選單」 |
| :732 `pointer_button`、:778 `press_at`、:822 `pointer_moved`、:855 `sync_cursor` | B5 |
| :1178 `event` | `MaximizedChanged` 臂；Key 分支插選單鍵處理 |
**app.rs 無需修改**（`window_focused` 已存在；版面變更經 `sync_area(layout.panes)` 自動傳遞）。
### C3. 主控整合（Wave 0 先 commit 契約，B 才動工）
`canvas.rs`（`UiAction` 新變體）、`model.rs`（`ChromeModel.{maximized,window_focused,custom_caption,can_close_tab,menu,new_tab_menu}`、`TabModel.host`、`HostBadge`、`NewTabMenu/NewTabEntry`、`MenuState/MenuKind`、`Dialog::CloseTab`）、`shortcuts.rs`（Ctrl+Shift+Space＋HELP＋測試）、`mod.rs:51`（`WindowConfig{ decorations: !cfg!(windows), ..}` ——即 Windows 為 false；`undecorated_shadow:true`）、`Cargo.toml:53–56` 與 `Cargo.lock`（4 個 acme-* 同 rev 同步 bump 至 A 的 merge commit）、`desktop_model.rs`/`desktop_protocol.rs`/daemon（`CloseTab`，與 hub 工作排程）、CHANGELOG／文件、`initial_window_bounds`（desktop_lifecycle.rs:21，確認以 client＝外框尺寸仍正確）。
### C4. 時序
Wave 0：主控 commit 契約（可與 A 並行起手，因 B 的純繪製／hit 邏輯不依賴 `ResizeEdge`）。B 先做 chrome.rs＋frame.rs＋測試（`frame.rs` 可先用本地 `enum Edge`，整合時換成 `acme_platform::ResizeEdge`）。A merge → 主控 bump rev → B 收尾 host.rs → 審查（獨立 Sonnet，須在 Win10 實機重現）。

## D. 測試與驗收
### D1. 必加測試
- **B / chrome_tests.rs**（改既有 + 新增）：①`layout`：titlebar `[0,0,W,32]`、body_top=40、tiny 視窗不為負（改 :10、:52、:57–80）；②titlebar 註冊 `TitleDrag` 為**首個** hit，且空白點 `hit_at` 解析為 `TitleDrag`；③頁籤右側 × 僅 active／hover 且 `can_close_tab` 時註冊，× 區域點擊解析為 `CloseTab` 而非 `SwitchTab`；④`+`、`▾` 位於最後頁籤右側並在頁籤溢出時仍可見；⑤caption 三鈕尺寸 46×32、x 位置貼右緣、`custom_caption=false` 時不註冊；最大化時第二鈕為還原 glyph 與 tooltip；⑥close hover 填色＝`#C42B1C` 且字為白（掃 scene 命令）；⑦`dialog!=None` 時僅 `TitleDrag`＋caption 三鈕有 hit；⑧新分頁選單：placeholder 條目、disabled 列點擊不產生 `NewTabFrom`、錨定超出右緣時右對齊、鍵盤 selected 略過 disabled；⑨溢出選單項順序與 en/zh 標籤、AutoFocus ✓；⑩遠端徽章：`host=Some` 有色條，`None` 無；fnv1a 色相穩定；⑪active 頁籤填色＝`background`、非 active＝透明；⑫icon 字型缺失走後備繪製（以 `Fonts` 注入 None）；⑬深淺兩主題各跑一次 titlebar 無 panic 且文字對比 ≥4.5（沿用 theme.rs:151 測試手法）；⑭tooltip 新臂 zh／en。
- **B / frame.rs**：`edge_at` 八向＋角落優先於邊、`maximized=true` 恆 None、視窗小於 2×EDGE 不 panic；`exceeds_threshold` 邊界（=4 不觸發）；`TitleClicks`：雙擊成功、逾時／位移 >4px 失敗、第三擊不連鎖。
- **B / host.rs 測試**（沿用 :1360 `host()` 夾具）：caption 三動作各產生對應 `WindowRequest`；點擊空白不產生 `DragMove`，移動 >4px 且 pressed 才產生一次；邊緣按下產生 `DragResize` 且不留 `press`；`MaximizedChanged` 更新 `maximized`；選單開啟時 Esc 不進終端；失焦清 `Press::Caption`。
- **shortcuts（主控）**：Ctrl+Shift+Space → `ToggleNewTabMenu`；Ctrl+Space 仍 None。
- **A**：見 A2 測試清單。
- 共同：`cargo +1.96.1 fmt --all --check`、`clippy --locked --workspace --all-targets -- -D warnings`、隔離環境測試（見 AGENTS.md）。

### D2. 驗收清單（Human／Agent／Control 三檢，docs/principles.md）
視覺（Win10 19045，深淺各一，100% 與 150% DPI，寬 720／1280／1920）：
1. [ ] 只剩一層標題列；無原生 min／max／close；頂部無縫隙或黑線（陰影 1px 已被 `window_frame` 蓋住）。
2. [ ] active 頁籤上圓角、與下方 body 同色相連，底線在其下斷開；inactive 無邊框、hover 淡底。
3. [ ] 頁籤 × 只在 active／hover 出現；`+`／`▾` 緊貼最後頁籤；頁籤過多時 active 永遠可見。
4. [ ] caption 鈕 46×32；close hover 紅 #C42B1C＋白字；失焦時字變暗；最大化時為還原圖示。
5. [ ] 字型後備：暫時改名 `SegoeIcons.ttf`／`segmdl2.ttf` 偵測失敗時仍可辨識四種圖示。
6. [ ] ⋯ 選單與新分頁選單位置、列高、分組、disabled 樣式符合 B3；720 寬不與頁籤重疊。
行為：
7. [ ] 空白處拖曳可移動；拖到上緣吸附最大化；最大化狀態拖回還原於游標下；雙擊空白最大化／還原；單擊空白不移動視窗、不殘留按下狀態。
8. [ ] 邊緣 6px 八向縮放且游標正確；最大化時無縮放區；尊重 min 720×440。
9. [ ] Win+方向鍵、Alt+F4、Alt+Space 系統選單可用；右鍵標題列空白開系統選單。
10. [ ] 最小化、最大化／還原、關閉（等同舊原生 ✕）正確；關閉後守護程序仍在。
11. [ ] 頁籤：點選、雙擊改名（既有）、中鍵／×（`can_close_tab` 開啟後）確認後關閉。
12. [ ] Ctrl+Shift+Space 開新分頁選單，↑↓／Enter／Esc 可用；Ctrl+Shift+T、Ctrl+Tab 不退化；終端內 Ctrl+Space 仍送終端。
13. [ ] 開啟任一對話框時，caption／拖曳／縮放仍可用，頁籤與選單鈕不可點。
14. [ ] 側欄開關、窗格版面、終端行列數在新版面下正確（`sync_area` 無溢出）；多一層 24px 內容高。
15. [ ] 非 Windows 建置：維持原生標題列，無 caption／邊緣縮放，單元測試全綠。

## E. 風險與未決（需主控裁決）
- `CloseTab` 後端不存在（B3）：是否納入本輪 Wave 0？預設：× 先隱藏。
- Win11 Snap Layouts（最大化鈕 hover 飛出）v1 不做，列 v2（方案 B）。
- 頂邊 6px 縮放區蓋住 caption 鈕頂 4px；若審查認為誤觸，可降為 4px（只改 `EDGE_TOP` 常數）。
- 150%+ DPI 的 `drag_window` 座標與 `PointerMoved` 邏輯座標一致性須實機驗證（winit 內部用實體座標，應無差；標為 NOT_RUN）。
- `Fonts` 偵測以檔案存在判斷，未驗證使用者自訂字型目錄；後備繪製覆蓋。

```text
Agent Role: ux_designer (team-ux-designer), design-spec author, read-only on source
Instruction File: D:\CrewDesk\AGENTS.md; D:\CrewDesk\docs\team\r11-hub-titlebar\plan.md (section 1); role file agents/ux_designer not present (not required; no agents/ux_designer/AGENTS.md read)
Assigned Task: write implementation-ready WT-style titlebar spec (AcmeUI frameless API + CrewDesk titlebar + ownership/tests/acceptance)
Files Modified: D:\CrewDesk\docs\team\r11-hub-titlebar\spec-titlebar.md (new, only file written)
Tests Executed: none (spec only). Read-only checks: git diff 99e8b16..origin/master on acme-platform+Cargo.toml = empty (PASS); winit 0.30.13 source read for decorations/NCCALCSIZE/drag APIs
Verification Results: PASS = API drift check, winit behaviour citations. NOT_RUN = any build, visual render, Win10 behaviour, 150% DPI drag. Contrast 5.7:1 for #FFFFFF on #C42B1C is hand-computed, not tool-verified
Unresolved Issues: CloseTab has no daemon/protocol support; Win11 Snap Layouts deferred; top-edge 6px overlap; agents/ux_designer role file not found/not read
Handoff Notes: owner next = supervisor (lead) to finalize contract (canvas.rs UiAction, model.rs types, shortcuts, mod.rs config, Cargo rev bump) then dispatch implementers A (AcmeUI) and B (chrome.rs/frame.rs/host.rs); independent review by a different instance
```
