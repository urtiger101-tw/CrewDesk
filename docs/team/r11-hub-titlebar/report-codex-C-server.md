# C server 實作與驗證

## 任務、計畫、所有權

- task_id / revision：`r11-hub-titlebar-C-server` / 1。
- actor_instance / receiver：`/root/w0_contracts` / `/root`。
- base_sha / head_sha：`e9def560c43eac0738d21d6de1911dd59b4e9f2f`；共用 dirty tree，未提交。
- write_scopes：`src/net/server/mod.rs`、`tests/lan_server.rs`、本報告。未修改其他 production 檔案。
- acceptance：非 panic 的 start／隔離 start_at、預設無 listener、TLS／hello 邊界、認證後透明 bridge、hot reload、撤銷／停用／Drop ≤3 秒、限流、私有 CLI 與秘密不進 log。
- dependencies：主代理擁有 CLI、server 啟動鉤及共用 duplex；`c_primitives` 擁有 TLS／devices／pairing／limits。三方 API 已直接對齊。
- budget / authorization：不使用外部或付費模型、不執行 git mutation、不連線或重啟現用 daemon、不更改防火牆；測試只用私有 socket／home 和 loopback。
- 計畫：單一 watcher 以 50ms nonblocking accept、公用連線 registry 及 1s 檔案重載管理生命週期；認證後兩條 blocking 8KiB copy；先交付可編譯來源，再協調 Cargo，保留第一失敗並用不同 bounded probe 定位 Windows 行為。

## 實作

`src/net/server/mod.rs` 提供：

- `LanConfig { enabled, listen: SocketAddr, allow_cidrs, max_conns }`、`Default`（disabled、127.0.0.1:7420、private CIDRs、32）、`validate()`、`load_config(&Path)`、`save_config(&Path, &LanConfig)`、`now()`。缺設定時讀取不建立檔案；實際寫入共用 LAN file lock 與 atomic replace。
- `start(String) -> Option<ServerHandle>` 與 `start_at(PathBuf, String) -> Result<ServerHandle>`。公開入口驗證 CrewDesk 私有 IPC namespace；start 失敗只記固定結果，不 panic。
- watcher 每秒重載 config／devices／pairing，更新 `runtime.json { updated, connected }`；設定／devices／pairing 損壞時關 listener 並關所有連線。缺設定或 disabled 不綁 port。
- 原始 accepted `Arc<TcpStream>` 登記在 control，涵蓋尚未 TLS／hello／認證的連線；watcher 以單一 absolute 5s deadline 關閉，slow trickle 無法重設期限。Windows accepted socket 明確切回 blocking。
- TLS ALPN 必須等於 `crewdesk-hub/1`；hello 上限 4096 bytes、proto version、client name 1..64 字元且無控制字元。認證／限流透過已驗證的共用 helpers。
- 認證後以獨立 probe thread＋1s `recv_timeout` 連私有 IPC；失敗回 Busy，accept 不被 busy pipe 阻塞。Accepted 後位元組不再解析；兩條 blocking copy 各用 8KiB buffer。
- 撤銷／停用／Drop：TCP／TLS shutdown，加上 Windows 原始 socket 的 `CancelIoEx`、本機管道 `CancelIoEx`（Unix 用 descriptor shutdown）；watcher 對已 kill 的 control 重複取消至 worker 結束，處理 read-start race。連線 idle 沒有 per-connection polling。
- 所有臨時診斷 `eprintln` 與階段 log 已移除，保留固定結果 log；未記錄 error payload、hello、token、code、proof 或 key。

## 真實失敗與修正證據

1. 第一輪 integration：3 passed、8 failed，第一筆 TLS 後 hello write 為 Windows 10053。固定階段標記顯示 TLS complete_io 尚未返回。獨立 std-only loopback probe 證明 nonblocking listener 的 accepted socket 仍為 nonblocking：`WouldBlock`、0ms；連線入口 `set_nonblocking(false)` 修復。
2. 下一輪：10 passed、1 failed；立即 Drop 再啟用的 hub 等待約 120 秒，違反 3 秒要求。追蹤確認 raw/TLS shutdown、本機 CancelIoEx 都返回，downstream 已結束，upstream TCP recv 還阻塞。
3. bounded std probe：clone socket `shutdown(Both)` 成功，但 blocked recv 在 2 秒內不返回；`CancelSynchronousIo` 在此實際 Winsock 情境無效。對保留原始 socket handle 呼叫 `CancelIoEx`，blocked recv 立即返回。主代理據此修正共用 duplex own-reader cancellation；本 slice 同步改為保留 accepted 原始 Arc 以處理 preauth。
4. 上述修正後，net 35 與 server integration 12 全部通過，包括先前失敗情境。未藉修改預期或放寬期限讓測試通過。

診斷期間只曾確認並停止本代理的 stalled integration test PID 14344；其他停用請求因 PID 已結束而未執行。未停止任一現用或測試外 daemon。

## 驗證紀錄

Windows x86_64 MSVC；Rust 1.96.1；cwd=`D:/crewdesk`；`CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex`。Cargo shell 清除繼承 CREW／CREWDESK／TMUXLIKE 控制變數；CLI 子行程另設私有 home／socket／log，結束時停止自己的 daemon。

