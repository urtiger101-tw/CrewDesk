日期時間：本回合未提供可讀時鐘；受 file-tools-only 限制，未執行日期指令，也未臆造時間戳。

任務摘要：完成 r12 LAN settings 的原始碼整合與測試案例；建置、測試、實機操作及獨立審查仍待主管執行，不能視為驗證通過。

主人，已接續完成 LAN 設定實作與測試案例；未執行建置驗證。

## 計畫與完成範圍

延續既有成果，沒有重做已完成的功能：

1. 核對 brief、Implementer 規約與既有實作。
2. 整合共用非互動 LAN 邏輯、CLI 相容介面、GUI 背景工作及 catalog 寫入。
3. 補足解析、RFC 1918、對話框、busy／關閉／成功清理等測試，靜態檢查安全與生命週期。
4. 本檔交接；執行驗證依 brief 由主管負責。

## 檔案與函式變更摘要

### 新增

- `src/net/setup.rs`
  - `private_subnet`、`detect_private_ipv4`、`enable_auto`：UDP connect 選取位址，不傳送資料；只接受 RFC 1918，使用具體 IPv4、7420 與單一 /24。偵測與拒絕位址發生在修改 LAN 設定之前。
  - `enable`、`disable`、`status`、`create_invite`、`list_devices`、`revoke`：共用非 GUI 操作；保留既有 ACL、TLS、配對及 device-store 路徑。
  - `parse_destination`、`parse_invite`、`join`：共用位址驗證、完整 fingerprint 解析、既有 TLS/exporter 配對與 credentials 寫入。GUI 固定傳入 pin，不走 TOFU。
  - `Invite`／`ParsedInvite` 的 Debug 遮蔽秘密；無效輸入的錯誤鏈改為固定訊息，不反射連線碼。
  - `hub_label`：清理 hub 名稱並保留唯一化後綴空間；Windows `firewall_arguments` 供 GUI／CLI 共用同一條規則。
- `src/desktop_acme/lan.rs`
  - `HubDialog`、`MachinesDialog`、`Action`、`Jobs` 與對話框 parts。
  - 啟用、停用、status、invite、join、revoke、firewall 都在背景工作執行，channel 傳回結果後經 `Remote::wake` 喚醒 GUI。
  - busy 阻止重複操作；關閉會丟棄 receiver 並取消 transport，舊結果不會寫入重開的對話框。
  - Windows 使用 `ShellExecuteExW`／`runas`、絕對 System32 `netsh.exe`，處理取消、失敗與 exit code；非 Windows 沒有防火牆按鈕。
  - 私有 FFI 宣告使用既有 windows-sys features，沒有新增 crate 或 feature。

### 修改

- `src/net/mod.rs`：註冊 `setup`。
- `src/net/cli.rs`：命令改用 setup helpers，保留人類可見輸出與既有選項；firewall 提示與 GUI 使用同一規則。
- `src/net/client/pair.rs`：保留 CLI 的 options、stdin、明確 TOFU 提示；共用 join 並在返回後釋放控制器保留的 transport。
- `src/remote.rs`：抽出 `save_lan_machine`，CLI 與 GUI 共用同一 `store::edit`／`Catalog::add` 路徑；GUI 在鎖內處理標籤重複，CLI 仍拒絕同名。
- `src/desktop_acme/mod.rs`：註冊 LAN module。
- `src/desktop_acme/canvas.rs`：新增 typed GUI actions。
- `src/desktop_acme/model.rs`：加入有狀態的 Machines／LAN dialog。
- `src/desktop_acme/dialogs.rs`：Settings 的雙語 LAN 入口、完整連線碼顯示、Device／Revoke parts、LAN 捲動與可見範圍 hit clipping；檔案仍少於 800 行。
- `src/desktop_acme/dialogs_tests.rs`：Settings、paste field、LAN off/on、五台裝置上限、完整 fingerprint 與捲動可見性測試。
- `src/desktop_acme/host.rs`：連接背景 jobs、關閉／結果清理、Ctrl+V／IME 既有編輯器、成功後 `GuiAction::RefreshHubs`；關閉或清除秘密時清除 Painter 保留來源字串的 shape cache。

`Cargo.toml` 僅閱讀，未修改。

## 本次續作額外收尾

- 配對字串解析完成後，先釋放完整貼上字串，再進入網路／儲存操作。
- `Jobs::poll` 在正常回覆或 worker disconnect 後都取消並釋放 control。
- shared join 不會提前取消呼叫者的成功操作；CLI adapter 與 GUI worker 各自在操作結束後清理 transport。
- 保留原始 ACL 錯誤鏈，不加入改變 CLI 訊息的額外 permission 包裝。
- 加強成功結果的 control 清理斷言，以及失效邀請、停用狀態、畸形貼上與 Debug 遮蔽測試。
- 自動壓縮後接續完成 LAN on／invite／scroll 測試碼的手動排版；沒有重做既有功能，也沒有執行 rustfmt。
- 另核對 `LanConfig` 的比較 trait、catalog 的 `FnOnce` 編輯契約、dialog variants 與非 Windows 條件編譯使用點；這些僅屬靜態核對，不替代編譯或獨立審查。

## 驗收需求與測試名稱

這些是已寫入來源的測試，全部尚未執行。

