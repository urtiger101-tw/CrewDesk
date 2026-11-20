2026-11-20 18:34:28 +08:00 — 第二輪獨立審查 Round 3b 修正、完整 Round 3 差異及 guard／attention 回歸。

主人，第二輪審查結論：**BLOCK**。發現 **2 項 P1、2 項 P2**：`PaneSendText` 仍可繞過接管、空值 Git 選項漏擋、人類 `:` 啟動命令遭誤擋，以及文件對部分寫入的保證不準確。

驗證：guard 42、attention 8、連線層 6 測試通過；完整 workspace 測試僅 3 項已知 baseline 失敗。未修改實作。以下結論來自本次重新執行，沒有以實作者報告代替驗證。

**基準與範圍**

- 工作樹：`F:\CrewDesk-r3`，分支 `feat/round3-guardrails`，與本次請求相符；沒有切分支。
- HEAD／tested SHA：`5ccd485056debb89898424e32d3c9cb32ad2828b`。
- 修正範圍：`git diff dcf469d..HEAD`，20 檔，+2088/-79；完整範圍：`git diff main...HEAD`，45 檔，+5494/-31。
- main：`4f255ceb11408c0056716224e04f63247acbb0ce`；前輪審查 HEAD：`24e5572be7f2617b90d0b613617b52dfbec5abe7`。
- 已讀指定的 `F:\CrewDesk\AGENTS.md`、reviewer 規則、brief（含 Round 3b）、前輪審查、兩份 3b 修正報告及 `docs/principles.md`。採用 `team-review` 的獨立取證方法。本人未參與被審查的實作。
- 驗證前後工作樹均乾淨，HEAD 未變。僅新增本報告；編譯及測試產物留在忽略的 `target/review`。本次指定僅寫此報告，未另建 `result_*.md`。

**前輪發現逐項處置**

前輪正式編號只有 1–4；報告 A 所稱「finding 5」是 brief 的第 5 項，實際對應前輪第 4 項 attention。報告 B 所稱「finding 4」則是旁路清冊，分列於下表之後。

| 前輪發現 | 本輪處置 | 本次獨立證據 |
|---|---|---|
| 1／P1：`PaneResume` 繞過 hold／pause | **CLOSED** | `guard::tests::resume_must_respect_hold_and_pause_all` 通過，兩種 guard 均零寫入且 `resume_requested` 維持 false；`write_helpers_refuse_a_hold_without_admission` 亦通過。`src/guard.rs:198`、`:272` 加入 admission，`src/api/pane/resume.rs:13` 在實際寫入鎖域呼叫無鎖的 `refuse`。 |
| 2／P1：放鎖後的輸入未重查 | **PARTIALLY FIXED／OPEN** | `AgentPrompt`／`PaneRun` 的 hold 交錯、`PaneRun` 的 pause 交錯及 `PaneSubmit` settle 交錯測試均通過，Enter 確實停止。但 `PaneSendText` 仍只有進場檢查；獨立 harness 在 admission 後完成 hold／pause，再執行真正 handler，兩次皆寫入完整 `echo review\r`。見本輪發現 1。 |
| 3／P1：Git 短選項附接值誤判 | **原案例已修；回歸未結案** | `git_short_options_with_attached_values_parse_per_subcommand` 通過；獨立 before／after 規則 harness 亦確認前輪列出的 `-enode_modules`、`-eignored`、`-ofoo`、`-ofoo --force-with-lease` 均已正確。但新 long-option walker 引入空附接值漏擋，見本輪發現 2。 |
| 4／P2：同規則新輸出世代漏發 attention 邊緣 | **CLOSED** | `attention::tests::attention_same_rule_output_must_emit_edges` 通過：同規則新 mark 為 true／false／true，共 3 事件；相同 mark 重複 refresh 無新增；再換規則為 5 事件。`:208` 比較整個 `PromptHint`，依序關閉舊世代再啟用新世代。 |

**前輪旁路清冊逐項覆核**

