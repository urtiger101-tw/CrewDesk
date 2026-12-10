# DONE — Q1 逐題回答

Codex 與 Claude 的單一請求都能取得各題獨立的答案。指定的三組隔離測試共 275 項通過，workspace fmt 與 Clippy 通過。獨立唯讀審查提出一項錄製遮罩問題，修正後複查結果為 `APPROVE`。

## 調查與實作計畫

工作樹為 `F:/crewdesk-ws/q`，分支 `feat/t3code-per-question-answers`，起始與交付 HEAD 均為 `699e5d8`。起始時只有 brief 所在目錄未追蹤，index 為空。依 Implementer 角色、q1 brief、共用隔離規則與 Human / Agent / Control 原則執行。Windows 10.0.22631、PowerShell、Cargo 1.96.1 MSVC 與現有快取可用，無須安裝套件或修改 lockfile。

對照 report-c、t3code 行為差異與本機 Codex schema 後，確認原本 Codex 對此方法回覆 `-32601`，Claude 的普通 allow 會回傳原始 input。實作順序為建立共同答案驗證、接上各 provider 與 wire、在 hub 消耗 pending request 前解析 CLI 及驗證，再檢查秘密答案保存路徑。以不同答案的兩題請求、錯誤重試、guard、舊格式相容與錄製遮罩作為驗收案例。

## 變更與驗收

| 範圍 | 行為與實作位置 | 測試證據 |
|---|---|---|
| Codex | `codex.rs` 的 `on_server_request` 與 `respond_permission` 保留 native question ID 和 JSON-RPC ID。拒答回傳 RPC error，取消另送指定 thread 與 turn 的 interrupt。 | `question_answers_validate_before_consumption_and_round_trip_by_native_id`、`question_deny_and_cancel_echo_the_rpc_id_and_cancel_interrupts_its_turn`、`duplicate_and_oversized_question_sets_get_one_error_reply` |
| Claude 與 ACP | `claude.rs` 的 `on_control_request` 與 `respond_permission` 對有效的 AskUserQuestion 建立位置 ID。回答時保留原 input，以原始問題文字組成 `updatedInput.answers`。多選用逗號及空格連接。格式錯誤或題目文字重複時，沿用普通權限請求。ACP 維持原有權限流程。 | `question_answers_preserve_input_and_use_question_text_as_provider_keys`、`malformed_question_tool_stays_an_ordinary_permission` 及現有 ACP suite |
| 驗證與界限 | `event.rs` 定義 `Question`、`QuestionOption`、`Decision::Answer` 與 `CodecError::InvalidAnswer`。`questions.rs` 的 `parse_questions` 和 `Decision::validate_questions` 檢查完整 ID 集合、空值、單／多選及選項標籤。每個請求最多 16 題，每題最多 32 個選項，題目欄位合計及答案值合計各限 16 KiB UTF-8。 | Codex round trip 在同一個 pending request 依序提交漏題、多餘 ID、錯誤數量、錯誤選項、空值及超量位元組，最後成功重試。 |
| Wire 與顯示 | `crewdesk-proto/src/agent_session.rs` 增加 `QuestionView`、`QuestionOptionView` 與 wire decision，hub 公開路徑重新匯出 `RespondDecision`。舊 permission 反序列化為空題組，序列化空題組會省略欄位。CLI 的 `read`／`list` 維持既有 JSON 文字輸出，pending 帶有 ID、header、問題、選項說明與 secret 標記。 | `question_wire_round_trips_and_legacy_permissions_omit_questions`、hub 整合測試同時讀取 read／list。 |
| Hub、CLI 及保密 | `cli::respond` 保留每次 `--answer` 的拼法。`handlers::respond` 在 epoch 和 pending 檢查的同一把鎖下呼叫 `resolve_answers`、驗證後排入 pump。輸入無效時回傳 `invalid_argument` 和預期 ID。handler 與 pump 都檢查 guard。`Record::answered` 將 `answer` 與遮罩後的摘要寫入 journal／transcript，secret 欄位為 `(hidden)`。 | `cli_answer_prefixes_use_pending_ids_and_preserve_repeated_values`、`question_answer_retry_is_guarded_and_secret_values_stay_out_of_history` |
| Transport | `Session::step` 在啟用錄製時記住哪些問題可公開。`Session::send` 將完整回覆寫到 stdin，再由 `recorded_reply` 投影出錄製副本。找不到對應 metadata 或同時出現重複 RPC ID 時，答案欄位一律遮蔽。 | `recorded_question_reply_masks_only_secret_fields` 檢查公開／秘密混合回覆及重複 RPC ID 的反向回答順序。 |