| 需求 | 主要測試 |
| --- | --- |
| 完整 pin／六位 ASCII code、秘密安全的錯誤 | `parse_invite_accepts_full_pin_and_leading_zero_code`、`parse_invite_rejects_malformed_input_without_echoing_secrets`、`generated_invite_round_trips_the_entire_secret_and_pin` |
| RFC 1918／/24、拒絕 loopback／public | `private_address_check_derives_only_rfc1918_slash24` |
| 取消在網路前生效、合法預設標籤 | `cancelled_join_never_reaches_authorization_or_network`、`hub_names_become_valid_labels_with_space_for_uniqueness` |
| off/on、paste、裝置上限、完整邀請與捲動 | `machines_dialog_has_a_paste_field_connect_and_one_ssh_hint`、`lan_off_dialog_warns_and_offers_enable_in_both_languages`、`lan_on_dialog_has_address_count_invite_disable_and_at_most_five_devices`、`lan_invite_keeps_full_fingerprint_and_close_visible_while_scrolling` |
| busy／重複操作 | `busy_state_ignores_repeated_clicks`、`pending_job_rejects_another_start_without_editing_the_field`、`disabled_or_unknown_hub_rejects_unavailable_actions` |
| close／舊結果／秘密清除 | `late_result_after_close_is_dropped_even_after_reopen`、`queued_secret_is_discarded_on_close`、`status_update_removes_inactive_or_disabled_invites`、`expired_invite_is_discarded_before_copy` |
| 成功清空欄位、只刷新一次、worker 異常復原 | `queued_join_success_clears_field_and_refreshes_hubs_only_once`、`successful_join_clears_text_caret_preedit_and_error`、`disconnected_worker_clears_busy_without_refreshing_hubs` |
| 無效貼上與 peer error 不洩密 | `malformed_join_is_rejected_without_echoing_the_paste`、`join_errors_never_echo_input_or_peer_text` |
| 複用 char／IME 編輯、busy 禁止輸入 | `empty_or_composing_field_does_not_start_pairing`、`machines_field_reuses_char_editor_and_ime_without_terminal_input`、`busy_machines_field_ignores_editing_ime_and_connect` |
| CLI 同名拒絕／GUI 鎖內唯一化 | `lan_catalog_commit_preserves_cli_conflicts_and_uniquifies_gui_labels` |

## 命令與實際輸出

**NOT_RUN：下列命令均未啟動，沒有 exit code、測試通過數或建置輸出。** 原因為 brief 明定 file tools only，由主管執行驗證。

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --lib net::setup::tests
cargo +1.96.1 test --locked --lib desktop_acme::lan::tests
cargo +1.96.1 test --locked --lib dialogs_tests
cargo +1.96.1 test --locked --lib desktop_acme::host::tests
cargo +1.96.1 test --locked --lib remote::tests::lan_catalog_commit_preserves_cli_conflicts_and_uniquifies_gui_labels
```

完整測試、debug／release builds 與其他 CI checks 應依 `.github/workflows/ci.yml`／`.github/workflows/crewdesk_ci.py` 在隔離環境執行；不要把一般工作環境的 plain cargo test 視為等同 CI。每個 filter 必須核對實際執行數，零測試不能當 PASS。若 fmt 或 clippy 有診斷，請回傳原始輸出；手動排版不等於 rustfmt 驗證。

## 尚未完成的驗證與無法確定事項

- 未編譯；不能保證本機或 CI 編譯、fmt、clippy、測試通過。
- 未執行 CLI regression tests，未以 Git diff 對照基線；CLI 相容性仍須主管驗證。
- 未進行雙機 enable → invite → explicit Copy → pinned join → RefreshHubs → revoke／disable 的端到端測試。
- 未實際操作 Windows UAC 取消／同意、netsh exit code、ACL 拒絕或 macOS／Linux GUI；FFI 的平台編譯與執行仍需驗證。
- 未執行獨立審查；本作者所做的是靜態自查，不是另一位作者的 Review。
- 未使用 Git，故未查驗目前 branch、索引或其他人的既有變更；沒有 add／commit／push／restart。
- 已讀 `atw-verification-router`；專案沒有 `.team-verification/WORKFLOW.md`，全域 kit WORKFLOW 的讀取遭 workspace 權限拒絕。未繞過邊界，也未執行該 kit 腳本。
- 檔案工具沒有提供目前本機日期時間，故報告採任務名，沒有捏造 `YYYYMMDD_HHMMSS`。

## Lightweight acceptance：未執行，不標 PASS

- **Human**：已實作 Settings → LAN enable／invite 與 Machines paste／Connect 的雙語操作路徑；仍待真人雙機與最小視窗實測。
- **Agent**：共用非互動 setup 與既有 CLI／catalog 路徑已整合；仍待執行測試證明相容性。
- **Control**：程式碼保留既有 TLS pin、ACL、配對與 device-store 安全邊界；firewall 需明確按鈕及 UAC。尚未實機驗證。

## 主管接手順序

1. 檢視這 12 個來源檔的 diff，確認沒有覆寫其他人的變更。
2. 執行 fmt／clippy 及上述 scoped tests，回傳任何原始診斷；不要略過或弱化測試。
3. 跑隔離 CI 檢查與雙機／Windows UAC 實測。
4. 交由另一位作者唯讀獨立審查，重現問題後再修正。
5. 由主管依主人當次授權決定 commit／push；本報告不需加入 Git。

## 最終交接摘要

```text
Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: docs/team/r12-lan-settings/brief.md 全部實作
Files Modified: 共 12 個來源檔；新增 setup.rs、lan.rs，整合 CLI、pair、catalog 與 Acme GUI。
Tests Executed: 0；依 file-tools-only 限制，未跑 fmt、clippy 或 tests。
Verification Results: 已補齊測試案例並做靜態檢查；尚非編譯或測試 PASS。
Unresolved Issues: 待主管驗證、Windows UAC／雙機實測及獨立審查。
Handoff Notes: 無新增依賴；未做 Git 操作、重啟或防火牆變更。驗證指令見報告。
```
