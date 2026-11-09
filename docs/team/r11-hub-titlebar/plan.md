# Round 11 計畫：WT 式標題列 ＋ crewdesk-hub（LAN 多機多帳號）

日期：2026-11-09　狀態：已核可（2026-11-09：名稱 crewdesk-hub、TLS、Haiku+Sonnet、v0.7.0；測試機 armbian.lan 192.168.80.207）

## 現況（已讀碼確認）
- 標題列：`src/desktop_acme/chrome.rs` 已於視窗內自繪一條 titlebar（側欄鈕、品牌、分頁、動作鈕），但其上仍有 Windows 原生標題列（最小化／最大化／關閉），故有兩層。
- AcmeUI（`acme-platform`，winit）之 `WindowRequest` 僅有 `SetTitle/Focus/Minimize/Close/SetImeAllowed/SetCursor`；無無框視窗、最大化、拖曳移動、邊緣縮放。
- 通訊：`src/proto.rs` 為 u32-LE 長度前綴＋JSON；`src/ipc.rs` 只走本機 named pipe。遠端僅有 SSH federation（`src/remote/`，需遠端為 POSIX＋OpenSSH）。Windows 對 Windows 之 LAN 直連不存在。
- `crewdesk-cli` 同時是 daemon 與 CLI；repo 內約 96 檔引用此名（腳本、hook、文件、agent 指令）。

## 一、Windows Terminal 式標題列
1. **AcmeUI 擴充**（另一 repo `stevenke1981/AcmeUI-Native`，先 PR、merge，再於 CrewDesk bump rev）：
   - `WindowConfig.decorations: bool`（false 即無原生標題列，保留可縮放邊框）。
   - `WindowRequest::{ToggleMaximize, DragMove, DragResize(Edge)}`；事件回報 `maximized` 狀態。
   - 維持 Aero Snap、雙擊最大化、Win+方向鍵。
2. **CrewDesk 標題列重繪**（`chrome.rs`）：
   - 分頁置頂於標題列：圓角上緣分頁、作用中分頁與內容區同底色相連、每分頁有 `×`、hover 才顯示；`+` 新分頁與 `▾` 下拉（選主機 × agent profile，即 WT 之 profile 下拉）。
   - 右側 caption 鈕：最小化／最大化(還原)／關閉，46×32，關閉 hover 為紅底白字；遵循深淺主題。
   - 空白處為拖曳區；雙擊切換最大化；邊緣 6px 縮放熱區。
   - 現有動作鈕（AutoFocus、語言、ⓘ、⏏）收進 `⋯` 選單或保留於分頁列右側，以免擠壓分頁。
   - 分頁顯示主機徽章（本機不顯示，遠端顯示機名色點）。

## 二、crewdesk-cli → crewdesk-hub
- **命名**：新主程式名 `crewdesk-hub`（daemon＋LAN 閘道＋CLI 皆在此）。`crewdesk-cli` 保留為同一 exe 之別名一版（argv0 判斷），以免 96 處腳本與執行中 agent 之指令斷裂；文件改以新名為主。
- **LAN 監聽**（預設關閉，須明示開啟）：
  `crewdesk-hub lan enable --listen 0.0.0.0:7420`
  - 握手：協定版本＋機器 ID＋能力清單；其後沿用既有 frame 協定，GUI 與 CLI 不需另一套 API。
  - **加密**：TLS（rustls，自簽憑證＋指紋釘選／TOFU）。
  - **配對**：主機顯示 6 碼配對碼（5 分鐘、限次）；客戶端配對後得長期 device token，存於使用者設定；主機可 `lan devices` 列出、`lan revoke` 撤銷。
  - 錯誤次數限流；token 不入 log；防火牆規則只開「私人網路」設定檔（installer 詢問）。
