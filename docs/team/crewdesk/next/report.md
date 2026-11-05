# CD-NEXT 交付報告

2026-11-05，Windows / Asia-Taipei。工作目錄始終為 `D:\CrewDesk-next`；
branch `feat/crewdesk-next`，HEAD `2da4edb940037cc350d1de4eb658dfca3cd76682` 未改動。
本報告交給外層 lead Claude 執行最終 guardian gates 與提交；這裡沒有提交或發布。

## 角色與邊界

| 執行者 | 角色／模型 | 實際工作 |
|---|---|---|
| lead | team-orchestrate 主代理／整合實作者 | T1 修正、toolbar、shared protocol/server/backend、本機時間、文件、聚焦驗證與本報告 |
| submit_review | team_independent_reviewer／GPT-6.1 Terra xhigh | 唯讀審查原 submit 差異；對具體修正作針對性複查，最終 PASS；未執行測試 |
| ux_review | team_independent_reviewer／GPT-6.1 Sol xhigh | 唯讀審查七筆既有 commits、T2/T3 及整合修正，最終 scoped source PASS；未執行 GUI／測試 |
| pane_status | team_desktop_engineer／GPT-6.1 Terra xhigh | 僅負責 panes.rs 初版標頭、複製、blocked 導覽與幾何測試；lead 整合及修正審查 finding |

指定模型都成功啟動，未替換模型或推理層級；同時最多四個執行者。依 brief
在同一工作樹以互斥檔案所有權協作，沒有建立或修改其他 worktree。獨立審查
是不同、未撰寫該變更的 agent；唯讀限制是任務契約，沒有聲稱 OS 強制隔離。
使用 [team-orchestrate](C:/Users/eda/.agents/skills/team-orchestrate/SKILL.md)
及 atw-verification-router、build-test/static 驗證規則。

