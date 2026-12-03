# 終端擷取與更新

## 結果

Capture 交付三項變更。無可見變更的更新略過整張 grid 的擷取，ACK 後的 patch 直接重用已計算的 JSON 位元組數，伺服器依接收端的暫存成本選擇 Patch 或 Full。

| 指標 | 修改前中位數 | 修改後中位數 | 變化 |
|---|---:|---:|---:|
| 無可見變更的更新 | 1,386.05 µs | 2.60 µs | −99.8% |
| ACK 後第一個 patch | 1,473.92 µs | 63.78 µs | −95.7% |

兩項是不同的後端操作，使用 50 × 160 的單 pane 測試。整合 GUI 延遲與 FPS 由 supervisor 的驗收另行記錄。

## 實作與回歸

| 變更 | 行為與證據 |
|---|---|
| 從單一 viewer 的 ACK 判斷無變更 | capture 比對最後 ACK 的 pane 版號、順序、捲動與當下中繼資料。可見內容相同時略過 grid 匯出與整張 frame 的 JSON 驗證。unchanged_capture_skips_grid_but_rechecks_viewer_scroll_and_metadata 驗證 hidden pane 更新、兩個 viewer 的獨立捲動、控制設定更新、頁籤更名與 alternate-screen epoch。 |
| 重用驗證時已計算的 JSON 長度 | GridFrame::validate_with_encoded_size 把精確計數沿 PreparedGrid 和 ACK 傳給 baseline。舊的 validate 入口維持驗證契約。a_patch_the_client_could_not_stage_beside_its_frame_falls_back_to_a_full 比對實際 JSON 長度。 |
| 用接收端的暫存成本選擇交易 | DisplayTransaction::staging_bytes 使用 TransactionAssembler 同一個 frame_memory，並從編碼器計數扣除每則訊息的外層保留量。Patch 同時計入已套用的 frame JSON。a_patch_the_client_could_not_stage_beside_its_frame_falls_back_to_a_full 將 hub 選擇的交易逐段送進實際組裝器。暫存空間剛好足夠時成功套用 Patch，少一位元組時原 Patch 拒絕並由 Full 成功取代，連 Full 也放不下時選擇結果為空。獨立重現的 20 × 60 範例中，舊判斷使用 257,195 bytes，實際接收 Patch 至少需 305,135 bytes。 |

wire DTO 無欄位變動。圖片測試覆蓋多張大型 PNG 的分段傳輸、能力協商與 pane 範圍。

## 效能量測

Windows 11 Pro，Ryzen 9 3900X，Rust 1.96.1 x86_64-pc-windows-msvc。以 36e532c 加計時器為基準。兩版依專案設定使用 release 的 opt-level 3、fat LTO 和單一 codegen unit。mock pane 先寫入 250 行 ANSI 樣式、中日韓寬字與組合附加符號，保留歷史。計時器停用控制模型，以隔離擷取成本。

~~~powershell
cargo +1.96.1-x86_64-pc-windows-msvc test --release --locked -p crew --lib repeated_desktop_capture_timing -- --ignored --nocapture
~~~

無變更更新包含 hub invalidation 和判斷是否產生下一張 frame。1 輪暖機後量 7 輪，每輪 100 次。兩個整合二進位都通過 opt-in 測試，候選測試報告 1.42s。此二進位先於暫存預算修正和逐列實驗撤回，但無更新的分支在這兩段程式碼執行前返回。交錯執行基準、候選、候選、基準時，兩次基準中位數為 1,403.93 和 1,373.62 µs，候選為 1.55 和 1.63 µs。

~~~text
baseline idle-check: median 1386.05 us/op, samples [1371.10, 1375.77, 1384.83, 1386.05, 1409.72, 1414.66, 1424.88]
candidate idle-check: median 2.60 us/op, samples [2.58, 2.59, 2.59, 2.60, 2.60, 2.61, 2.61]
~~~

ACK 後的 patch 樣本以更新一列的少量字元為輸入。加入接收端暫存成本後，擷取最終版與原版的 Baseline 和 next_transaction 進同一個輔助程式，使用最新的最佳化 protocol 與 vt100。等值斷言確認兩個路徑產生的 patch JSON 位元組完全一致。輪替順序取 11 輪，每輪各 100 次。準備樣本時複製和釋放畫面均在計時區間之外。

