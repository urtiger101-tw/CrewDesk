# CrewDesk

`crewdesk-cli` 是 `crewdesk-hub` 的舊版相容別名；新腳本請使用 `crewdesk-hub`。

可選的 [Luna Decision 決策層](docs/team/automation/luna-decision.md) 提供模型與 effort 路由、skill 選擇、檢索、記憶建議與上下文壓縮。`crewdesk-hub decision` 預設使用本機規則，無 Node、Luna 或 API key 也能運作；排程器可透過 `router.luna` 明確啟用。

[GPT-6 Luna high 中控與工作提案](docs/team/automation/luna-high-control.md) 說明固定 Responses 控制模型、六種決策，以及 `orchestrator propose` 從自然語言建立待檢查 Plan 的流程；附有[離線 Windows fixture](docs/team/automation/luna-high-proposal.windows.json)。提案不會執行 worker。

CrewDesk 是專為 AI 協作代理團隊打造的 Windows 優先原生桌面工作區（Native Rust Desktop Workspace）。本專案源自 [Crew](https://github.com/urtiger101-tw/Crew) 專案，保留完整的 Git 歷史演進與 [MIT 授權條款](LICENSE)。CrewDesk 作為全新的原生桌面客戶端，專注於提供高效能、低延遲、強型別隔離與多代理（Multi-Agent）協同環境。

[English Documentation](README.en.md)

文件索引：[docs/README.md](docs/README.md)

啟動 `crewdesk.exe` 會開啟桌面；帶上命令時（例如 `crewdesk.exe doctor --json` 或 `crewdesk.exe pane list`），會使用與 `crewdesk-hub.exe` 相同的命令列入口與 daemon。`crewdesk.exe` 是 GUI 子系統程式：在 cmd 或 PowerShell 主控台直接執行時，殼層不會等待它結束，也不提供可靠的結束碼；腳本與 agent 請改用 `crewdesk-hub.exe`，或經管線／重導捕獲輸出（例如 PowerShell `| Out-String`）。正式 CLI 檔名是 `crewdesk-hub.exe`。請將同次建置的 `crewdesk.exe`、`crewdesk-hub.exe`、相容別名 `crewdesk-cli.exe` 與拒絕守衛 `crew.exe` 放在同一目錄。

Hub 命令、TLS 配對與防火牆手動設定請參閱 [Hub CLI 說明](docs/crewdesk-hub.md)。可從指定 Windows 窗格啟用 [Claude 五小時額度自動壓縮](docs/crewdesk-hub.md#claude-code-五小時額度自動壓縮)。

兩個入口均使用 `CREWDESK_SOCKET`。若窗格結果不一致，分別執行 `doctor --json` 核對 `client_executable`、`client_socket`、daemon 的 `executable`／`pid`／`socket`，即可辨識不同套件或端點。舊 Crew 使用自己的端點；CrewDesk 不會自動接管它。

---

> 產品原則：先為人打造工具，AI agent 為彈性協作者。詳見 [docs/principles.md](docs/principles.md)。

## 現行開發狀態（Current Status Note）

依據 2026-11-03 W1 里程碑驗證紀錄：
- **安全基礎與核心測試**：核心安全架構（W1-A Safety Foundation）、行程樹所有權管理、私有命名空間隔離與可攜式核心，已通過 672 項 Windows 本機測試與 662 項 Linux/WSL 整合測試，程式碼已同步至 CrewDesk 專屬私有儲存庫（Commit `0bad2ff`）。
- **待驗收項目**：原生桌面 GUI 執行期完整驗收、實體 Windows 繁體中文注音輸入法（IME）候選字框位置對齊、4 窗格閒置 CPU 效能評測（目標 < 2%）以及 本機 ZIP／Inno Setup 安裝包，目前仍處於待驗收（NOT_RUN）狀態。本文件如實記載已實作之軟體架構與操作規格。

---

## 核心架構特點

### 1. Windows 優先原生 GUI 與架構解耦
CrewDesk GUI 採用純 Rust 打造（基於 [AcmeUI-Native](https://github.com/stevenke1981/AcmeUI-Native)：wgpu 繪製並有 CPU 軟體後援，深色玻璃與金屬語意配色，殼層模組位於 `src/desktop_acme/`），絕非 Web、Electron 或 Tauri 封裝應用：
- **職責分離**：後台守護行程（Authoritative Daemon）全權負責 ConPTY 終端管理、VT100 虛擬終端解析、代理進程偵測、版面佈局（Layout）與狀態維護；原生 GUI 僅作為獨立呈現前端，負責像素投影、字型排版、本機文字選取與工作階段瀏覽，絕不二次解析 PTY。
- **不可阻斷通信**：GUI 與後台透過嚴格定義的 `crewdesk-grid` 1.0 長度前綴 JSON 協定通訊（預設訊框上限 1 MiB，原子化 Begin/Chunk/End 事務交換），終端機與側邊欄資料異步推送，僅在內容變更或使用者操作時要求重繪；幀率與閒置 CPU 需另外實測。

### 2. 嚴格私有命名空間硬隔離
CrewDesk 與既有的 Crew 系統實行嚴格的實體隔離，確保開發與測試時互不干擾：
- **通訊端點**：預設使用 `crewdesk-*` 具名管道（Windows）或 Unix Domain Socket（Linux）。
- **資料儲存根目錄**：設定檔、狀態與偏好設定位於 Windows 漫遊目錄 `APPDATA/crewdesk`（Linux 位於 `~/.config/crewdesk`；可使用 `CREWDESK_HOME`、`CREWDESK_CONFIG` 與 `CREWDESK_STATE` 明確覆寫）。
- **環境變數**：僅讀取 `CREWDESK_*` 前綴之設定，強制拒絕並清除繼承之舊版 `CREW_*` 環境變數。
- **相容拒絕守衛（Refusal Guard）**：套件隨附之 `crew.exe` 是專門的拒絕相容守衛二進位檔，若使用者誤輸入 `crew` 命令，將直接拒絕並提示改用 `crewdesk-hub`，防止意外連接至舊系統。

### 3. 跨平台可攜支援
- **Windows**：首要支援平台，具備原生 ConPTY、DirectX 12 硬體加速渲染與系統字型整合。
- **Linux / WSL**：完整支援可攜式伺服器核心、CLI 終端與 Session 解析管線。

---

## 側邊欄架構（Sidebar Architecture）

CrewDesk 提供垂直分割的左側邊欄，將當前執行的代理與歷史工作階段一體化整合：

### 1. 上下分區佈局
- **上半部：代理面板（Agents）**：
  - 即時列出目前分頁快照提供的終端窗格。
  - 顯示代理執行狀態（Idle / Working / Blocked / Done）、所屬窗格編號（`#pane_id`）與專屬字元圖示。
  - 支援自動焦點（AutoFocus）狀態切換按鈕。
  - 點擊任一代理即可將焦點導向該窗格，並自動關閉暫時浮動面板。
- **下半部：最近對話（Recent Conversations）**：
  - 聚合本地支援之 AI 工具歷史工作階段。
  - 提供即時搜尋欄，支援依標題、所屬專案或代理名稱過濾歷史項目。
  - 支援單次點擊後在目前工作區建立一個新窗格續接，或以「新分頁（New tab）」獨立開啟。

### 2. 展開、窄欄與隱藏
側邊欄有三種模式，由使用者手動切換（偏好設定會記住）：
- **展開（Expanded）**：完整 280 DIP 側邊欄。
- **窄欄（Rail，52 DIP）**：只留圖示列。頂部 `»` 展開；中間依側邊欄順序列出每個代理（代理字母、代理顏色、狀態圓點，目前焦點窗格會高亮，滑過顯示「代理名稱 · 狀態」）；點擊即聚焦該窗格。放不下時顯示「+N」，點擊展開側邊欄；底部為「設定」。最近對話與版面按鈕不在窄欄中顯示。
- **隱藏（Hidden）**：完全隱藏，終端網格使用整個寬度。
- 切換方式：標題列 ◧ 按鈕或 `Ctrl+Shift+B`（展開 ⇄ 窄欄；隱藏時回到展開）、側邊欄右上角的 `«`（收合成窄欄）、`⋯` 選單的「隱藏側邊欄／顯示側邊欄」。

### 3. 垂直調整分隔線
- 代理面板與最近對話之間設有水平分隔調整軸。
- 支援滑鼠點擊拖曳，亦可透過鍵盤獲得焦點後以 `ArrowUp` / `ArrowDown`（搭配 `Shift` 可加速微調）或 `Home` / `End` 快速吸頂或觸底。

---

## 工作階段索引與安全喚醒（Sessions & Safe Resume）

CrewDesk 具備獨立於 UI 執行緒的純唯讀背景工作階段索引模組（`crates/crewdesk-sessions`），支援多種主流 AI 代理格式：

### 1. 支援的代理來源與格式
- **Claude Code**：讀取專案目錄結構 JSONL（`~/.claude/projects/<sanitized-cwd>/<UUID>.jsonl`），支援 SDK 標準 `summary` 行與 `customTitle` 優先級排序。
- **OpenAI Codex**：讀取 Rollout 記錄串流（`$CODEX_HOME/sessions/.../rollout-*.jsonl`），支援 `session_meta` 配合 `response_item` 輸入標題，並自動略過 `function_call` 工具輸出。
- **OpenCode**：讀取 SQLite 資料庫中之 `session`（v1.19.3）或 `session_v2`（dev）資料表；舊版 JSON 格式不支援。啟用 WAL 的資料庫目前明確標示無法使用，不會假設它是靜態檔案。

### 2. 標題消毒與隱私安全（Privacy & Redaction）
- **長度限制**：嚴格限制單行最多 100 個 Unicode 字元聚簇（Grapheme Clusters），換行與定位點替換為單一空格。
- **敏感資訊脫敏**：自動比對並遮蔽常見之 Bearer Token、API Key、私密金鑰區塊與授權標頭；若標題過度模糊或分類不確定，主動回退至泛用標題 `Conversation / 對話`。
- **隱私模式（Privacy Mode）**：工具列提供「隱私（Privacy）」切換核取方塊，勾選後，最近對話的標題與專案改用通用標記；終端內容仍然可見。

### 3. 強型別安全喚醒（Safe Resume Specification）
喚醒程序採二階段防禦驗證：
1. **中繼資料解析階段**：所有中繼資料產出之初始狀態皆為 `PendingValidation`（未經授權），解析器絕無權限自動啟動進程。
2. **喚醒啟動驗證**：使用者明確點擊後，本機檢查合成前置條件（工作目錄真實存在、原生二進位執行檔有效解析、安裝版本設定檔相容）。
3. **命令列向量隔離**：嚴格傳遞獨立參數陣列（例如 `["claude", "--resume", "<id>"]`），絕不將文字組合成 PowerShell 或 cmd 字串，避免把工作階段參數當成 shell 程式碼。
4. **工作目錄失效防護（Review148 L2）**：若記錄之專案工作目錄於喚醒前已被刪除或無法存取，系統回傳 `Unavailable(MissingCwd)`，執行**嚴格零啟動（Zero Launch）**，絕不擅自回退至目前應用程式目錄或使用者主目錄。

---

## 視窗生命週期：分離與完全結束

CrewDesk 實作明確的客戶端視窗生命週期控制：

- **點擊視窗關閉按鈕（X）= 分離（Detach）**：
  關閉原生 GUI 視窗僅代表前端中斷通訊（向 daemon 發送 Detach 請求），背景守護進程與所有執行中之終端窗格（包括長時間編譯或 AI 推理任務）持續保持運作。再次啟動 `crewdesk` 時即可重新接回現有工作環境。
- **結束全部（Quit All）**：
  若需徹底關閉所有服務，可由工具列選單「更多（More）→ 結束全部…（Quit all…）」觸發。系統將跳出二階段確認視窗：
  > 「結束全部？這會關閉私人 CrewDesk 服務及其窗格。」
  
  經使用者明確確認後，前端將發送帶有預期 daemon epoch 與明確確認旗標的 `QuitAll` 操作，乾淨關閉背景守護進程、終止所有子進程窗格並清理暫存資源。

---

## 介面控制、主題與多語系

### 1. 語系支援（Internationalization）
介面原生支援繁體中文（台灣）與英文：
- 點擊頂部工具列的「**繁中**」或「**EN**」按鈕，即可即時切換介面語言。
- 系統自動根據用戶端環境地區偏好初始化預設語系。

### 2. 主題外觀（Themes）
- **桌面 GUI**：支援即時「深色（Dark）」與「淺色（Light）」模式切換，一鍵自訂面版畫布與文字對比。
- **終端主題**：後端支援預設風格如 `studio`、`aurora`、`terminal`、`dark`、`light` 及 `mono`。

### 3. 鍵盤導航與輸入法控制
- **焦點切換（`F6`）**：從終端移至側欄導覽；以 Tab 或點擊回到終端。
- **終端文字選取**：按住 `Shift` 鍵拖曳滑鼠，可強制使用本機選取模式，即使當前終端窗格啟用了應用程式滑鼠回報協定。
- **輸入法（IME）安全保護**：本機注音/輸入法預編輯（Preedit）區塊精確錨定於終端游標位置。當所屬窗格失去焦點、視窗切換或游標消失時，系統會主動發送取消通知，防止輸入殘留或字元誤送。

---

## 常用指令快速參考

### 1. 啟動原生桌面 GUI
```powershell
# 建置並啟動 Windows 原生桌面環境
cargo run --bin crewdesk
```

### 2. 啟動命令列客戶端（CLI）
```powershell
# 啟動命令列互動式介面或連線至現有 daemon
cargo run --bin crewdesk-hub

# 或使用安裝後的二進位執行檔
crewdesk-hub attach
```

### 3. 常見命令列操作
```powershell
# 檢視目前執行中之工作區與窗格狀態
crewdesk-hub list-windows

# 建立新窗格或水平分割
crewdesk-hub split-window -h

# 調整側邊欄預設靠左或靠右 (支援 left | right)
crewdesk-hub set sidebar-side left
```

### 4. 舊版相容提示
```powershell
# 若執行舊版指令名稱，相容守衛將提示並退出：
crew
# 以結束碼 2 退出，提示改用 crewdesk-hub。
```

---

## 授權條款與致謝

CrewDesk 採用 [MIT 授權條款](LICENSE)，目前於私有儲存庫開發。

本專案承繼自 [Crew](https://github.com/urtiger101-tw/Crew) 的終端核心技術與多代理協同架構設計，保留原始著作權與授權條款。