| 狀態 | 指令／檢查 | exit code | 結果 |
| --- | --- | --- | --- |
| PASS | `cargo +1.96.1 test --locked --no-default-features --lib net::` | 0 | 35 passed、0 failed、1.16s；另 sessions crate 為 0 matching tests，不將其作為新增 coverage |
| PASS | `cargo +1.96.1 test --locked --no-default-features --test lan_server -- --test-threads=1` | 0 | 12 passed、0 failed、0 ignored、23.52s |
| PASS | `rustfmt +1.96.1 --check --edition 2024 src/net/server/mod.rs tests/lan_server.rs` | 0 | 無輸出 |
| PASS | `git diff --check -- src/net/server/mod.rs tests/lan_server.rs` | 0 | 無輸出 |
| PASS | 來源檢查無臨時 `eprintln!` | 0 | 無臨時診斷輸出 |
| NOT_RUN | 此 slice 的 full default-feature fmt／clippy／workspace tests | — | 由主代理統一執行；不對未執行項目宣稱 PASS |
| NOT_RUN | Linux／aarch64、真實 LAN host、真實雙 Codex 帳號、GUI、hosted CI | — | 此 slice 未執行；Windows loopback 不能替代這些證據 |
| PASS | 最終獨立 review gate | 0（獨立 probes） | `/root/independent_review` APPROVE；見 `review-codex-C.md`。獨立重跑 raw/TLS preauth Drop 0.52s、token／disable／reenable Drop 2.35s，own-reader shutdown 立即喚醒；檢視 35+12 全套 author logs，無未解 P0/P1 |

headless build 的 clipboard dead_code warnings 為既有、範圍外警告；本 slice 無 compiler warning。

## 12 個 integration 情境

```text
absent_configuration_stays_disabled_and_explicit_disabled_port_is_not_bound
absolute_deadline_closes_quiet_and_slow_trickle_clients
client_name_limit_counts_unicode_characters
drop_cancels_raw_and_tls_preauthentication_reads
five_authentication_failures_block_the_source_ip
forbidden_cidr_and_seventeenth_unauthenticated_connection_are_closed
isolated_cli_lifecycle_never_logs_issued_credentials
malformed_configuration_or_device_registry_fail_closed
mismatched_alpn_is_rejected_by_real_tls_negotiation
oversized_hello_bad_version_and_invalid_client_name_are_rejected
paired_tls_bridge_round_trips_bytes_and_revoke_closes_existing_connection
token_authentication_disable_and_drop_close_both_bridge_directions
```

TLS test client使用 generated cert 的正常 RootCertStore 驗證，未繞過 certificate／signature 驗證。CLI 測試涵蓋 invalid args 在檔案建立前失敗、initial disabled、enable／status／pair／devices／revoke／disable；log 斷言先確認觀察到認證事件，再確認所有實際 issued token、code、proof 與失敗 token sentinel 均未出現。

## Artifacts / SHA256

| Artifact | SHA256 |
| --- | --- |
| `src/net/server/mod.rs` | `691d5835384cc8fd9e6eb2a05bb3870bcc9bbba4daec456b50dbfe4f1188532e` |
| `tests/lan_server.rs` | `c9c5a688570db259699f067bd25ca5d2e31b0cb42f2dac71077d9ff9fbb83028` |
| `target/r11-codex/c-net-final.log` | `92cfc605810a5406502d54050b041d87f4c90f17d23ae2bfb424221e3de5064a` |
| `target/r11-codex/c-lan-server-final.log` | `b67ef31da0365e62f7b6b118b54b860fcf6f3e9f9e50d132b80a9a31f01c891b` |

## 目前限制與下一位 owner

- 規格指定先認證再 IPC／capacity 結果，因而 capacity full 或 IPC Busy 時，成功 Pair 可能已消耗 code 並留下尚未交付 token 的 device record。獨立 reviewer 已重現；主代理依指定順序判定為 recoverable P2，不在本 slice 改 auth transaction。回復：釋放容量後重新 `lan pair`；可另撤銷 orphan device。
- Windows busy named pipe 的 probe thread 可在 OS connect 中等待到 pipe 可用；它不持有 server／TLS state，handler 在 1 秒內回 Busy。此為既有 probe 策略限制。
- Human：私有 CLI 全流程與可理解錯誤已驗證；GUI 與真實 LAN NOT_RUN。Agent：結構化 hello／API bytes bridge 與 status 取得已驗證；D client workflow 尚需後續驗收。Control：所有測試 home／socket 隔離、loopback，無現用 daemon／防火牆／發布操作。
- 下一位 owner：獨立 review 已 APPROVE；主代理執行最終共享檢查並依 brief 接續 D／E；build/test owner 可由上方 logs 重現。

```text
Agent Role: Implementer / Rust Systems Engineer (C server slice)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md
Assigned Task: r11-hub-titlebar-C-server; listener, hot reload, authenticated IPC bridge, lifecycle and isolated integration tests
Files Modified: src/net/server/mod.rs; tests/lan_server.rs; docs/team/r11-hub-titlebar/report-codex-C-server.md
Tests Executed: net::35 tests; lan_server12 tests; scoped rustfmt/diff; bounded Windows socket probes
Verification Results: PASS final Windows headless tests (exit0), fmt/diff and focused independent review APPROVE; NOT_RUN full default/other platforms/real LAN/GUI/hosted CI
Unresolved Issues: recoverable Busy-pair orphan per mandated sequence; OS busy-pipe probe limitation; main final gates pending
Handoff Notes: SOURCE_READY and TESTS_PASS; logs target/r11-codex/c-net-final.log and c-lan-server-final.log; no git mutation, live daemon restart, firewall or paid model calls
```
