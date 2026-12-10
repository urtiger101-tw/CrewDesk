**PARTIAL** — Windows 原生 pane 已能用 OSC 7501 回報狀態。隔離環境的 fmt、workspace Clippy 與 47 項測試全部通過。尚有兩個位於 stream A 所有權以外的整合點：根程序先退出而 pane 仍存活時的事件，以及共用顯示層的 agent 標籤。詳見「整合交接」。

## 範圍與實作

工作樹為 `F:\crewdesk-ws\a`，分支 `align-stream-a`，起始 HEAD 為 `e6cb7e4`。執行環境是 Windows 10.0.22631、PowerShell 7.7.0，隔離 wrapper 回報 `cargo 1.96.1 (356927216 2026-06-26)`。依實作者角色與本輪 common/brief，在此工作樹以離線 Cargo 快取完成建置。起始未追蹤檔是本輪三份 brief 與 common.md。未安裝套件或新增相依性。

原計畫是追查 PTY callback 與消費端，實作有界解析、回覆與狀態優先順序，再用 parser、API、writer、生命週期測試驗證。查到 vendored vt100 在呼叫 `unhandled_osc` 前已遺失 BEL/ST 與部分控制位元組，並受底層 OSC 參數數目限制。因此改在 PTY 讀取邊界保留原始 payload，包括所有分號。兩份上游 diff 僅用於確認行為。

| 檔案與入口 | 實作 |
|---|---|
| `src/server/model.rs`，`ProgramOsc::process`、`program_message` | 跨 read 辨識 OSC 7501，payload 最多 4,087 bytes。子報告、過長欄位、無效編碼及控制位元組不會更新狀態。一般畫面資料與既有 OSC callback 仍交給 vt100。 |
| `src/server/model.rs`，`Pane::program_status`、`Pane::effective_agent_kind` | 程式狀態保存在 pane 的執行期資料。顯式回報、程式標籤、程序偵測依序提供身分。根程序已結束或 host 已失去時停止提供程式狀態。已知執行檔名稱依現有偵測結果正規化，自訂標籤保留清理後的小寫文字。 |
| `src/server/spawn.rs`，`process_pane_output`、`apply_program_report`、`State::clear_program_status` | 每個 reader 各自持有解析狀態，依序處理每個完整訊息。查詢回覆沿用 BEL 或 ST，與同一 read 的終端查詢回覆一起排入原有 PTY writer。純回報或查詢保留原本的活動時間。EOF 路徑清除程式狀態。 |
| `src/api/agent.rs`，`status`、`record_program_change`、`release_agent` | 保留顯式回報語意，接著採用程式狀態，再回到活動與 prompt 推導。有效狀態改變時沿用 `agent.status`。解除顯式回報時可重新顯示先前收到的程式狀態。 |
| `src/api/mod.rs`，`pane_json` | `pane get/list` 僅在有回報時加入 `program_status`。API 的 `display.agent` 與 `display.kind_source` 可反映程式標籤；`agent`、`detected_agent` 和 instance/seq 各保留原有資料。 |
| `src/server/osc7501_tests.rs`、`docs/agent-detection.md` | 新增 11 個測試，包括原生 transport 與成本取樣；新增英文協定說明、shell 範例及查詢格式。 |

## 驗證

| 項目 | 結果與證據 |
|---|---|
| Wire 格式與限制 | **PASS**。`root_states_and_clear_at_every_read_boundary` 在兩種終止符及每個切割位置檢查所有狀態。`rejects_invalid_frames_without_applying_a_partial_report` 包含空／非空 id、bogus、未知 key、分號、編碼、16/32-byte 欄位、封包大小邊界及超長未終止輸入。 |
| 既有終端行為 | **PASS**。`legacy_terminal_bytes_and_callbacks_survive_framing` 比對畫面、標題、OSC 133 與剪貼簿。`other_terminal_strings_do_not_create_reports`、`cancelled_report_preserves_following_output_and_new_sequences` 驗證其他 control string、取消後文字與後續回報。 |
| Reply 順序與位元組 | **PASS**。`queued_writer_replies_in_output_order_with_original_terminators` 從實際 QueuedWriter 的下游擷取輸入，逐 byte 比對交錯的 DA、DSR、BEL、跨 read ST 回覆。 |
| 狀態與 API／控制權 | **PASS**。`pane_api_precedence_events_and_instance_isolation` 透過 API handler 驗證 get/list、事件及解除顯式回報。quiet 時仍可 working，busy 時仍可 blocked；done 回報保留 idle。僅程式／偵測身分時，wait/prompt 皆回 `agent_not_found`，writer 沒有收到 prompt。顯式 instance 和 seq 保留。 |
| 根程序與儲存 | **PASS**（可見狀態、儲存內容）。`retained_pane_loses_root_authority_and_new_pane_starts_empty` 使用根程序退出處理路徑，檢查存活 pane 無法再採用子程序回報。`program_status_does_not_change_saved_layout` 在專屬測試子程序呼叫 production save，比對回報前後快照逐 byte 相同。保留 pane 的狀態轉換事件仍待整合。 |
| 原生 transport | **PASS**。`native_program_status_transport` 在私有 Windows ConPTY 啟動 PowerShell，驗證收到尾隨的可見標記與 `blocked/probe`，並關閉測試 pane。Linux 和 macOS 原生 transport **NOT_RUN**。 |
| 處理成本 | **PASS**（完成量測）。`compare_terminal_processing_cost` 在同一 debug binary 交替執行直接 vt100 與加上 framing 的路徑，各取 7 次中位數。純文字 262,080 bytes 為 73,526／73,951 µs，ANSI 262,048 bytes 為 64,900／63,070 µs。每組的最終畫面一致。這是本機解析取樣，未訂定 release 或端到端延遲門檻。 |

