# CrewDesk 終端與 Windows 更新驗收

本次以 origin/main 36e532c（0.19.0）為基礎，在 Windows 11、Ryzen 9 3900X、32 GB、RTX 3060 及 Rust 1.96.1 MSVC 上實作。桌面資源編譯需要 MSVC，本機預設的 GNU 工具鏈會被 build.rs 拒絕。使用既有 MSVC 和 Inno Setup 6，保留全域設定。

## 十項變更

| # | 實際行為 | 證據 |
|---|---|---|
| 1 | 重音字和 CJK 變體依所屬終端格寬定位，下一個字維持原欄。 | [字格修改與測試](display.md) |
| 2 | 過寬的符號及 emoji 先按格寬縮放，剩餘的墨跡在欄界裁切。 | [實拍比較](cell-comparison.png) |
| 3 | 帶底色或底線的純空白保留裝飾，省略空的文字繪製命令。 | [Display](display.md) |
| 4 | 框線、區塊及點字直接寫入繪圖命令。相同幾何校驗值的常見 TUI 負載由 459.6 降到 123.2 ns/格。 | [Display](display.md) |
| 5 | 終端只更新內容時略過相同版面的尺寸計算。換 Hub、換分頁和分割窗格仍會重算。256 次純輸出更新的重算次數由 256 降至 0。 | [Host](host.md) |
| 6 | 游標被應用程式隱藏或正回看歷史時停止游標閃爍重繪，兩種情境各 12 次計時觸發均由 12 次重繪降至 0。 | [Host](host.md) |
| 7 | 拖曳或滾動已達邊界的捲軸時，略過畫面不變的重繪。兩種情境各 128 次輸入均由 128 次重繪降至 0。 | [Host](host.md) |
| 8 | Hub 在畫面、元資料及該使用者的捲動位置皆與已確認畫面相同時，略過格子匯出。在 160×50 的測試畫面上，無變更檢查從 1,386.05 降至 2.60 µs/次。 | [Capture](capture.md) |
| 9 | 沿用上一張已確認畫面的精確 JSON 大小。包含最後接收端預算檢查的成對最佳化測試，首次差異更新由 1,473.92 降至 63.78 µs/次。 | [Capture](capture.md) |
| 10 | 發送端納入接收端組裝畫面的記憶體預算。差異更新放不下時改用能容納的全畫面，兩者都容納不下時回報限制。 | [獨立審查](review.md) |

效能時間都是特定 CPU 程式路徑的中位數。視窗輸入到螢幕像素的延遲、實體 IME 與數小時使用的記憶體曲線未量測。曾試行的逐列匯出最佳化在整合測試中較慢，已撤回。

## 真實輸入與大量輸出

* 在隔離的 Windows 原生視窗開啟 Claude Code 2.1.335、Codex CLI 0.173.0 及 agy 1.5.22。在三個草稿加上「甲乙Z」，以實際 Backspace 退兩次，確認只剩「甲」，再鍵入「新」並核對結果。「信任專案資料夾」由擁有者明確授權。三個代理都未送出提示詞。[退格後實拍](draft-backspace.png)
* 三個輸入框各追加 65 個 x 和「界Z」，實際換行後按八次 Backspace。三者均回到單行、保留 59 個 x，清除已刪除的中文字及 Z。
* 6,000 行終端輸出後用實體滾輪回看，八格滾輪讓首列從 5987 移到 5963。另一次使用 120 批各 500 行的繁中輸出，在獨立 pane 的螢幕讀回判定抵達第 60,000 行及結束標記。
* 原本機安裝沒有隨附 ConPTY。以相同草稿經 CrewDesk 寫入實際 CLI，Windows 內建 ConPTY 下，Codex/agy 把 NFD 組合重音呈現為普通 e，Claude 顯示 é。使用專案 inventory 所列 Microsoft ConPTY 1.25.260930003，Codex/agy 的終端畫面保留 e + U+0301；Claude 顯示等價的預組字 é。NuGet 套件、conpty.dll 及 OpenConsole.exe 的 SHA-256 均符合專案記錄。

## 第一輪驗證

Windows 使用 cargo +1.96.1-x86_64-pc-windows-msvc。fmt --all --check、clippy --locked --workspace --all-targets -- -D warnings、桌面組建均通過。workspace 完整隔離測試兩輪（預設並行及四執行緒）均為 2,325 通過、4 失敗、8 忽略。三個 plugin_pane_path 測試的預期 PATH 未含實際 shim 目錄，同一測試搭配從上游 0.19.0 正式 portable 取得的程式也重現相同三項失敗。另一個 slow_body_hits_the_deadline 對錯誤字串的斷言偶發失敗，單獨連跑五次四次通過，一次取得 read failed 而非 timed out。這四項失敗的修正與重測結果列於下方。審查未使用 Odin（本次未註冊），另有獨立原始碼、測試、接收端及實拍檢查。