| 範圍 | 結果與證據 |
|---|---|
| 六種輸入、agent target resolution | 既有 hold／pause 測試通過；keys、run、submit、prompt 的寫入時 helper 已補查。`PaneSendText` 的 admission-to-write 空窗仍開放，不能宣稱全部完成。 |
| `PaneSplit`／`WorkspaceCreate`／`TabCreate` 的 command | **PASS，限已測行為。** API 真實測試在拒絕時確認 panes／sessions／tabs 不增加。另以獨立 `create_guards_cover_both_startup_modes`，分別設定 `powershell.exe` 與 `sh.exe`，對三種 request 測命令規則及 pause 共 12 次拒絕；均得到正確 code、零寫入、數量不變。檢查位於 `startup_shell`／spawn 之前，涵蓋 native argv 與非 native typed-command 的共同入口；沒有把此結果當作真實 native command 啟動的端到端測試。 |
| legacy CLI `send-keys`／`Command::Run` | **PASS，限程式路徑及既有測試。** `conn_run → run_cli_command → exec_global_input` 在持有 State 時使用無鎖 `refuse_text`；`legacy_cli_send_keys_respects_hold_and_pause_all` 通過。沒有另外對正式 socket 發送命令。 |
| legacy `split-window`／`new-window --command` | **PASS，限程式化拒絕。** `server::conn::tests::cli_creation_commands_are_refused_before_they_spawn` 通過：command rules／pause 於 spawn 前拒絕，無 command 的 create 仍可用。 |
| 人類鍵盤、desktop、`ClientMsg::Event`、`:` | 直接 `write_pane` 和 unguarded `exec_global` 的豁免仍存在；獨立正向 harness 在 pause 後仍寫入 `human`。但人類 `:` 的非 native create command 被共用 `submit` 誤擋，見本輪發現 3。真人 GUI／鍵盤操作 **NOT_RUN**。 |
| compact／`PaneSubmit` | 相關 guard 與 submit 測試通過。receipt 的等待與 settle／sleep 位於 State 鎖外；Enter 前重查。`PaneSubmit` 中途被擋回報 `unconfirmed`／`guard_blocked_before_enter`，不是宣稱完全未貼入。 |
| 鎖與原先掛起 | 修正過的 `write_helpers_refuse_a_hold_without_admission` 通過，guard suite 執行 4.73 秒，完整 lib 平行執行 46.56 秒，無掛起。抽查新增呼叫鏈沒有持 State 再呼叫 `guard::admit`／其他會鎖 shared 的同步 helper，也沒有持 State 等 writer receipt。`QueuedWriter::write/flush` 為 enqueue-only；不能把其 `flush` 誤算為等待底層 PTY。 |
| MAX_HANDOFFS | 完整 lib 中 `offer_loop_pauses_at_max_handoffs`、`human_resume_grants_a_fresh_budget`、`store_without_handoff_base_still_loads` 通過；scheduler 排除 paused task，resume 重置 baseline。 |
| Wire／serde／b-v1 fixture | Guard 仍在 DryRun 前、DryRun 仍最後；舊 enum 拒絕及 store 載入／roundtrip 測試通過。`inbox_cli` 7 通過，fixture 未變。非零 handoff_base 仍不保證可降版給 deny_unknown_fields 的舊 hub。 |
| Attention／OSC 133 | attention 8 測試通過；完整 lib 的 chunked OSC 133、exit code／garbage、event drain 測試通過。32 筆 pending command-finished 上限未變。真實 ConPTY 傳遞 **NOT_RUN**。 |

**本輪編號發現**