最終指令從工作樹根目錄執行，各 PowerShell 工作階段皆設定 `$env:CARGO_NET_OFFLINE='true'`。以下為精確指令與輸出末行。

~~~powershell
& 'C:\Program Files\Git\bin\bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
~~~

Exit 0，無輸出。

~~~powershell
& 'C:\Program Files\Git\bin\bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
~~~

~~~text
    Checking crew v0.19.0 (F:\crewdesk-ws\a)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 04s
~~~

~~~powershell
& 'C:\Program Files\Git\bin\bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib -- osc7501_tests:: api::agent::tests:: api::tests:: server::spawn::tests:: server::tests::osc server::tests::terminal_title --include-ignored --nocapture --test-threads=1
~~~

~~~text
test server::tests::terminal_title_callbacks_receive_chunked_osc_without_changing_screen_text ... ok
test server::tests::terminal_title_callbacks_sanitize_and_bound_untrusted_display_text ... ok

test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 1946 filtered out; finished in 2.28s
~~~

## 整合交接

1. **根程序退出事件。** 在 `src/server/host.rs` 的 `State::pane_root_exited`，取得 `refreshed(p, &[])` 後、設定 `root_exited` 或移除 pane 前，呼叫 `self.clear_program_status(id)`。目前 accessor 已使 get/list 立刻回到正常推導，但 root 先退出、子程序仍握住 PTY 時，事件訂閱者可能漏掉這次轉換。建議在此入口補上保留 pane 的 `agent.status` 事件斷言。
2. **共用顯示身分。** 將 `src/metadata/display.rs::pane` 的 kind 與 kind_source 接到 `Pane::effective_agent_kind`，並讓 `src/semantic.rs::identity` 保留顯式名稱後採用相同 kind，檢查直接選用 detected agent 的 render/title 呼叫端。現在 `app=pi` 且偵測為 `gemini` 時，API 的 `display.agent` 是 `pi`，標題、側欄、identity 或色彩仍可能使用 `gemini`。共用投影接好後可移除 `pane_json` 中的局部覆寫。另可將 `src/agent_detection.rs::kind` 改為 crate 可見，以便程式標籤直接共用該表。

獨立 Reviewer（GPT-6.1 Sol xhigh）的唯讀原始碼審查提出三項 P2，結論為 `APPROVE WITH FIXES`。CAN/SUB 取消後吞掉一般文字的問題已修正。Reviewer 再次檢查程式碼後確認該項已解決，實作者執行的每個 read 切點回歸測試也已通過。其餘兩項見上。Odin MCP 在本次工具清單中不可用。Reviewer 未獨立執行 runtime 測試。

首輪 Clippy 指出測試中多餘的 `clone`，改用 `std::slice::from_ref` 後已通過 workspace Clippy。未執行全 workspace 測試或重啟服務，未連線至使用者的 live hub。原生測試 pane 已關閉，暫存的測試快照已清除。

~~~text
Agent Role: Implementer
Instruction File: docs/team/herdr-t3code-r2/brief-a-osc7501.md
Assigned Task: CrewDesk alignment round 2，stream A，OSC 7501 program status。
Files Modified: src/server/model.rs、src/server/spawn.rs、src/server/osc7501_tests.rs、src/api/agent.rs、src/api/mod.rs、docs/agent-detection.md、docs/team/herdr-t3code-r2/report-a.md。
Tests Executed: 隔離 wrapper fmt、workspace/all-targets Clippy、47 項 targeted tests，含 Windows 原生 ConPTY 與成本取樣。
Verification Results: PARTIAL。fmt、Clippy 通過；47 passed、0 failed、0 ignored。
Unresolved Issues: 保留 pane 的 root-exit 事件，以及標題、側欄與色彩的共用 agent 身分選擇。
Handoff Notes: Supervisor 可分別接入 State::clear_program_status 和 Pane::effective_agent_kind。未執行 Git 寫入操作；修改與新增測試、報告均未暫存。
~~~
