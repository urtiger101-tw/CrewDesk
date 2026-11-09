日期時間：僅檔案工具可用，未取得本機時鐘，故未虛構時間戳。任務摘要：修正未使用 import，並將指紋防護保留在 join 層，恢復低階 save_at 的覆寫語意。

主人，本輪僅修正主管指定兩項。

**Agent Role:** Implementer
**Instruction File:** `agents/implementer/AGENTS.md`、`docs/team/r12-lan-settings/brief.md` 及本輪主管回饋。
**Assigned Task:** 移除 unused import，恢復低階 credential store 語意，確保回歸測試驗證 join 層檢查。
**Files Modified:** `src/desktop_acme/lan_errors.rs`、`src/net/client/store.rs`、`src/desktop_acme/lan_join_tests.rs`。
**Tests Executed:** **NOT RUN**；僅檔案工具，未執行 fmt、clippy、編譯或測試。
**Verification Results:**
- 移除 `lan_errors.rs` 未使用的 `setup` import。
- 移除 `save_at` 的指紋 guard，恢復原本新增／覆寫；原驗證、鎖及寫入方式不變。
- 保留 `join` 呼叫的 `save_join_credentials_at`：讀取既有 credentials，指紋不同即在 `save_at` 前回傳 typed error。
- 將低階寫入 guard 測試改為 `join_credentials_rejects_a_different_stored_pin_without_writing`，直接驗證上述 join helper 與憑證檔位元組不變。
- 未修改 `tests/lan_client.rs`、`setup.rs` 或其他程式檔。
**Unresolved Issues:** 尚待主管重跑 clippy、原失敗整合測試及 join 回歸測試；未宣稱通過。
**Handoff Notes:** 前報告中「低階寫入鎖內重檢」及其競態測試說明已作廢。本輪未執行 Git 操作。

報告：`result_r12-lan-settings-guard-layer.md`

## 交主管驗證（全部 NOT RUN）

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --test lan_client pin_mismatch_is_hard_failure_and_does_not_update_client_file
cargo +1.96.1 test --locked --lib desktop_acme::lan::join_tests::
```

依專案規約使用既有隔離驗證環境。本輪沒有命令輸出、exit code、實跑測試數或 PASS 證據。

## 靜態核對

- `lan_errors.rs:2` 現為 `use super::pick;`。
- `store.rs:95-108` 的 `save_at` 為驗證 → 取得原鎖 → 載入 → insert／overwrite → 檢查上限 → 原子寫入；不再做指紋比對。
- `setup.rs:329-337` 由 `join` 將 `reply.hub_id` 及 connection fingerprint 交予 `save_join_credentials_at`；`:349-354` 在 `find_at` 後比對指紋，失敗回傳 `HubCertificateChanged`，成功才呼叫低階 `save_at`。本輪未修改此既有 join 路徑。
- `lan_join_tests.rs:205-219` 改驗證此 join 層檢查，不再要求低階 store 拒絕覆寫。既有 GUI／CLI mismatch 不改 catalog 回歸測試保留。
- 無其他 production source／測試檔案變更；本報告為新增交接文件。
