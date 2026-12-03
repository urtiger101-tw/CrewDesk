# Windows 安裝與更新

新版 Windows 安裝程式會先檢查預設安裝目錄中的 CrewDesk 程式與執行階段。檔案仍在使用時，互動式安裝會停在「重試／取消」。退出占用檔案的程式後，可以在同一個安裝視窗按「重試」。無人值守模式會在複製前以非零狀態結束。

## 更新已註冊版本

1. 儲存工作，等本機終端窗格完成。若還要保留執行中的工作階段，可以先保留安裝視窗，晚一點再更新。
2. 關閉 CrewDesk 視窗。這只會分離 GUI，Hub 與窗格仍會執行。在要更新的安裝目錄開啟 PowerShell，執行 `.\crewdesk-hub.exe doctor --json`，核對 daemon 的 `executable` 與 `socket`。若使用了自訂的 `CREWDESK_HOME`、`CREWDESK_SOCKET` 或設定位置，沿用該 Hub 的原始設定。
3. 確認目標無誤且窗格工作已完成後，執行 `.\crewdesk-hub.exe server stop`。這會結束窗格，啟用持久化時會先儲存版面。如果儲存失敗，停止要求會回傳錯誤，Hub 仍在執行。GUI 的「結束全部工作階段」會清除已儲存的版面，適合有意清除工作階段的情況。
4. Hub 與其他占用程式退出後，按安裝程式的 **重試**。安裝完成後，再開啟 CrewDesk。

無人值守更新可執行 `CrewDesk-版本-windows-x64-setup.exe /VERYSILENT /NORESTART /LOG="path-to-update.log"`。檔案仍在使用時，查閱記錄中的檔名，正常關閉對應程式後再執行安裝程式。操作期間請保持相關程式關閉。

## 從同一路徑的可攜版或本機編譯版轉換

目前若在 `%LOCALAPPDATA%\Programs\CrewDesk` 存有舊程式而沒有安裝註冊，Setup 會先讓使用者備份整個目錄。先按照上面的步驟關閉本機 GUI、Hub 和窗格。從檔案總管將 `CrewDesk` 重新命名為同層的 `CrewDesk-backup`，同名已存在就使用另一個未被使用的名稱。保留完整備份，再按 **重試**。Setup 會建立新的 `CrewDesk` 目錄。 預設資料目錄為 `%APPDATA%\crewdesk`，與安裝路徑分開。若自訂的 `CREWDESK_HOME`、`CREWDESK_CONFIG` 或 `CREWDESK_STATE` 指向舊程式資料夾中的位置，改名也會搬移這些資料。再次啟動前，請確認要保留或搬移的位置並調整設定路徑。

若要回復舊安裝檔，先正常結束本機 GUI、Hub 和窗格，再從 Windows 已安裝的應用程式解除安裝新版本。如果有使用者自己新增的檔案，解除安裝後可能仍有 `CrewDesk` 目錄。先把殘留目錄改成同層另一個未使用的名稱，再把舊備份改回 `CrewDesk`。兩份目錄都可以保留；獨立的 CrewDesk 資料目錄留在原處。

## 設計與驗證

在 Windows 11 22631 使用既有的 Inno Setup 6 和 Rust 1.96.1 MSVC，無需新增工具或修改全域組態。實作順序是先驗證安裝目錄與註冊位置，再檢查檔案替換權限，在正式加入更新前完成兩個路徑的驗證。保留原有 per-user 路徑、拒絕重新導向及關閉／重啟應用的設定。編譯時發現舊版捷徑使用了 Inno 無法辨識的 `{userprofile}`，因此改成受支援的 `{%USERPROFILE|{app}}`。

