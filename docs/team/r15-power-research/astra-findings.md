# R15：可靠提交、等待與恢復

研究日期：2026-11-10。角色：依本 brief 指派的 Astra 研究員；不是獨立程式審查。
範圍：只讀 `main@a6b406f800eebc693ac2b77106860c0dda7777b9`，只寫本檔。下列程式行號均指該 revision，避免混入工作樹內尚未提交的 UI 修改。

## 基準與證據界線

- `git rev-parse main` 回傳上述 SHA；`git log main -6 --oneline` 顯示 #17 merge；`git log main --oneline --grep='Merge pull request #16'` 回傳 `59bbe19`。這證實本機 main 含兩項合併，不代表執行中的 GUI 已更新。
- 已讀 `docs/principles.md`、`docs/team/roadmap/{roadmap,sequencing,ui-plan}.md`。Profiles、跨 hub attention、subagent views、安裝包、協作 GUI 已在舊規劃：`roadmap.md:28`、`:150`；不重新列為新能力。
- **修正 brief 的已知痛點描述：**目前 `pane submit` 已嘗試一次 Enter 並觀察 composer；會回傳 `status/stage/evidence`，成功證據仍是 `composer_cleared_display_heuristic`（`src/api/pane/submit.rs:249`、`:334`、`:367`）。不能概括成「完全不送 Enter」，也不能把 `submitted` 當成任務接受。
- **既有能力應重用：**事件已有 epoch/cursor/loss（`src/events.rs:67`）；錯誤已有機器碼（`src/api/mod.rs:264`）；inbox 有 read/done ack（`src/inbox/store.rs:295`）；CAR 有帶 lease 的 `task accept`（`src/collab/tasks.rs:168`）；agent wait 已拒絕被替換的 occupant（`src/api/agent.rs:47`）。
- 證據等級：以下程式行為為 **STATIC_VERIFIED**；使用者失誤頻率、工時收益、實機重現均 **UNVERIFIED**。所有提案都尚未實作、尚未測試。未連線或操作執行中的 hub。

## 1. Human：最值得處理的問題

| 問題／具體情境（影響為推論） | 程式證據 | 提案 | Effort |
|---|---|---|---|
| 送出後不確定是否接受，再送一次可能重複派工；不同入口的成功字樣含義不同 | `src/api/pane/submit.rs:376` 回報畫面 heuristic；`src/api/agent.rs:619` 寫 Enter 後非等待模式回 `sent=true` | P1：同一操作回執顯示目標、已嘗試階段、證據及下一步；接受須連到既有 task ack，無 ack 顯示未知 | M |
| 等第二次測試時，舊的「passed」可能立即解除等待 | `src/api/pane/mod.rs:185` 每次搜尋現存行；`src/api/pane/read.rs:180` 無本次操作邊界；`skills/crewdesk/SKILL.md:48` 已提醒舊輸出會匹配 | P2：等待「這次之後」的新輸出，並標出是哪次操作；舊畫面不得滿足新等待 | M |
| 黑畫面或斷線時，難判斷要重開 GUI、重連 hub，還是恢復 agent | `src/doctor.rs:45` 需 daemon 回覆；`src/api/mod.rs:408` 有 restore/host_lost 資料；`src/persist/mod.rs:646` 區分 restored-shell/not-running/resume-requested | P3：故障分層診斷與恢復預覽，顯示哪些工作仍活著、下一步影響範圍；不是「全部重啟」按鈕 | M |
| 已找到 agent 執行檔，仍不知狀態 hook 是否真的接通 | `src/integrations.rs:209` doctor 只查 PATH，`:217` 固定標 hook unverified；`:236` 明說 report 不等於獨立驗證程序身分 | P6：使用者啟動的 integration 自測，回報實際 hook 往返及時效；不驗證第三方登入帳號、不自裝 hooks | M |

帳號／多機方面：啟動 profile 與目前登入帳號不可等同，舊規劃已明訂（`ui-plan.md:356`）。本輪不重提帳號管理；P1/P3 的目標與診斷須帶 hub/epoch/pane/instance，帳號證據缺少就顯示未知。真實多帳號混淆頻率 **UNVERIFIED**。

## 2. Agent：實際介面的缺口