1. **[P1] `PaneSendText` 仍未在實際寫入時重查 hold／pause（前輪 2 尚未完成）。**

   位置：`src/api/pane/mod.rs:156–161`，尤其 `:159`；鎖域對照 `src/api/mod.rs:451`、`src/guard.rs:278–279`。該 handler 本輪沒有修改，但屬 Round 3b「Every API write」的必要修正範圍。

   **VERIFIED。** `guard::admit` 自行取得及釋放 State 鎖；之後 `send_text` 重新取得另一個鎖，直接 `write_pane`。報告 B 的「one uninterrupted lock」說法不成立。獨立 harness 使用原始 admission 與原始 pane handler，刻意在這兩個正式階段之間完成 `api::handle(Guard(...))`，排空 recording writer 後得到：

   ```text
   paused=false, reply=Ok(Json(Object {"sent": Bool(true)})), bytes="echo review\r"
   paused=true, reply=Ok(Json(Object {"sent": Bool(true)})), bytes="echo review\r"
   send_text_rechecks_after_admission ... FAILED
   left: 2; right: 0
   ```

   這是可排程發生的 production 兩階段交錯；harness 沒有聲稱攔截正在執行中的單次 `api::handle`，也沒有執行寫入字串中的 shell 命令。影響是 hold／Kill Switch 回覆完成後仍能送入含 Enter 的輸入。

   **修正：** 在 `send_text` 已取得的同一個 State 鎖內，於 `write_pane` 前呼叫 `st.guard.refuse(pid)?`。補測 admission → hold／pause → 真正 handler 的次序。現有 `held_pane_refuses_send_keys_and_send_text_at_write_time` 在進場前就設 hold，實際只證明 admission，不能捕捉此缺口。不要在持鎖時呼叫 `guard::admit`。

2. **[P1] 新 walker 把 `--option=` 的空附接值當作「沒附值」，吞掉下一個 force 旗標。**

   位置：`src/guard/rules.rs:262–266`。

   **VERIFIED（直接編譯原始規則；未執行 git clean／push）。** `split_once('=')` 有成功與完全沒有 `=` 的情況都轉成空字串，再以 `attached.is_empty()` 決定消耗下一 token。明確的空值已滿足該 option，不應再消耗後面的 `-fd`／`--force`。同一次 harness 比較 `dcf469d` 與 HEAD：

   ```text
   "git clean --exclude= -fd"
     before=Some("git-clean-force"); after=None
   "git clean --exclude=\"\" -fd"
     before=Some("git-clean-force"); after=None
   "git push --push-option= --force origin main"
     before=Some("git-push-force"); after=None
   "git push --push-option=\"\" -f origin main"
     before=Some("git-push-force"); after=None
   ```

   這些字串具有真正的 force option，沒有 dry-run。合法的空 exclude／push-option 不應把它隱藏；預設 `guard-commands=block` 因此會放行敏感命令。

   **修正：** 保留 `split_once` 是否成功的資訊，只有「完全沒有 `=`」才消耗下一 token；有 `=` 時即使值為空也不得跳過下一項。加入上述四例及既有非空附接／分離值的回歸測試。

3. **[P2] 共用 `submit` 的新 guard 擋到應豁免的人類 `:` startup command，且回報成功後只留下空窗格。**

   位置：新增檢查 `src/api/pane/keys.rs:176`、`:183`；受影響呼叫鏈 `src/server/exec/session_cmds.rs:15–28` → `src/server/create.rs:130`／`src/server/split.rs:27` → `src/server/split.rs:41`。

   **VERIFIED。** 在隔離 fixture 建立 human client，設定非 native startup 的 `cmd.exe /D /Q`、pause-all，從人類 `State::exec` 路徑執行 `NewWindow { command: "echo R3B_HUMAN_EXEMPT" }`。只有測試自己的 shell 被啟動，完成後已關閉；沒有呼叫或重啟正式 hub。結果：

   ```text
   human State::exec NewWindow returned Ok; pane=101;
   startup_rejected=true; echo=false;
   log=pane 101: startup command failed: all API input is paused: R3B_HUMAN_TEST
   human_new_window_command_must_remain_exempt ... FAILED
   test result: FAILED. 0 passed; 1 failed; finished in 0.03s
   ```

   人類入口雖保留 unguarded `exec`，其非 native 啟動工作仍共用已強制 guard 的 `pane::submit`，所以「Keep the human `:` prompt exempt」並未成立。同一 helper 亦供 human split 使用；native startup 不經這條 typed-command helper，造成依 shell 分歧的行為。

   **修正：** 將人類／程式化來源沿 startup submit 路徑保留下去，或提供明確的豁免入口；API 與 socket CLI 仍必須在每次寫入前受 guard 保護。補人類 `:` new／split 在 pause-all 期間仍執行 command 的測試，保留程式化 create 的拒絕測試。

