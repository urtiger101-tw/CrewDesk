# Round 9 T1 — 幾何驗證與修復

任務：codex-round9/T1，revision 1；actor `/root/t1_geometry`（GPT-6.1 Sol xhigh）。
base/head：`286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`；共享 dirty worktree，不建立分支或工作樹。
所有權：`src/desktop_acme/geometry.rs`、本報告、`evidence/t1-*` 記錄；其他檔案保留。

## 計畫與驗收

1. 以目前 round8 原始碼重跑 round7 七窗格樹與既有有界 property，核對精確 `(138,35)` 固定點及 frame/grid 分離、grid/frame/area 包含。
2. 以實際 `Node::layout`、geometry 與 monotonic refit 規則執行有界搜尋；只有確認失敗才修改 production code，補實際反例回歸。
3. 執行 pinned Rust 1.96.1 的 fmt、clippy 與 desktop 聚焦測試，Cargo 前清除繼承的 `CREW*`。獨立審查交由 root 派定 reviewer，完整隔離 suite 由 root 最終執行。

限制：不碰 `target/release`、既有 release 程序、daemon/protocol、相依套件及 Git 狀態；本片段不需 GUI。使用 atw-verification-router、atw-verify-build-test、atw-verify-static；實際 Odin LSP 導覽與診斷可用。

## 初始證據

- `geometry.rs` 起始 SHA256：`32e3ad433988375b1d15a52c32bc3862681ffc6327866424b02257409af57beb`。
- `cargo +1.96.1 test --locked --lib desktop_acme::geometry::tests:: -- --nocapture`：exit 0，18 passed / 0 failed；sessions crate 選到 0 tests，不列額外覆蓋。完整輸出：`evidence/t1-baseline-tests.log`。
- Odin `project_analysis` 確認 `crewdesk` 根目錄 `D:\CrewDesk`；`find_symbol` 找到 lanes、snap_boxes 與兩個 round8 regression；`get_diagnostics_for_file` 為 current/verified、0 findings、`clean_build_proven=false`。

## 確認的失敗與最小修復

Round7 原樹已由 round8 修復：在 `(1472,759)`、cell `(10,18)`，從 `(138,35)`、`(160,50)`、`(80,24)` 各自 fresh-fit 後都收斂至 `(136,37)`，reserve `(5,2)`。plain 與 snap 的 frame/grid 分離及包含條件通過；此時 snap 使用可容納的 snapped candidate。這是目前 reserve 對應的新固定點，並非宣稱舊 `(138,35)` 不需 refit。

但既有 24 樹樣本漏掉另一個真實缺陷。初次 source harness 在 seed 88 找到 9-pane 樹的 plain frame overlap `16×18`，exit 1（`evidence/t1-search.log`）。縮成以下 7-pane 樹後仍失敗，全部 pane 尺寸為正；最小 pane 是 8 columns / 3 rows，並非零尺寸情況：

```text
V(0.51,
  H(0.33,V(0.80,p1,H(0.33,p2,p3)),p4),
  H(0.33,V(0.33,p5,p6),p7))
area=(810,788), cell=(10,18), settled viewport=(74,34)
p3 cells=(row14,col9,rows3,cols15), frame=[115,297,166,90]
p7 cells=(row18,col25,rows16,cols49), frame=[275,369,506,324]
frame overlap=6×18 pixels
```

最小 harness 的 compile exit 0、execute exit 1（`evidence/t1-minimal.log`）。原始 cell rectangles 的 rows、columns 都互不相交，但兩者 `above=1`，chrome 位移破壞了對角方向原本的垂直分離。舊 horizontal chain 又因原 row spans 不相交而省略這一對。

新增 `diagonally_separated_panes_do_not_overlap_after_chrome_offsets`，在未修 production code 時取得真實 Cargo RED：exit 101、0 passed / 1 failed，錯誤為上述 `6×18` frame overlap（`evidence/t1-regression-red.log`）。沒有放寬舊測試或改寫其期望。

Production 只修改 `geometry::lanes`，保留既有 helpers、reserve 與 both-axis fallback：

1. 先算原有 above longest chain。
2. 計算 left chain 時，只有「原 row spans 不相交，且下方 pane 的 above offset 嚴格較大」才省略 horizontal edge。其他原 column spans 分離的 pane 包含對角鄰居，都保留 left chain 的分離條件。

