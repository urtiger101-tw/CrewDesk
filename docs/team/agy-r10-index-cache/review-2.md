# agy-r10 索引快取第二輪獨立審查（review-2）

審查對象：工作樹未提交 diff（`crates/crewdesk-sessions/src/discovery.rs`、`crates/crewdesk-sessions/src/lib.rs`、`src/desktop_sessions.rs`）。審查者未參與實作；未修改任何原始碼，未執行 git 寫入指令。清除所有 `CREW*` / `CREWDESK*` / `TMUXLIKE*` 環境變數；cargo 一律 `--target-dir D:\CrewDesk-review-target`（scratch harness 用其 `r2` 子目錄）。

結論：三項原 finding 皆已修復並重現確認；另有 1 項 MEDIUM（修復 1 的副作用使 F2 於真實 store 失效）與 1 項 LOW。無 CRITICAL / HIGH。

## 原 finding 複核

### 1（原 HIGH）不完整遍歷被快取成完整 —— 已修復
- 修復：`src/desktop_sessions.rs:697-718` 只在 `!scan.partial` 且 `!scan.uncacheable` 時存入 listing；`reused` listing 在 `scan.partial` 時丟棄。`discovery.rs` 的 `into_visited_dirs()`（約 444-447 行）在任一已走目錄無法記錄 mtime、或超過 `MAX_VISITED_DIRS=4096` 時回 `None`，使 `uncacheable=true`。
- 重現：新測試 `partial_walk_is_never_cached_as_complete` 通過（深度 7 目錄 → `listings` 為空、下一輪再次列舉、仍 partial）。靜態核對 `discovery.rs:338-344`：深度限制設 `incomplete`，最終頁 `completeness=Partial`（421-425），`desktop_sessions.rs:633-636` 設 `scan.partial`。
- 溢出續傳：`discovery.rs:405-410` 將 `visited_dirs`、`visited_set`、`dirs_untracked`、`incomplete` 帶入新 cursor；`record_dir` 以 `visited_set` 去重，保留最早（較保守）的 mtime。Budget 診斷在 `has_more` 時雖被略過，但 `incomplete` 已跨 cursor 保留，最終頁仍為 Partial，故不會漏標。
- mtime 取得在 `read_dir` 成功之後、列舉之前，故列舉期間的變動會使下一次驗證判為 Changed（保守方向）。

### 2（原 HIGH）快取目錄驗證繞過 deadline —— 已修復
- 修復：驗證改為 `ListingCheck`（`desktop_sessions.rs:~340-395`，`check_listing`）每步最多 `CHECK_CHUNK=32` 個目錄，每個目錄後檢查 `clock.now_ms() >= deadline`；`Pending` 則 `continue` 並於下一 tick 續跑。主迴圈在選 source 之前先檢查 deadline 與 cancel（585-591）。
- 重現（scratch `h lat`，4 root × 801 目錄、`SystemClock`、force refresh）：`calls=2 max_call_ms=250 total_ms=419 scanning=false`。原失敗為單次 433 ms；現在單次呼叫被限在約 250 ms（= TICK_MS），工作分兩 tick 完成。
- 單一 `metadata` 呼叫（含 `approved_local`）變慢仍可超出 deadline，但每個目錄後都會檢查，且程式註解已聲明為合作式 deadline；不另列 finding。進度保證：即使 clock 已過 deadline，`check_listing` 也先驗證一個目錄再檢查，故不會停滯。
- 取消於驗證途中：listing 於掃描開始時自 `self.listings` 移除並由 `scan.checking` 持有；取消只中斷迴圈，`scanning` 維持 true，下一次 refresh 續跑同一世代。重現（scratch `h cancel`）：取消後 `scanning=true listings=0`；之後在快取目錄 `d150` 新增檔案，續跑時驗證判 Changed、重新列舉（`enums_delta=1`）並找到新檔（rows 1→2），完成後 `listings=1`；下一世代 `enums_delta=0`、`partial=false`。取消世代的 `partial=true` 來自 `record(Cancelled)`，為既有語意。
- 索引對齊：`scans` 由 `config.roots.iter().enumerate()` 逐 root 恰好 push 一筆（544-571），`config` 全檔只讀（grep 僅 544、608、810 三處引用），故 Changed 分支 `config.roots[index]`（608）與 `scans[index]` 對齊。
- `done`（679-681）：`cursor.is_none() && pending.is_empty() && checking.is_none()`。驗證中 `checking=Some` 不會誤判完成；Unchanged 後 `pending` 由 listing.files 填入；listing 無檔案時立即 done，正確。

### 3（原 MEDIUM）listing 檔案路徑無上限 —— 已修復
- 修復：`MAX_LISTING_FILES = MAX_CACHED_FILES (4096)`；超過即 `uncacheable=true` 並釋放 `discovered_files`（`desktop_sessions.rs:643-651`）。每個 listing 最多 4096 路徑、最多 `MAX_ROOTS` 個 listing，總量有界。
- 重現：`listing_over_the_bound_is_not_cached`（4097 檔）通過：走完、`listings` 為空。恰 4096 檔仍可快取（判斷式為 `>`）。