4. **[P2] error-code 文件仍保證「Nothing was written」，但修正後中途被擋的請求已可能貼入文字。**

   位置：`docs/crewdesk-cli.md:76–77`；另見 `CHANGELOG.md:8` 及 §4.5a `:180–181`。

   **VERIFIED。** 本次通過的 `hold_between_paste_and_enter_must_stop_enter` 明確斷言回 `pane_held` 且最終 bytes 為 `echo review`；pause 測試同樣已貼入文字再回 `guard_paused`。因此這兩個 error code 不能再代表整個請求完全零寫入；按文件直接重試可能把文字重複貼入現有 composer。

   **修正：** 區分「最初寫入前拒絕，零寫入」與「paste 後拒絕 Enter，文字保留未提交」，提醒呼叫方先檢查 pane／composer。Unreleased 應同步列出新增的 resume、startup command、legacy input 範圍及部分提交語意。§4.5a 對 write-time check 與人類 `:` 豁免的保證須與發現 1、3 一起修正；不能僅改文字掩蓋程式缺口。

**文件與非 guard pane 回歸核對**

- `docs/agent-detection.md:84–90` 已準確描述新 output generation 的 false → true 與不重複發事件；明確 report 優先、普通 shell 不觸發、OSC 133／ConPTY 限制亦保留。
- §4.5a 已補入 create／legacy CLI 範圍，故報告 B 的「文件尚未補齊」交接事項在 HEAD 已處理；仍有上述保證不符與部分寫入語意問題。
- 獨立 `unguarded_writes_and_human_input_still_work` 通過：無 hold／pause 時依序走真正 `PaneSendText`、`PaneSendKeys`、`PaneRun`、`AgentPrompt`，再 pause 並走人類直接寫入，最終為 `plain\recho run\ragent prose\rhuman`。既有 creation_commands 測試與 pane_resume 6 個整合測試亦通過。這些正向結果不解除發現 3。
- `src/guard/tests.rs` 1248 行超過 brief 約 600 行的模組指引，是可交 supervisor 整理的維護事項，不另列阻擋級風格發現。

**本次實際命令、結果與證據**

cwd 均為 `F:\CrewDesk-r3`，Windows／Git Bash，Rust toolchain 由 wrapper 固定為 `1.96.1-x86_64-pc-windows-msvc`。所有 cargo 呼叫均由以下隔離命令執行；`timeout 1800` 只包住同一 wrapper，沒有直接執行 cargo：

```bash
R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/review timeout 1800 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh <args>
```

| `<args>`／其他命令 | 結果 | `target/review/` 中的證據 |
|---|---|---|
| `build --locked --workspace --bins` | **PASS**，exit 0，41.49 秒 | `r3b-review-build.log` |
| `fmt --all --check` | **PASS**，exit 0 | `r3b-review-fmt.log` |
| `clippy --locked --workspace --all-targets -- -D warnings` | **PASS**，exit 0，21.30 秒 | `r3b-review-clippy.log` |
| `test --locked -p crew --lib guard -- --nocapture --test-threads=1` | **PASS**，exit 0，42 passed／0 failed，測試 4.73 秒 | `r3b-review-guard.log` |
| `test --locked -p crew --lib attention::tests -- --nocapture --test-threads=1` | **PASS**，exit 0，8 passed／0 failed，0.01 秒 | `r3b-review-attention.log` |
| `test --locked -p crew --lib server::conn -- --nocapture --test-threads=1` | **PASS**，exit 0，6 passed／0 failed，0.08 秒 | `r3b-review-conn.log` |
| `test --locked --workspace --no-fail-fast` | **FAIL**，exit 101，總牆鐘 168.24 秒；僅指定 baseline target 失敗，不能寫成全通過 | `r3b-review-workspace.log` |
| `rustc +1.96.1-x86_64-pc-windows-msvc --edition=2024 --crate-name r3b_rules_compare -o F:/CrewDesk-r3/target/review/r3b-rules-compare.exe -`，stdin 包含前後原始 rules 模組；再執行該 exe | 編譯／執行 exit 0；印出發現 2 的四個退化及前輪四個已修案例 | 輸出已逐字摘錄於發現 2；exe 留在 target |
| `r3b-review-harness.exe r3b_review_only --nocapture --test-threads=1` | **FAIL**，exit 101；2 passed／1 failed，0.19 秒：create 雙模式及 unguarded 正向通過，send-text 交錯失敗 | `r3b-review-harness.log` |
| `r3b-human-review.exe r3b_human_review --nocapture --test-threads=1` | **FAIL**，exit 101；0 passed／1 failed，0.03 秒；明確觀測 startup 拒絕後清理自建窗格 | `r3b-human-review.log`、`private/r3b-human-runtime.log` |
| `git diff --check dcf469d..HEAD`；`git diff --check main...HEAD` | **FAIL**，僅前輪 `review-codex-1.md` Markdown 行尾空白／EOF 空行 | 未修改前輪報告 |
| 上述兩個 `git diff --check` 加 `-- . ':(exclude)docs/team/r3-guardrails-attention/review-codex-1.md'` | **PASS**，均 exit 0 | 無輸出 |

