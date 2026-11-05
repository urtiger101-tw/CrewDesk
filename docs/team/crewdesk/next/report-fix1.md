# CD-NEXT fix wave 1

2026-11-05，工作目錄 `D:\CrewDesk-next`，HEAD 維持
`2da4edb940037cc350d1de4eb658dfca3cd76682`。本次只處理 fix-wave-1.md。

## 實作結果

| Finding | 處理與證據 |
|---|---|
| F1 wrapped／多行 | FIXED：以最近 marker 到 cursor 的所有列重組，移除 UI 縮排／邊框，按要求去空白比對完整文字；最後一列 cursor 必須緊接內容。單列仍要求原文相等，防止 `rm -r f` 與 `rm -rf` 等新回歸。八字前綴碰撞、歷史 composer 加 approval row、不同重組文字及錯誤 cursor 均拒送。 |
| F1 placeholder | FIXED：貼上前先 capture 最近 composer 是否已有 placeholder；只允許新出現的一個完整 token，無相鄰文字，且 cursor 緊接 token。已有 placeholder、多個 token、prefix/suffix、錯誤 cursor 仍拒送。 |
| F1 Codex hint | FIXED（指定的 display heuristic）：新增獨立 `known_hint_composer_row`，只接受 unboxed、cursor 在 input start 的兩個已知完整 hint literal。`empty_composer_row` 仍拒絕 hint，所有原 assertions 保留；未知 hint 仍 `unconfirmed`。 |
| F2 submit 文件 | FIXED：skill 新增 status／stage／evidence 表格、先 read、任何 `unconfirmed` 不可自動重送；區分 paste write 完成與畫面證據，及 `enter_attempted` 重送可造成重複提交。 |
| F3 compact 提示 | FIXED：提示有獨立 20 DIP 區域；header／終端從提示下方開始，viewport 計算包含此保留空間。合成 draw/layout 測試確認後續矩形沒有蓋住提示。 |
| L1 disabled tooltip | FIXED：badge 同時使用 `on_hover_text`、`on_disabled_hover_text`，停用時保留 per-pane 說明。原生 hover 驗收 NOT_RUN。 |
| L2 failed resize | FIXED：成功或失敗都記錄已嘗試的尺寸 key，並結束 initial pending；相同尺寸不重送，尺寸變更可再次嘗試。headless backend 計數測試通過。 |
| L3 header focus | FIXED：header 使用不取鍵盤焦點的 `Sense::CLICK`，primary click 呼叫 `go_to_pane` 並避免和 Go button 重複送出。組字期間保留 guard；焦點在所有 pane interactions 完成後恢復，避免隨後的 outside-click 處理再次清除。實際 headless pointer-click／IME assertion 通過。 |
| L4 DST elapsed | FIXED：共用 label 函式接收 UTC elapsed；本機值只用於日界線／日期。合成秋季 DST 的 24/25 小時案例不再顯示 23 h ago。 |

保留上一波的控制字元／非 bracketed 換行拒絕、agent/detected identity 變更取消、
錯誤畫面停止、零自動重試、border-as-empty 拒絕，以及 generic-shell 的原合約。
沒有新增 dependencies、protocol 欄位或 Approve/Deny。

## 獨立審查及保證邊界

主代理實作 F1、F2、L4 並整合；`pane_status`（team_desktop_engineer，
GPT-6.1 Terra xhigh）只實作 panes.rs／toolbar.rs 的 F3、L1–L3；
`submit_review`（team_independent_reviewer，GPT-6.1 Terra xhigh）未撰寫任何變更，
以唯讀任務審查 F1 及本波其他差異，沒有自行執行測試。指定模型均可用，沒有替換。

審查發現單列去空白會將 `rm -r f` 與 `rm -rf` 視為相同，已修成單列原文比對，
並補上單列空白差異／被壓成單列的 multiline 拒絕測試。審查也提醒 `stage=pasted`
只能證明 paste write 完成，文件已修正。L3 的第一次 focused test 與第一次重查
失敗；查明 egui terminal response 在 header 後處理 outside click，將焦點恢復移到
全部 pane interactions 後，保留原 assertion，最後測試通過。

