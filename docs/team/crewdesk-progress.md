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

## 進行中：在設定裡完成 LAN 連線（Round 12）

分支 `feat/lan-settings-ui`，工作單 `r12-lan-settings/brief.md`，尚未 commit。

- [x] 流程定案：被連端「開啟 → 產生連線碼 → 複製」，連線端「貼上 → 連線」
- [x] Sigma 設定 OpenAI 金鑰（用環境變數 `OPENAI_API_KEY`），`gpt-6.1-sol` xhigh 回覆測試成功
- [~] Sigma（`gpt-6.1-sol` xhigh）實作中：已新增 `src/net/setup.rs`（441 行）、`src/desktop_acme/lan.rs`（678 行），並修改 7 個既有檔案
- [ ] 編譯、fmt、clippy
- [ ] 隔離全套測試
- [ ] 獨立審查（含安全）
- [ ] 實機試用
- [ ] commit、PR、合併、發版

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

## 變更歷史

| 版本 | 日期 | 內容 | 影響範圍 |
|------|------|------|----------|
| v1.0 | 2026-11-09 | 初版 | docs/team |