完整 workspace 的 lib 為 **1654 passed／0 failed／5 ignored**，46.56 秒。`guard_cli` 4、`inbox_cli` 7、`pane_resume` 6、`dry_run_cli` 5、`cli_contract` 10、proto 30、sessions 20+2+4+13 均通過。唯一失敗 target 為 `-p crew --test plugin_pane_path`，4 passed／3 failed：

```text
fresh_panes_get_enabled_paths_and_record_their_own_snapshots                 :777
confirm_before_bindings_prepare_paths_when_confirmation_is_disabled        :751
restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides    :991
```

三者均為預期 PATH 前多出 `...\private\tmp\crewdesk-plugin-pane-...\shims\...`，符合 brief 明列 baseline；未修改該測試，未宣稱本次另在 main 重建 baseline。測試中的 synthetic parser panic 被既有 panic-containment 測試捕獲，該測試最後為 ok，並非新增掛起或失敗。

**補充 harness 的重現方式**

兩個 lib harness 均依前輪附錄的方法從 stdin `include!("F:/CrewDesk-r3/src/lib.rs")` 編譯，沒有修改原始碼。使用 `--edition=2024 --cfg feature="desktop" --test -`、`-L dependency=F:/CrewDesk-r3/target/review/debug/deps`；`--extern` 清單、windows-sys 0.52 rlib、native 搜尋路徑、CARGO_PKG_VERSION 系列與 CARGO_MANIFEST_DIR 值沿用前輪附錄。crate name／輸出分別改為 `r3b_review_harness`／`r3b-review-harness.exe`、`r3b_human_review`／`r3b-human-review.exe`；兩次 rustc 編譯均 exit 0。

執行透過 `ProcessStartInfo`，清除既有 CREW／CREWDESK／TMUXLIKE 環境，HOME、APPDATA、LOCALAPPDATA、TEMP、TMP、CODEX_HOME、CLAUDE_CONFIG_DIR 與 CrewDesk config／state／plugin／log 指向 `target/review/private`，package-bin 指向本次 `target/review/debug`，socket 名稱使用離線專名。human harness 另設 session roots／native npm bins 為 `[]`。沒有連接正式 hub。

send-text 的最小重現核心（fixture 為既有 mock pane 9 加 recording `QueuedWriter`）：

```rust
let req = Request::PaneSendText { pane: 9, text: "echo review\r".into() };
crate::guard::admit(&shared, &req).unwrap();
crate::api::handle(&shared, Request::Guard(guard_request)).unwrap(); // Hold 或 PauseAll
let reply = crate::api::pane::handle(&shared, req);
let receipt = crate::api::lock(&shared).panes[&9].writer.submit(Vec::new()).unwrap();
receipt.wait_timeout(Duration::from_secs(2)).unwrap(); // State lock 已釋放
// 兩種情況 reply 均 Ok，bytes 均 echo review\r，應拒絕且零寫入。
```

human harness 的關鍵設定及路徑：

