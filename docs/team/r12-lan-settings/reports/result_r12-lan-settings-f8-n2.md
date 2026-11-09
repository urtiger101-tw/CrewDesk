日期時間：本輪工具未提供本機時鐘，未虛構時間戳。任務摘要：依主管 F8／N2 BLOCK 回饋，補上 hub_id 的既有憑證綁定檢查、恢復 CLI catalog 行為，並使背景 Poll 保留使用者訊息與錯誤。

主人，本輪僅使用檔案工具，以下為實作交接，並非驗證通過宣告。

Agent Role: Implementer
Instruction File: `agents/implementer/AGENTS.md`、專案規約及 `docs/team/r12-lan-settings/brief.md`。
Assigned Task: F8 指紋衝突保護、CLI catalog 相容性及 N2 Poll 訊息保留。
Files Modified: `src/net/setup.rs`、`src/net/client/store.rs`、`src/remote.rs`、`src/desktop_acme/lan.rs`、`lan_tests.rs`；新增 `lan_errors.rs`、`lan_join_tests.rs`（後四檔均在 `src/desktop_acme/`）。
Tests Executed: **NOT RUN**；遵守僅檔案工具限制，未執行編譯、fmt、clippy 或測試。
Verification Results:
- 加入具型別 `HubCertificateChanged`；儲存前檢查舊指紋，寫入鎖內重檢，GUI／CLI 顯示固定雙語指引。
- 原地更新僅限 GUI；CLI 恢復原本新增語意。
- Poll 成功／失敗均保留使用者訊息與錯誤，下一個使用者動作才清除。
- 已補不同指紋不改 credential／catalog、相同指紋重連及 Poll 回歸測試；`lan.rs` 為 **740 行**。
Unresolved Issues: 尚待主管執行驗證及獨立複驗，未宣稱 PASS。
Handoff Notes: 請於隔離環境執行 fmt、clippy 與測試；LAN filter 使用 `desktop_acme::lan::`，涵蓋兩個測試模組。本輪未 commit／push。

## 計畫與實際變更

1. 檢查共用 join、credentials／catalog 儲存與 Poll 結果處理。
2. 先保護既有指紋，再恢復 CLI 新增；以實際共用 post-handshake 函式測試，而不變動 TLS／pairing。
3. 保留 Poll 的作業標記直到結果套用；抽出錯誤呈現與配對測試，維持檔案大小。
4. 以檔案工具靜態核對呼叫點、舊錯誤字串移除、模組接線與末行行號；執行驗證交主管。

### F8 的細節

- `client::store::find_at` 回傳 `Result<Option<Credentials>>`。只將有效 registry 裡的缺項視為未配對；既有讀取、ACL 與資料驗證失敗皆向上傳遞，不以 `get_at(...).ok()` 吞錯。
- `setup::save_join_credentials_at` 是 `join` 使用的共用 post-handshake 儲存路徑，先讀既有 credentials，再檢查 fingerprint，最後才呼叫 `save_at`。
- `save_at` 亦在原有 LAN 寫入鎖內、`entries.insert`／`write_atomic` 前重檢 fingerprint。除這個憑證檢查外，格式、驗證、32 hub 上限、權限及寫入方式不變。
- 兩處衝突均回傳同一具型別錯誤。GUI 以 downcast 優先處理，不靠錯誤文字包含 fingerprint／TLS 的判斷。
- mismatch 會在 `join` 回傳 Machine 前失敗，因此 CLI 與 GUI 均不進入 catalog commit。測試比較 `client.json` 與 `machines.json` 原始位元組。
- 原地重連測試改為先建立可信憑證，再以**相同指紋、更新 token／device_id**通過同一儲存路徑，保留 id、label、enabled、單一條目及 next_id 不變等原有斷言。
- 原先測試中「CLI 同 hub 必須失敗」的斷言依本輪要求撤換；`remote` 測試新增同 hub 不同 label 可新增、舊條目不變，以及重複 label 失敗不改檔的斷言。

### N2 與拆檔

