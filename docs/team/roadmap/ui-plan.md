# CrewDesk UI 與互動計畫

以下 UI1–UI10 為提案 IDs；尺寸是設計計算，不是實機驗證結果。現行 source 優先於 `docs/design/crewdesk-spec.md`、`docs/design/slint-shell.md` 等歷史 stack／titlebar 設計。

## UI1｜資訊架構與 720×440 shell

### 資訊層級

```text
Window
├─ Titlebar：sidebar toggle／active hub 的 tabs／+／▾／⋯／caption buttons
├─ Sidebar
│  ├─ Hub selector
│  ├─ 工作區 tree：workspace → tab → pane
│  ├─ Agents：live agents → 已確認關聯的 subagents
│  ├─ Recent：有來源標示的歷史 sessions
│  └─ 版面／機器／設定入口
├─ Workspace：daemon layout 中的 terminal panes／read-only view panes
└─ Statusbar：active hub／connection／attention／問題詳情

Settings
├─ 一般：language、terminal font、snap
├─ Profiles：本機啟動設定
├─ 機器與 LAN
├─ Sessions／subagents：來源、啟用範圍、隱私
└─ 診斷與關於
```

不在同一層混放「正在執行的 agent」與「可恢復的歷史 session」。選 live row 是聚焦；開 Recent 是建立新 pane，兩者文案與圖示不同。

### 沿用的 geometry

來源：`src/desktop_acme/chrome.rs`、`caption.rs`、`terminal.rs`、`geometry.rs`。

| 元件 | 現有尺寸 |
|---|---:|
| Titlebar | 32 |
| Tab／一般 control | 28 |
| Caption buttons | 每個 46×32，共 138 寬 |
| 外距／區域間距 | 10／8 |
| Sidebar | 280 寬 |
| Statusbar | 30 高 |
| Pane header／pane gap | 26／6 |
| Terminal 總 inset | X=16、Y=36 |
| Terminal minimum | 20 columns × 5 rows |

將 720×440 傳入目前 `chrome::layout()`：

| 區域 | `[x, y, width, height]` |
|---|---|
| Titlebar | `[0, 0, 720, 32]` |
| Sidebar | `[10, 40, 280, 352]` |
| Panes，sidebar 開啟 | `[298, 40, 412, 352]` |
| Panes，sidebar 關閉 | `[10, 40, 700, 352]` |
| Statusbar | `[10, 400, 700, 30]` |

**Assumption：**上述用 shell layout 座標描述。實作驗收須分別記錄 logical client size、實體像素與 DPI，不能把外框 720×440 當成相同 client area。

```text
┌──────────────────────────────────────────────────────────────┐
│ ☰ [repo-a ×] [review ×]  + ▾       ⋯           ─   □   ×      │ 32
├───────────────────────┬──────────────────────────────────────┤
│ 本機 ▾                │ #3 Claude · work       工作中     ×  │
│ [工作區][代理][最近]  │                                      │
│                       │          terminal / view              │
│ Claude · work         │                                      │
│ Codex · personal      │                                      │
│ agy · 未驗證隔離      │                                      │
│ Sigma · custom        │                                      │
│                       │                                      │
│ [版面] [機器] [設定]  │                                      │
├───────────────────────┴──────────────────────────────────────┤
│ 本機 · 已連線 ▾      ! 待處理 2       [狀態詳情]              │ 30
└──────────────────────────────────────────────────────────────┘
```

示意圖不表示所有文字都能以固定字元數放入；實際仍依 text measurement。

### 最小視窗的 sidebar 配置

目前三個清單已有各自 scrolling；問題是高度分配，不是缺 scroll。`sidebar.rs` 還有三行 pinned footer，壓縮內容區。

**提案：**body 高度不足時，改成「工作區／代理／最近」三選一；每區保留原 scroll、selection、filter。大視窗才保留多區同時可見。

280×352 sidebar 內距 12 後：

| 區域 | 高度 |
|---|---:|
| Hub selector | 28 |
| Gap | 8 |
| 三個 segment buttons | 28 |
| Gap | 8 |
| 目前清單 viewport | 220 |
| Gap | 8 |
| 單行 footer | 28 |
| 合計 | 328，加上下內距 24＝352 |

清單可容納四個 46 高 agent rows 與三個 6 高 gaps；更多內容捲動。compact 模式是呈現變化，不清除資料、不改 agent 狀態。

### Pane 可容納性

