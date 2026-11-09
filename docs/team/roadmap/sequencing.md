# CrewDesk 交付順序

以下是後續開發安排，不表示本次已開始實作、取得發布授權或完成驗證。

## 1. 逐輪交付

| 輪次 | Roadmap／UI | 交付內容 | 依賴與停止條件 |
|---|---|---|---|
| 第 1 輪 | [R1、R2](roadmap.md)；[UI1–UI3、UI5、UI8、UI9](ui-plan.md) | 現有 GUI LAN 的真機閉環、完整 devices 清單、歷史安全 follow-ups 對帳；720×440 compact shell、bounded menus、可操作 status、統一安全 dialog focus | 先核對目前 v0.8.0 證據，勿重做已發布功能。第二台真機、UAC 或本機替換未獲授權時，相關項保持未驗證 |
| 第 2 輪 | R3；UI4 | 本機 Claude：每個 subagent 獨立 read-only pane，父來源、follow／pause／copy／close、bounded tail 與錯誤恢復 | 先凍結 schema fixtures、parent mapping、view kind 與 capability。無法可靠對應時顯示 unavailable，不猜測 |
| 第 3 輪 | R4；UI6、UI7 | 本機 GUI profiles、launch-profile metadata、profile loading/error states；Codex 第二帳號與 agy／Sigma 隔離矩陣 | 依賴共用 validation。真實登入由主人完成；未證實的隔離仍標未驗證 |
| 第 4 輪 | R5、R6；UI3、UI5、UI7、UI9 | 跨 hub attention 摘要、清楚 stale／disconnect；本機優先 onboarding、package prerequisites、可驗證 portable package | 不要求新全域 polling。Installer 等 ConPTY runtime／授權輸入齊備再交付，不能阻擋可用 portable flow |
| 後續需求輪 | R7；UI10 | 現有 task／inbox／automation plan 的輕量 GUI | 以主人實際工作流為觸發；不提前實作另一套 orchestrator |
| 遠端延伸輪 | R8；UI4–UI6 | Remote subagent views／profile management | R3–R5 穩定後再做；需 capability、混合版本與獨立安全驗證，不承諾固定日期 |

每輪開始先寫清楚 brief、檔案 ownership、共用契約與驗證範圍；同一檔案同時只有一個 owner。實作者不能擔任該變更的獨立 reviewer。依據：`AGENTS.md`、`agents/supervisor/AGENTS.md`。

## 2. Protocol／domain 變更邊界

| 項目 | 是否需要 protocol change | 契約 |
|---|---|---|
| R1 LAN／devices 收尾 | 通常不需 Grid wire 變更 | 優先使用既有 setup／devices domain；新增錯誤細節不得洩漏 secrets |
| R2 compact UI／focus／menus | 不需 Grid wire 變更 | UI state、hit testing、semantic focus；不改 PTY truth |
| R3 read-only subagent panes | **需要** | 新 view kind、stable source identity、subscribe／unsubscribe、bounded append／reset、generation／sequence、source status；domain 拒絕 input |
| R4 本機 profile editor | Editor 本身不必新增 remote Grid mutation | 重用／整理本機 profile domain 與安全寫入；不能假設已有 `ProfileAdd` remote API |
| R4 launch-profile 顯示 | **需要 metadata extension** | 只送非敏感 profile identity；舊 pane／舊 hub 可為 unknown，不從 title 猜 |
| R5 跨 hub 摘要 | 第一版不需要 | 由既有 `TabMeta.state` 聚合；若日後要精確跨 tab agent count，另提 bounded summary contract |
| R6 onboarding／package | 不需要 | 本機 prerequisites 與既有 launch action |
| R7 協作 GUI | 優先既有 API／adapter | 未具備的 transport （模型輸出在此截斷）