| 問題／具體情境 | 程式證據 | 提案 | Effort |
|---|---|---|---|
| `agent prompt` 與 `pane submit` 的提交保證不同；timeout 後呼叫者難判定應讀取、等待或重送 | `src/api/agent.rs:593` paste、`:597` 固定延遲、`:619` write；`src/api/pane/submit.rs:296`、`:339` 等待寫入回執 | P1：共用提交結果契約，保留 agent occupant/blocked 檢查；增加 operation ID 與可查詢結果，明示是否可能已送 Enter | M |
| `wait-output` 沒有 output generation/offset 起點，回覆只有匹配行；重跑相同測試會誤讀舊結果 | `src/api/pane/mod.rs:174`、`:186`；對照 `src/api/agent.rs:47`，agent wait 已有 instance 保護，不應重造 | P2：新增有界的新輸出 cursor；pane 被替換、reset 或資料淘汰要回明確失效原因，不能回舊成功 | M |
| 普通 snapshot 與 events 缺少同一時點的銜接資訊，斷線後需自行重建同步流程 | `src/api/pane/query.rs:39` snapshot 頂層僅 version/sessions；federation 有 epoch 但無事件 cursor（`src/api/mod.rs:437`）；events 可回 loss/restart（`src/events.rs:67`） | P4：在同一狀態鎖內產生 snapshot + epoch/cursor；提供既有 events 的續接規則與 loss 後重取流程 | M |
| 呼叫者須讀 help/skills 才知道命令與限制；package version 不等於個別操作能力或權限 | `src/api/cli/mod.rs:17` 列命令群；`:90` api 子命令只有 snapshot；`:66` profile mutation 有 local-only 限制；`src/api/mod.rs:264` 已有錯誤碼 | P5：小型 capability/action manifest，列支援介面、目標欄位、副作用、可用性與錯誤碼；權限仍由既有 domain 執行時檢查 | M |
| 程序種類、hook report、任務接受、登入身分是不同證據，呼叫者容易混用 | `src/integrations.rs:231` 明列 classification source；`src/api/mod.rs:413` process detection 標 kind_only；CAR acceptance 用有效 lease（`src/collab/tasks.rs:171`） | P6：自測結果攜來源、instance、最近觀測時間；只宣稱實測到的層級，與 P1 的 acceptance 分開 | M |

MCP 搜尋：`git grep -n -i -E '\bmcp\b|tools/list|tools/call' main -- src skills Cargo.toml` 無命中、exit 1。僅能說指定範圍未找到內建 MCP 實作；外部橋接與宿主實際 tools/list 均 **UNVERIFIED**。不因此建議立即另造 MCP server；先讓 P5 契約可供橋接使用。
Session 介面已有名稱、視窗數、attached 與尺寸（`src/api/pane/query.rs:104`），pane snapshot 已有 workspace/tab IDs（`src/api/mod.rs:392`）；P3/P4 應補恢復與時點語意，不重造 session registry。

## 3. 排序與共用 domain

H/A 是研究者對價值的主觀估計，非量測；V = 0.65H + 0.35A，取三位小數。S=局部修正、M=跨入口契約與測試、L=新子系統；不是工期承諾。以下恰為六個提案，尚未取得實作授權。

| 排名／名稱 | H | A | V | Effort | 風險 | Human check | Agent check | Control check |
|---|---:|---:|---:|---|---|---|---|---|
| P1 統一提交回執 | .95 | .95 | .950 | M | 回執遺失後重複執行 | 能辨認目標與未知結果 | 查同一 operation，不盲目重送 | blocked/換 instance 拒絕，ack 不冒充批准 |
| P2 本次輸出等待 | .85 | .95 | .885 | M | VT reset、歷史淘汰 | 不把上次測試當本次 | cursor 過期/目標替換有明確結果 | 不以超時觸發 Enter 或重跑 |
| P3 故障分層恢復 | .95 | .70 | .863 | M | 恢復時重啟存活工作 | 看見仍活著的工作與影響預覽 | 結構化 plan 與恢復結果相符 | 僅執行明確選定的恢復動作 |
| P4 Snapshot 事件續接 | .80 | .95 | .853 | M | 混用 epoch 或誤以為無漏失 | 重連後不呈現虛假的最新狀態 | cursor/loss/restart 可重建 | 續接不重放 mutation |
| P5 能力與操作目錄 | .75 | .95 | .820 | M | manifest 與執行規則漂移 | disabled 動作有具體原因 | 能發現支援介面與錯誤碼 | discovery 不授權，執行重查 policy |
| P6 Integration 自測 | .75 | .80 | .768 | M | 自報被誤當可信身分 | 找到 hook 斷在哪一層 | 同一 instance 有實際往返證據 | 不改登入／hook 設定、不發付費請求 |