- 最小視窗先以一個主 pane 為可讀基準；需要更多同時可見內容時，提供收起 sidebar 或使用既有 zoom／layout 操作。
- 兩個上下 pane 的計算高度為 `(352−6)/2 = 173`；每個 terminal 必須仍滿足：
  - `floor((width−16)/cell_width) ≥ 20`
  - `floor((height−36)/cell_height) ≥ 5`
- 這是 geometry 條件，不保證所有字級都適合兩 pane。9–28 的 terminal font 範圍沿用 `prefs.rs`；較大字級須重新計算。
- Snap 僅影響 pixel projection；不足時沿用 plain-box fallback，不為了裝飾對齊偷偷改 PTY size，也不自動殺掉或合併 pane。

## 目前程式問題與對應修正

| 現況／證據 | 提案 |
|---|---|
| `sidebar.rs` 的 tree／Agents／Recent 分配有限高度，agent row 高 46；已有獨立 scroll | UI1：compact segments，footer 合併一行；不重做 scrolling |
| `menu.rs::menu_rect()` 計算完整高度，只調整位置，未 clamp height | UI2：bounded viewport、scroll、讓鍵盤選取項保持可見；hit regions 同步 clip |
| `chrome.rs::statusbar()` 不註冊 hits；測試也明確驗此現況 | UI3／UI9：只把有 action 的區塊做成 button，更新相關測試契約 |
| `terminal.rs` header 沒有 profile／parent／read-only metadata | UI3／UI4／UI6：新增來源 metadata 後才呈現，不能從 title 猜 |
| `desktop_hubs.rs` 將 profile error `unwrap_or_default()` 成空清單 | UI6：分開 Loading／Empty／Error／Disconnected |
| `HubInfo` 沒有跨 hub attention 摘要；既有 next-attention 只在 active hub | UI5：利用已收到的 tab metadata 建摘要，不新增常駐抓取 |
| `host.rs::dialog_key`：Quit 的 Enter 直接 `QuitAll`，ClosePane／CloseTab 則取消 | UI8：統一 explicit focus；destructive dialog 初始焦點取消 |
| `canvas.rs::Hit` 只有 rect／action，未證實統一 semantic focus／UIA | UI8：穩定 control identity、role／name／state 與 focus model |
| `lan.rs` 只列 `status.devices.iter().take(5)` | UI5：完整可捲動清單；按 device ID 撤銷 |
| `net/setup.rs::private_subnet()` 固定算 `/24` | UI5：明說「預設允許此 /24」，不能稱偵測到真實網段遮罩 |
| `dialogs.rs` Settings 有 language、font、snap、LAN，未見 profile editor | UI6／UI7：加本機 profiles 頁，共用 domain validation |

這些是 source 層發現；尚未以實際視窗重現所有視覺問題。

## UI2｜Tabs、選單與導覽

### Tabs

- 只顯示 active hub 的 tabs，不把不同 machines 的 tab 混成一排。
- 保留既有 28 高、88–220 寬規則；720 寬時不顯示 brand，沿用目前 `<900` 行為。
- 超過可見容量時，從 `⋯ → 所有分頁` 選取；不能為塞更多 tabs 壓縮 138 寬 caption buttons。
- Tab 保留 title、state／attention indicator、close；完整名稱可由 keyboard focus 的 tooltip／詳情取得。
- 分頁 badge 表示該 tab 的 aggregate state；不冒稱已載入其所有 pane metadata。
- 關閉最後 tab 明說 daemon／saved sessions 的既有影響；關閉 read-only view 不能沿用「終止程序」語意。

來源：`chrome.rs`、`tree.rs`、`src/desktop_protocol.rs::TabMeta`、`CHANGELOG.md`。

### New-tab menu

沿用 `MENU_W=260`、row 28、header 22、padding 4；**新增 viewport height limit**。

- 720×440 時可用約 384 高、由 titlebar 下方起算；實際上限隨 anchor 與 window bounds 計算。
- 頂端顯示目標 hub；profiles 多時在已載入 metadata 中篩選，不掃磁碟。
- Hub／profile 區分標頭與可執行列；disabled row 顯示原因。
- Up／Down、Home／End、Enter 已存在；補 PageUp／PageDown、scroll-into-view，以及滑鼠／鍵盤一致的 clipped hit testing。
- Profile 尚未載入或載入失敗時，不能把選單當成「沒有 profiles」。
- 選取 launch 時固化 `(hub_id, profile_id)`；其後切 hub 不可改變 pending action 的目標。