每個 Cargo／測試 shell 先清除繼承的 `CREW*`；使用 `+1.96.1`、locked 依賴，
未設置 packaged CLI 變數或繞過 guardian。未接觸 live 或 compat daemon，未啟動
GUI／crew／installer／scripts/*.ps1，未變更 ACL／全域設定，未呼叫實際 agent
CLI、帳號或付費 provider。沒有 git add/commit/push/stash/reset/checkout/rebase/merge。
本次工具啟動的協作 subagents 與禁止的產品內實際 agent CLI／provider 呼叫分開。

## T1 — submit 審查及修正

**PASS：已示範問題的修正、聚焦模擬回歸及獨立源碼複查。實際 PTY／agent 端到端 NOT_RUN。**

- 同列完整文字、游標位於輸入尾端才有嚴格 composer 證據。八字前綴碰撞、歷史
  composer、wrapped／boxed／paste placeholder 只保留顯示辨識能力；證據不足時
  回傳 `unconfirmed`，已知 composer／agent 不送 Enter。
- 不同非空草稿、hint 及 `› │` 都不能確認清空。production 只以原始、空的 unboxed
  composer 列回報 `submitted`，證據字串仍明示 `display_heuristic`。
- 等待期間明確 agent 的 `None -> Some`、instance 或 detected identity 改變會取消 Enter。
  讀取畫面失敗也會停止；沒有重試貼上／Enter。
- 非 bracketed 目標的換行／Tab，以及其他控制字元，會在貼上前拒絕，避免 LF 先被
  轉成 CR 執行；新 mock 測試確認零寫入。保留所有既有 assertions。

限制：既有未回報、非 bracketed、單行 generic-shell fallback 仍送一次 Enter，回傳
`unconfirmed`。沒有 agent report 不能證明目前就是 shell；畫面證據也不能證明 agent
接受或執行。這不是普遍的「絕不送到未知 prompt」保證。wrapped／boxed／placeholder
真實 agent 可能因此保持 pasted/unconfirmed，呼叫者必須先 read，不能自動重送。

## T2 — Wave 3 與 H/A 驗收

獨立審查涵蓋 `b3e8f2b`, `22cefee`, `d9b2b4a`, `3e5521b`, `e5fade4`,
`fe36cdb`, `4bb2d3b` 七筆 non-merge commits。prefix／rename／orphan/no-op 路徑
沒有確認的 P0/P1；下列缺口依具體證據修正。

| 條件 | 程式／聚焦證據 | 原生人類驗收 |
|---|---|---|
| H1 窄側欄、截斷／tooltip／privacy | PASS，既有實作，9 個 sidebar 測試通過 | NOT_RUN |
| H2 清理 harness 標記及本地化通用標題 | PASS，5 個 title 測試；普通 HTML/code 內容刻意保留，並未承諾移除所有 XML-like 使用者文字 | NOT_RUN |
| H3 相對活動時間及完整本機時間 | PASS，修正本機日期／tooltip，6 個 activity 測試；Windows 轉換使用目標時間的 DST | NOT_RUN，歷史 DST 地區未實機驗收 |
| H4 黑色偏移／computed pane rect | PASS（source + synthetic），側欄／status 改變會重新要求 viewport，pane rect 去除舊全域偏移並保留 header budget；原 live 問題未重現 | NOT_RUN |
| H5 source health badge | PASS，既有實作及 sidebar 測試 | NOT_RUN |
| H6 可區別 split 圖示／tooltip／accessible name | PASS，11 個 toolbar 測試含雙語 accessible names | NOT_RUN |
| A1 pN／Copy ID／Copy CLI read | PASS，header 與 context menu；複製命令已寫入 skill | NOT_RUN，原生 clipboard 尚待確認 |
| A2 attention badge 點擊既有 NextAttention | PASS，指向已配置 Core control；backend queue／server capture 聚焦回歸通過 | NOT_RUN，實際 GUI -> private daemon 點擊待 guardian |
| A3 tab state glyph | PASS，摘要遍歷所有 tab panes，包含 inactive／zoom-hidden；實際 capture 與 GUI 合成回歸通過 | NOT_RUN |
| A4 GUI hand-off skill／CHANGELOG | PASS，已寫入且獨立審閱 | N/A，文件變更 |

H4 源碼原因：舊 native GUI 只在原生視窗尺寸變更時送 Resize；中央區域因側欄／
status 改變時可保留舊 viewport，又直接將 layout 座標乘上自然字寬。這裡修正
依中央區域重新計算、去除舊原點；新增 stacked header 預算與精簡 fallback。
合成幾何測試可以驗證這些路徑，不能當作原本 730px live gap 已實機重現／消失。

## T3 — 人類優先狀態

**實作 PASS；原生 Human／Agent 端到端 NOT_RUN。**

- 每個窗格 header 顯示 agent 名稱、語意 glyph／狀態詞、`pN`，privacy 模式隱藏名稱。
  blocked 以醒目邊框與狀態呈現，提供「前往窗格」及只切換焦點、不代核准／執行
  命令的說明。按鈕不注入任何按鍵，會恢復終端鍵盤焦點並保護 IME composition。
- 底列沿用 connection 顯示，新增 workspace、明示「畫面中」的 pane／attention 數。
  zoom 時只計可見窗格；不是跨 workspace 全域總數。沒有 CPU placeholder。
- 既有 zh-TW/en label 與 theme/semantic state 機制沿用，未新增 dependency。
  Cargo 僅啟用既有 windows-sys 的時間 API feature。
- CLI 沿用 `crewdesk-cli pane list`／`pane get pN`／`agent list` 的 JSON `status`、
  pane/tab/workspace ID 及 agent 欄位；以可見 pN 集合計算相同 attention 資訊。
  同一 `semantic::pane`／agent status 來源，mock capture/JSON 測試已通過；未執行 CLI。
- protocol 只有兩個可省略、具有 serde default 的 additive 欄位：`TabMeta.state`、
  `GridControls.next_attention`（既有 Core control ID）。沒有新增 action enum variant、
  terminal transcript 或 hidden pane screen；舊資料可解碼，缺少 control 時 badge disabled。

Control：沒有實作 Approve/Deny。未來若要核准功能，應由 agent 提供有型別的操作、
request ID、確切參數／範圍及時效，經對應授權通道回覆；無此可信合約時繼續由人
進入實際窗格確認。這只是提案，本次沒有實作或放寬授權。

## Finding 與處理

詳見 [review.md](review.md)。T1 六項具體問題已處理；T2/T3 已補 A1/A2/A3、本機
時間、Go 鍵盤焦點、8 層 stack 的 header 耗盡，以及無依據的歷史狀態說法。
整合中一度使用新的 NextAttention enum；獨立審查指出 mixed-peer 解碼問題，已改為
optional ID metadata，原 Core、epoch、capability、revision、confirmation guards 保留。
沒有未解決的阻擋性 code finding；審查 PASS 不等於原生 acceptance PASS。

## 執行命令與結果

以下均在本工作樹執行。每個 Cargo／test shell 前綴：

```powershell
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item "Env:$($_.Name)" }
```

最終驗證使用 `$env:CARGO_TARGET_DIR='D:\CrewDesk-next\target'`。
測試表內每列是 `cargo +1.96.1 test --locked --lib -q -- FILTER`，均 exit 0。
零測試的 sibling workspace footer 沒有計為 PASS；下表均有正測試數。

| FILTER | 最終結果行摘要 | log |
|---|---|---|
| api::pane::submit::tests::composer_clear_requires | ok. 1 passed; 0 failed | test-11.log |
| api::pane::submit::tests::composer_recognizes | ok. 1 passed; 0 failed | test-12.log |
| guarded_submit | ok. 3 passed; 0 failed | test-14.log |
| desktop_ui::panes::tests | ok. 8 passed; 0 failed | test-41.log |
| desktop_ui::sidebar::tests | ok. 9 passed; 0 failed | test-42.log |
| desktop_ui::toolbar::tests | ok. 11 passed; 0 failed | test-43.log |
| activity_ | ok. 6 passed; 0 failed | test-44.log |
| configured_control_queue | ok. 1 passed; 0 failed | test-45.log |
| status_metadata_is_additive | ok. 1 passed; 0 failed | test-46.log |
| next_status_capture | ok. 1 passed; 0 failed | test-47.log |
| rename_ | ok. 28 passed; 0 failed | test-48.log |
| toolbar_visibility_requests_resize | ok. 1 passed; 0 failed | test-49.log |
| active_pane_change_follows | ok. 1 passed; 0 failed | test-50.log |
| hidden_cursor_still | ok. 1 passed; 0 failed | test-51.log |
| search_retains_focus | ok. 1 passed; 0 failed | test-52.log |
| submit_evidence | ok. 1 passed; 0 failed | test-53.log |

另執行 `cargo +1.96.1 test --locked -p crewdesk-sessions --lib -q -- title::tests`：
`test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 11 filtered out`，exit 0
（test-titles.log）。以上最終選集共有 80 個正測試結果，沒有聲稱完整 suite 通過。

| 其他命令 | 結果／最終行 |
|---|---|
| cargo +1.96.1 fmt --all | exit 0，無輸出；格式化成功 |
| cargo +1.96.1 check --locked --all-targets | exit 0，Finished dev profile ... in 15.20s（check-final.log） |
| cargo +1.96.1 clippy --locked --all-targets -- -D warnings | exit 0，Finished dev profile ... in 19.97s（clippy.log）；涵蓋最後源碼 |
| git diff --check | exit 0，僅 LF/CRLF 提示，無 whitespace error |
| git status --short / log --oneline --no-merges 84d8b18..2da4edb / diff --numstat | exit 0；保留 dirty tree，七筆 commits 與修改清單已核對 |

失敗歷程保留，沒有改 assertion 換取通過：check.log 的 closure move E0507、
check-2.log 的已移除 native_size fixture E0560、check-3.log 的 test fixture visibility
E0603／test Vec2 import E0433，皆已修正；最後 all-target check 和 Clippy 通過。
新 headless test 曾因 fixture 沒有 layout，以及 layout tab ID 不符而失敗
（test-15.log、test-21.log）；修正 fixture，實際按鈕及 focus assertions 保留後通過。

`composer_` 寬篩選的 test-2.log：exit 101，`4 passed; 1 failed`。意外選中既有
`bracketed_composer_clear_and_swallowed_enter`，在啟動 PTY 前因
`missing packaged CrewDesk CLI ... target\debug\deps\crewdesk-cli.exe` 前置條件失敗。
該端到端驗證為 **NOT_RUN**，不是產品行為 FAIL；未建立替代 CLI、設 PackageBin、
執行 guardian 或重跑該 fixture。後續改為精確純函式 filter。
初次 test-submit.log 的 3 mock PASS、test-1/test-13 等重複結果僅保留歷程，未重複計數。

機器可讀的歷程為 [check-results.tsv](check-results.tsv)；最終 artifact hashes /
argv / exit code / PASS/NOT_RUN 在 [handoff.json](handoff.json) 與
[candidate-sha256.json](candidate-sha256.json)。

## 三項 lightweight acceptance 與待執行項目

| Check | 本次證據 | 狀態 |
|---|---|---|
| Human | 合成 egui：雙語 names、privacy、Go 實際 click、focus、幾何；沒有開原生 GUI | PASS（headless scope）；原生 NOT_RUN |
| Agent | mock capture 與現有 CLI JSON 的狀態一致；沒有連接實際 CLI/agent | PASS（structured source/mock scope）；端到端 NOT_RUN |
| Control | Go 僅 FocusPane，blocked 不盲目核准；typed Core control 保留 guards；沒有高風險外部操作 | PASS（source/headless）；guardian 整合 NOT_RUN |

外層 lead 尚須執行最終 guardian gates、packaged CLI／原 submit 的五個 PTY tests、
named-pipe／private-daemon checks，及 Windows 原生 dark/light、zh-TW/en、窄視窗／
多分割、clipboard、IME、滑鼠、DPI 驗收。H4 原 live gap 及歷史 DST 地區驗收 NOT_RUN。
完整 suite、hosted CI、其他 OS、發布／安裝器驗證均 NOT_RUN；提交／推送為 N/A（未授權）。

## 修改清單與建議提交分域

1. 原先 pending 原則文件：`AGENTS.md`, `README.md`, `README.en.md`,
   `docs/principles.md`, `docs/team/crewdesk/w1/native-validation.md` 與原 prefix changelog
   保留，不回滾既有內容。既有 concept PNG／brief／UX plan 也保留。
2. `fix: make submit evidence conservative`：`src/api/pane/submit.rs`、
   `src/server.rs` 的 cfg(test) fixture re-export。含初始未提交 heuristic 工作與本次修正。
3. `feat(desktop): expose human-readable agent attention`：`Cargo.toml`,
   `src/desktop_protocol.rs`, `src/server/desktop.rs`, `src/desktop_backend.rs`,
   `src/desktop_sessions.rs`, `src/desktop_ui.rs`, `src/desktop_ui/{panes,sidebar,toolbar}.rs`,
   `skills/crewdesk/SKILL.md`、本次 CHANGELOG 項目。
4. `docs: record CD-NEXT review and validation handoff`：本目錄的 dispatch、progress、
   review、report、handoff、hashes、命令紀錄。由外層 lead 決定需要保留哪些原始 logs。

以上只是拆分建議，沒有執行 git 寫入命令。基底七筆 commits 的落地主線也由外層 lead 處理。
需要 owner 決定：是否另開明確 opt-in 的 strict submit 模式以移除 generic-shell fallback；
本次保持既有單行 shell contract，沒有自行擴大 API／權限政策。

STATUS: READY_FOR_LEAD