共享規則：目標使用穩定 hub/epoch/pane/instance；結果使用階段與證據；等待使用時點邊界；恢復與重試只依已知結果。GUI 顯示與 CLI 結構化回覆共用這些 domain 決策，避免各自猜測。
與舊路線圖的差額：P1 是一般終端提交的相關回執與兩個 API 一致性，非重做 R7 task/inbox GUI；P2/P4 是新增時間邊界；P3 是故障時的恢復決策；P5/P6 是能力發現與主動連線驗證，非 profiles/onboarding 換名。

## 4. 下一輪第一條端到端切片

建議 **P1：單一明確目標的提交 → 回執 → 觀察結果**。原因是同時減少人工二次 Enter 與代理重送，且兩條現存提交路徑已提供足夠切入點。

1. 先限定本機、單一 pane，定義 operation ID、目標 instance、stage/evidence 與結果查詢。只記必要 metadata；不預設持久化 prompt 內容。GUI 操作詳情與兩個 CLI 提交入口使用相同結果語意。
2. 共用 checked write/觀測流程，但保留 `agent prompt` 的 occupant 與 blocked 邊界；不要把它直接換成身分無關的 shell submit。CAR task 才連接既有 accept/lease；普通 shell 或無 adapter 的代理接受狀態保持 unknown。
3. 同一 ID 的重試在同一 daemon epoch 內不得再貼上或送 Enter；epoch 改變或結果遺失回 unknown，禁止自動重送。這不承諾跨崩潰 exactly-once，也不把終端輸入宣稱可撤銷。
4. 預定驗收：慢速 paste、吞 Enter、paste 後 blocked、occupant 替換、回覆遺失後查詢、重複 operation ID。先以隔離 fixture 驗證，再由主人使用的真實 agent CLI 驗一次；所有這些檢查目前 **NOT_RUN**。

P2 可在 P1 後串接本次輸出；P4 後續支援重連。第一片不依賴全域 scheduler、多帳號登入、遠端執行或新的模型服務。

## 5. 不做

- 不做「超時就重貼／補 Enter」：`enter_attempted` 可能已生效（`src/api/pane/submit.rs:338`），結果不明不等於未執行。
- 不承諾終端指令通用 undo／跨崩潰 exactly-once；提出可重開的布局或恢復計畫也不能回滾外部副作用。
- 不把 PTY 活動、composer 清空、hook idle、task accepted 混成同一個完成狀態（`src/api/agent.rs:85`、`src/api/pane/submit.rs:379`、`src/collab/tasks.rs:182`）。
- 不重建 profiles、subagent panes、跨 hub attention 或 task GUI；不擴充成第二套 scheduler（`docs/team/roadmap/roadmap.md:28`、`:154`）。
- 不同步 credentials、不推論已登入帳號、不用付費 LLM 判定按鍵是否送達；不以自動批准或全體重啟提升成功率。

## 6. 交付

```text
Agent Role: Astra researcher — read-only source research, not code reviewer
Instruction File: AGENTS.md; agents/implementer/AGENTS.md (original role); docs/team/r15-power-research/brief.md (research scope override)
Assigned Task: R15 human-first / agent-friendly capability research
Files Modified: docs/team/r15-power-research/astra-findings.md only during R15
Tests Executed: NOT_RUN — research only; git rev-parse/log/show/grep and report structure/source-reference checks
Verification Results: Main SHA and local merge ancestry verified; cited source paths/lines checked; six unimplemented proposals; scores are estimates
Unresolved Issues: Live GUI, hook execution, MCP bridge, multi-account/multi-machine behavior, failure rates and benefit estimates UNVERIFIED
Handoff Notes: No production edits, git writes, service/process actions or paid calls; prior UI work is separate; proposed first slice P1
```