來源：`menu.rs`、`host.rs::menu_key`、`desktop_hubs.rs`。

## UI3｜Pane header、agent states 與 attention

### Header 資訊優先順序

保留 26 高，不改成吃掉 terminal 的多層 toolbar：

1. Pane identity。
2. agent／view kind。
3. **Read-only 標示**，若適用。
4. 狀態。
5. launch profile，空間足夠時顯示。
6. title；不足時 ellipsis。
7. close／details。

```text
#3 Claude · work       工作中      ×
#7 agent-a12 · 唯讀    跟隨中      ×
```

較窄 pane 可把 profile、父 session、完整 title 放進 header details；read-only 不能只剩顏色或不明鎖頭。現有 18 大 close glyph 可保留外觀，hit target 擴大到 header 容得下的範圍並避免重疊。

**重要語意：**`work` 是啟動時 profile，不是「已驗證目前使用公司帳號」。

### State model

| Domain state | zh-TW | 視覺／行為 |
|---|---|---|
| `Idle` | 閒置 | 靜態中性圖示；不等於可以安全關閉 |
| `Working` | 工作中 | 圖示＋文字；不以永久動畫作必要辨識 |
| `Blocked` | 等待處理 | 高對比 attention；提供定位，不代答 |
| `Done` | 已完成 | 必須有 authoritative lifecycle evidence |
| `Unknown` | 狀態未知 | 不偽裝成 Idle 或 Done |

來源：`src/desktop_protocol.rs::PaneState`、`docs/agent-detection.md`。

另外顯示而不混入上述 lifecycle 的狀態：

- connection：Connecting／Connected／Disconnected；
- launch：Starting／Launch failed；
- data freshness：Current／Stale；
- transcript：Following／Paused／Source unavailable。

Process detection 只能證明 agent kind；Recent timestamp、檔案追加或沒有輸出，都不能證明完成。

### Attention

- 保留既有 Ctrl+Shift+A 與 needs-you 入口，不宣稱它們是新功能。
- 在文字輸入、IME composition、selection、drag 或 modal 中不奪焦。
- Sidebar 收起時仍可看見 attention 入口。
- R5 才增加「所有機器」scope；若資料只能支持 blocked tabs，label 寫「待處理分頁」，不寫「等待中的 agents」。
- 不用 blink、聲音或持續動畫催促主人；以固定 badge、文字與可操作的清單呈現，只有狀態變更時更新。

## UI4｜Claude subagent read-only panes

### 開啟與來源關聯

**提案預設：**主人對某個 Claude 父 session 啟用「檢視子代理」後，該 session 下每個已識別 subagent 都有獨立 pane。新增檢視放在同 hub 的「子代理」分頁，不自動擠壓正在操作的父 terminal、不搶焦點；sidebar 保留父子關聯與返回入口。

這不是將所有 transcript 混成一個總清單。小視窗可一次聚焦一個 view，但每個 subagent 仍保有自己的 identity、scroll position 與 follow state。

來源：

```text
~/.claude/projects/<project>/<session>/subagents/agent-*.jsonl
```

- Identity 至少區分 `hub + approved source root + parent session + subagent`；不能只用檔名。
- 父 session 與正在執行 pane 的關聯必須有已驗證證據；找不到時顯示「尚未連結父窗格」，不能猜最近使用的 Claude pane。
- 使用非預設 Claude config root 時，由已核准的本機設定提供來源；不全 home 掃描。
- Recent 的 discovery 仍排除 `subagents`；新增專用 adapter，不讓子代理檔案誤成可 resume 的一般對話。

依據：`src/desktop_sessions.rs`、`crates/crewdesk-sessions/src/discovery.rs`。具體 Claude schema 與 parent mapping 屬 **assumption A2**，須先驗證。

### Pane 呈現

```text
┌ #7 agent-a12 · 唯讀 · 跟隨中                         × ┐
│ 父：Claude #3 / work        [返回父窗格] [⋯]           │
│──────────────────────────────────────────────────────│
│ 14:32 assistant                                      │
│ 正在整理測試結果……                                   │
│                                                      │
│ 14:33 tool result                                    │
│ 已辨識的文字摘要；不執行內容                           │
│                                                      │
│                       [有新內容 · 回到底部]            │
└──────────────────────────────────────────────────────┘
```