- `Jobs::poll` 在呼叫 `apply` 後才清除 `polling`。`apply` 收到背景旗標後，不論結果成敗均不動使用者的 `message`／`error`。
- Poll 啟動 worker 失敗亦不呼叫 `fail`；使用者動作失敗仍照原路徑顯示錯誤。
- 原有 `hub_error`／`join_error` 搬至 `lan_errors.rs`；僅新增 typed certificate-change 分支，其他訊息與分類保留。
- 原有 storage permission、取消後完成 catalog commit、重連測試移至 `lan_join_tests.rs`；前兩者保留原實作及斷言。

## 回歸測試對照（均未執行）

`desktop_acme::lan::join_tests`：
- `reconnect_with_matching_certificate_updates_the_saved_hub_without_duplicates`
- `same_hub_with_different_certificate_changes_neither_credentials_nor_catalog`（GUI／CLI commit 路徑各一次）
- `credential_write_rechecks_the_pin_after_an_absent_preflight_read`（以決定性 interleaving 模擬另一個 join 先寫入）
- `join_credentials_propagates_invalid_storage_without_overwriting_it`
- `certificate_change_has_fixed_bilingual_cli_and_typed_gui_messages`
- 搬移且保留：`enable_preserves_the_cli_storage_permission_wrapper`
- 搬移且保留：`cancellation_after_credentials_are_written_still_saves_the_machine`

`desktop_acme::lan::tests`：
- 用 `successful_poll_preserves_action_error_until_the_next_user_action` 取代 `successful_poll_clears_stale_errors_without_refreshing_hubs`；同時檢查 status 更新、失效 invite 清理、非 busy、無 hub refresh、receiver 清空、取消 control，以及下一個使用者 Refresh 清錯。
- 新增 `failed_or_disconnected_poll_preserves_action_messages_and_errors`
- 新增 `successful_poll_cannot_replace_an_action_message_even_with_nonempty_text`
- 保留 `next_user_action_including_refresh_clears_the_old_error` 與其他既有斷言；直接呼叫 `apply` 的測試補上非 Poll 參數。

`remote::tests`：
- 補強 `lan_catalog_commit_preserves_cli_conflicts_and_uniquifies_gui_labels`。

靜態可見 LAN 測試宣告：`tests` 23 個、`join_tests` 7 個；**實跑 0 個，並非通過 30 個**。

## 交主管執行的檢查

以下均為 **NOT RUN**，本輪無命令輸出、exit code 或通過證據。

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --lib net::setup::tests
cargo +1.96.1 test --locked --lib desktop_acme::lan::
cargo +1.96.1 test --locked --lib remote::tests::lan_catalog_commit_preserves_cli_conflicts_and_uniquifies_gui_labels
```

全套檢查須依 `.github/workflows/ci.yml`、`.github/workflows/crewdesk_ci.py` 的隔離環境執行，不可直接以一般本機 `cargo test` 結果取代 CI 驗證。CI 定義另包含 debug/release bins build 與 `cargo +1.96.1 test --locked --workspace --no-fail-fast`。

## 檔案行數（檔案工具末行行號）

| 檔案 | 行數 |
|---|---:|
| `src/net/setup.rs` | 505 |
| `src/net/client/store.rs` | 123 |
| `src/remote.rs` | 625 |
| `src/desktop_acme/lan.rs` | 740 |
| `src/desktop_acme/lan_errors.rs` | 76 |
| `src/desktop_acme/lan_tests.rs` | 626 |
| `src/desktop_acme/lan_join_tests.rs` | 254 |

## 輕量驗收狀態

- Human：程式與固定雙語訊息已修改；GUI／真實 CLI 操作未驗證。
- Agent：GUI／CLI 共用相同指紋 guard；catalog 分流已有回歸測試，尚未執行。
- Control：本機憑證衝突拒絕路徑與鎖內重檢已實作；沒有變更 server、TLS、pairing、`devices.rs`、依賴或授權邊界。獨立複驗仍必要。

報告：`result_r12-lan-settings-f8-n2.md`
