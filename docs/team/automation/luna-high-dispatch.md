# GPT-6 Luna high 中控接線

基準：`7c0a79e279633e5bbf6f202b6a2880bfc24cc883`。使用者要求由 p6 sigma 實作 OpenAI API 的 GPT-6 Luna high 作為中控模型。延續前次可選 Luna 整合，缺少 API 或 key 時仍能運作。

## 範圍與驗收

- Human：提供可用的 Responses adapter 設定與說明，清楚辨別中控 `gpt-6-luna` / `high` 和被選的 worker 模型 / effort。
- Agent：現有六種決策及排程器可使用標準 `POST https://api.openai.com/v1/responses`，實際 request 固定 model 與 reasoning effort；raw Responses 輸出會經現有 Rust 邊界驗證。
- Control：仍採明確 opt-in；local 離線、auto 故障備援、luna 嚴格失敗，候選、預算、隱私與 `--execute` 不變。實作測試只用 injected fetch / 本機 fixture，不發付費請求、不重啟服務、不更改全域設定。

使用者已回覆「1+2」：除六種決策與既有排程路由，另加入自然語言拆任務、自動產生可驗證的分工 DAG。`orchestrator propose` 僅產生 Plan，之後另用既有 `--execute` 執行。缺少 API 時以單工作 Plan 備援。

## 所有權

| 執行者 | 範圍 |
|---|---|
| p6 sigma | Responses adapter、測試、必要 Rust provenance/CLI/router/自然語言提案接線初版；完成作者交接後停止寫入 |
| Sol xhigh | 唯讀核對官方 Responses 合約與既有排程邊界；後續負責獨立的使用說明與離線範例 |
| 主代理 | 本計畫、整合修復、guardian 驗證、證據與 Git 交付 |
| Terra xhigh | 依語言分開且不重疊的必要獨立審查 |

程式初版由使用者指定的 p6 sigma 完成，主代理在作者停止寫入後接手整合與修復。保留原 `D:/CrewDesk` 三個未追蹤報告。延續使用 Agent Team Workflow、atw-verification-router；使用者已授權 commit/push/merge，合併目標沿用先前明確確認的現有 `main`（遠端無 `master`）。

## 官方依據

- [GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna)：model ID `gpt-6-luna`，支援 `reasoning.effort=high` 與 Responses。
- [Structured Outputs](https://developers.openai.com/api/docs/guides/structured-outputs)：JSON 輸出格式與 schema 限制。

API 接線、mock 測試與真實付費推論分開報告；環境未提供可確認的 API key/project 時，live inference 為 NOT_RUN。

## 驗證與審查結果

Windows PowerShell 7、Node 24.20.0、Rust/Cargo 1.96.1；沿用 lockfile，未新增依賴。命令經既有 `scripts/crewdesk_guarded_checks.ps1` 執行，原 Crew daemon 的 PID、啟動時間及執行檔身分保持一致，完成後沒有所屬殘留程序。

| 檢查 | 結果 | 本機證據 |
|---|---|---|
| `node --test scripts/luna-responses-adapter.test.mjs` | PASS，35 passed、0 failed/skipped，含七種 adapter kind | `target/verification/luna-high/integration/command-1.stdout.log` |
| `cargo +1.96.1 check --locked --workspace --all-targets` | PASS，含預設 desktop | `target/verification/luna-high/final-gates/command-2.stderr.log` |
| 完整 workspace/all-targets 序列測試 | PASS，22 binaries、888 passed、0 failed、5 ignored；**在最後兩項 Rust 審查修正之前執行** | `target/verification/luna-high/final-gates-fixed/command-3.stdout.log` |
| 修正後 `cargo test --locked --no-default-features --lib automation::orchestrator::planner::tests:: -- --test-threads=1` | PASS，19 passed、0 failed/ignored，含不啟動 adapter 的 marker 回歸及受保護 config 路徑 | `target/verification/luna-high/review-fixes/command-2.stdout.log` |
| 修正後 workspace/all-targets Clippy `-- -D warnings`、CLI/守衛 build、fmt check | PASS；Rust 命令均使用 `+1.96.1` | `target/verification/luna-high/review-fixes/receipt.json` |
| 修正後實際 CLI → production adapter → mocked raw Responses | PASS，六種決策；worker medium 與 controller high 分開保存；雙代理 DAG 可載入且不執行；strict 拒絕 cycle；auto 在錯誤 DAG／無 key 時備援 | `target/verification/luna-high/review-fixes/command-5.stdout.log` |
| 文件中離線 Windows walkthrough | PASS；只 propose/plan，沒有 worker/API 執行 | `target/verification/luna-high/doc-walkthrough/receipt.json` |

完整套件的五項 ignored 不計入 PASS。最後的模板預檢及 config 路徑修正後，重跑受影響的 planner、編譯/lint 與 CLI 主流程；沒有把前一候選的 888 項完整結果當作最後候選的完整重跑。來源雜湊與檢查記錄見 [luna-high-handoff.json](luna-high-handoff.json)。原始 logs 位於忽略的 target 目錄，不包含真實 API 憑證。

Terra xhigh 分別進行不重疊的 JavaScript 與 Rust 獨立審查，均已核准。JavaScript 修復：保留超過 80 段的壓縮帳目、候選文字遮蔽、project/org headers、retrieve needed、未知記憶 target、quoted JSON secret 與超量 DAG 拒絕。Rust 修復：輸出跨目錄仍保留 REQUEST-relative cwd/state；在 adapter 前拒絕無效 caller 設定及既有 out；config 檔案使用既有受保護路徑邊界。各項已做限定複核。

初次 integration 的 Node preload 使用 Windows 路徑而非 file URL，修正離線 harness 後通過；初次嚴格 Clippy 找到兩處布林 assert，修正後通過。失敗 logs 保留，未當作成功證據。

## 三項驗收與未執行範圍

- Human：設定、說明、實際 CLI 提案／預覽與可理解的來源及備援欄位 PASS。
- Agent：六種決策、controller/worker effort 分離、自然語言 DAG 合約及無 API 備援 PASS（離線 fixture）。
- Control：opt-in、local 不呼叫 adapter、strict 拒絕無效結果、提案不執行、候選與路徑邊界 PASS；Git 交付使用使用者既有授權。
- 真實 OpenAI/Luna 付費推論、帳單及 live API：NOT_RUN。
- Hosted CI：NOT_RUN；既有 workflow 需另行授權 hosted minutes，本次未啟動。
- Linux 執行、GUI 真人操作、安裝／部署／服務重啟：NOT_RUN，本次未變更 UI 或安裝環境。

本紀錄不代表遠端 merge 已完成；PR 與 merge 狀態以 GitHub 實際結果及交付訊息為準。