```rust
let (mut st, _, _) = crate::server::mock_pane_state();
st.cfg.shell = Some("cmd.exe /D /Q".into()); // 非 native startup
st.cfg.pane_utf8 = false;
st.next_id = 100;
st.clients.insert(1, crate::server::test_client("private"));
st.guard.paused_all = Some(crate::guard::Hold {
    reason: Some("R3B_HUMAN_TEST".into()), since_ms: 1,
});
let shared = Arc::new(Mutex::new(st));
let pid = {
    let mut st = crate::api::lock(&shared);
    st.exec(&shared, 1, crate::commands::Cmd::NewWindow {
        name: Some("human-review".into()),
        command: Some("echo R3B_HUMAN_EXEMPT".into()),
    }).unwrap();
    st.active_pane(0)
};
// 鎖外最多觀察 3 秒：等指定 pane 的 startup-failure log 或預期 echo。
// 已觀察到明確 guard_paused log；清理 st.kill_window_at(si, wi) 後才斷言失敗。
```

**驗收、未執行及交接**

- Human：CLI／JSON／bridge 與普通未受 guard 的輸入通過；人類 `:` create command 的豁免因發現 3 不合格。
- Agent：resume 與 delayed Enter 修正已確認；完整「每次實際寫入前重查」因發現 1 尚未達成。
- Control：發現 1、2 均能令應拒絕的程式化輸入放行，必須修正後才可核准。
- Odin：工具探索沒有提供 Odin；`project_analysis`、`find_symbol`、`find_referencing_symbols`、`call_hierarchy`、`get_diagnostics_for_file` 均 **NOT_RUN**，實際呼叫 **0 次**。沒有收到 Odin backend 結果，未以 rg／原始碼判讀冒稱 Odin 證據。
- `atw-verification-router` 未在可用技能找到；本機 `.team-verification/WORKFLOW.md` 與指定 `C:/Users/eda/.codex/agent-integrations/agent-team-workflow-verification-update/WORKFLOW.md` 均不存在，套件路由 **NOT_RUN**。未安裝或更改全域設定。
- 未啟動 subagent 或切換模型；此會話的實際啟動模型／推理設定未另經工具驗證，不宣稱以 Odin 或指定型號額外驗收。
- 正式 hub、真人 desktop／鍵盤、真實 agent、ConPTY OSC 133 傳遞、Linux／macOS runtime、5 個 ignored lib 測試及 1 個 ignored 整合測試：**NOT_RUN**。doc-tests 為 0，無覆蓋可宣稱。未 commit、push、stash、切分支、替換安裝 binaries 或重啟服務。
- 下一位 owner：supervisor 將本輪發現 1–3 交實作者修正、發現 4 交文件 owner；完成後只需重驗受影響的場景與必要 gates。不要把既有全綠單測當作解除本次新重現的證據。

```text
Agent Role: Reviewer — second round, independent/read-only
Instruction File: F:\CrewDesk\AGENTS.md; F:\CrewDesk\agents\reviewer\AGENTS.md; docs/team/r3-guardrails-attention/brief.md (Round 3b)
Assigned Task: 核對前輪 1–4 與 bypass inventory，審查 dcf469d..HEAD／main...HEAD，重跑隔離證據及鎖／豁免／文件回歸
Files Modified: 僅 F:\CrewDesk\docs\team\r3-guardrails-attention\review-codex-2.md；忽略的 target/review 內產生測試與編譯產物
Tests Executed: wrapper build/fmt/clippy/guard/attention/server::conn/workspace；before-after rules harness；send-text/create/unguarded harness；human startup harness；git diff --check
Verification Results: guard 42、attention 8、conn 6 通過；lib 1654 passed、5 ignored；workspace 僅 3 項明列 baseline 失敗；獨立重現 2 項 P1、1 項 P2 程式缺陷及 1 項 P2 文件錯誤
Unresolved Issues: 本輪發現 1–4；Odin／verification kit 不可用；其餘 NOT_RUN 見上文
Handoff Notes: HEAD 5ccd485056debb89898424e32d3c9cb32ad2828b 未變；未修改實作；人類測試只清理自建 pane；請交實作者／文件 owner 修正後定向覆驗
```

BLOCK