第二行是 view 內的來源列，不增加所有 terminal panes 的 header 高度。窄 pane 可將完整來源移入 details。

| 操作 | 行為 |
|---|---|
| 選取／複製 | 只對主人選取內容操作 |
| 向上捲動 | 暫停自動跟隨，不停止 bounded ingestion |
| 回到底部 | 恢復跟隨 |
| 返回父窗格 | 只聚焦已確認關聯的 pane |
| 關閉 | 移除／取消訂閱檢視，不停止 agent、不刪 JSONL |
| 輸入／貼上／submit | 不提供；domain 層亦拒絕 |
| 關閉含 terminal 的混合 tab | 分別列出將終止的程序與只會關閉的 views |

不得因關閉最後一個 read-only view，誤觸既有「最後 tab 結束 daemon」流程。

### 狀態與錯誤

| View 狀態 | 顯示與恢復 |
|---|---|
| Discovering／Loading | 正在尋找／讀取來源；不宣稱 agent Working |
| Following | 跟隨中；顯示最近收到資料時間 |
| Paused | 暫停自動捲動；新內容 badge 不搶位置 |
| Source unavailable | 保留最後內容並標 stale；提供重試 |
| Unsupported format | 顯示格式未支援，不猜欄位或 lifecycle |
| Truncated／Rotated | 明確分隔新一代內容，避免重複或接錯檔案 |
| Explicit completion | 只有已識別的完成證據才顯示「已完成」 |

半個 JSON line 等待後續完整資料；超長／非法紀錄以安全錯誤類別處理，不把 parser 原文塞進通知或診斷。

### 資源與安全規則

- 以目錄事件合併通知、增量 offset 與 bounded queue／buffer 實作；不新增每個 pane 一個常駐 timer。
- 來源事件、讀取與 parsing 不阻塞 UI thread；畫面只重繪變動區域。
- 隱藏 view 不持續排版；大量子代理的 subscription 必須有上限與公平排程，超限顯示延後載入，不讓部分子代理永久消失。
- 關閉訂閱後釋放 watcher／buffer。若 OS watcher 不可用，顯示狀態與手動刷新，不默默退回全域高頻 polling。
- 將已識別文字當作不可信純文字；不執行 ANSI／OSC、clipboard escape、URL 或嵌入命令。
- Transcript 可能含敏感資料；不承諾全面自動去密。內容不進一般 logs、診斷包、OS caption 或自動匯出。
- 第一版只提供本機來源；這是功能範圍，不是限制 paired device 完整權限的安全措施。

## UI5｜Multi-hub 與 LAN

### Hub 呈現

Sidebar 頂部提供完整 hub selector；sidebar 收起時，statusbar 仍保留 active hub 的文字入口。

```text
機器
✓ 本機             已連線
  build-pc         已連線 · 待處理分頁 1
  i711700          已斷線 · 狀態已過期
────────────────────────────────
新增機器…
管理機器…
```

- Local／LAN 用文字與圖示區分；顏色只作輔助。
- 每個 hub 保留自己的 tabs、focus 與 cached state；切換不是重新啟動工作。
- 斷線可保留最後畫面，但覆以清楚狀態，不讓 stale terminal 看起來仍可操作。
- Pending action 固定原目標與 generation；若目標已失效，取消並提示，不改送目前 active hub。
- 移除作用中 hub 時明說將切回本機；不得靜默 fallback 後繼續送出原本輸入。
- R5 的跨 hub 摘要來自既有連線收到的資料，不增加全機器輪詢。

來源：`src/desktop_hubs.rs`、`src/desktop_model.rs`。

### LAN 設定流程

**被連端：**

```text
設定 → 區網連線
  預設：關閉
  [開啟]
      ↓
  顯示實際 listen address、port、允許 CIDR
  狀態：啟用中 → 監聽中／失敗
      ↓
  [產生連線碼] → 顯示到期時間 → [複製]
```

**連線端：**

```text
機器 → 新增機器
  貼上完整連線碼
      ↓
  顯示目標位址與信任提醒
      ↓
  [連線] → 已配對／具體錯誤
```

沿用 v0.8.0 的單一連線碼；完整 fingerprint 已包含其中，不強迫主人抄寫 64 個 hex 字元。但必須說明：**連線碼須透過可信管道取得；碼內 fingerprint 並非自動證明傳送者身分。**

必要文案：

