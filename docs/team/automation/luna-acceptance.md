# Luna Decision 驗收紀錄

日期：2026-11-07。基準：`afb55d41c2c05d34f54dade4183ad058d073d2c8`。Windows 原生 PowerShell 7、Rust/Cargo 1.96.1、Node 24.20.0。實作與驗證在獨立工作樹進行，使用既有 lockfile，未新增 Cargo 依賴。

## 完成行為

- `decision route/skills/retrieve/recall/remember/compress` 皆有純 Rust 本機規則、JSON 輸入與相同形狀的輸出。候選由呼叫端提供。
- `local` 預設不啟動 adapter；`auto` 在未設定、未安裝、非零退出、逾時、格式錯誤或候選外結果時退回規則並回報原因；`luna` 嚴格回報失敗。輸入錯誤在所有模式皆失敗。
- 排程器的 `router.luna` 使用既有候選模型及價格，備援保持最低成本選擇；任務狀態保存模型、effort、來源與備援原因。原外部 router 的失敗語意、工作預算與 `--execute` 保留。
- 記憶 save/update/skip 與上下文壓縮皆為建議；不寫記憶庫、不改輸入檔。Bridge 使用明確指定的 core 套件、記憶內候選與關閉的 ledger，不讀 core 設定檔。

## 已執行檢查

所有下列命令退出碼皆為 `0`。Cargo 命令使用 `+1.96.1`；測試在既有 `scripts/crewdesk_guarded_checks.ps1` 與 `-PackageBin` 下執行，保護原 Crew daemon。

| 檢查 | 結果 | 本機證據 |
|---|---|---|
| `cargo test --locked --no-default-features --lib automation:: -- --test-threads=2` | PASS，51 tests，0 failed/ignored | `target/verification/luna/acceptance/command-2.stdout.log` |
| `cargo test --locked --no-default-features --test luna_decision` | PASS，2 tests；六種 CLI 範例、stdin、status、auto/strict | `target/verification/luna/acceptance/command-3.stdout.log` |
| `node scripts/luna-core-bridge.test.mjs <CORE_ROOT>` | PASS，9 tests，0 skipped；實際 Node 子程序、無 key auto 失敗、記憶排序、副作用檢查 | `target/verification/luna/gates/command-2.stdout.log` |
| 實際 core 離線結果 → CrewDesk 外部 adapter 驗證 | PASS，六種 kind 全部接受，無 fallback error，calls=0 | `target/verification/luna/acceptance/command-4.stdout.log` |
| `cargo check --locked --workspace --all-targets`（含預設 desktop） | PASS | `target/verification/luna/acceptance/command-5.stderr.log` |
| `cargo clippy --locked --workspace --all-targets`（含預設 desktop） | PASS，無警告 | `target/verification/luna/acceptance/command-6.stderr.log` |
| `cargo fmt --all -- --check` | PASS | `target/verification/luna/acceptance/receipt.json` |
| CLI/相容拒絕守衛 build（無 desktop） | PASS | `target/verification/luna/cli-build/receipt.json` |
| `cargo test --locked --workspace --all-targets -- --test-threads=1`（含預設 desktop） | PASS，最終修正後 22 test binaries、868 passed、0 failed、5 ignored | `target/verification/luna/acceptance/command-7.stdout.log` |

完整套件保留原先的 5 個 ignored 測試，未將其列為執行通過。Rust 與 JavaScript 的獨立審查均 APPROVED，已發現的問題全部完成修復與限定複核。

Guardian 的每批 `receipt.json` 保留前後觀察與退出碼；原 Crew daemon 的 PID、啟動時間與執行檔身分均保持一致。原始輸出位於忽略的 `target/verification/luna/`，未提交使用者資料或全域帳戶設定。

## 修復與獨立審查

Sol xhigh 撰寫決策模組與 bridge；主代理處理 CLI/排程器與整合；p6 sigma 撰寫使用手冊。Terra xhigh 分別進行不重疊的 Rust 與 JavaScript 審查。

JavaScript 審查發現 bridge 忽略呼叫端記憶分數；已修正並加入原重現案例，獨立限定複核確認解決。整合另修正 core 自己的排序備援可能改變最低成本候選：改由 Rust 統一處理 auto fallback。

Rust 審查發現疑似秘密可能從 adapter 的結果或任意理由/錯誤欄位回傳，以及檢索/摘要可能低報 token 數。修正為在 adapter 呼叫前攔下疑似秘密（auto 安全 skip，luna 明確拒絕），並檢查 token 數不得低於本機估計，保留預算與壓縮總數檢查。新增回歸覆蓋 text/reasons/error 洩漏、嚴格/備援模式及 token 低報；限定靜態複核確認解決。

最初程序測試缺少既有打包 CLI fixture；補齊 build 與 `-PackageBin` 後通過。新增 PowerShell effort 測試先暴露測試命令的 argv 接法錯誤，修正測試 fixture 後通過。CLI 測試改用有效的私人命名空間，符合共用啟動驗證。這些失敗記錄仍保留於先前批次，未當作通過證據。

完整套件首次以 `--test-threads=2` 執行時，library 796 passed / 4 ignored；既有 `tests/pane_host_lost.rs:90` 的目錄命名僅使用程序 ID 加系統時間，兩個平行 fixture 在同一 Windows 時鐘刻度發生 `AlreadyExists`。此為未修改的測試 fixture；後續改用 `--test-threads=1` 完整重跑，原始失敗留在 `target/verification/luna/full-tests/`。不將平行套件宣稱為 PASS。

## 三項驗收與未執行範圍

- Human：CLI 實際程序、說明與六種可執行範例 PASS；真人 GUI 操作 N/A（本次為前景決策層）。
- Agent：六種結構化入口、實際 core 合約與排程備援 PASS。
- Control：預設離線、候選驗證、建議不自行套用、原有模型成本/執行授權與 daemon 保護 PASS。
- Live Luna API、API 帳單與真實付費模型：NOT_RUN。
- Hosted CI：NOT_RUN，既有 workflow 要求另外授權 hosted minutes；本次未啟用。
- Linux 執行、原生 GUI/IME 驗收、安裝/部署/服務重啟：NOT_RUN；本次未改 UI 或安裝環境。

使用者已授權 commit、push，並明確確認合併到現有 `main`。PR 與最終 merge 狀態以 GitHub 實際結果及交付訊息為準。
