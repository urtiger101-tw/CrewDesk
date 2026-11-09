# T2 clipboard slice

- task_id: T2-clipboard; revision: 1; actor_instance: t2_clipboard; recipient: root / reviewer。
- base/head SHA: `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`；共享 dirty worktree，無 git mutation。
- write scope: `src/clipboard.rs`、本報告、`evidence/t2-clipboard-*`；`target/round9-t2-*` 僅隔離 scratch。
- dependencies: T1 APPROVE；root 擁有 app.rs/host.rs GUI 整合、引號及 notices；reviewer 獨立審查。budget: 只做本 slice，不新增模型、費用、dependency。

## 計畫與驗收
1. 保留 `read_image` / `image_available`，新增 `paste_available` / `read_paths`；CF_HDROP 檔案優先，不改既有 CLI 行為。
2. 以 GlobalSize/GlobalLock bounded native copy 讀取 CF_HDROP、PNG、CF_DIBV5；DROPFILES Unicode/ANSI decode 僅在邊界驗證。
3. 明確讀取 DIBV5、包裝 BMP 後使用現有 Windows PowerShell/System.Drawing 轉 PNG；測試實際 decode 與圖素，不將格式 presence 當成功。
4. 聚焦 clipboard 測試、own-file rustfmt；清除繼承 CREW*。不碰 live clipboard；桌面 smoke ignored/manual，GUI matrix 與全域 gates 交 root。

## 實作與測試對應
- `paste_available` 查 CF_HDROP 或 `image_available`；後者明確查 CF_DIBV5、CF_DIB、CF_BITMAP 與 registered PNG。保留原 client.rs 的 image API 與 shortcut policy。
- `read_paths` 先讀 CF_HDROP，無檔案才將 `read_image` 的單一路徑轉 Vec；root 接引號、namespace display normalization、原 GridTarget 與 notice。
- `read_format` 共用 native HGLOBAL 邊界；用 GlobalSize 限制 slice、檢查 handle/lock、copy 後 unlock/close，不 free clipboard-owned memory。
- `decode_dropfiles` 驗證 20-byte DROPFILES header、pFiles offset 與 double NUL；Unicode 用 OsString::from_wide 保留 Windows 字元，ANSI 用系統 CP_ACP。`dropfiles_decodes_unicode_multiple_paths_and_ansi` 涵蓋中文/空格/UNC/多檔與 allocator trailing padding；`dropfiles_rejects_truncated_header_offsets_and_missing_terminator` 涵蓋邊界錯誤。
- `read_image` 明確 `GetClipboardData(CF_DIBV5)`，`dibv5_bitmap` 加 BMP file header；`save_windows_image` 將 BMP bytes 經 stdin 給原 Windows PowerShell/System.Drawing 轉 PNG，PNG 以 binary stdout 回 Rust 驗簽及寫原 path。script 固定、CREATE_NO_WINDOW，保留 `configure_child`。
- `dibv5_bitmap_rejects_invalid_headers_and_palette_bounds` 驗證 header/palette offset；`dibv5_decodes_to_png_with_correct_pixels_and_orientation` 實際執行 Windows 解碼器，對 top-down / bottom-up 32bpp BI_BITFIELDS 各存 PNG，再以 System.Drawing 讀回確認 2×2、上紅下綠圖素。測試不讀寫 desktop clipboard。
- 未加 dependencies、manifest、protocol、daemon changes；未操作 release target/processes；未做 git mutations。

## Exact commands / results
平台 Windows PowerShell；cwd `D:\CrewDesk`；toolchain pin `1.96.1`；Cargo.lock 未改。

初版聚焦命令（PASS exit 0；後續實際 native smoke 發現 GDI+ path 缺陷，修復證據見下節）：
```powershell
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item "Env:$($_.Name)" }
$env:CREWDESK_HOME='D:\CrewDesk\target\round9-t2-home'
$env:CREWDESK_SOCKET='crewdesk-round9-t2-clipboard-tests.sock'
$env:CREWDESK_TEST_PACKAGE_BIN='D:\CrewDesk\target\debug'
cargo +1.96.1 test --locked --lib clipboard::tests -- --nocapture
```
`evidence/t2-clipboard-tests.log`：5 passed / 0 failed / 1 ignored / 1003 filtered，1.26s；workspace sessions crate 此 filter 為 0 tests，不當成額外測試 PASS。

格式/差異檢查（各 exit 0）：
```powershell
rustfmt +1.96.1 --edition 2024 src/clipboard.rs
rustfmt +1.96.1 --edition 2024 --check src/clipboard.rs
git diff --check -- src/clipboard.rs
```
輸出：`evidence/t2-clipboard-fmt.log` 無錯誤；`evidence/t2-clipboard-diff-check.log` 僅 Git 既有 LF→CRLF 提示。

保留首次失敗與新假設：root 在 source 編寫中先遇 E0277（error conversion 寫在 Result 外），已修正；root 原紀錄 `evidence/t2-app-tests.log`。本 slice 第一輪 exit 101：socket fixture 未使用 `crewdesk-*.sock`；證據 `t2-clipboard-tests-first.log`。第二輪 exit 101：修正 socket 後出現 missing packaged CLI，證據 `t2-clipboard-tests-second.log`；檢查 brand.rs 與 ci_env_test.ps1 確認需 `CREWDESK_TEST_PACKAGE_BIN`，補已存在的 target/debug bin 後成功，未修改產品設定。