> 配對後，這台裝置將擁有與此 hub 本機使用者相同的完整權限，包括執行程式及讀取該使用者可存取的資料。只配對您信任的裝置。

### LAN 狀態與恢復

- `enable_auto` 使用 private IPv4、7420 與預設 `/24`；UI 寫「預設允許的網段」，不寫「已偵測實際 subnet mask」。
- 設定已寫入不等於正在監聽；必須分開「已設定」「啟用中」「監聽中」「失敗」。
- 特殊網段第一輪保留精確 CLI 指引，不在失敗後自動改成 `0.0.0.0` 或放寬 CIDR。
- 防火牆是獨立、明確的按鈕；說明將建立的規則與 UAC，拒絕後仍可閱讀設定、取消操作。
- Unsafe ACL 顯示問題路徑與處理說明；不自動改 ownership／ACL。
- Certificate changed：阻擋連線，要求主人查明變更；不提供「忽略並繼續」。
- Invite 過期後顯示「已過期／重新產生」，不背景不斷續碼。
- 停用 LAN 與撤銷 device 分清楚：停用不代表刪除 certificate／device records。
- 全部 paired devices 可捲動查看；撤銷以穩定 device ID 操作。同名裝置顯示可辨識的 ID 尾碼。
- Last-seen 不是即時在線證明；目前寫入節流可能使其延遲，UI 不用它冒稱即時連線。

來源：`src/net/setup.rs`、`src/desktop_acme/lan.rs`、`docs/crewdesk-hub.md`、`CHANGELOG.md`。

## UI6｜Multi-account 與 profiles

### 身分層次

| 層次 | UI 表達 | 不可推論 |
|---|---|---|
| Hub | 本機／build-pc | 同名即同一台可信機器 |
| Agent | Claude Code／Codex／agy／Sigma | 有 process 就已 ready |
| Profile | `work`／`personal` | 名稱即真實登入帳號 |
| Launch provenance | 此 pane 由哪個 profile 啟動 | 執行期間帳號從未變更 |
| Isolation evidence | 已驗證的版本、方式與日期 | 所有版本永久支援 |

同名 profile 在不同 hub 是不同設定。Menu、確認與錯誤訊息使用 `hub › profile`，不是只顯示 `work`。

### 本機 profile editor

基本欄位：

- Name：沿用 `[a-z0-9][a-z0-9_-]{0,31}`。
- Description：人類可讀說明，不作 identity。
- Executable／arguments。
- 絕對 cwd。
- 已驗證的 agent config/home 隔離設定。
- 「檢查設定」與「啟動」分開；檢查不自動登入或執行 agent。

沿用 `src/profile.rs` 的控制字元、smart quotes、reserved env keys 與 cwd 檢查，不在 GUI 另寫較寬鬆版本。

對既有自訂 env：

- 一般摘要只顯示 keys。
- 不能因 GUI 不認識某欄位而覆寫或清掉原值。
- 不將 secrets 載入一般列表、tooltip 或診斷。
- 第一版不提供 remote profile editing；這不是遠端使用者權限較低，而是尚未交付的 UI 能力。

### 啟動與失敗

```text
本機 › Codex › work
設定有效 → 啟動中 → 已建立 pane → 依實際 evidence 顯示 agent 狀態
```

- `ProfileList` loading／empty／error／disconnected 必須不同。
- 不存在或無法解析的 profile：顯示錯誤，不靜默以 default account 啟動。
- 修改 profile 只影響後續 launch；既有 pane 保留啟動來源。
- 移除 profile 前說明不會登出第三方帳號、不刪 credentials、不停止現有程序。
- Codex 第二帳號、agy、Sigma 各自驗證隔離；未驗證項目仍可作自訂 launch，但不能標「多帳號隔離已支援」。

來源：`src/profile.rs`、`src/profile/cli.rs`、`src/desktop_hubs.rs`、`src/api/cli/mod.rs`。

## UI7｜首次啟動、Settings 與 Recent

### 首次啟動

使用可跳過的本機優先流程，不用全螢幕強制 wizard：

1. **本機狀態：**hub 是否連接、必要 runtime 是否齊備。
2. **開啟工作：**選擇已安裝的 agent 或既有 profile；沒有設定時提供「新增啟動設定」。
3. **建立第一個 pane：**顯示啟動結果；失敗保留輸入與可重試原因。
4. **選用功能：**另列「連接另一台機器」「檢視 Claude 子代理」，不作入門必經步驟。

