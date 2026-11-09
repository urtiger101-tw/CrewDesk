# agy-r10 索引快取獨立審查

結論：**BLOCK**。本審查由未參與 agy 實作的 reviewer 執行；實際執行模型為 GPT-6.1 Terra（專案角色文件所列預設為 Sol xhigh），沒有宣稱切換模型。以下三項皆有實際失敗重現；修正後應針對相同情境重跑。沒有修改產品程式或執行 git。

## Findings

### HIGH — 不完整目錄遍歷被快取成完整，下一輪會丟棄 stale session

- 證據：`src/desktop_sessions.rs:586`、`:633-650` 將不完整 scan 的 `discovered_dirs` / `discovered_files` 一併寫入 listing，未檢查 `scan.partial`；`:511-521` 命中 listing 時卻令該 source 的 `partial=false`、`reason=None`。`crates/crewdesk-sessions/src/discovery.rs:330-339` 遇到深度限制會標記 incomplete。
- 重現：先在 depth 5 建立可見 session，完整掃描後將其移入新建的 depth 6 子目錄。第一輪如預期回報 partial，保留 2 筆並將其中 1 筆標為 stale；未再變更檔案，下一輪卻回報 complete，並移除該 stale session（剩 1 筆）。後續不再重新遍歷，除非已記錄的目錄 mtime 改變。拒絕/讀取失敗的子目錄同樣有此控制流程風險。
- 實際失敗測試：`target/agy-r10-review/repro/src/main.rs` 的 default 模式；`target/agy-r10-review/repro.log` 記錄 `first.partial=true first.rows=2 stale=1`、`second.partial=false second.rows=1`，最後 assertion 失敗、exit 101。核心 assertion：

```rust
let baseline = finish(&mut service);
assert_eq!(baseline.rows.len(), 2);
assert!(!baseline.partial);
fs::create_dir_all(&deep).unwrap();
fs::rename(&moved, deep.join(moved.file_name().unwrap())).unwrap();
let first = finish(&mut service);
let second = finish(&mut service);
assert!(first.partial);
assert!(second.partial, "incomplete traversal must not become complete"); // FAIL
```

- 修正方向：只有完整的 discovery 結果可作為完整 listing 快取；不完整結果須持續標示原因且允許後續重新探查，不能讓下一輪刪除未見的舊資料。

### HIGH — 快取目錄驗證繞過 tick deadline 與取消檢查

- 證據：`src/desktop_sessions.rs:364-382` 對每個快取目錄同步執行 `approved_local` / `metadata`，`:511` 在建立 scan 時就先做完；deadline / cancellation 直到 `:546-557` 才檢查。這不是單次 OS I/O 延遲：多次可分段的目錄檢查都在同一個不可讓出的迴圈裡。
- 實際失敗測試：4 個 root、每個 root 801 個目錄，先完成一次遍歷，再使用 `SystemClock` 執行一個 force refresh。在本機 Windows 上，單次 refresh **433.2646 ms**，超過 `TICK_MS=250`，執行後仍為 scanning；assertion 失敗、exit 101。`target/agy-r10-review/latency.log` 與 scratch harness `latency` 模式有完整結果。時間是此機一次量測，並非跨機效能保證；一般合作式 deadline 也無法保證個別 OS I/O 延遲。

```rust
let start = std::time::Instant::now();
let next = service.refresh(RefreshRequest { force: true, privacy: false },
                           &clock, &NeverCancel);
let elapsed = start.elapsed();
assert!(elapsed.as_millis() < 250, "cache validation exceeded tick"); // FAIL: 433 ms
```

- 修正方向：將快取目錄驗證本身納入可續跑的 deadline / cancellation budget，而不是在第一個檢查之前處理完整清單。原本由 per-tick 轉成 per-file 的讀取額度使工作量也不再受原累計 bytes cap 限制；是否造成額外的實際超時尚未另外量測，不以推論冒充實測。

### MEDIUM — listing 檔案路徑快取無上限

- 證據：`src/desktop_sessions.rs:591-597` 不斷累加每頁候選路徑，`:641-646` 整批存入 listing；`crates/crewdesk-sessions/src/discovery.rs:400-405` 在 overflow 時重新遍歷並繼續輸出新頁。`MAX_CACHED_FILES=4096` 僅限制解析結果 `self.files`（`src/desktop_sessions.rs:749-751`），不限制 `discovered_files` / `CachedListing.files`。每次命中另複製完整路徑向量（`:381`）。
- 實際失敗測試：在單一 root 建立 4,097 個空白候選檔，遍歷完成後的 listing 含 **4,097** 個路徑、`partial=false`，超過既有解析快取 4,096 上限；assertion 失敗、exit 101。`target/agy-r10-review/bound.log` 與 harness `bound` 模式保留完整結果。4,096 是比較既有 cache cap 的測試值；程式碼本身對 listing 沒有任何固定上限，可隨目錄候選數持續成長。此測試在 `target/` 的原碼副本末尾只追加讀取長度的 inspection seam，未改動正式原始碼或處理邏輯。

```rust
for i in 0..4097 {
    fs::write(root.join(format!("entry-{i:05}.txt")), b"").unwrap();
}
let result = finish(&mut service);
assert!(!result.partial);
assert!(service.review_listing_len() <= 4096); // FAIL: 4097
```

- 修正方向：明確設置 listing 的數量／記憶體上限，超過時安全退回可續跑的遍歷，不可靜默宣稱完整或丟棄 session。

## 前項 F1 / F2 處置