**沒有把獨立審查的 FAIL 改寫成 PASS。** Reviewer 對原 T1 更強的文字一致／
不會誤報保證仍給 FAIL；最後修正的 scoped recheck 沒有新增 code finding。
以下兩項是本波明定演算法與強保證間的限制，必須由外層 lead 評估：

1. 多列去除所有空白不是語意相等的證明。例如送 `rm -r f`，畫面為 `› rm` 加
   下一列 `  -rf`，去空白後都為 `rm-rf`。本次依 F1.1 使用指定的多列等價規則，
   因而不能宣稱它保留所有有意義的空白，或能排除每一種不同草稿。
2. 指定已知 hint literal 與內容完全相同的真實草稿，無法只靠 terminal 文字區分。
   例如 Enter 被消耗、draft 變成已知 hint 並把 cursor 移到起點，仍可能符合顯示
   啟發式。因此 `submitted`／`composer_cleared_display_heuristic` 不等於接受或執行證明。

Lead 的處理是依本波較具體的 normalized-multirow／known-literal 指示實作，將
上述風險明示交接；沒有宣稱原更強 assurance 已驗證，也沒有自行改掉指定演算法。
若外層 lead 要求恢復那個強保證，需裁定是否改用保留語意空白的證據，以及可辨識
hint／draft 的額外狀態，或接受保守 `unconfirmed` 的限制。

## 新測試

已執行：

- `fix1_submit_full_wrapped_multiline_and_boxed_input_authorizes_enter`
- `fix1_submit_reassembled_mismatch_and_wrong_cursor_stay_refused`
- `fix1_submit_placeholder_requires_pre_paste_transition_and_end_cursor`
- `fix1_submit_known_unboxed_hint_is_distinct_from_empty_input`
- `fix1_submit_wrapped_mock_sends_one_enter_and_observes_known_hint`：280 字經 vt100
  自動折行，完整 input bytes 恰為一次 paste 加一次 Enter，再模擬已知 Codex hint；
  呼叫 production submit 路徑回報 submitted。這是記憶體模擬，沒有真正 PTY／agent。
- `compact_marker_is_not_covered_by_the_pane_header`
- `pane_header_click_focuses_and_preserves_ime_guard`
- `failed_resize_is_not_retried_until_size_changes`
- `fix1_activity_dst_calendar_does_not_recompute_utc_elapsed`

已新增但 **NOT_RUN**：

- `bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted`：真實 PTY integration
  fixture，280 字比 80-column pane 寬，檢查完整 bytes 及 `ENTERS=1`／無 `ENTERS=2`。
- `fixture_wrapped`：上述 integration 的 ignored 子行程 fixture；一般 fixture_clear／
  fixture_swallow 的 wrapped=false 路徑保持原行為。

## 命令與最終結果

每個 Cargo／test shell 都先執行：

```powershell
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item "Env:$($_.Name)" }
$env:CARGO_TARGET_DIR='D:\CrewDesk-next\target'
```

以下均使用 `+1.96.1`、locked 依賴、cwd=`D:\CrewDesk-next`；fmt 是無依賴解析的
`cargo +1.96.1 fmt --all`。未執行完整 suite。

