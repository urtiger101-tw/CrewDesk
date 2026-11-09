# Security follow-up — profile F7 / F2

Task `r11-security-profile`, actor `/root/c_primitives`, base/head `e9def560c43eac0738d21d6de1911dd59b4e9f2f`。本 author 僅擁有 `src/profile.rs`、`src/profile/tests.rs` 與本報告；shared tree 其他內容由主控保管，未改 Cargo、Git 狀態、live daemon 或全域 ACL。

依據：`AGENTS.md`、`agents/implementer/AGENTS.md`、`brief-codex.md`、`lead-codex.md` 的 independent security review BLOCK 與 `review-sonnet-security.md`。主控集中執行 Cargo；本 author 不平行啟動測試或 reviewer。

## F7：schema 一次驗證

先新增回歸測試，未先改 production：

- `profile_rejects_smart_quotes_in_command`
- `profile_rejects_smart_quotes_in_args`
- `profile_rejects_control_characters_in_command`
- `profile_rejects_control_characters_in_args`
- 正向 `profile_accepts_literal_ascii_apostrophes`

智慧引號涵蓋 U+2018..U+201B；control 涵蓋 NUL/LF/CR/TAB/ESC/DEL/NEL。測試不執行不可信 shell 字串。

主控 RED 證據：`evidence/security-profile-red.log`，四個 rejecting tests **1 passed / 3 failed**。具體失敗輸出：

```text
accepted U+2018 in command
accepted U+2018 in args
accepted U+000A in args
test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 1178 filtered out
```

在收到 RED 後，於 `AgentProfile::validate` 新增單一共用 predicate：`char::is_control` 或 U+2018..U+201B。command 與每個 arg 共用檢查，保留既有長度／數量限制；`command_line` 未改，ASCII apostrophe 的 PowerShell／Posix literal quoting 保留。沒有在下游重複檢查，也沒有新增 helper chain。

F7 GREEN：主控集中驗證的 `evidence/security-lib-green.log` 中，`profile::tests` **11/11 PASS**，包含五項 F7 rejecting／ASCII apostrophe cases。scoped rustfmt/check 已 exit **0**。

## F2：profile file 權限與 parent 邊界

計畫：把 `edit_managed_at` 改為主控提供的 `devices::with_profile_lock`，避免將 LAN directory ACL 規則套用到使用者既有 parent；`LockedLan::write_atomic` 的 temp/file private 權限由主控統一實作。

已新增 Windows 回歸 `profile_managed_windows_acl_is_private_and_parent_acl_is_unchanged`：以 absolute System32 WindowsPowerShell 5.1 呼叫 .NET `Directory/File.GetAccessControl`，不依賴 `Get-Acl` 模組；明確處理 canonical drive path 的 verbatim prefix。檢查 create／replacement 前後 parent SDDL 完全相同，file DACL 不繼承、只授權 current user／SYSTEM、兩者都有 ACE 且 current user 為 owner。SDDL 僅在測試記憶體內比較，不輸出或保存，不修改 parent ACL。Unix 既有 0600 回歸保留。

F2 old-behavior RED 已由主控集中執行，`evidence/security-profile-acl-red.log` **0 passed / 1 failed**。在 main 的 LAN ACL 邊界實作後，舊 `with_lan_lock(parent, ...)` 會對 profile parent 套用 LAN 存放限制，因此 `edit_managed_at` 回 `ApiError { code: "profile_storage", message: "LAN storage permissions" }`，測試在寫入處失敗，沒有放寬 parent 檢查。

收到 RED 與 API landing 通知後，已把 `edit_managed_at` 單一入口改為 `devices::with_profile_lock(parent, ...)`；測試在 create 與 replacement 的 .NET ACL 檢查後，都再呼叫 `permissions::verify_private(&path, false)`。parent SDDL 完全相同的斷言保留；scope 沒有擴到 shared permissions 實作。

F2 GREEN：同一個 `security-lib-green.log` 中，Windows `profile_managed_windows_acl_is_private_and_parent_acl_is_unchanged` **PASS**，實際完成 create／replacement 的 .NET ACL 與 native verifier 檢查，且 parent SDDL 未變。本 author 未平行執行 Cargo。scoped rustfmt/check/diffcheck 已 exit **0**。

## 驗證與交接

主控擁有 Windows ACL 實作、集中 Cargo、最終完整 suite 與靜態檢查。本 author 沒有把 parent ACL 假設當作 PASS。未執行平台與實機仍為 NOT_RUN。

集中驗證結果分開記錄：

| 證據 | 實際結果 |
|---|---|
| `evidence/security-lib-green.log` | profile subset 11/11 PASS；該整體 lib run 為 **FAIL**：1182 passed、1 failed、5 ignored。唯一失敗為 `net::devices::tests::lock_serializes_independent_read_modify_write_handles` 在 250 ms timeout 下競爭逾時，不是 profile failure。 |
| `evidence/security-net-green.log` | 主控將 lock timeout 改為 1 s 後，net **40 passed / 0 failed / 0 ignored**，含鎖競爭與 timeout 測試。 |
| `evidence/security-server-green.log` | server integration **22 passed / 0 failed / 0 ignored**，含 ACL 拒絕與 held-lock 強斷場景。 |
| `evidence/security-fmt.log`／`evidence/security-clippy.log` | **PASS**（由主控集中執行）。 |
| [evidence/full-suite-3.log](evidence/full-suite-3.log) | 最終完整 suite **PASS**；實際 runner exit **0**，30 個 ok result blocks：**1307 passed / 0 failed / 6 ignored / 0 filtered**。 |

上述後續 net timeout 修復、server 與靜態檢查皆由主控負責；本次只更新報告，profile source 保持凍結。Unix 條件測試與其他平台未因此成為 PASS。

來源 SHA256（source-ready revision）：

```text
76B531EB7F2EDBF761E918381377D1C75E62800DE87C0A79371EDC8935AFB5AD  src/profile.rs
A6D834D72852A51DBD6292B40E86CD84DBA75A870490C3583BF54AD42E458408  src/profile/tests.rs
```

```text
Agent Role: Authorized Codex Implementer / Rust Systems Engineer (profile security slice)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; brief-codex.md; lead-codex.md; review-sonnet-security.md
Assigned Task: r11-security-profile — F7 schema rejection and F2 profile-only lock integration
Files Modified: src/profile.rs; src/profile/tests.rs; docs/team/r11-hub-titlebar/report-codex-security-profile.md
Tests Executed: main central F7/F2 RED retained; security-lib-green profile subset 11/11 PASS; main net40/server22 PASS after lock timeout fix; main fmt/clippy PASS; author scoped rustfmt/check/diffcheck exit 0; no parallel Cargo
Verification Results: F7 and Windows profile ACL/unchanged-parent regression PASS; original overall lib run FAIL recorded separately; final full suite PASS (1307 passed / 0 failed / 6 ignored / 0 filtered; runner exit 0)
Unresolved Issues: Final full-suite-3 PASS; Unix/other-platform checks NOT_RUN for this slice
Handoff Notes: Validate once at schema; preserve ASCII apostrophes; do not change parent ACL; main owns shared permissions/lock implementation and validation
```
