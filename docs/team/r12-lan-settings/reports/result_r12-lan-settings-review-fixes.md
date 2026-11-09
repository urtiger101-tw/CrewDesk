日期時間：file-tools-only 環境未提供可讀本機時鐘；未臆造時間戳，報告採任務名稱。

任務摘要：接續既有 LAN settings 實作，完成 F1/F2/F3/F4/F6/F7/F8 的原始碼修正與回歸案例；本輪僅靜態核對，驗證交由主管執行。

```text
Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 修正 F1/F2/F3/F4/F6/F7/F8，補回歸測試，維持既有安全機制。
Files Modified: src/desktop_acme/{dialogs.rs,dialogs_tests.rs,lan.rs,lan_tests.rs,host.rs,model.rs}；src/net/setup.rs；src/remote.rs。
Tests Executed: 0；依 file-tools-only 限制，未執行 shell、Git、fmt、clippy、建置、測試、GUI 或網路操作。
Verification Results: 已實作全部七項修正；LAN 測試新增 11 個，共 24 個，另加強既有捲動及 Copy 錯誤清除斷言。靜態行數：lan.rs 796、lan_tests.rs 641、dialogs.rs 524、dialogs_tests.rs 514。未改 server、TLS、pairing 或 device-storage 安全機制。
Unresolved Issues: 本輪尚未編譯或測試；上一版通過結果不代表本輪通過。F7 採原始碼結構回歸測試，未實測 painter cache；F6 採本機憑證寫入替身，未做真實 TLS 競態測試。
Handoff Notes: 主人，請主管跑 Rust 1.96.1 fmt、clippy、LAN/dialogs/remote 範圍測試及隔離環境完整套件；新測試均置於 lan_tests.rs，未新增依賴或進行 Git 操作。詳細對照與指令見報告。
```

報告：`result_r12-lan-settings-review-fixes.md`

## 修正對照（變更摘要，非完整檔案）

### F1 — 捲動高度與 renderer 一致

- `dialogs::scroll_lan` 自完整視窗高度扣除 `chrome::TITLEBAR_H`，再套用與 renderer 相同的 `DIALOG_MARGIN`。
- 兩處 host 呼叫仍傳入完整視窗高度，避免重複扣除。
- 加強 `lan_invite_keeps_full_fingerprint_and_close_visible_while_scrolling`：720×440、32px title-bar offset、五台裝置及完整 invite；斷言底部最後一個 Revoke 保有完整控制項高度，且 stored scroll 符合 renderer 可用高度。

### F2 — 背景 poll 不進入 busy

- 新增內部 `Action::Poll`；每兩秒的 tick 使用它，而使用者 Refresh 仍用 `Action::Status`。
- Poll 不設 busy、不清使用者訊息，因此不禁用按鈕或 Copy，也不新增 Working 行。
- `Jobs` 記錄 pending 工作是否為 poll；使用者動作可取代 poll，取消其 control 並丟棄舊 receiver，避免舊結果覆蓋新動作。
- 回歸案例：
  - `background_poll_keeps_buttons_copy_and_layout_available`
  - `user_action_supersedes_a_poll_and_drops_its_late_result`
- 原有 busy 重複點擊及關閉後丟棄結果測試保留。

### F3 — CLI 權限錯誤包裝

- `setup::enable` 對 `ensure_lan_dir` 失敗恢復 `LAN storage permissions: {error}`，不變更 ACL/驗證步驟。
- `enable_preserves_the_cli_storage_permission_wrapper` 使用隔離暫存目錄中的一般檔案阻擋建立 LAN 目錄，檢查前綴及原檔保留；不會走到啟動 hub 的路徑。

### F4 — 貼上長度與掃描量有界

- `RenameField::machine_paste` 只掃描 clipboard 前 600 個 Unicode 字元，去除控制字元及 Unicode 行分隔符，再依欄位剩餘容量限制插入量；host 在 insert 前呼叫。
- 欄位現有長度的計算也只讀前 600 字元。
- 回歸案例：
  - `machine_paste_is_single_line_and_bounded_in_unicode_characters`
  - `machine_paste_does_not_scan_past_the_bounded_clipboard_prefix`
- 有界的是字串清理／插入前處理；未更改系統 clipboard API 的讀取與配置方式。

### F6 — 憑證寫入後完成 catalog commit