**提案預設：**首次語言參考 OS locale，之後以主人儲存的選擇為準。LAN、autostart 仍關閉。

不得為偵測安裝狀況而讀 credential store、啟動登入流程或下載 agent。缺 runtime 時提供明確缺項，不以無限 spinner 掩蓋。

### Settings 在最小視窗的尺寸

**提案：**720×440 時使用 `[40,40,640,352]` card。

- Header 32、footer 44，中間內容 viewport 276 高。
- 內部 padding 算在各區域內，不再額外把 card 撐出 bounds。
- 小視窗採「設定分類清單 → 單頁 → 返回」，不硬塞雙欄 navigation。
- Body 可捲動，標題與取消／儲存固定。
- 使用現有 LAN dialog 的 clipped body／pinned controls 經驗，擴成共用機制；不單純刪掉超高內容。
- 需要完整值的 fingerprint／路徑可換行或在 details 展示；不以 ellipsis 取代必要安全資訊。

來源：`src/desktop_acme/dialogs.rs`；目前 LAN dialog 已有 scrolling，不需從零建造。

### Recent

- 維持 on-demand、in-memory、安全 metadata；不是全 transcript 搜尋。
- 區分 Loading、Empty、No matches、Partial、Unsupported、Denied、Stale。
- 點選前重新驗證 session／executable／cwd；重複 activation 合併，不建立重複 panes。
- 只有確認 launch 後才說已啟動；不是一建立 pane 就宣稱 agent ready。
- 本機來源始終標示「本機」。當 active hub 是遠端時，明示「在本機開啟」，不可把本機 session ID／cwd 悄悄交給遠端。
- 過期或不存在的 cwd 不替換成 app cwd、home 或另一個 project。

來源：`src/desktop_sessions.rs`、`docs/design/inputs/ux.md`、`docs/design/inputs/session-index-contract.md`；歷史設計中的輪詢參數不直接當成現行實作。

## UI8｜Keyboard、accessibility 與雙語文字

### 鍵盤覆蓋

保留現有 shortcuts：

| Shortcut | 行為 |
|---|---|
| Ctrl+Tab／Ctrl+Shift+Tab | 切換 tabs |
| Ctrl+Shift+T | 新 tab |
| Ctrl+Shift+Space | New-tab menu |
| Ctrl+Shift+A | 目前 hub 下一個需要處理的目標 |
| Alt+Shift+D | 新 pane |
| Alt+Arrow | 方向性 pane focus |
| Ctrl+Shift+W | 關閉 focused pane，依類型確認 |
| Ctrl+Shift+B | Sidebar |
| Ctrl+=／Ctrl+-／Ctrl+0 | Terminal 字級 |
| Ctrl+Shift+L | 切換語言 |

Plain Ctrl+Space、terminal Tab 及既有 terminal keys 不重新占用。來源：`src/desktop_acme/shortcuts.rs`。

**新增互動提案：**

- 提供明確「進入 shell controls／回到 terminal」的 chord；候選為 Ctrl+Shift+F6，須先完成衝突檢查，不能直接吞掉 plain F6。
- Shell focus mode 中 Tab／Shift+Tab 依序走：
  `sidebar toggle → tabs → titlebar actions → sidebar → status actions → 返回 active pane`。
- 清單／tab strip 用 arrows；Enter 啟動明確選取項；Escape 關 popup 並回復先前有效焦點。
- Dialog Tab 僅在 dialog 內循環；Enter 執行**目前 focused button**。
- Destructive dialog 初始焦點為取消。需要執行時必須移到具體動作，不靠模糊「確定」。
- Read-only pane 的 keyboard scroll、selection、copy 可用；不把文字鍵轉發給父 terminal。
- IME composition 中不把 Enter／Escape 誤判為 shell submit／close。

### Accessibility

- 以穩定 control ID 建立 focus identity；不要用座標或列表 index 當長期 identity。
- 每個 interactive control 提供 localized name、role、enabled／selected／expanded state。
- Button 的可點區與 keyboard／accessibility target 一致；被 clip 的列不能留下畫面外 action。
- Focus ring 不只靠 hover；狀態不只靠顏色。
- 正文對比目標至少 4.5:1；focus／重要非文字指示目標至少 3:1。
- 保留正常 Windows caption／system menu 行為；驗證高對比、縮放與每螢幕 DPI。
- 不在每次 transcript append 時讓 screen reader 重讀整頁；只在必要狀態變更時做節制通知。