## 新 finding

### MEDIUM —— 以 `scan.partial` 判斷是否可快取，使 F2 在含任何檔案層級診斷的 source 上完全失效
- 證據：`desktop_sessions.rs:700-713` 以 `scan.partial` 為條件；而 `report()`（782-786）與 `reuse()`（845-847）會因單一檔案的 Malformed / Unsupported / Oversized / Budget / Stale 等診斷把 `scan.partial` 設為 true。檔案層級診斷與「目錄遍歷是否完整」是兩件事；遍歷是否完整只由 cursor 的最終頁決定。
- 重現一（scratch `h diag`）：3 個正常 session + 1 個內容為 `{bad json` 的 jsonl。結果 `listings=0`，第二輪 `enums_delta=1`（每次輪詢整棵重新列舉）；對照組只含正常檔案：`listings=1 enums_delta=0`。
- 重現二（真實 store，唯讀的 ignored `real_store_baseline_measurement`）：三個 source 皆 partial（Claude=Budget、Codex=Budget、OpenCode=Unsupported），`AFTER INITIAL: files=1248, listings=0`；IDLE 為 3.0021 s、parses=0、rows=28。（Codex 第一輪量得 idle 156 ms，當時 store 與程式碼狀態不同，兩次不可直接比較；但 `listings=0` 表示 idle 輪詢每次都完整列舉。）
- 影響：F1（idle 零 parse）仍成立；F2 的「idle 零列舉」承諾在真實 store 上不成立。非正確性缺陷，不會丟資料；是修復 1 時過度保守造成的效能退步。
- 建議：另記一個「遍歷是否完整」旗標（取自 cursor 最終頁 `Completeness` 與診斷，不含 `report()`/`reuse()` 的檔案診斷），僅以此決定快取；檔案層級診斷由 F1 的 `CachedFile.diagnostics` 重放即可。屬後續改進，不阻擋本次。

### LOW —— 新增的 deadline 後重排隊可能對「單檔解析本身超過 TICK_MS」的檔案反覆重解析
- 證據：`desktop_sessions.rs:672-677`：parser 實際執行、事後已過 deadline、且結果未進 `self.files` 時，`pending.push_front(path)`。`full_tick` 為真且 `len > MAX_BYTES` 之外的 Budget 診斷不可快取（`cacheable`，1155-1166）。
- 影響：只有在單一檔案解析確實逾 250 ms 且結果不可快取時，該 source 才會每個 tick 重做同一檔案而無法收斂；一般因前面檔案耗掉 tick 而造成的重排隊，在下個 tick 從整份預算開始會收斂。未能在本機構造出此情境，僅靜態推論，標為 LOW、未重現。

## 其他檢查項
- 驗證迴圈停在 tick deadline：是（見上，實測 max 250 ms）。
- F1/F2 idle：`unchanged_tree_causes_zero_parses` 通過（零 parse、零列舉）；`changed_file_is_reparsed`、`new_file_is_discovered`、`deleted_file_is_removed`、`changed_directory_mtime_triggers_re_enumeration` 皆通過。新路徑（`reuse` 的 entries 重放、`reused` 還原）未造成 F1 的 parse 退步；退步僅限上述 MEDIUM 的列舉層。
- `reuse()` 改存完整 `Entry`（`#[derive(Clone)]`，`lib.rs:78`）：快取最多 4096 檔，記憶體有界；遺失 owner 時改走 `apply_entries` 重放，邏輯正確。

## 驗證結果
| 指令 | exit | 結果 |
|---|---|---|
| `cargo +1.96.1 test --locked --lib desktop_sessions --target-dir D:\CrewDesk-review-target` | 0 | 30 passed、0 failed、1 ignored（`real_store_baseline_measurement`） |
| `cargo +1.96.1 test --locked -p crewdesk-sessions --target-dir D:\CrewDesk-review-target` | 0 | 16 + 2 + 3 + 11 = 32 passed、0 failed |
| 唯讀 ignored `real_store_baseline_measurement` | 0 | initial 11.71 s / 332 parses；idle 3.00 s / 0 parses；listings=0 |
| scratch harness `D:\CrewDesk\target\agy-r10-review2\h`（`diag`/`cancel`/`lat`） | 0 | 結果如上 |

Scratch 只位於 `target\agy-r10-review2`；原始碼為複本（僅移除 `cfg(test)` 以暴露列舉計數與 `listings_len`），不影響正式碼。

## 未能執行 / 限制
- 未執行 fmt / clippy / 全 workspace test（任務只要求兩組 test）。
- 未能製造「單次 `metadata` 呼叫極慢」的情境，單點 I/O 超時僅靜態判斷。
- 單檔解析超過 250 ms 的重排隊情境未重現。
- 真實 store 的 3.0 s 為一次量測，store 內容與前次審查不同，不作跨輪比較。
- 工作樹原有的未追蹤檔案與 `scripts/` 非本次範圍，未檢視。

## 判定
APPROVE