| 命令／filter | exit | 最終結果行／log |
|---|---|---|
| cargo +1.96.1 fmt --all | 0 | 無輸出，格式化成功 |
| cargo +1.96.1 check --locked --all-targets | 0 | Finished dev profile ... in 4.84s；fix1-check-final.log |
| cargo +1.96.1 clippy --locked --all-targets -- -D warnings | 0 | Finished dev profile ... in 9.75s；fix1-clippy-final.log |
| cargo +1.96.1 test --locked --lib -q -- fix1_submit | 0 | ok. 5 passed; 0 failed；fix1-test-submit-final.log |
| cargo ... test --locked --lib -q -- guarded_submit | 0 | ok. 3 passed; 0 failed；fix1-test-22.log |
| cargo ... test --locked --lib -q -- submit_evidence | 0 | ok. 1 passed; 0 failed；fix1-test-23.log |
| cargo ... test --locked --lib -q -- api::pane::submit::tests::composer_clear_requires | 0 | ok. 1 passed; 0 failed；fix1-test-24.log |
| cargo ... test --locked --lib -q -- api::pane::submit::tests::composer_recognizes | 0 | ok. 1 passed; 0 failed；fix1-test-25.log |
| cargo ... test --locked --lib -q -- desktop_ui::panes::tests | 0 | ok. 11 passed; 0 failed；fix1-test-21.log |
| cargo ... test --locked --lib -q -- desktop_ui::toolbar::tests | 0 | ok. 11 passed; 0 failed；fix1-test-7.log |
| cargo ... test --locked --lib -q -- activity_ | 0 | ok. 7 passed; 0 failed；fix1-test-8.log |
| git diff --check | 0 | 無 whitespace error，僅既有 LF/CRLF 提示 |

表內 `cargo ...` 代表同一個 `cargo +1.96.1`。最終選集 **40 個正測試結果**；
0-test sibling footer 不計 PASS，重查不重複計數。初次／中間 clippy/check 成功記錄
保留於 fix1-check.log、fix1-clippy.log；失敗的 focus 測試記錄保留於
fix1-test-6.log／fix1-test-panes-recheck.log，最後精確 filter 的 fix1-test-header-focus.log
及全部 panes group 都已通過。fix1-check-results.tsv 保留分組歷程。
上一波寬篩選 `composer_` 命中舊 PTY fixture 的 packaged-CLI 前置條件失敗，仍記錄於
原 report.md／test-2.log；本波沒有重跑它，新 wrapped PTY fixture 也完全未執行。

fix-wave-1.md 提供的舊 guardian next-gates-001、next-test-001（892 passed、4 ignored）
是**外層 lead 提供的前一候選版本證據**，不是本次重新執行或最終版本驗證。

## 檔案、限制與交接

本波程式／skill 修改只有：

- `src/api/pane/submit.rs`
- `src/desktop_ui/panes.rs`
- `src/desktop_ui/toolbar.rs`
- `src/desktop_sessions.rs`
- `skills/crewdesk/SKILL.md`

本目錄新增 fix1 baseline／submit-before snapshot、logs、機器可讀證據及本報告，
並依階段 append progress.md。所有其他未提交工作保留。
`fix1-evidence.json` 記錄各命令 argv／exit／正測試數、五個修改檔案的 SHA-256，
並保留獨立 review assurance FAIL，沒有把本機測試 PASS 當成完整整合 PASS。

原 `report.md` SHA-256 仍為
`b448b4bf856b327fa049b9a4289dfe0e9645cc91317c765f9034c6df96ae8fc7`；
lead 擁有的 `scripts/crewdesk_guarded_checks.ps1` 仍為
`5902383ca6d6d6eeb59a249d80cb307114509c6f5c8b5caa4c1d07ba6cb553a8`，
與本波開始前相同。沒有改這兩個檔案。

Human：headless compact/focus/IME 回歸 PASS；原生視窗、實際 IME、hover、clipboard、
DPI 為 NOT_RUN。Agent：pure／mock submit 與拒送回歸 PASS；真正 PTY／private daemon／
CLI／agent hand-off 為 NOT_RUN。Control：未新增核准或 key injection；較強的文字／hint
assurance 如前述，不能標示全面 PASS。

未執行 guardian、任何 scripts/*.ps1、GUI／crew／installer、live 或 compat daemon、
真實 agent／帳號／provider 呼叫；未改 ACL／全域設定，也未執行 git 寫入命令。
正式 PTY fixture 與最終 guardian gates、原生人類驗收及上述兩項 assurance 裁定交給
外層 lead；hosted CI、其他 OS 為 NOT_RUN，commit/push 為 N/A（未授權）。

最後狀態表示已完成本波授權的本機修正與驗證、可交外層 lead 接手；不代表 release、
原生整合通過，或獨立審查已對上述較強保證給 PASS。

STATUS: READY_FOR_LEAD