- **客戶端**：`crewdesk-hub machine add lan://192.168.1.20:7420`（沿用 `src/remote/store.rs` 之機器目錄，新增 kind=`lan`，SSH 照舊）。GUI 可同時連多台；側欄樹以機器分組。
- **Agent 帳號 profile**（核心需求：同機多帳號）：服務端設定
  ```toml
  [[profiles]]
  name = "codex-work"
  command = "codex"
  env = { CODEX_HOME = "D:/agents/codex-work" }
  [[profiles]]
  name = "agy-personal"
  command = "agy"
  env = { ... }   # agy 之帳號隔離方式待查證（可能需覆寫 HOME/USERPROFILE）
  ```
  - 憑證永遠留在服務機，不經網路傳送；客戶端只見 profile 名。
  - `crewdesk-hub profile add|list|remove`；新窗格／新分頁可指定 `--profile`；GUI 之 `▾` 下拉列「機器 › profile」。
  - pane 標頭顯示 profile 名，便於分辨同一 CLI 之不同帳號。

## 三、團隊分工（XL，依 Agent Team Workflow）
- Wave 0（主控 Opus）：規格由 Sonnet 設計角色出（協定／安全、UI 規格各一）→ 主控定案，先 commit 共用契約：`src/net/` 型別、握手 struct、profile schema、`UiAction` 新變體、AcmeUI API 介面。
- Wave 1（Haiku high 並行，各自 worktree，一檔一 owner）：
  | # | 職位 | 範圍 |
  |---|---|---|
  | A | team-desktop-engineer | AcmeUI 無框視窗＋WindowRequest（AcmeUI repo） |
  | B | team-ui-designer | `chrome.rs` 標題列／分頁／caption 鈕＋chrome_tests |
  | C | team-backend-engineer | `src/net/server`：TCP＋TLS＋配對＋device token |
  | D | team-rust-engineer | `src/net/client`＋`remote/store` lan 機器＋desktop_backend 多連線 |
  | E | team-backend-engineer | agent profile：設定、spawn env、CLI |
  | F | team-build-engineer | `crewdesk-hub` bin、別名、installer、腳本與文件改名 |
- Wave 2：Sonnet 獨立審查（C/D 另加 security review，須重現），修正波，Haiku 補文件。
- Wave 3（主控）：整合共用檔、`cargo +1.96.1 fmt --check`、clippy `-D warnings`、隔離環境全套測試、實測（本機 loopback 雙服務＋兩帳號 codex profile）、分批 commit → AcmeUI PR merge → CrewDesk PR → CI 綠 → merge main → tag `v0.7.0`、GitHub Release（打包 zip）→ 以 swap 腳本替換本機執行檔。

## 限制與未驗證
- 第二台實體電腦之 LAN 實測需主人提供機器；否則僅能以本機 loopback／不同 port 模擬。
- agy 多帳號之隔離機制未知，需實查；若 agy 不支援，僅能以不同 Windows 使用者／HOME 覆寫達成。
- 替換執行檔須自 CrewDesk 外執行（現行 GUI/server 執行中）。

## 下一輪（Round 12，本輪發版後）：Claude 子代理檢視窗格
主人 2026-11-09 選定做法 A：子代理啟動時自動開唯讀窗格，即時顯示工具呼叫與輸出，結束後標示完成。
- 資料來源：`~/.claude/projects/<專案>/<session>/subagents/agent-*.jsonl`（已確認存在）。
- 不用 tmux 相容層，不改 Claude Code 設定；完成後接上 hub 多機畫面。

## 變更歷史
| 版本 | 日期 | 內容 | 影響範圍 |
|------|------|------|----------|
| v1.1 | 2026-11-09 | 記錄 Round 12 子代理檢視窗格（做法 A） | docs/team/r11-hub-titlebar |
| v1.0 | 2026-11-09 | 初版計畫，已核可（2026-11-09：名稱 crewdesk-hub、TLS、Haiku+Sonnet、v0.7.0；測試機 armbian.lan 192.168.80.207） | docs/team/r11-titlebar-service |