對有效、互不相交且正尺寸的 daemon cell rectangles，兩種情況涵蓋每一對 pane：若符合上述省略條件，`y_lower - (y_upper + height_upper) >= GAP`；否則原 columns 必定分離，left chain 使 `x_right - (x_left + width_left) >= GAP`。這補上 round8 分離論證的漏項。所需 left reserve 仍由同一份 lanes 的最大值計算，settled fit 因而包含新增位移。這是原始碼的分離論證與有界測試；沒有宣稱形式工具已證明全部輸入。極小 area 被 daemon minimum 強制撐大的情況不在 containment 保證內。

修改函式與測試：`lanes`、上述新增 regression；round8 其他 production code 與既有回歸保留。本次相對 round8 的 production diff 在 `evidence/t1-diff.log`。

## 有界 property 的實際範圍

- 既有 Cargo property：24 個固定 binary split trees，2–7 leaves，4 areas × 2 cell sizes × 2 snap settings，共 384 個 settled geometry outputs；確認 frame pair 分離、grid pair 分離、grid 容納於 frame、frame 容納於 area。grid extent 由未修改的 daemon rows/cols 計算。
- Source harness：固定 seed `0..2000`，2–10 leaves；ratio 集合 `{0.20,0.25,0.33,0.40,0.49,0.50,0.51,0.67,0.80}`；areas `(1472,759)`、`(1034,624)`、`(810,788)`、`(1240,700)`；cells `(10,18)`、`(8.4,18)`；fresh-fit 起點 `(80,24)`、`(160,50)`；plain/snap 兩模式。總計 **64,000 outputs PASS**，zero-dimension exclusions **0**，保留同樣五項 geometry 條件。
- Harness 內嵌當時 shipping `geometry.rs` production 區段，以及原始 `Node::minimum_size`、`Node::layout`、`next_viewport` 函式內容；DTO/type scaffolding 僅替代無關相依。它不是手寫替代 layout policy，也不是完整 GUI 或 daemon 執行。範圍限 geometry outputs，未驗證實際繪圖、點擊或使用者操作。
- 起始 snapshot：`target/round9-t1-search.rs`；最小反例：`target/round9-t1-minimal.rs`；候選：`target/round9-t1-search-candidate.rs`。均為 root 額外授權的 ignored scratch，沒有碰 `target/release`。

## 可重現命令與結果

所有命令 cwd 均為 `D:\CrewDesk`。Cargo shell 開始時先執行以下共同前綴，繼承的 `CREW*` 在該 shell 後續 Cargo 命令中維持清空；未列印其值：

```powershell
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item "Env:$($_.Name)" }
```

每個 Cargo 命令的 stdout/stderr 以 `2>&1 | Tee-Object -FilePath <log>` 保存；隨後保存 `$LASTEXITCODE`、附加 `exit_code=<code>` 並以相同 code 結束 shell。

| 命令 | 結果 | 完整輸出 |
|---|---|---|
| `cargo +1.96.1 test --locked --lib desktop_acme::geometry::tests:: -- --nocapture`（起始碼） | PASS，exit 0，18 passed / 0 failed | `evidence/t1-baseline-tests.log` |
| `cargo +1.96.1 test --locked --lib diagonally_separated_panes_do_not_overlap_after_chrome_offsets -- --nocapture`（修前新測試） | 預期 RED，exit 101，0 passed / 1 failed；實際 frame overlap 6×18 | `evidence/t1-regression-red.log` |
| `cargo +1.96.1 test --locked --lib desktop_acme::geometry::tests:: -- --nocapture`（候選） | PASS，exit 0，19 passed / 0 failed | `evidence/t1-regression-green.log` |
| `cargo +1.96.1 fmt --all --check` | PASS，exit 0，無 formatter findings | `evidence/t1-fmt.log` |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS，exit 0；`Finished dev profile`，23.45s | `evidence/t1-clippy.log` |
| `cargo +1.96.1 test --locked --lib desktop_acme -- --nocapture` | PASS，exit 0，160 passed / 0 failed / 0 ignored，2.02s | `evidence/t1-desktop-tests.log` |
| `rustc +1.96.1 --edition=2024 -O -Awarnings -o target/round9-t1-search.exe target/round9-t1-search.rs`，再執行該 exe | compile exit 0，execute exit 1；找到真實 9-pane failure | `evidence/t1-search.log` |
| `rustc +1.96.1 --edition=2024 -O -Awarnings -o target/round9-t1-minimal.exe target/round9-t1-minimal.rs`，再執行該 exe | compile exit 0，execute exit 1；最小 7-pane failure | `evidence/t1-minimal.log` |
| `rustc +1.96.1 --edition=2024 -O -Awarnings -o target/round9-t1-search-candidate.exe target/round9-t1-search-candidate.rs`，再執行該 exe | PASS，compile / execute exit 0；`PASS checked=64000 skipped_zero_dimensions=0` | `evidence/t1-search-candidate.log` |
| `git diff --check -- src/desktop_acme/geometry.rs` | PASS，exit 0；只顯示既有 LF→CRLF 提示 | 本輪工具輸出 |

