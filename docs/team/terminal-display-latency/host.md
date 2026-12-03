# Host 終端工作包

完成三項 Host 修正，純終端輸出、不可見游標與已到界限的捲軸輸入現在只會觸發必要的工作。測試同時確認輸出內容、分割視窗、重連、捲動、hover 與錯誤通知仍會更新。

## 環境與計畫

- PASS。隔離工作樹以 `36e532c` 為基準。Windows 11 22631、AMD Ryzen 9 3900X、Rust 2024 edition。Rust 1.96.1 MSVC x64 與 LLVM 22.1.2 均從實際編譯器輸出確認。
- FAIL。預設 `cargo +1.96.1` 選 GNU，`build.rs:27` 拒絕連結 Windows 桌面圖示。改用已安裝的 `+1.96.1-x86_64-pc-windows-msvc` 後可編譯、執行測試。工具安裝及建置設定變動為 N/A。使用專案的既有測試入口與繁體中文交付。
- 先在基準程式加入聚焦計數和狀態驗證，再修改 `App::poll`、游標計時與 scrollbar 事件。從三組相同輸入收集前後計數，接著加入重啟解鎖、同一組 pane 重新排列及捲軸送出失敗等邊界測試。

## 修改與同負載結果

| 路徑 | 修改 | 修改前 | 修改後 |
|---|---|---:|---:|
| 純輸出時重算 viewport | `App::poll` 只在 pane 矩形、作用中分頁、連線／Hub／daemon epoch 或解除重啟阻擋時重算。視窗大小、字型及 Snap 由現有入口處理。 | 256 次更新重算 256 次 | 256 次更新重算 0 次 |
| 隱藏游標與歷史檢視 | `App::should_blink` 只為可見、作用中、位於即時內容的游標計時。`Host::paint` 在本地偏移非零時立即隱藏游標，等待 Hub 資料期間同樣維持正確狀態。 | 隱藏與歷史狀態各 12 次計時、各要求重繪 12 次 | 各 12 次計時、各要求重繪 0 次 |
| 捲軸到達上限 | `App::scroll_to` 與 Host 指標路徑只在偏移、錯誤通知或 hover 有變化時要求重繪。 | 128 次拖曳和 128 次滾輪輸入，各要求重繪 128 次 | 各要求重繪 0 次 |

以上量測的是實際工作次數。測試使用相同 Windows MSVC debug profile 和相同輸入。輸出測試另驗證收到最後一個 Frame 的文字與版本，游標測試驗證回到即時畫面後重啟閃爍，捲軸測試驗證在限位返回後位置確實改變。主代理另掌握原生視窗、效能及獨立審查驗收。

## 聚焦測試

基準刻意對照修正後預期，3 個測試先因工作次數過多而失敗。候選執行檔時間晚於所有 Host 檔案，6 項聚焦測試通過。另調整邊界測試的樣本，使重新排列分割後的 Frame 先通過協定驗證。

~~~text
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib host_work_ -- --nocapture
12 ticks per state: hidden redrew 12, scrolled redrew 12
256 output publications: 256 viewport fits
128 events per input: clamped drag redrew 128, clamped wheel redrew 128
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 1972 filtered out; finished in 0.23s

& './target/debug/deps/crew-9114cddbf45d8a38.exe' host_work_ viewport_refits_ scrollbar_redraws --nocapture --test-threads=1
12 ticks per state: hidden redrew 0, scrolled redrew 0
256 output publications: 0 viewport fits
128 events per input: clamped drag redrew 0, clamped wheel redrew 0
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 1975 filtered out; finished in 0.48s
~~~

~~~text
cargo +1.96.1-x86_64-pc-windows-msvc test --locked -p crew --lib desktop_acme -- --nocapture
test result: ok. 588 passed; 0 failed; 0 ignored; 0 measured; 1393 filtered out; finished in 44.57s

& './target/debug/deps/crew-9114cddbf45d8a38.exe' desktop_acme --nocapture --test-threads=1
test result: ok. 588 passed; 0 failed; 0 ignored; 0 measured; 1393 filtered out; finished in 78.73s
~~~

整合編譯曾遇到 Display 工作樹的兩個暫時編譯錯誤（E0277 與 E0502），各由該實作者修正。上列是修正後的實跑結果。

## 格式與差異

~~~text
rustfmt +1.96.1-x86_64-pc-windows-msvc --edition 2024 --config skip_children=true --check src/desktop_acme/app.rs src/desktop_acme/app/tests.rs src/desktop_acme/host/layout.rs src/desktop_acme/host/pointer.rs src/desktop_acme/host/tests/scrollbar.rs
git diff --check -- src/desktop_acme/app.rs src/desktop_acme/app/tests.rs src/desktop_acme/host/layout.rs src/desktop_acme/host/pointer.rs src/desktop_acme/host/tests/scrollbar.rs
~~~

兩個檢查皆 exit 0，無格式或差異診斷。自查後另外確認捲軸拖曳跨進 track 時偏移可維持原值，hover 仍要求重繪。工作樹保有使用者及其他代理的變更。

## 交接

~~~text
Agent Role: Implementer — Host
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 終端重繪與長時使用，修正 3 條 Host 路徑
Files Modified: src/desktop_acme/app.rs, src/desktop_acme/app/tests.rs, src/desktop_acme/host/layout.rs, src/desktop_acme/host/pointer.rs, src/desktop_acme/host/tests/scrollbar.rs, docs/team/terminal-display-latency/host.md
Tests Executed: MSVC 1.96.1 基準、候選 Host 聚焦測試、桌面模組驗證、檔案格式及差異檢查
Verification Results: 候選 6/6 聚焦通過，三組同負載的冗餘工作次數皆為 0。桌面模組 588/588 通過，另以單執行緒重跑同樣通過。
Unresolved Issues: 實際 Windows 視窗的外觀和端到端繪製時間、工作區 CI 及獨立審查由主代理負責。
Handoff Notes: caret 靜止條件採用實際可見游標及本地歷史偏移。Hub／epoch 變更重套目前 viewport，即使相同 pane 矩形。已複核基本輸入、scrollback 和重啟解鎖路徑。
~~~