原始工作樹的 main 已執行 git pull --ff-only；Git 保護 CHANGELOG.md、src/server.rs 和 src/server/desktop.rs 的未提交修改而停止。隔離工作樹已執行 git pull --ff-only origin main，結果為 Already up to date。本次所有程式修改都在隔離工作樹。第一輪驗收保留為工作樹變更。

## 第一輪 Windows 套件

本機候選維持專案版本 0.19.0，未簽署。檔案位於原始工作樹的 `target/terminal-update-20261203/CrewDesk-0.19.0-windows-x64`。安裝器 SHA-256 為 9dc7e878a80b99e9e531bada7b81911e7b9e6f2fba3c3257b2a0e325d2a197ad。逐一核對 169 個 payload 檔案、ZIP 內的對應檔案、manifest、Setup 與 ZIP 雜湊。最終 Release 使用相同五支可執行檔做 ConPTY 對照，GUI 亦確認載入的是該 payload 目錄的 conpty.dll。實際在該 GUI 重新打字、按 Backspace 與重打，三個 CLI 的文字和游標均正確。最終視窗回報 agy 1.5.23；相同版本亦在只有系統 ConPTY 的對照組重現 NFD 重音消失。八次基準二進位的慢速圖片測試中，也重現三次同樣的錯誤字串差異。

Setup 遇占用會提示重試或取消，無人值守模式提前失敗。未登錄的可攜或本機版本採用整個資料夾備份。更新前先儲存工作，核對本機 Hub 身分並正常停止；啟用持久化時正常停止會先儲存版面，正在執行的工作及草稿須另行保存。互動與靜默案例均在隔離 AppId 和目錄測試。正式安裝程式只建置及校驗，沒有在使用者現有安裝上試裝。原生 junction 個案受到自動審核限制，該項只有程式碼審查。[更新與復原步驟](installer-update.md) · [獨立更新審查](installer-review.md)

正常 Windows 發行流程也已在本機走完。兩個發行檔案位於本工作樹的 `target/windows-release-proof/`。安裝程式 SHA-256 為 `04efa6426bb48228f8daae58c54d38b4f71181e657a5615c8c2f8102fc680d76`，可攜 ZIP 為 `5aa1158f9f150867b5cdcb837dd5516f8ac57b4a680b961780a82e5c5bb60d13`。這次是另一輪本機封裝；上段列出的雜湊對應前一輪驗收用套件。可攜版延用現有下載檔名及目錄結構，內含兩個經驗證的 ConPTY 檔案。獨立審查逐一核對 159 個授權告知檔、執行階段與兩個發行檔案的雜湊。GitHub 上的發行工作未觸發。[Windows 發行封裝驗證](packaging.md)

## 提交前的修正與完整驗證

* 圖片下載收到 ureq 包裝過的本文逾時時會回報 `timed out`，在本文提前結束時仍回報 `read failed`。讀到 EOF 時也會確認整體期限。原始慢速案例在 16 次中有 3 次誤判。修正後，慢速、停滯、過早斷線三種 loopback 情境各測 20 次，共 60/60 通過。下載模組 26 通過、1 項既有外網測試略過。
* 窗格 PATH 測試會從該測試 Hub 的 active.json 讀取 shim 目錄，檢查目錄屬於該 Hub、含有 shim 標記，並比對 shim 與套件的順序。原有外掛優先順序、命令解析、儲存與還原斷言全部保留。Windows 上 7/7 通過。Unix 順序按原始碼核對，未在本機執行。
* Windows Rust 1.96.1 MSVC 執行 `cargo fmt --all --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings` 均通過。完整隔離執行 `cargo test --locked --workspace --no-fail-fast` 回傳 0，44 個結果合計 **2,331 通過、0 失敗、8 忽略**。逐項明細位於本機 `target/terminal-qa/round2-workspace.log`。原本的四項失敗全部通過。[獨立複驗](review.md)
* 本輪從 `origin/main` 成功執行 `git pull --ff-only origin main`。以專屬分支 `codex/terminal-display-latency` 交付，保留原始 main 工作樹。

## 交接

~~~text
Agent Role: Supervisor
Instruction File: agents/supervisor/AGENTS.md
Assigned Task: 實作十項終端顯示與長時間使用改善，驗證三個 CLI 草稿打字、退格與更新流程
Files Modified: 隔離工作樹中的 Desktop、Hub、協定、Windows 安裝與封裝、測試和本交付報告
Tests Executed: Rust 1.96.1 MSVC fmt、Clippy、workspace 隔離測試、Release 建置、CPU 基準、實際 Windows GUI 和三個 CLI、隔離安裝器 smoke
Verification Results: 十項改善及其聚焦檢查通過，逐檔驗證 Release 套件。提交前完整隔離測試 2,331 通過、0 失敗、8 忽略。
Unresolved Issues: 未量測多小時端對端延遲或記憶體曲線；未在使用者現有工作階段實際安裝；未執行雲端發行。
Handoff Notes: 三位 GPT-6.2 Sol xhigh 實作者分工，另由未參與實作的 GPT-6.2 Sol xhigh 獨立審查。所有實作保留於 origin/main 36e532c 的隔離工作樹。
~~~
