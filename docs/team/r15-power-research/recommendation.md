# R15 合併建議：讓 CrewDesk 更強、human first、agent friendly

日期：2026-11-10。合併者：Claude（p3，supervisor）。來源：`astra-findings.md`（GPT-6 Astra，靜態讀碼，main `a6b406f`）與 `claude-findings.md`（Claude，以 agent 身分實測 CLI）。
以下全部是提案，尚未實作、尚未測試。分數是兩位研究者的主觀估計，不是量測。

## 1. 一句話結論

功能其實不缺，缺的是「可信的結果」。人和 agent 都常常不知道：送出去了沒、對方收到沒、這個結果是不是這一次的、壞掉之後哪些還活著。下一步該補的是回條、時間邊界和恢復，不是再加新面板。

## 2. 兩邊一致的判斷

- **提交結果不可信是第一痛點。** `pane submit` 的成功依據是畫面啟發式（`composer_cleared_display_heuristic`）；`agent prompt` 走另一條路，保證不同（`src/api/pane/submit.rs:376`、`src/api/agent.rs:619`）。人會重送，agent 會盲目重試。
- **先不做 MCP server。** 程式內沒有 MCP 實作。先把一份能力與操作目錄做好，之後要包 MCP 再用同一份資料。
- **hook 是否接通無從得知。** `integration doctor` 只查 PATH，hook 一律標未驗證（`src/integrations.rs:209-217`）。
- **不重做舊路線圖已有的東西**：profiles、subagent 檢視、跨 hub attention、任務 GUI。

## 3. 互相補上的地方

- **Astra 修正了我的說法**：`pane submit` 其實會嘗試送一次 Enter，問題在「送了之後不確定」，不是「沒送」。brief 的描述過時。
- **Astra 補的**：`wait-output` 會被上一次的舊輸出滿足（`src/api/pane/mod.rs:185`）；snapshot 和 events 沒有同一時點的銜接資訊（`src/api/pane/query.rs:39`）。
- **我補的（實測才看得到）**：
  - `peer list` 是空的。信箱、任務、lease 都做好了，但沒有任何 pane 登記名稱，所以整層沒人用。
  - 事件流取樣全是 `pane.output`，且標示事件遺失；`events --help` 顯示的是 pane 的說明。
  - `pane list` 每個 pane 約 1.5KB；`api schema` 只有方法名稱。
  - CLI 查不到全域 auto-focus 模式；從 GUI 切換後不會寫回設定檔（重啟即失效，`UNVERIFIED`：未讀持久化程式碼全貌）。
  - 黑畫面後主人不知道上一輪做到哪；worktree 與分支無清理入口；換版靠手動。
- **一處取捨**：我原本想做「一鍵全部續接」。Astra 反對全體重啟，理由成立（可能重啟還活著的工作）。合併後改為「恢復預覽，逐項勾選才執行」。

## 4. 合併後的排序

V = 0.65H + 0.35A。

| 序 | 提案 | H | A | V | 工作量 | 說明 |
|---|---|---:|---:|---:|---|---|
| 1 | 統一提交回條（Astra P1） | .95 | .95 | .950 | M | 每次提交有 operation ID、目標 instance、階段、證據；同一 ID 重試不再貼字或送 Enter；結果不明就回 unknown |
| 2 | 「這次之後」的輸出等待（Astra P2） | .85 | .95 | .885 | M | 等待帶時間邊界；目標被替換或資料淘汰要回明確原因 |
| 3 | 故障分層恢復預覽（Astra P3 ＋ Claude H1/H2） | .95 | .70 | .863 | M | 重啟後第一眼：哪些工作還活著、每個 pane 最後狀態與可續接指令；勾選才執行 |
| 4 | pane 啟動時自動登記身分（Claude A1） | .70 | .95 | .788 | M | 讓信箱與任務接受真的可用；第 1 項的「對方已接受」才有來源 |
| 5 | Snapshot 與事件續接（Astra P4） | .80 | .95 | .853 | M | 同一把鎖內給 snapshot + epoch/cursor；附語意事件篩選（Claude A4） |
| 6 | 能力與操作目錄（Astra P5 ＋ Claude A7） | .75 | .95 | .820 | M | 一份資料產生 `--help`、`api schema`、未來的 MCP；含錯誤碼與副作用 |
| 7 | Integration 自測（Astra P6 ＋ Claude A9） | .75 | .80 | .768 | M | 主人啟動，回報 hook 實際往返；不自動安裝 hook |
| 8 | 工作區清理與換版入口（Claude H3/H4） | .80 | .40 | .660 | M | 「可安全清理」清單（已合併且乾淨才列）；版本頁含換版與退回。與舊路線圖 R6 一起做 |

第 4 項 V 較低但排在前面，因為它是第 1 項「接受回條」的前提，而且信箱與任務層已經寫好，只差登記。

**不必排隊的小修（各 S，可隨任何一輪帶上）：**
- 改 `agents/supervisor/AGENTS.md:27-31` 與 brief 範本，教 `agent prompt --wait`、`agent wait`、`msg send/ack`。零程式碼。
- `events --help` 顯示正確說明。
- `pane list`、`agent list` 加 `--compact` 或 `--fields`。
- CLI 可查全域 auto-focus 模式；GUI 切換後寫回設定。
- pane 的 `cwd` 標明是 shell 起始目錄，或顯示 agent 回報的專案目錄。
- 查明為何啟動後有兩個 `crewdesk-hub.exe`。

## 5. 建議的下一輪

**第一條端到端切片：統一提交回條，限定本機、單一 pane。** 兩位研究者都選它。

1. 定義共用結果：operation ID、目標 instance、stage、evidence、可查詢。不預設保存 prompt 內容。
2. `pane submit`、`agent prompt` 和 GUI 操作詳情用同一套語意；保留 `agent prompt` 的 occupant 與 blocked 檢查。
3. 同一 ID 在同一 daemon epoch 內重試不重複輸入；epoch 改變或結果遺失回 unknown，不自動重送。
4. 同一輪順手帶上：角色文件修正、`events --help`、`--compact`、auto-focus 查詢與持久化。
5. 驗收情境：慢速貼上、Enter 被吞、貼上後 blocked、occupant 被替換、回覆遺失後查詢、重複 ID。先隔離 fixture，再由主人用真實 agent 驗一次。

三項驗收：
- **Human**：送出後看得到「送到哪、到哪一階段、接下來做什麼」，不必再補 Enter 或重貼。
- **Agent**：用同一個 ID 查結果，不讀畫面猜。
- **Control**：blocked 或目標被替換時拒絕；回條不等於批准。

## 6. 不做

- 超時就自動重貼或補 Enter。結果不明不等於沒執行。
- 終端指令的通用 undo、跨崩潰 exactly-once。
- 把 PTY 活動、輸入框清空、hook idle、任務已接受混成同一個「完成」。
- 第二套 scheduler、credentials 同步、推論登入帳號、用付費模型判斷按鍵是否送達。
- 自動安裝 hook、自動批准、一鍵全部重啟。
- 現在就做 MCP server。

## 7. 未驗證

- 兩份研究都沒有跑測試。Astra 是靜態讀碼，未連線執行中的 hub；我只實測 CLI，沒讀大部分原始碼。
- 使用者失誤頻率、省下的時間、多帳號與多機行為都沒有數據。
- Astra 的行號是 `a6b406f`；工作樹目前有 Astra 另一項工作的未提交改動，行號可能已偏移。