## Odin / 來源
Odin `list_projects` PASS，crewdesk 為唯讀、allow_write/shell/inspections/debug=false。`read_file` 確認初始 clipboard hash `a1a7821ff844bfce2fb1a9daf21f44ef79e2b2712bd49ff84899c51bb3d5bed0`；`project_analysis` 與 Rust LSP `get_symbols_overview` PASS，未將結構/LSP 當編譯證據。trace IDs：`a5fdd5b7-f8dc-40fe-92c7-81f3c0b0f18b`、`b7ee54a1-d1e6-456f-b0b8-afec015bfa56`、`b2846236-c441-445f-8bd5-67424f498b63`、`7bfcaf0d-9775-4031-a637-707dbafd1afc`。

Native format 定義依據：[DROPFILES](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/ns-shlobj_core-dropfiles) 的 offset/ANSI/Unicode/double NUL 與 [BITMAPV5HEADER](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-bitmapv5header)、[Bitmap Header Types](https://learn.microsoft.com/en-us/windows/win32/gdi/bitmap-header-types) 的 packed DIB/BMP layout；均於本輪查閱官方來源。

## Candidate / handoff
- frozen `src/clipboard.rs` SHA256: `3a069ea5d27b2180740eabbe01208058178c1b1a32d0d362fe0a99b39fbc6181`（取代初版 `4929f6a230048e0fb0e05b1b418d7d25acd8727c7f714189cff778b8d7bdf493`）。
- base/head/tested commit SHA: `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`，實際 candidate 含共享未提交更改，以 clipboard hash 標識本 slice。等待 root/reviewer findings 才再改 source。
- manual fixture `target/round9-t2-fixtures/set-dibv5.ps1` SHA256: `78b320ef1d7520a4d2e2787e04059135c65b7b9f4bd2047fdd6dec4f6fdd90d0`。執行會覆寫 clipboard，只供 root 的序列 GUI 時段：`powershell.exe -NoProfile -STA -File D:\CrewDesk\target\round9-t2-fixtures\set-dibv5.ps1`；僅提供 CF_DIBV5，上紅下綠 2×2，無 PNG supplied。本 slice 未執行此 fixture。
- Human: GUI matrix NOT_RUN（root 擁有）；Agent: 聚焦測試與格式 PASS，workspace fmt/clippy/full isolated suite NOT_RUN（root 接續）；Control: PASS（scope、live process、dependency、raw policy 邊界保持）。
- 獨立審查 NOT_RUN by author，交 root 指定的獨立 reviewer；遠端 CI N/A，無外部發布需求。Windows 以外平台 NOT_RUN；取消行為沿用現有同步外部 decoder，本 slice 無新增取消介面。

## 實際 V5 native smoke 缺陷修復（最新 candidate）
- root 的 `evidence/t2-v5-native-smoke.log`（保留未改）顯示 `read_image()` 使用 `brand::paths().clipboard` 的 `\\?\D:\...` 路徑時，GDI+ `$image.Save($file, PNG)` 拋出「不支援指定的路徑格式」。初版普通 `D:\` 測試未覆蓋實際 canonical namespace，此為已確認缺陷。
- 新回歸 `windows_decoder_saves_to_canonical_brand_clipboard_path` 直接使用 `brand::paths().clipboard`，保留 `\\?\` 前綴、中文子目錄與 >260 字元長路徑；先於未修產品上 RED exit 101，同樣 Save/path exception，紀錄 `evidence/t2-clipboard-canonical-red.log`。
- 修復只改 `save_windows_image`：System.Drawing 在 MemoryStream 編碼 PNG、從 binary stdout 返回；Rust 檢查 PNG signature 並以原 canonical path create_dir_all/write。不剝除 verbatim prefix、不改長路徑語義；同時修正 DIBV5 與 CF_BITMAP fallback 共用儲存邊界，API、其他 source 均不變。
- 在上列相同 isolated CREWDESK_HOME/SOCKET/TEST_PACKAGE_BIN 下執行 `cargo +1.96.1 test --locked --lib clipboard::tests -- --nocapture`，PASS exit 0，6 passed / 0 failed / 1 ignored，1.63s；`evidence/t2-clipboard-canonical-green.log`。原上下方向與 RGB pixel 讀回仍 PASS，新 canonical/long-path PNG signature 與 2×2 IHDR PASS。
- `rustfmt +1.96.1 --edition 2024 --check src/clipboard.rs` 與 `git diff --check -- src/clipboard.rs` 各 exit 0，紀錄 `evidence/t2-clipboard-canonical-fmt.log`、`evidence/t2-clipboard-canonical-diff-check.log`。
- 原 desktop smoke 由 root 重跑前屬 NOT_RUN for this candidate；本 actor 不操作 live clipboard。新 hash 已交 root / 同一 reviewer，只追此 actual finding，不新增 review chain。

## OWNER DECISION（未實作）
對已知 agent CLI 轉送 raw Ctrl+V 可讓其自行讀剪貼簿，但將依 agent/平台改變貼上行為。
本輪維持產生 PNG／貼檔案路徑；是否轉送 0x16 留 owner 決定。

```text
Agent Role: Implementer / team_rust_engineer (t2_clipboard)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/codex-round9/brief.md; ownership.md
Assigned Task: T2 CF_HDROP / CF_DIBV5 clipboard slice
Files Modified: src/clipboard.rs; docs/team/codex-round9/t2-clipboard-report.md; evidence/t2-clipboard-*; target/round9-t2-* scratch
Tests Executed: cargo +1.96.1 test --locked --lib clipboard::tests -- --nocapture; own-file rustfmt check; scoped diff check
Verification Results: PASS 6 tests / 1 ignored; canonical regression RED101 then GREEN0; own format/diff exit 0; GUI/workspace gates NOT_RUN by this actor
Unresolved Issues: Independent review / GUI source matrix / full gates owned by root; raw Ctrl+V OWNER DECISION
Handoff Notes: Source frozen at stated hash; next owner root / independent reviewer; no commit or external side effects
```