文件更新限於 CLI 手冊、automation 的 agent-session 小節與 adapter 設計。兩個 desktop 測試 fixture 的 `PermissionView` literal 各補一行 `questions: Vec::new()`。Probe 採 brief 允許的選擇，繼續自動拒絕問題與權限請求；提供逐題答案的入口為 `agent-session respond`。Completion 僅列子命令，既有子命令清單涵蓋 `respond`。

## 驗證命令與實際輸出

以下從工作樹根目錄執行，exit code 均為 0。各測試區塊列出實際結果行。

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
```

無輸出。

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
```

```text
    Checking crewdesk-agent-protocol v0.1.0 (F:\crewdesk-ws\q\crates\crewdesk-agent-protocol)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.34s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crewdesk-agent-protocol
```

```text
test result: ok. 135 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
   Doc-tests crewdesk_agent_protocol
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crewdesk-proto
```

```text
test result: ok. 43 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 8.49s
   Doc-tests crewdesk_proto
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib agent_session
```

```text
test result: ok. 97 passed; 0 failed; 0 ignored; 0 measured; 1907 filtered out; finished in 6.73s
```

`git diff --check` 通過。Human、Agent、Control 三項均以本機 fixture、真實 codec／transport 寫入及模擬 hub 驗證。外部 provider 帳號與使用者目前運行中的 hub 為 `NOT_RUN`。Q1 的 desktop 變更僅補測試資料，GUI 視覺驗收為 `N/A`。

## 效能與獨立複查

使用 AMD Ryzen 9 3900X 在 release 模式量測 Codex 的 JSON 解碼、建立 pending、驗證及回覆編碼。每題提供 32 個選項，選最後一項。每組 200 次，取 11 組的每次耗時中位數。1 題約 54 µs，16 題約 569 µs。此數據涵蓋記憶體內的 codec 呼叫；provider、IPC 與 UI 延遲另計。臨時 probe 已移除。

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked --release -p crewdesk-agent-protocol --test q1_performance_probe -- --nocapture
```

```text
questions=1 options_per_question=32 frame_bytes=1749 samples=11 iterations=200 median_ns_per_round_trip=54057
questions=16 options_per_question=32 frame_bytes=26040 samples=11 iterations=200 median_ns_per_round_trip=568582
test sample_codex_question_round_trips ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.43s
```

獨立 reviewer 以原始碼和隔離測試確認正常流程。首輪發現異常 provider 同時重用 raw RPC ID 時，公開與秘密題的錄製設定可能錯配。修正後，reviewer 複跑 `test --locked -p crewdesk-agent-protocol transport::tests`，10 項通過，確認此問題結案。Odin 工具在本次環境為 `BLOCKED`，複查使用直接原始碼與實際測試。正式整合由 supervisor 接手。

```text
Agent Role: Implementer
Instruction File: docs/team/t3code-questions/brief-q1-core.md
Assigned Task: Q1 per-question answers across the provider codecs, hub, wire and CLI.
Files Modified: crates/crewdesk-agent-protocol/src/{acp,claude,claude_tests,codex,codex_tests,event,lib,questions,transport}.rs; crates/crewdesk-proto/src/agent_session.rs; src/agent_session/{cli,handlers,mod,pump,pump_tests,store,tests}.rs; src/desktop_acme/{agent_session_float_tests,host/keyboard}.rs (test literals only); docs/{automation,crewdesk-cli,design/agent-protocol-adapters}.md; docs/team/t3code-questions/report-q1.md.
Tests Executed: Isolated workspace fmt and Clippy, 135 protocol tests, 43 wire-crate tests, 97 main-crate agent_session tests, release-mode codec sampling, git diff --check.
Verification Results: DONE. All required checks passed, 275 tests passed, independent follow-up approved the recording fix.
Unresolved Issues: No open Q1 findings. Live provider sessions were not run. Odin was unavailable for review.
Handoff Notes: Q2 can consume PermissionView.questions and RespondDecision::Answer. The non-interactive probe still denies requests. Changes are unstaged; HEAD 699e5d8.
```
