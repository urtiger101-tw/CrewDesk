# Round 11 C — TLS、裝置、配對與限流

狀態：helper 實作與 Windows 核心測試 **PASS**；預設 desktop 編譯 **BLOCKED**（其他 owner 的標題列拆檔正在修改）；完整 C 整合與獨立審查由主控接手。

## 任務與計畫

- task_id: `r11-C-auth`；actor_instance: `/root/c_primitives`；角色：獲 brief 授權的 Codex implementer。
- base/head/tested Git SHA：`e9def560c43eac0738d21d6de1911dd59b4e9f2f`，實際測試包含共用樹尚未提交的 W0/F/C 內容。
- 寫入範圍僅 `src/net/{tls,devices,pairing,limits}.rs` 與本報告；未修改 Cargo、server、CLI、shared contracts、B2、D 或 E。
- 依賴：主控確認 F SOURCE_READY 後送出 `START C`，W0 net contracts 與既有鎖定依賴；Cargo slot 經主控協調。
- 計畫：用單一 `lan/.lock` 序列化狀態；首次產 TLS identity；以 hash 認證裝置；把配對驗證與裝置建立放進同一交易；以明確時間參數驗證 TTL／限流；最後執行隔離 helper 測試。
- 預算／模型未變更。未 commit、push、啟動或連線至 live daemon；未開非 loopback listener，未改服務、全域設定或防火牆。

## 變更與驗收對應

| 檔案 | 行為與證據 |
|---|---|
| `src/net/tls.rs` | `ensure_identity_at(dir, listen)` 回 `Identity { hub_id, fingerprint, config }`；random 16-byte hex hub-id、P-256 憑證、10 年有效期、localhost/hostname/listen-IP SAN；明確 ring provider 與 `crewdesk-hub/1` ALPN。重載保留 identity；缺檔或無效檔 fail closed。`identity_is_stable_with_expected_fingerprint_and_alpn` 實查 PEM/DER 的 P-256 OID、SAN 與日期。 |
| `src/net/devices.rs` | `with_lan_lock` 用穩定 `.lock` 加 `File::lock()`；`LockedLan` 做限長讀取、0600 tmp 寫入、sync/rename 與刪除。registry 僅存 SHA256；token 為 `cdt1_` 加 32 random bytes 的 43 字 base64url 無 padding；未知 device 仍做 dummy constant-time compare。認證 touch last_seen/IP，revoke 依 id/name。兩個並行鎖測試分別驗證不同 handle 與三個真實子行程的 RMW 不丟更新。 |
| `src/net/pairing.rs` | getrandom rejection sampling 產六位碼；TTL 300 秒、初始 5 次；每個認證嘗試遞減，歸零即刪且第五次正確 proof 也拒絕；HMAC-SHA256 綁 TLS exporter/device name，使用 `ConstantTimeEq`。成功在同一檔案鎖內先寫 device 再刪 pairing；device commit 失敗保留配對；刪 pairing 失敗則還原原 device 檔。測試含 biased-tail 邊界、前導零、完整百萬值區塊均勻分布、TTL／缺檔／錯 proof 統一拒絕與 session binding。 |
| `src/net/limits.rs` | 預設私網 CIDR 含 IPv4/IPv6；未認證上限 16、已認證依 max_conns；每 IP 60 秒內 5 次失敗封鎖 300 秒。`set_max_conns` 保留現有計數與封鎖。Busy promotion 不扣未認證計數，交呼叫端結束清理。測試驗證邊界與第 17 條拒絕。 |

新 secret-bearing helper types 未實作 `Debug`，無 secret log。原 W0 proto 的 Debug 洩漏風險已回報主控，由主控加 redacted Debug；本次 net:: 測試含該回歸。

驗收測試使用明確暫存目錄；不改 process-global env。跨行程鎖測試僅用 `Command::env` 把專用目錄傳給子測試行程。暫存目錄 Drop 前檢查 canonical temp parent 與專屬名稱。

## 命令、輸出與狀態

平台：Windows x86_64 MSVC，cwd `D:\CrewDesk`，固定 `CARGO_TARGET_DIR=D:\CrewDesk\target\r11-codex`。Cargo shell 先清除繼承的 `CREW*` 變數，不影響父程序環境。

1. `rustfmt +1.96.1 --edition 2024 src/net/tls.rs src/net/devices.rs src/net/pairing.rs src/net/limits.rs` — exit **0**。
2. `cargo +1.96.1 test --locked --lib net::` — exit **1**，**BLOCKED**；測試尚未執行。原始輸出節錄：

```text
error[E0425]: cannot find function `rgb` in this scope
  --> src\desktop_acme\caption.rs:45:18
error[E0433]: cannot find type `Face` in this scope
  --> src\desktop_acme\caption.rs:93:19
error[E0422]: cannot find struct, variant or union type `NewTabEntry` in this scope
  --> src\desktop_acme\menu_tests.rs:78:22
error[E0425]: cannot find value `MENU_GAP` in this scope
   --> src\desktop_acme\menu_tests.rs:187:57
error[E0425]: cannot find value `CLOSE_HOVER` in this scope
  --> src\desktop_acme\caption_tests.rs:82:47
error[E0422]: cannot find struct, variant or union type `RenameField` in this scope
  --> src\desktop_acme\dialogs_tests.rs:77:17
error[E0433]: cannot find `canvas` in `super`
   --> src\desktop_acme\dialogs_tests.rs:219:31
warning: `crew` (lib test) generated 8 warnings
error: could not compile `crew` (lib test) due to 53 previous errors; 8 warnings emitted
```

