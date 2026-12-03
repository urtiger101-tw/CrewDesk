# Display 顯示工作包

完成四項終端顯示修正。MSVC 1.96.1 可用，工作基準是隔離工作樹的 <code>36e532c</code>。全域記憶沒有這條渲染路徑的專屬偏好，採用專案的既有字型、DPI 與驗證規約。依 brief 由主代理執行整合檢查、獨立審查和 Windows GUI 驗收。

## 計畫與實作

先閱讀 <code>GridRow</code>、<code>PaneView</code> 和 AcmeUI 的字形目的矩形與 atlas 來源契約，再確認各使用路徑的保留行為。依序修正格線與字形配置、樣式空白、程序字形，執行聚焦測試，最後用同一組輸入比較最佳化後的熱路徑。接受目標是字形與格線一致、樣式及輸入語意維持、程序字形輸出等同。效能數字只以同機器、同編譯設定、交錯重複量測提出。

| 修正 | 修改前與修改後 | 驗證 |
|---|---|---|
| 多 Unicode scalar 佔用同一格 | 同一格的結合重音可能併入左右字串，單一寬格的 CJK 加變體選擇符也會落在左緣。以協定的格寬決定文字段與居中位置，共用列基線。 | <code>cells_with_multiple_scalars_keep_their_column_spans</code> 驗證窄格、寬格與續格。<code>standalone_clusters_center_on_their_grid_spans_at_fractional_scale</code> 驗證兩種字群在 125% DPI 的座標，及相鄰 ASCII 仍靠左。 |
| 字形跨格覆蓋 | 原本只有 pane 層級的裁切。字形筆畫現在服從同一組吸附到實體像素的欄界，左側裁切時同步移動 atlas 採樣位置。字型符號或 emoji 比單格寬時先等比縮小，避免心形少掉半邊，再裁掉殘餘越界。 | <code>adjacent_runs_keep_ink_within_their_snapped_columns</code> 走真字型，涵蓋 150% DPI 及不同底色相鄰的斜體。<code>clipping_glyph_edges_moves_the_atlas_source_only_on_the_left</code> 驗證 Alpha8 及 RGBA8、雙側及完全裁除。<code>overwide_heart_variations_fit_instead_of_losing_half_the_glyph</code> 驗證 Windows 上的 VS15 及 VS16。 |
| 帶樣式的空白 | 每個全空白文字段先前都會 shaping、檢查字形 atlas 並推送一筆空文字命令。現在只畫底色及底線。列基線度量在每個 pane 的第一個有墨文字段需要時才計算一次。 | <code>styled_spaces_keep_background_and_underline_without_submitting_text</code> 驗證相同位置的兩個裝飾矩形及零筆額外文字命令。 |
| 大量框線、區塊及點字 | 原本每個非空圖形分配零件向量，框線依碼位逐項掃描表。現在將非空零件直接寫入場景，以固定步幅取表。 | <code>box_table_indexes_each_codepoint_with_the_same_arms_as_the_text_table</code> 全表比對，既有測試檢查 100%–175% 的連接與接縫。兩組同樣輸入的最佳化基準輸出校驗值一致。 |

程式範圍在 <code>src/desktop_acme/grid.rs</code> 的 <code>row_runs</code>、<code>terminal.rs</code> 的 <code>draw_runs</code> 與列基線、<code>paint.rs</code> 的 <code>text_in_cells</code> 與 atlas 座標，以及 <code>terminal_glyphs.rs</code> 的 <code>draw</code> 與 <code>box_lines</code>。對應測試在原有檔案或原有測試模組。保留協定形狀、原字型選擇和畫面外層的選取、插入點及 IME 流程。裁切僅限制筆畫的水平欄範圍。

## 最佳化量測

Windows 11 22631、AMD Ryzen 9 3900X、Rust 1.96.1 MSVC、LLVM 22.1.2。測試實際的舊版與候選 <code>terminal_glyphs::draw</code>，以重用容量的命令容器擷取矩形和透明度。每案例先預熱，輪流交換舊版／候選版的順序，9 組各輸出 80 個 120×50 格、125% DPI 的畫面。校驗值取自同一幀所有順序固定的矩形與透明度。測試涵蓋 CPU 幾何及命令寫入，整窗、GPU 或輸入到像素延遲另由主代理驗收。

| 負載 | 修改前中位數 | 修改後中位數 | 差異 | 相同輸出校驗值 |
|---|---:|---:|---:|---|
| 常見 TUI 框線、區塊、點字 | 459.6 ns/格 | 123.2 ns/格 | −73.2% | <code>474bc8dab4c78b46</code> |
| 全部程序字形 | 332.4 ns/格 | 134.2 ns/格 | −59.6% | <code>b69eec65f7e92b87</code> |