檔案探查透過 `OPEN_EXISTING` 取得寫入和刪除權限，然後釋放 handle。探查只涵蓋現有套件的五支 CrewDesk EXE 及兩個 ConPTY 檔案。其他資料夾中同名程序持續執行。這項檢查只驗證檔案在檢查當下是否能替換，因此在更新完成前仍需讓相關程式保持關閉。[Microsoft CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) · [Inno Setup 安裝事件](https://jrsoftware.org/inno-setup/documentation/topic_scriptevents.htm)

| 驗收 | 結果 | 證據 |
|---|---|---|
| 編譯正式安裝腳本 | PASS | ISCC 6，使用最小測試 payload，輸出 `target/terminal-qa/installer-compile/verify-production-script.exe` |
| 單獨 GUI、單獨 Hub、兩者同時執行、明確開啟的檔案 handle | PASS | 四組靜默執行各 exit 1，安裝檔雜湊一致，測試程序保持執行 |
| 同名程序位於其他目錄 | PASS | 測試 Setup 更新到 1.0.1，其他目錄的測試程序持續執行 |
| 互動助理按取消 | PASS | GUI 測試程序持續執行，已安裝檔案雜湊一致 |
| 釋放鎖後在同一安裝視窗重試 | PASS | Hub 測試程序依自身停止訊號退出，安裝程式更新到 1.0.1 |
| 同一路徑含未註冊資料 | PASS | 靜默模式保留原檔並 exit 1，互動模式將整個資料夾改名後按重試成功 |
| 解除安裝後還原舊備份 | PASS | 解除安裝保留使用者新增的檔案，殘留資料夾與原備份各自保留 |
| 在既有正式安裝上實跑 | NOT_RUN | 實跑範圍為獨立 AppId、目錄、登錄與捷徑的測試安裝程式 |

桌面測試使用真正的 Windows PE 程序與共享限制，並藉由實際視窗和控制項 ID 操作本機語系的 Retry／Cancel。第一輪因英文 `Next` 標籤與測試選擇器不同而逾時，第二輪發現對話框標題由系統統一提供，第三輪抓到系統語系的「重試」及「取消」。以同一個測試 Setup 程序的視窗範圍和標準控制項 ID 修復之後，整組互動測試通過。獨立審查發現遠端 Hub 也支援「結束全部工作階段」，而且會清除已儲存的版面。因此提示改用同一安裝目錄的 `doctor --json` 核對本機端點，再以 `server stop` 正常停止。

### 執行指令與輸出

~~~powershell
python scripts/crewdesk_installer_update_smoke.py --iscc "$env:LOCALAPPDATA/Programs/Inno Setup 6/ISCC.exe" --interactive
python scripts/crewdesk_installer_update_smoke.py --iscc "$env:LOCALAPPDATA/Programs/Inno Setup 6/ISCC.exe"
git diff --check -- installer/crewdesk/crewdesk.iss scripts/package_crewdesk.ps1
~~~

~~~text
PASS unregistered: exit 1, files unchanged
PASS interactive-portable-retry
PASS gui-only: exit 1, files unchanged
PASS hub-only: exit 1, files unchanged
PASS both-running: exit 1, files unchanged
PASS locked-file: exit 1, files unchanged
PASS interactive-cancel
PASS interactive-retry after fixture exit
PASS outside-target-running: installed 1.0.1
PASS isolated uninstall and rollback preserves both folders
~~~

最終原生互動與回復證據在 `target/terminal-qa/installer-smoke/CrewDeskUpdateQA-022813e236`，共 10 項 PASS。額外的靜默與回復證據在 `CrewDeskUpdateQA-4cc098e5cf`。格式檢查與 PowerShell 的 `Parser::ParseFile` 檢查皆 exit 0。

~~~text
Agent Role: Implementer — Windows installer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 保護執行中更新、舊可攜版遷移流程、隔離實測與交付說明
Files Modified: installer/crewdesk/crewdesk.iss, scripts/package_crewdesk.ps1, scripts/crewdesk_installer_update_smoke.py, docs/team/terminal-display-latency/installer-update.md
Tests Executed: 正式腳本編譯、隔離安裝程式靜默與互動實測、PowerShell parser、git diff --check
Verification Results: GUI、Hub、兩者執行、檔案鎖、重試、取消、可攜版改名和還原實測通過
Unresolved Issues: 測試發行物使用獨立 PE fixtures。正式打包、獨立複核和交付由主代理整合。
Handoff Notes: 使用者現有未註冊目錄採手動整體改名備份。安裝程式提供同一視窗重試。核對本機端點與 server stop 的流程已納入英文 Setup 與雙語套件 README。
~~~
