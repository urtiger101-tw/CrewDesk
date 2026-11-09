日期時間：僅檔案工具可用，未取得本機時鐘，故未虛構時間戳。任務摘要：加入私有 timeout seam，讓兩項鎖互斥測試使用 60 秒，保留正式 1 秒 timeout 與 bounded-timeout 測試不變。

主人，本輪只修改 `src/net/devices.rs`，另新增本交接報告。

**Agent Role:** Implementer
**Instruction File:** `agents/implementer/AGENTS.md`、專案規約及本輪主管授權。
**Assigned Task:** 避免鎖互斥測試受平行套件負載造成的 1 秒 timeout 干擾，不變更正式行為。
**Files Modified:** `src/net/devices.rs`。
**Tests Executed:** **NOT RUN**；僅檔案工具，未執行 fmt、clippy、編譯或測試。
**Verification Results:**
- 新增私有 `with_file_lock_timeout`；原 `with_file_lock` 仍傳入未更動的 `LOCK_TIMEOUT`（1 秒）。原鎖定、重試及錯誤處理不變。
- `lock_serializes_independent_read_modify_write_handles` 與 `lock_serializes_processes` 改由 seam 使用 60 秒。
- 保留 8 threads、每個 20 updates，以及 counter 精確等於 `"160"` 的原斷言；程序測試亦保留 3 processes、每個 20 updates 與 `"60"` 斷言。
- 未修改 `security_contended_lock_times_out_instead_of_stalling_forever`，仍走正式路徑並保留 2 秒接收期限。
**Unresolved Issues:** 尚待主管在完整平行套件下複驗；未宣稱通過。
**Handoff Notes:** 請重跑兩項互斥測試、bounded-timeout 測試及隔離環境完整套件；本輪未執行 Git 操作。

報告：`result_r12-lan-settings-lock-timeout.md`

## 最小變更範圍（靜態核對）

1. `devices.rs:65-73`：原函式成為固定傳入 `LOCK_TIMEOUT` 的 wrapper，原函式主體移入帶 `timeout: Duration` 的私有函式。
2. `devices.rs:82`：deadline 改用傳入的 timeout，正式呼叫仍為原本 1 秒。
3. `devices.rs:796-806`、`:823-833`：僅兩項互斥測試改呼叫新 seam，傳入 60 秒；原 counter read-modify-write 完整保留。測試用 `TestDir` 仍建立並限制私有目錄權限。
4. `devices.rs:624-648`：bounded-timeout 測試內容未改。

## 交主管執行（全部 NOT RUN）

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --lib net::devices::tests::lock_serializes_
cargo +1.96.1 test --locked --lib net::devices::tests::security_contended_lock_times_out_instead_of_stalling_forever
```

完整平行套件依專案 CI 隔離環境執行。本輪沒有命令輸出、exit code、實跑測試數或 PASS 證據。