測試命令另外選到 sessions crate 的 0 tests，不把該空集合列為測試覆蓋。沒有執行完整 `cargo test`。

實際環境：Windows NT `10.0.19045.0`、`x86_64-pc-windows-msvc`；`rustc 1.96.1 (31fca3adb 2026-06-26)`、LLVM `22.1.2`；`cargo 1.96.1 (356927216 2026-06-26)`。保持 pinned 版本與 lockfile。

## Odin 與候選識別

實際執行的 read-only Odin calls：`list_projects`、`initial_instructions`、`project_analysis`、`find_symbol`（geometry lanes/snap_boxes/regressions）、兩次 `get_diagnostics_for_file`。起始與候選皆為 current、version_verified、0 findings；候選 version 2、`clean_build_proven=false`。沒有 Odin 寫入、後端重啟或設定修改。

| Artifact | SHA256 |
|---|---|
| 起始 geometry.rs | `32e3ad433988375b1d15a52c32bc3862681ffc6327866424b02257409af57beb` |
| 候選 geometry.rs | `f656a88438828853b0a2919a52667e481e7c7fa8e358b874ee7ef1f1dd440710` |
| layout.rs（harness來源） | `9d735e3dfc7d5e4d7f3c2380fb90e46c80dbed09fd9be25b8fa7f3d9f07b50f5` |
| app.rs（harness來源） | `590bc1b41a2e2ad8b8d6018be6e59608c7af7dd8dff8acd476ffbcc45172ba68` |
| Cargo.lock | `0550c4a3cf2523c08dd3aa9e716e3603c6c730d2cfe521693648ff110c513cd1` |
| 候選 source harness | `eb1a75a818628e66ef83905ee1f2ef12fd01e3d3313ca33924f1a0f3ea07532b` |

其餘 source、manifest、scratch 與 evidence hashes：`evidence/t1-hashes.log`。base/head commit 相同，工作區包含既有未提交變更，所以以 geometry content hash 識別本候選。

## 交接與未執行範圍

- Human：幾何回歸與 containment 的 headless 證據 PASS；本 slice 的實際 GUI/PTY、點擊路由及使用者驗收 NOT_RUN（brief 不要求本 slice GUI）。
- Agent：非空 Cargo suites、fmt/clippy、已界定 source property PASS。Formal tool verification N/A（本次未使用形式工具）；遠端 CI NOT_RUN。
- Control：PASS，修改只在指派範圍；沒有 Git mutation、release build、停止既有程序、daemon/protocol/dependency 修改或外部 side effects。
- 獨立審查：root 指定 `/root/reviewer`（GPT-6.1 Terra xhigh），在 [review-t1.md](review-t1.md) 對相同候選 hash 給出 **APPROVE**。Reviewer 獨立重現 baseline seed 88 failure，候選 source harness 的 64,000 outputs PASS，未發現 reviewed scope 內的剩餘確認缺陷。Reviewer 的額外 Cargo attempt 在編譯期間依 lead 指示取消，未產生 test result（NOT_RUN）；不以作者測試冒充獨立 Cargo 結果。
- 完整隔離 suite：NOT_RUN，由 root 在最終候選透過 `docs/team/codex-round9/ci_env_test.ps1` 執行。
- 下一 owner：root 已收到獨立 APPROVE，負責接受、整合及最終 full isolated suite。來源維持凍結，本次審查沒有要求後續修復。

```text
Agent Role: Implementer / T1 Rust geometry owner, /root/t1_geometry
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/codex-round9/brief.md
Assigned Task: codex-round9/T1 revision 1; replay round7 and bounded separation property; fix confirmed failures
Files Modified: src/desktop_acme/geometry.rs; docs/team/codex-round9/t1-report.md; evidence/t1-*.log; authorized ignored target/round9-t1-* scratch
Tests Executed: Rust 1.96.1 fmt/clippy; 18 baseline geometry, RED 1 regression, GREEN 19 geometry, 160 desktop tests; 64,000 bounded source-harness outputs
Verification Results: local gates PASS; real pre-fix failure preserved; candidate geometry SHA256 f656a88438828853b0a2919a52667e481e7c7fa8e358b874ee7ef1f1dd440710; independent review APPROVE in review-t1.md
Unresolved Issues: full isolated suite, GUI/PTY and remote CI NOT_RUN; no known remaining failure within declared geometry scope
Handoff Notes: next owner root; independent reviewer /root/reviewer approved; base/head 286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9; no git mutations or external side effects
```