~~~powershell
cargo +1.96.1-x86_64-pc-windows-msvc build --release --locked -p crewdesk-proto --lib
rustc +1.96.1-x86_64-pc-windows-msvc --edition=2024 --crate-name=capture_patch_compare -C opt-level=3 -C lto=fat -C codegen-units=1 -C strip=symbols -L dependency=target/release/deps --extern vt100=target/release/deps/libvt100-4b2c2dc294d3479a.rlib --extern crewdesk_proto=target/release/libcrewdesk_proto.rlib --extern serde_json=target/release/deps/libserde_json-2e91cd7cb9f539f8.rlib target/capture-evidence/patch-compare.rs -o target/capture-evidence/patch-compare-final.exe
.\target\capture-evidence\patch-compare-final.exe
~~~

~~~text
first patch after ACK: old median 1473.92 us/op [1420.034, 1447.315, 1451.633, 1456.264, 1468.742, 1473.924, 1474.588, 1477.687, 1479.558, 1493.405, 1509.799]
first patch after ACK: new median 63.78 us/op [61.943, 62.045, 63.043, 63.088, 63.244, 63.781, 64.173, 64.368, 64.631, 66.519, 66.995]
~~~

逐列借用 vt100 cell 的方案已撤回。隔離程式的單列路徑有加速，完整二進位交錯執行時則穩定變慢。基準的 live 中位數為 277.65–281.94 µs，候選為 301.22–310.78 µs。基準的 history 為 287.21–289.26 µs，候選為 306.82–308.24 µs。接受以整合結果為準。基準二進位、候選二進位和輔助程式保留在隔離工作樹的 target/capture-evidence。

## 最終聚焦驗證

使用 target/capture-tests 作為 process-local CREWDESK_HOME、獨立 socket crewdesk-capture-tests-8edb20.sock、絕對 target/debug 作為 CREWDESK_TEST_PACKAGE_BIN，並將 CREWDESK_SESSION_ROOTS 和 CREWDESK_NATIVE_NPM_BINS 設為 []。

~~~text
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib server::desktop::tests -- --test-threads=1
test result: ok. 61 passed; 0 failed; 0 ignored; 0 measured; 1919 filtered out; finished in 3.10s

cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib image_preview::tests -- --test-threads=1
test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 1954 filtered out; finished in 2.69s

cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crewdesk-proto --lib desktop_protocol -- --test-threads=1
test result: ok. 36 passed; 0 failed; 0 ignored; 0 measured; 6 filtered out; finished in 26.32s
~~~

三個測試指令皆回傳 0。針對擁有的 Rust 檔案執行 rustfmt +1.96.1 --check --edition 2024 --config skip_children=true，git diff --check 回傳 0。沒有安裝新工具、新增依賴、調整全域設定、變更 Git 狀態或接觸其他工作樹的 pane。

前置嘗試中的無 desktop feature 測試因既有圖片測試引用 desktop_model 而失敗，GNU 桌面建置則被 build.rs 的 Windows 圖示資源檢查阻擋。改用專案預設 desktop feature 和已安裝的同版 MSVC 工具鏈。首次整合聚焦編譯的 paint.rs E0502 在 Display 修正後重跑通過。輔助效能程式初次連結抓到不同 feature 的 serde_json，依最終 protocol release 建置輸出的依賴改正後編譯並執行成功。

## 交接

依工作包以繁體中文交付。rust-dev、rust-performance、rust-programming-expert、rust-windows-compiler-optimizer 用於實際工具鏈診斷、基準設計與 Rust 驗證。Human 端的整合 GUI 檢查由 supervisor 負責。Agent／Control 端以透過同一 wire 入口的 ACK、viewer 隔離、能力和預算回歸驗證。交易時序與暫存上限的證據涵蓋 Windows MSVC 上相同 receiver 與 sender 建置。

~~~text
Agent Role: Implementer / Capture
Instruction File: AGENTS.md, agents/implementer/AGENTS.md, docs/team/terminal-display-latency/brief.md
Assigned Task: 持續使用終端時的擷取及更新，維持圖片行為、wire 相容性與 pane 隔離。
Files Modified: src/server/desktop.rs, src/server/desktop/{attach,capture,tests}.rs, crates/crewdesk-proto/src/desktop_protocol/{frame,transaction}.rs, docs/team/terminal-display-latency/capture.md
Tests Executed: 61 個桌面伺服器、26 個圖片預覽、36 個 wire 協定測試、所屬 Rust 格式與 diff 檢查、release 成對效能測試。
Verification Results: 聚焦功能與最佳化量測 PASS，接收端正確套用 Patch 或 Full，沒有可用交易時回傳空結果。
Unresolved Issues: 獨立審查、整合 GUI 和 workspace 全套驗收由 supervisor 彙整。
Handoff Notes: 測量後已撤回負向的逐列實驗。最終報告的 ACK 數據包含最後加入的暫存成本修正。
~~~