其他同輪錯誤同樣在 `desktop_acme/{caption,caption_tests,chrome_tests,dialogs,dialogs_tests,menu,menu_tests}.rs`：缺 import／拆檔後私有常數或函式不可見。未修改這些檔案。

新診斷假設：default desktop 的並行拆檔阻擋整個 lib test；用 `--no-default-features` 區分 C/core 是否可編譯，而不變更其實作或預設功能。

3. `cargo +1.96.1 test --locked --no-default-features --lib net::` — exit **0**，**PASS**。

```text
warning: enum `ClipboardKind` is never used
  --> src\clipboard.rs:45:17
warning: function `paste_kind` is never used
  --> src\clipboard.rs:52:15
warning: function `read_paths` is never used
  --> src\clipboard.rs:68:15
warning: `crew` (lib test) generated 3 warnings
    Finished `test` profile [unoptimized + debuginfo] target(s) in 30.83s
     Running unittests src\lib.rs (target/r11-codex\debug\deps\crew-f57dcca1c9b0ab3a.exe)

running 34 tests
test result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 855 filtered out; finished in 1.17s

     Running unittests src\lib.rs (target/r11-codex\debug\deps\crewdesk_sessions-da5202ed31bae6bc.exe)

running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 0.00s
```

主 crate 的 34 項實際非空測試包含 22 項新增 helper 測試與 W0 shared tests；次要 sessions crate 的零測試不作為 PASS 證據。這次不把 desktop feature 或 GUI 視覺／操作標成已驗證。

4. `rustfmt +1.96.1 --edition 2024 --check src/net/tls.rs src/net/devices.rs src/net/pairing.rs src/net/limits.rs` — exit **0**，無輸出。
5. `git diff --check -- src/net/tls.rs src/net/devices.rs src/net/pairing.rs src/net/limits.rs` — exit **0**，無輸出；這些 W0 新檔仍為 untracked，主要格式證據為 scoped rustfmt check。

## 原始碼 SHA256

```text
01160924846F8298AB7767894E56BB63181F57F2BA69475A93D039FB27EE800D  src/net/tls.rs
3B7E614E8E51F09B21D866FC2C5329F47F853B1FC991CB03F0558F64EF63C20C  src/net/devices.rs
43B6688BB12E4DD8741E52C203A8A656522C8BD12C4D458F23844F12060926FC  src/net/pairing.rs
6B812B05B453ED19E800038B000170F3E869A31B362B5D48099EB87F4CC9B9E3  src/net/limits.rs
```

## 尚未執行與交接

- **NOT_RUN**：完整 workspace fmt/clippy、server 整合／revoke/disable/ALPN/hello 洪水/log 洩漏測試，由主控與 server owner 接手；不在本次 helper 範圍冒稱 PASS。
- **NOT_RUN**：Unix 0600 條件測試、Linux/aarch64 建置、Armbian 真機、真實雙帳號 Codex／agy；本報告只證明 Windows 核心範圍。
- **NOT_RUN**：獨立 reviewer 的審查，由主控安排；此報告為 author handoff，不是自我核准。
- hostname SAN 產生讀取系統 `hostname` 指令；Windows 測試實跑成功，其他平台未實跑。
- 下一 owner：主控 `/root` 與 server owner `/root/w0_contracts` 接手整合與 focused review。
- Human：CLI/server 接線待主控整合；Agent：明確 path/clock API 與隔離測試 PASS；Control：無 daemon、服務、Git 或外部副作用。

```text
Agent Role: Authorized Codex Implementer / Rust Systems Engineer (C helpers)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: r11-C-auth; implement TLS identity, serialized device/pairing storage, authentication, CIDRs and in-memory admission limits
Files Modified: src/net/tls.rs; src/net/devices.rs; src/net/pairing.rs; src/net/limits.rs; docs/team/r11-hub-titlebar/report-codex-C-auth.md
Tests Executed: cargo +1.96.1 test --locked --lib net:: (exit 1, desktop compile blocked); cargo +1.96.1 test --locked --no-default-features --lib net:: (exit 0, 34 passed); scoped rustfmt --check (exit 0); scoped git diff --check (exit 0)
Verification Results: PASS Windows no-desktop net/core tests; BLOCKED default desktop compilation in unrelated titlebar split; NOT_RUN Unix/aarch64/live-device/full-C integration/independent review
Unresolved Issues: Default desktop compilation requires B2 owner; main owns remaining C acceptance and clippy
Handoff Notes: API names remain as agreed; LockedLan shared with CLI/client; successful pairing/device issuance serialized; Cargo slot released to main; no Git/services/global state changes
```
