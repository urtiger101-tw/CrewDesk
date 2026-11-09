日期時間：file-tools-only 環境未提供可讀時鐘，未臆造本機時間；報告採任務名稱。

任務摘要：依主管回饋，只拆出 LAN 測試、修正兩處 Jobs 初始化並整理測試縮排，未改動生產邏輯。

```text
Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 修正主管回報的 E0509、拆分 LAN 測試及整理排版。
Files Modified: src/desktop_acme/lan.rs（756 行）；新增 src/desktop_acme/lan_tests.rs（318 行）。
Tests Executed: 0；依 file-tools-only 限制，未執行 fmt、clippy、編譯或測試。
Verification Results: 靜態核對全部 13 個測試與斷言保留；兩處初始化明列全部欄位，避免從具 Drop 的 Jobs 搬移欄位；以 cfg(test)／path 載入，兩檔均低於 800 行。
Unresolved Issues: 排版僅手動整理，尚未確認 rustfmt 或編譯／測試通過。
Handoff Notes: 主人，本次未改生產邏輯或其他來源檔；請主管執行 cargo +1.96.1 fmt --all --check、cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings 及 cargo +1.96.1 test --locked --lib desktop_acme::lan::tests（應保留 13 個測試）。報告：result_r12-lan-settings-feedback.md
```
