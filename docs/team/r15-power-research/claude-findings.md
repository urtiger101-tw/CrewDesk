# R15 研究：Claude（p3）第一手發現

日期：2026-11-10。來源：本次 session 以 agent 身分實際使用 `target\test-main\release\crewdesk-cli.exe`（main `a6b406f`）。未讀原始碼的項目標 `UNVERIFIED`。

## Agent 面（實測）

| # | 問題 | 證據 | 建議 | 工作量 |
|---|---|---|---|---|
| A1 | 信箱、任務、協作層已存在，但實際沒人用 | `peer list` 回 `"peers":[]`；p1（Codex）和 p3（Claude）都沒登記名稱。`msg send` 需要「live reported peer name」 | pane 由 profile 啟動時自動登記 peer 名稱，不依賴各家 hook | M |
| A2 | 角色文件只教 `pane submit` + 讀畫面 + 補 Enter | `agents/supervisor/AGENTS.md:27-31`。CLI 其實已有 `agent prompt --wait`、`agent wait`、`msg send/ack` | 先改文件與 brief 範本（零程式碼），再補一條「送達回條」契約 | S |
| A3 | `pane submit` 的成功判定是畫面啟發式 | 回傳 `"evidence":"composer_cleared_display_heuristic","stage":"enter_attempted"` | 回條分三級：已貼上／已送出／對方已開始處理；不確定時明講 | M |
| A4 | 事件流被輸出位元組事件淹沒 | `events list --limit 5` 全是 `pane.output`，且 `"events_lost":true` | 加 `--kind` 篩選，或把狀態變化獨立成一條語意事件流（是否已有篩選：`UNVERIFIED`） | S–M |
| A5 | `events --help` 顯示的是 pane 的說明 | 實測輸出為 pane 說明全文 | 修正說明路由；每個子指令有自己的短說明 | S |
| A6 | 清單輸出太肥，耗 agent 的 token | `pane list` 兩個 pane 約 3KB；每個 pane 帶完整 display/semantic 結構 | 加 `--compact` 或 `--fields id,agent,status,title` | S |
| A7 | `api schema` 只有方法名稱，沒有參數結構 | 輸出 1724 bytes，註明「params.args array」＝CLI 參數陣列 | 每個方法附參數與錯誤碼；同一份資料產生 `--help` | M |
| A8 | 沒有 MCP 入口 | `rg -il mcp src crates` 無結果 | 低優先。先把 CLI 說明與 schema 做好；之後可用同一份 schema 包一層薄 MCP | L（延後） |
| A9 | 狀態只靠程序偵測，hook 全部未驗證 | `integration doctor`：所有 agent `hook_status":"unverified"`；pane 的 `process_detection.kind_only: true` | GUI 提供「安裝狀態 hook」引導，逐項顯示會改哪個檔，主人同意才寫入 | M |
| A10 | pane 的 `cwd` 不是 agent 的工作目錄 | p1 顯示 `C:\Users\eda`，但 Codex 狀態列是 `D:\CrewDesk` | 顯示 agent 回報的專案目錄；沒有就標「shell 起始目錄」 | S |

## Human 面（本次 session 觀察）

| # | 問題 | 證據 | 建議 | 工作量 |
|---|---|---|---|---|
| H1 | 黑畫面後，主人不知道上一輪做到哪 | 本次開頭的問題：「不知道有沒有 merge main」 | 「上次發生了什麼」頁：每個 pane 最後狀態、最後訊息、可續接指令；重啟後第一眼看到 | M |
| H2 | 重啟後程序不會回來 | CLI 說明：「Processes do not survive a restart」 | 一鍵「全部續接」：用各 agent 的 resume 指令重開，逐項列出，主人確認 | M |
| H3 | worktree 和分支無人整理 | 本次清掉 73 個 worktree、50 個分支，全靠手動盤點 | 「可安全清理」清單：已合併、無未提交改動才列入；其餘先備份再刪 | M |
| H4 | 換版靠口頭問「可以換了嗎」 | lead-status 記錄主人問過；本次也是手動 build 到另一個資料夾再開 | 版本頁：目前版本、可用的新 build、換版與退回，各一個按鈕 | M |
| H5 | 啟動後有兩個 `crewdesk-hub.exe` | PID 31884、23136，原因 `UNVERIFIED` | 先查原因；狀態列顯示 daemon 健康狀態 | S |

## 外部參考（部落格為主，僅供方向）

- 同類工具（herdr 等）主打的也是側欄四態（blocked／working／done／idle）、自動偵測 agent、socket API；CrewDesk 這些都有。差異化應在「多帳號、多機、可恢復」。
- agent 友善 CLI 的共識：JSON 輸出、穩定錯誤碼、短說明、能回答「成功了嗎、要不要等」。MCP 與 CLI 可並存，先把一份 schema 做好。

Sources:
- https://mer.vin/2026/07/herdr-explained-terminal-multiplexer-for-running-multiple-ai-coding-agents/
- https://dev.to/uenyioha/writing-cli-tools-that-ai-agents-actually-want-to-use-39no
- https://nibzard.com/agent-experience
- https://www.speakeasy.com/blog/mcp-vs-cli
- https://smithery.ai/blog/mcp-vs-cli-is-the-wrong-fight