- `setup::join` 保留寫入憑證前的取消檢查，移除寫入完成後的取消阻擋。
- worker 經 `join_and_save` 接續既有 `save_lan_machine`；配對回傳成功後，即使 control 已取消，仍嘗試完成 catalog save。儲存錯誤仍正常回報，不宣稱能排除 I/O 失敗。
- `cancellation_after_credentials_are_written_still_saves_the_machine`：替身呼叫既有私有憑證 storage API 寫入有效測試憑證後取消 control，斷言憑證及 catalog entry 都存在；全程使用唯一暫存路徑，不使用真實 TLS 或使用者資料。

### F7 — 不在每次更新清 painter cache

- host 的 LAN poll／tick／Copy 不再呼叫 `set_families`。
- 關閉敏感 dialog 與成功 join 後仍清 cache；既有真正切換語言／字型的路徑保留。
- `host_does_not_clear_the_lan_shape_cache_on_poll_tick_or_copy` 以原始碼結構保護這些 invalidation sites，未將它描述為 cache 執行期實測。

### F8 — 錯誤清除、分類與 hub 去重

- 使用者有效動作（包括 Refresh、Copy、Join）清除舊錯誤；成功 poll 也清除 stale error，但不因空 poll 訊息刪掉非錯誤成功提示。
- `join_error` 不再僅憑 catalog/storage/permission 關鍵字判定儲存權限問題；區分重複名稱、清單已滿、具體 ACL 前綴及型別化 PermissionDenied，輸出仍為固定雙語文字，不回顯 secret。
- `save_lan_machine` 在既有 catalog edit lock 下比對 LAN hub_id：GUI 更新同一筆並保留既有 id、label、enabled；CLI 拒絕重複 hub，不新增第二筆。
- 既有 CLI 名稱衝突／GUI 名稱唯一化測試改用不同 hub_id，保留全部衝突及名稱斷言，避免新 hub 去重行為遮蔽原測試目的。
- 新增案例：
  - `successful_poll_clears_stale_errors_without_refreshing_hubs`
  - `next_user_action_including_refresh_clears_the_old_error`
  - `join_permission_messages_require_a_real_permission_failure`
  - `reconnect_updates_the_saved_hub_without_adding_a_second_entry`
- 另加強既有 `expired_invite_is_discarded_before_copy` 的 message/error 清除斷言。

## 靜態核對與限制

- 所有 13 個原 LAN 測試保留，加上 11 個新案例；此為原始碼案例數，不是已執行或已通過數。
- 新測試初始化 `Jobs` 時未省略不可 Copy 的欄位，避免 Drop 型別的 struct-update 搬移錯誤。
- Catalog 的 private next_id 透過既有 Serialize 輸出檢查，未擴大欄位可見性。
- F3 測試使用 let-else 取出錯誤，不要求沒有 Debug 的 TLS Identity 實作 Debug。
- 其餘相關檔案行數：model.rs 299、setup.rs 489、remote.rs 607。host.rs 為既有超過 800 行的大檔，只做本題要求的局部修改，未擴大範圍重構。
- 未編輯 server/TLS/pairing/device-storage 安全實作檔，未新增 crates，未執行網路、防火牆、服務或全域設定操作。
- Human：720×440 捲動、Copy/按鈕及錯誤提示已有回歸斷言，尚待執行與 GUI 實測。
- Agent：CLI 仍共用 setup/catalog 路徑，錯誤字串及衝突案例有覆蓋，尚待主管驗證。
- Control：權限檢查、TLS pin、pairing proof、憑證私有儲存及 UAC 實作未改動；本輪未執行高風險操作。

## 交主管執行（本輪均 NOT RUN，無命令輸出）

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --lib desktop_acme::lan::tests
cargo +1.96.1 test --locked --lib desktop_acme::chrome::tests::dialogs_tests
cargo +1.96.1 test --locked --lib net::setup::tests
cargo +1.96.1 test --locked --lib remote::tests
```

請核對非零測試數及失敗資訊；LAN 範圍預期 24 個案例。dialogs_tests 已靜態確認由 chrome::tests 註冊，上列使用其完整 module filter；尚未執行確認實際案例數。

完整套件依 `.github/workflows/ci.yml` 與 `crewdesk_ci.py` 的隔離環境執行，不直接在使用中的環境跑完整 cargo test。Windows CI 入口為 `python -B .github/workflows/crewdesk_ci.py --target x86_64-pc-windows-msvc`；Linux 原生 target 為 `x86_64-unknown-linux-gnu`。本輪未執行這些入口，也未聲稱獨立審查或 CI 通過。
