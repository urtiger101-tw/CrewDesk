# DONE — Q2 桌面卡片逐題回答

本機操作者可以點選一個完整可見的選項，回答單一、非機密的單選題。複選、多題、機密、純文字及被裁切的問題會顯示題目預覽、拒絕選項和可複製的終端機指令。機密題的預覽只取題目欄位。一般權限卡沿用原有的一次性選項。

## 環境與計畫

- Windows 11 Pro 10.0.22631，AMD Ryzen 9 3900X，工作樹 `F:/crewdesk-ws/q`。分支 `feat/t3code-per-question-answers`，HEAD `699e5d8`。開始時 Q1 已有未暫存變更，包含兩個桌面測試 fixture 及 CLI 文件。Q2 在這些內容之上增補。
- 遵循 Implementer 角色、Q2 brief、共用隔離規則及 Human / Agent / Control 原則。已讀 Q1 報告，並核對 wire 型別、卡片的繪圖與 hit 流程、host 派送及 CLI 解析。套件為 `crew`，desktop 是預設 feature。隔離 wrapper 的版本探測回傳 `cargo 1.96.1 (356927216 2026-06-26)`。使用既有依賴與快取。
- 計畫先將題目投影至既有 permission block，量測可見列與按鈕，再接回既有 Respond 工作佇列。驗收以實際卡片 hit、mock transport、鍵盤事件、機密資料對照、雙語渲染及指定 Cargo checks 為準。

## 變更與驗收

| 範圍 | 實作與證據 | 結果 |
|---|---|---|
| Human · 顯示與單擊 | `agent_session_float.rs` 的 `request_body`、`question_button_widths` 與 `paint_request` 使用卡片的字型量測、換行與列數上限。英文及繁中區分單題、多題與機密。簡單題直接用按鈕呈現各選項。實際指標按下及放開後，`clicking_the_card_sends_the_answer_and_clicking_the_hint_only_copies` 從 mock transport 收到完整答案。 | PASS |
| Agent · 終端機 | `paint_terminal_hint`、`answer_command` 產生帶 session、request ID 與 `--answer ID=VALUE` 的命令。點提示或複製連結會交給 host 的 clipboard request。測試涵蓋空白、引號、選項形狀的 request ID，以及複製流程。需要引號的 ID 在 Windows 使用 PowerShell 語法，在其他平台使用 POSIX shell 語法。CLI 手冊新增一則卡片操作說明。 | PASS |
| Control · 回覆 | `Cards::answer_question` 和原有 `answer` 共用 `respond`，重新核對本機連線、焦點、可見性、300 ms 延遲、最新 request、選項、發送中狀態。新答案使用同一條 `Request::Respond` 佇列與 epoch。`only_an_armed_local_click_queues_one_offered_answer_for_the_shown_question` 同時檢查 LAN、斷線、未知標籤、過期 ID 與重複點選。 | PASS |
| Control · 過期畫面 | 變動的問題會重新計時；按下與放開須屬於同一次顯示。Host 的 `run_card_action` 在送答前同步最新快照。worker 完成時只可解除自己那筆發送，換 hub 或 epoch 會隔離先前的回報。`replacing_question_text_with_the_same_ids_and_labels_invalidates_the_old_click`、`a_question_click_checks_the_latest_host_snapshot_before_repaint`、`a_failed_answer_unlocks_the_buttons_again` 涵蓋相關路徑。 | PASS |
| 複雜題與機密 | `complex_secret_free_text_and_cut_questions_only_offer_reject_and_the_terminal_command` 驗證多題、複選、機密、無選項、過長題目、標頭與按鈕標籤。每種狀態保留拒絕及正確的 CLI 指令。`a_secret_question_paints_only_question_metadata_in_both_languages` 在 raw summary、detail 與 option description 植入不同私密內容，比對完整繪圖指令仍相同；改變題目文字則畫面改變。 | PASS |
| 鍵盤 | `host/keyboard.rs` 僅變更測試。已繪製且啟用的權限與問題按鈕均通過 Enter、Space、Tab、Escape、ArrowDown 測試。另驗證 prompt 輸入、Enter 送出 prompt、Escape 離開的原有路徑。 | PASS |

`host/actions.rs` 的新增接線只有兩種卡片動作及送答前的快照同步。`AnswerQuestion` 送入卡片的驗證路徑，`CopyAnswerCommand` 交給既有剪貼簿處理。沿用 `UiAction::AgentSession`，公開 wire 與畫布介面均沿用 Q1。

## 複查、視覺與效能