<pre>
rustc +1.96.1-x86_64-pc-windows-msvc --edition 2024 -C opt-level=3 -C lto=yes -C codegen-units=1 -C strip=symbols target/display-bench/bench.rs -o target/display-bench/bench.exe
&amp; ./target/display-bench/bench.exe
common before [455.0, 456.1, 458.5, 459.1, 459.6, 462.8, 462.9, 463.2, 474.1]
common after  [121.6, 121.8, 122.1, 122.5, 123.2, 123.9, 124.0, 124.2, 124.5]
full before   [331.7, 331.8, 331.9, 331.9, 332.4, 333.1, 334.0, 334.3, 336.3]
full after    [133.5, 133.9, 134.0, 134.1, 134.2, 134.2, 134.5, 134.7, 134.9]
</pre>

本地實驗程式及兩版原始碼留在隔離工作樹的 <code>target/display-bench/</code>。

## 聚焦驗證

<pre>
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme::terminal:: -- --test-threads=1
test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 1947 filtered out; finished in 2.00s
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme::grid:: -- --test-threads=1
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 1964 filtered out; finished in 0.00s
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme::paint:: -- --test-threads=1
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 1961 filtered out; finished in 0.62s
</pre>

以上是先完成四組修改後的第一輪格式及聚焦檢查。主代理的 Windows 基準圖 <code>target/terminal-qa/before-details.png</code> 顯示 <code>L❤︎R</code> 及 <code>L❤️R</code> 的心形與後一格的 R 重疊。因此再加等比縮小及 Windows 真字體測試。第二輪 <code>paint</code> 測試 15 通過，0 失敗。同一個 125% DPI 的 MSVC Windows 量測中，16 px 字型在 12 實體像素寬的欄裡，VS15 從 19×15 px 限位成 12×9 px，VS16 從 20×18 px 限位成 9×8 px。兩個字形皆留在同一欄，保留 Alpha8 與 RGBA8 格式。重現資料在 <code>target/display-bench/heart.rs</code>。

<pre>
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme::paint:: -- --test-threads=1
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 1966 filtered out; finished in 1.38s
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme::terminal:: -- --test-threads=1
test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 1953 filtered out; finished in 3.41s
&amp; ./target/debug/deps/crew-9114cddbf45d8a38.exe desktop_acme::terminal:: --test-threads=1 --quiet
test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 1953 filtered out; finished in 3.42s
&amp; ./target/debug/deps/crew-9114cddbf45d8a38.exe desktop_acme::grid:: --test-threads=1 --quiet
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 1970 filtered out; finished in 0.00s
text VS15 natural advance 15.55 logical px; span 17..29 device px
baseline: bitmap 19x15 physical px, x 17..36, Alpha8
fitted: bitmap 12x9 physical px, x 17..29, Alpha8
emoji VS16 natural advance 21.97 logical px; span 17..29 device px
baseline: bitmap 20x18 physical px, x 20..40, Rgba8
fitted: bitmap 9x8 physical px, x 18..27, Rgba8
</pre>

環境探查 PASS。Windows 的預設 <code>cargo +1.96.1</code> 是 GNU，第一次依專案規則因桌面圖示資源拒絕而退出。重用已安裝的 1.96.1 MSVC 解決，沒有安裝或修改任何建置組態。第一輪字形表測試修正了 E0277 的測試比較型別。Windows 心形擬合時有 E0502，透過先取 DPI 純值解決。兩處均已重跑成功。

## 交接

<pre>
Agent Role: Implementer — Display
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 終端顯示、欄界及程序字形熱路徑
Files Modified: src/desktop_acme/{grid,paint,paint_tests,terminal,terminal_tests,terminal_glyphs,terminal_glyphs_tests}.rs; docs/team/terminal-display-latency/display.md
Tests Executed: Windows 1.96.1 MSVC 的 terminal、grid、paint 測試及最佳化幾何基準
Verification Results: PASS，terminal 28、grid 11、paint 15。程序字形兩個案例皆與基準輸出一致。
Unresolved Issues: 主代理持有實際 GUI、獨立審查及整合驗收。尚無全窗延遲量測。
Handoff Notes: GUI 比對兩種心形、寬字及結合重音、底線空白和框線接縫。對濃密結合文字，將多 scalar 格保持為單獨 shaping 段。固定格欄界優先於讓字型的外伸筆畫覆蓋鄰格。
</pre>
