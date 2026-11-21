# CrewDesk 進度清單

更新時間：2026-11-09 18:14。`[x]` 完成並有實證，`[~]` 進行中，`[ ]` 未做或未驗證。

## v0.7.0（Round 11）：已發布

- [x] Windows Terminal 式標題列（無原生標題列、頂部分頁、`+`、`▾`、`⋯`、自繪視窗鈕）
- [x] 關閉分頁，含確認框與最後一個分頁的警告
- [x] `crewdesk-cli` 改名 `crewdesk-hub`（舊名保留一版當別名）
- [x] LAN 連線：TLS 1.3、憑證釘選、配對碼、裝置撤銷（預設關閉）
- [x] 多機（一個視窗多個 hub，同時一個作用中）
- [x] Agent 帳號 profile（`--profile`、`▾` 選單）
- [x] 獨立審查：標題列 APPROVE；安全審查兩次 BLOCK，修正後 APPROVE
- [x] fmt、clippy 全工作區通過
- [x] 隔離全套測試：1318 通過、0 失敗、6 忽略
- [x] AcmeUI PR #29 合併，CI 10 項全綠
- [x] CrewDesk PR #13 合併（main `794c654`）
- [x] Tag 與 GitHub Release `v0.7.0`（私有 repo，可攜 zip）
- [x] 本機替換為 0.7.0（舊版在 `target\release\bak-20261109-r11\`）

### v0.7.0 尚未驗證

- [ ] 實體視窗操作：拖曳、貼齊、邊緣縮放、150% DPI、`▾` 選單點擊
- [ ] 兩台實體電腦的 LAN 連線（只測過 loopback；i711700 的 SSH 未開）
- [ ] 第二個真實 Codex 帳號
- [ ] agy 多帳號隔離（未驗證，不宣稱支援）
- [ ] Linux／Armbian 執行
- [ ] CrewDesk GitHub 託管 CI（需另行授權分鐘數）
- [ ] 以系統管理員 shell 執行 `lan enable`；relay socket 的 Windows DACL

### v0.7.0 遺留項目

- [ ] 安裝程式（缺 ConPTY runtime 輸入）
- [ ] 第三方授權聲明補上 rustls 等新套件
- [ ] U1–U4 低優先改善（`lan enable` 成功前應檢查所有狀態檔等，見 `r11-hub-titlebar/review-sonnet-security.md`）

## v0.8.0（Round 12）：已發布

- [x] 設定內完成 LAN：被連端「開啟 → 產生連線碼 → 複製」，連線端「貼上 → 連線」
- [x] fmt、clippy 通過；隔離全套 1361 通過、0 失敗、6 忽略
- [x] 獨立安全審查（兩次 BLOCK，修正後 APPROVE）
- [x] PR #14 合併（main `a999ab0`），Tag 與 GitHub Release `v0.8.0`
- [ ] 本機替換為 0.8.0（待主人）
- [ ] 兩台實體電腦完整流程、UAC 防火牆動作、新對話框實際操作

## v0.9.0（Round 13）

- [x] 窗格調整大小：拖曳邊界、雙擊還原 50/50、Ctrl+Alt+Shift+方向鍵
- [x] fmt、clippy 通過；隔離全套 1390 通過、0 失敗、6 忽略
- [x] 獨立審查（一次 BLOCK，修正後 APPROVE）
- [x] Windows release 靜態連結 C 執行階段（解壓後雙擊即可啟動）
- [x] 後續規劃：`docs/team/roadmap/`（`sequencing.md` 末行截斷）
- [ ] 實體滑鼠拖曳、拖曳時 CPU 量測

## 排隊中

- [ ] Claude 子代理檢視窗格（主人選定做法 A）

## 待主人決定

- [ ] 舊 PR #2（Bevy 外殼）：建議關閉
- [ ] 是否刪除已上傳到 OpenAI 的程式碼（file `file-Ro7dpep3EUNdgtgH99hnrr`）
- [ ] 是否跑 CrewDesk 託管 CI
- [ ] 是否開放 i711700 的 SSH 以做實機 LAN 測試

## 清理

- [ ] 建置資料夾 `target\r11-*`
- [ ] AcmeUI worktree `D:\AcmeUI-r11-frameless`
- [ ] 舊 CrewDesk worktree（`git worktree list` 共 64 筆）
- [ ] 主人的 `scripts/cleanup-d-drive-20261108.ps1` 仍未納入版控（未動）

## v0.13.0 / v0.14.0（Human first, agent friendly 各輪）

- [x] 0.13.0：CLI 結束碼契約（0 成功 / 1 執行期 / 2 用法錯誤）
- [x] 0.13.0：文件單一事實來源（docs/crewdesk-cli.md）、prune、proto 拆分、release workflow，已透過 tag workflow 發佈
- [x] 0.14.0：`status` 指令、events `--kind`/`--pane` 過濾與合併（coalescing）、`--dry-run`
- [x] 0.14.0：LAN 裝置對話框分頁、desktop_sessions 拆分、release 測試閘門
- [ ] R3 子代理窗格
- [ ] R4 GUI 設定檔編輯器
- [x] kill switch（0.15.0 `guard pause-all`）
- [x] 危險指令防護 / 最大交接次數（0.15.0 guard 指令規則、`MAX_HANDOFFS = 6`）
- [ ] GUI 總覽卡片 / 核准列
- [x] JSON Schema（0.17.0 `crewdesk-hub schema`）
- [ ] 結構化事件轉接器
- [ ] LAN 分頁的實機 GUI 驗證

## 變更歷史

| 版本 | 日期 | 內容 | 影響範圍 |
|------|------|------|----------|
| v1.0 | 2026-11-09 | 初版 | docs/team |

## v0.17.0（Round 5：歷史輸入延遲、MCP/CLI、拆分）

- [x] 上下鍵歷史輸入卡頓：hub 只讀可見列、線性編碼器、每幀只驗證一次、`patch` 能力送列差異
- [x] 長捲動歷史造成桌面斷線重連（`LimitExceeded`）修正
- [x] GUI：無畫面變化的按鍵不重繪、每列文字 run 快取
- [x] CLI：`completions`、`schema`、`ls --json`、`help <群組> <子指令>`
- [x] MCP：`resources/list`、`prompts/list` 空清單、cursor 驗證、`mcp` 說明與錯誤格式、Claude Desktop 設定
- [x] doctor：`mcp_registered`（唯讀）與 `skip` 狀態
- [x] 拆分 agent_inject、image_preview、net::devices；五個檔案的測試移出
- [ ] 實機 GUI 手感驗證（按住上下鍵）待主人確認
- [ ] 後續：controls 快取、autofocus 節流、PaneView.runs 改 Arc（量測後再做）
