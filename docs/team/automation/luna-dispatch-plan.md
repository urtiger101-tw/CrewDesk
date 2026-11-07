# Luna Decision 整合

基準：`afb55d41c2c05d34f54dade4183ad058d073d2c8`。使用者授權實作、測試、commit、push，並確認合併到現有 `main`。

## 範圍與驗收

- Human：`crewdesk-cli decision` 提供六種可直接使用的 JSON 決策、說明與狀態；無 Node、Luna 套件或 API key 時本機規則仍可完成相同入口。
- Agent：可傳入候選模型、skills、chunks、memories、context segments；排程器可明確啟用 Luna 路由，持久化模型、effort 與備援原因。
- Control：預設 local；auto 故障退回規則、luna 嚴格失敗。模型限於明確候選，原有預算、外部 router 與執行授權保留。記憶寫入、壓縮只回傳建議，不自動套用。測試不呼叫付費 API、不重啟服務。

## 所有權與依賴

| 執行者 | 工作樹 | 所有權 | 依賴 |
|---|---|---|---|
| lead | `D:/CrewDesk-luna` | CLI、router、orchestrator 接線、測試、交付 | Sol 介面契約 |
| GPT-6.1 Sol xhigh | `D:/CrewDesk-luna-adapter` | `src/automation/decision/`、`scripts/luna-core-bridge.mjs` | 已凍結 Config/Kind/Decision API |
| GPT-6.1 Terra xhigh | 唯讀候選工作樹 | 獨立整合檢查與最終 review | 實作與驗證證據 |
| p6 sigma | `D:/CrewDesk-luna-docs` | `docs/team/automation/luna-decision.md` | 最終 CLI/input 契約 |

採用 Agent Team Workflow、atw-verification-router、build-test/static。作者不自審；主代理整合修復，Terra 一次聚焦 review。變更僅限決策功能；保留原工作樹的三個未追蹤報告。

## 驗證與交付

使用 Rust 1.96.1、既有 lockfile 與 Windows guardian，執行聚焦六種決策/故障備援/CLI/排程器測試、fmt、Clippy 與 CLI build。實際 bridge 使用本機 core 與 heuristic，隔離記憶及 ledger，不做 live inference。Hosted CI 需要另行 minutes 授權，本次 NOT_RUN；GUI 與部署 N/A（前景 CLI 決策層）。驗收紀錄由 lead 完成後附於本目錄。