獨立 Reviewer 首輪提出兩項問題。第一項是在收到新快照到下一次重畫之間，舊 hit 仍能送答。修正前隔離測試以 `stale hit must be disarmed at dispatch` 失敗。修正後，同一 host 流程在 pointer-down 與 release 之間替換題意，新題會重新等待。第二項是窄卡指令的尾端被省略，且深色主題的提示前景／背景對比約 2.51:1。修正提升指令對比至 14.53:1，加入明確的複製連結，並依寬度調整指令文字。[初版窄卡](../../../target/q2-initial-narrow.png) · [修正後窄卡](../../../target/q2-narrow.png)

隔離 fixture 以實際 AcmeUI 字型、paint 與 CPU renderer 產生圖片。檢視涵蓋英文單題、繁中混合機密題、亮／暗主題、300 px 卡片及最低高度卡片。寬卡顯示本地化提示與命令，窄卡優先顯示命令；若 provider ID 特別長，單行仍可能省略，點選後可取得完整內容。[英文單題](../../../target/q2-simple.png) · [繁中暗色](../../../target/q2-mixed-zh.png) · [繁中亮色](../../../target/q2-light-zh.png) · [低高度卡片](../../../target/q2-short.png)

| 視覺項目 | 獨立評分 | 觀察 |
|---|---:|---|
| 構圖與層級 | 5/5 | 題目區、回覆按鈕與 prompt 分區清楚。 |
| 字體與可讀性 | 4/5 | 兩種主題的指令均可讀，窄卡字級較小。 |
| 色彩與對比 | 5/5 | 指令前景及複製連結可在兩種主題中辨識。 |
| 間距與細節 | 5/5 | 短卡及多題版面維持按鈕、提示與輸入區間距。 |
| 互動與回饋 | 4/5 | 點選、延遲、複製及拒絕經實際 hit 路徑驗證。 |
| 視覺識別 | 5/5 | 使用原卡片的警示邊框、字型及金屬按鈕。 |

加權分數 94/100，目標至少 90，且各項至少 4/5、零重大視覺缺陷。Reviewer 以原始碼、隔離測試及圖片完成複查。Odin 工具在此工作階段未提供（`NOT_RUN`）。Reviewer 最終另以 61 項卡片測試複驗同 epoch、同 request ID 的舊 worker 無法解鎖新回覆，結論為 `APPROVE`。

效能取樣在同一台 Windows 主機、debug test profile、492 px 內容寬度下，以相同 Painter 量測 `request_body`。每組 250 次，11 組，以各組單次耗時的中位數報告。一般權限為 4.38 µs，簡單單題 11.36 µs，兩題 15.34 µs，16 題各 32 個選項的 fixture 為 64.92 µs。取樣涵蓋題目列生成與文字／按鈕量測，未量測整幀、IPC 或 GPU 延遲。渲染與量測以臨時 `q2_render_probe` 經 wrapper 執行；測試程式和臨時 renderer 原始碼已移除，PNG 證據在工作樹的 `target/`。

## 隔離檢查

以下命令皆在工作樹根目錄執行，列出最終輸出行。

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
```

無輸出，exit code 0。

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
```

```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 14.08s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib agent_session_float
```

```text
test result: ok. 61 passed; 0 failed; 0 ignored; 0 measured; 1950 filtered out; finished in 2.35s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib desktop_acme::host::keyboard::tests
```

```text
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 2000 filtered out; finished in 1.35s
```

以上四項均為 `PASS`，exit code 0。兩組測試共 72 項。`git diff --check` 通過，index 為空。依 brief，live hub、外部 provider、實機 OS 剪貼簿及整個 workspace 的測試套件為 `NOT_RUN`。指標與鍵盤驗收使用實際 host 事件路徑及 mock transport。Q2 僅變動指定來源檔、測試、CLI 手冊及此報告。

```text
Agent Role: Implementer
Instruction File: docs/team/t3code-questions/brief-q2-desktop.md
Assigned Task: Q2 desktop agent-session questions, guarded one-click answers and terminal fallback.
Files Modified: src/desktop_acme/agent_session_float.rs, src/desktop_acme/agent_session_float_tests.rs, src/desktop_acme/host/actions.rs, src/desktop_acme/host/keyboard.rs (tests only), docs/crewdesk-cli.md, docs/team/t3code-questions/report-q2.md.
Tests Executed: Isolated workspace fmt and Clippy, 61 card tests, 11 host keyboard/pointer tests, headless CPU renders, request-body timing and git diff --check.
Verification Results: DONE. All required checks passed. 72 tests passed. Independent review approved. Visual acceptance 94/100.
Unresolved Issues: No blocking Q2 findings. Very long provider request IDs can elide on narrow cards; the copy action preserves the complete command. Live hub, native OS clipboard and Odin were not exercised.
Handoff Notes: Q1 edits preserved. Q2 is unstaged on feat/t3code-per-question-answers at HEAD 699e5d8. No Git state changes, dependency additions or service restarts.
```