**A4 的處置：**先檢查實際 pinned AcmeUI checkout。`Canvas::Hit` 並不證明 UIA 已完整接通；若缺 hooks，提出最小 semantic adapter 與新增工量，不默認換框架。未完成 Narrator／UIA 實測就標未驗證。

### zh-TW／English text fit

| zh-TW | English | 用途 |
|---|---|---|
| 等待處理 | Needs attention | 狀態／attention |
| 狀態未知 | Unknown state | 不確定 lifecycle |
| 啟動設定 | Launch profile | 避免混稱帳號 |
| 唯讀 | Read-only | View 類型 |
| 跟隨中 | Following | Transcript 行為 |
| 來源無法讀取 | Source unavailable | 可恢復錯誤 |
| 已斷線・內容已過期 | Disconnected · stale | Cached state |
| 關閉檢視 | Close view | 與終止程序區分 |

- 沿用 `paint.rs` 的 measurement／`text_elided`，不以字元數猜寬、不重新做文字 renderer。
- 同一 control 同時測 zh-TW 與 English；English 可能更長，不能只以中文字寬設計。
- 長 hub／profile／tab 名稱單行 ellipsis；完整安全名稱在 focus details 可讀。
- 安全警告允許換行；不縮到 tiny 10 字級來硬塞。
- UTF-8 截斷、selection、caret 不能用任意 byte offset；測 CJK、combining characters、emoji 與中英混合路徑。
- 以 Windows Microsoft Bopomofo 實測 composition、候選位置、resize、切 hub／focus；synthetic key tests 不代表 IME 已通過。

來源：`src/desktop_acme/{canvas,paint,prefs,host}.rs`、`docs/design/inputs/ux.md`。

## UI9｜Statusbar、診斷與 idle CPU

### Statusbar

30 高 statusbar 的資訊順序：

1. Active hub 與 connection。
2. Attention 入口。
3. 目前重要 notice／狀態詳情。
4. 空間足夠才顯示字級、AutoFocus 與快捷提示。

短訊息不能擠掉 hub identity。純資訊不裝成 button；有 action 的 chip 才註冊 hit／focus。詳細錯誤留在可重開的「狀態詳情」，不只依賴短暫 toast。

診斷預設只包含版本、capabilities、狀態、錯誤類別與 timing；不包含 invites、tokens、private keys、env values 或 transcript。匯出須顯示範圍並由主人執行。

### Performance contract

現況不是「完全沒有 polling」：

- `host.rs` 有 caret cadence 與條件式 background polling。
- `app.rs` 有 idle blink 停止機制。
- `src/net/server/mod.rs` 已有 watcher／reload intervals。

提案重點是**不為新功能增加全域常駐 polling 或永久 repaint**，不是未量測就宣稱零 wakeups。

**建議量測方法，尚未執行：**

- 相同 Windows 10、電源模式、DPI、pane 數與 idle fixtures。
- 暖機後固定取樣；例如暖機 60 秒、取樣 120 秒，重複三次。
- 同時列 GUI、private daemon、所屬 PTY host 的 CPU，報 Windows total-normalized percent 與程序明細。
- 排除真實 agent 推論／網路活動，但不可漏掉新功能新增的 worker。
- 比較沒有 subagent、開啟多個靜止 subagent views、隱藏／最小化的情境；另測持續輸出 latency。
- 對齊主人 2.6% 基線後，若 idle 增幅超過量測雜訊，先定位來源，不重新定義基線。

舊 `docs/design/crewdesk-spec.md` 的 `<2%` 是歷史設計門檻，不作本次已達成宣稱；本規劃以主人要求「保持接近 2.6%」為約束。

## UI10｜Later 的協作入口

只在主人實際使用 Crew CAR workflow 後加入：

- Sidebar 或獨立頁面的 Tasks／Inbox，不塞進 terminal header。
- 明確區分 Offered、Accepted、Running、Completed 與 lease 狀態。
- 顯示 task 的來源 hub、verified actor 與實際結果，不從 pane title 推測 agent 身分。
- Automation 先展示 plan、預期動作與高風險項；執行按鈕與 propose 分開。
- Human intervention 使用既有 policy；GUI 不建立第二套權限或 scheduler。

來源：`src/collab/`、`src/automation/`、`docs/design/crew-car.md`。未實作的 P3–P5 不因新增 UI 而被視為完成。