| 項目 | 獨立驗證結果 |
|---|---|
| F1：未變檔案不重新 parse | PASS：獨立真實 store 測量中 idle parse 0；既有 focused tests 通過。 |
| F1：原位 append | PASS：合成 fixture 對現存檔 append 一筆不合法 JSON，root mtime 不變，而下一輪出現 parse partial，證實重新讀取；詳 `mutations.log`。 |
| F2：nested 新增 | PASS：在既有子目錄新增檔案，父 root mtime 不變，下一輪 1→2 筆；詳 `mutations.log`。 |
| F2：刪檔與移除 root | PASS（行為有區別）：完整 traversal 下刪檔後 2→1；root 消失則保留既有 row 為 stale、source partial，屬現有設計而非立即刪除。快取清理由 `src/desktop_sessions.rs:635-650` 核對。 |
| F2：完整性 / 上限 / deadline | FAIL：見上述三項。 |

補充：`discovery.rs:273-278` 的目錄 metadata / modified 讀取失敗時不會收錄該目錄，但仍可能完成遍歷；若能構造「read_dir 成功但 metadata 失敗」的實際環境，需要另外驗證是否造成未失效的 listing。目前是靜態風險，未計入上述已確認 finding。

## 驗證及界限

- 已清除繼承的 `CREW*` 變數；合成測試只使用 `D:\CrewDesk\target\agy-r10-review\fixture`，socket 明確隔離為 `crewdesk-review-index-cache.sock`。未對正式 daemon 發命令或按鍵，未重啟應用。
- Gate（獨立 `D:\CrewDesk-review-target`）：`cargo +1.96.1 fmt --all --check` PASS；`cargo +1.96.1 clippy --locked --workspace --all-targets --target-dir D:\CrewDesk-review-target -- -D warnings` PASS；`cargo +1.96.1 test --locked --lib desktop_sessions::tests --target-dir D:\CrewDesk-review-target` PASS（27 passed、1 ignored）；`cargo +1.96.1 test --locked -p crewdesk-sessions --target-dir D:\CrewDesk-review-target` PASS（16+2+3+11 passed）。紀錄在 `target/agy-r10-review/`。本審查未自行執行 full workspace test。
- 獨立真實 store 量測：只讀執行 ignored `desktop_sessions::tests::real_store_baseline_measurement`，initial 7.730389 s、322 parses；idle 156.4418 ms、0 parses，exit 0。這只證實本次變更後的一次量測；變更前 5,588 ms / 183 parses 沒有獨立重建與重測，因此不確認改善倍數。詳細原始日誌在 ignored target，可能含本機路徑，不複製到此報告。
- Read-only 靜態檢查：該 ignored test 只建立 service、refresh 與輸出結果；session 文件以讀取路徑處理，SQLite 為 `SQLITE_OPEN_READ_ONLY` 且發現 `-wal` 即拒絕（`crates/crewdesk-sessions/src/sqlite.rs:73-84`）。本輪測試未使用 resume / agent 啟動。不等於對所有 OS / SQLite 組合做了寫入追蹤。
- 測試 seam：`PARSE_CALLS`、`ENUM_CALLS` 與 `set_mtime` 位於 `cfg(test)`，非 test 的 `note_enumeration()` 為空函式；未執行 release binary 證明。
- 工作樹中相關檔案在檢查開始／結束 SHA-256 一致：`desktop_sessions.rs` `3e8554721808e425548df0eee0ec258aa3e0fdc5405de623f3d1e789c738510d`；`discovery.rs` `54f293719617c4522ef92b72778076659b3625b5c169d7adc0998b09f59a1615`；`lib.rs` `5072a1eca6704058503a794c62de779ea3bc6d38067fcc8e5b02662e4db64341`。`Cargo.toml`、`Cargo.lock` 的前後 hash 亦一致。

## Odin 呼叫紀錄

- `project_analysis(crewdesk)`：已辨識 Rust 工作區；結構分析本身不證明 build。
- `find_symbol(src/desktop_sessions.rs, valid_cached_listing)`：找到 `impl SessionService/valid_cached_listing`，LSP 位置 364 行。
- `find_referencing_symbols` 第一次以 `SessionService/valid_cached_listing` 查詢得到 BACKEND_ERROR（未找到）；改用 `impl SessionService/valid_cached_listing` 成功，找到 `refresh` 於 511 行的呼叫。
- `call_hierarchy` incoming（364 行 symbol）：找到 `refresh` 於 511 行呼叫；Odin 未宣稱索引完整。
- `get_diagnostics_for_file` 三個 scope 檔案：current、0 errors、0 warnings；分別 4 / 2 / 2 個 inactive-code hints。LSP 診斷不能取代上方 gate。

## 判定

BLOCK

Agent Role: Independent Reviewer
Instruction File: D:\CrewDesk\agents\reviewer\AGENTS.md
Assigned Task: agy-r10-index-cache F1/F2 independent read-only review
Files Modified: docs\team\agy-r10-index-cache\review-codex-1.md；僅 ignored target 下建立測試 harness、fixture 與日誌
Tests Executed: fmt、clippy、desktop_sessions、crewdesk-sessions、ignored real-store measurement、3 個失敗重現與 mutation fixture
Verification Results: gates PASS；3 項缺陷重現 FAIL；驗證後 source hashes 與開始相同
Unresolved Issues: 3 confirmed findings；變更前基準與 full workspace suite 未獨立重測
Handoff Notes: BLOCK；交由 implementer 修正後重測
