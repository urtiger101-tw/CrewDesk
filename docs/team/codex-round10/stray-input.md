# Round 10：正式 p3 疑似誤輸入調查

## 結論

**未找到本輪主代理以未隔離的 crewdesk-cli 對正式 p3 發送 Ctrl+V／Alt+V 的命令，也未找到未指定視窗的 Ctrl+V／Alt+V 桌面按鍵。** 本輪確實對「隔離 daemon 的 p3（agy）」測過這些鍵，且確實產生過 PNG 附件；這與主人描述的現象相似，但 p3 是各 daemon 內部獨立編號，不能憑名稱或內容相似認定兩者是同一窗格。

**正式 p3 的附件及「. v」實際來源／根因：UNKNOWN，現有證據不足以確認或排除本輪桌面合成輸入誤投。** 我沒有當時正式 p3 的輸入事件、附件原始檔 hash、出現時間及逐次實際前景 PID；桌面工具的 `delivered_unverified` 也不是每次實際接收進程的證明。不能把「CLI 有設定 socket」擴大成「絕不可能透過桌面誤投」。

## 命令紀錄與 socket

- 查閱本輪主代理完整 tool-call 紀錄：`C:\Users\eda\.codex\sessions\2026\11\09\rollout-2026-11-09T06-55-02-01a1bd5f-4e0e-7143-b28d-b9131adb7415.jsonl`，從第2089行起（UTC 2026-11-09 00:45:22，即台北08:45:22）。以 `$round10Cli` 呼叫的40個 PowerShell 區塊、117個 CLI 呼叫，第一個 CLI 使用之前同一區塊皆先 dot-source `docs/team/codex-round10/evidence/iso-env.ps1`；未找到另一條直接以 `crewdesk-cli ... pane send/run/submit` 呼叫的工具命令。此統計為工具輸入記錄中的靜態審計，非作業系統封包或每個子程序的追蹤。
- `iso-env.ps1` 先清除繼承的 `CREW*`，明確設 `CREWDESK_SOCKET=crewdesk-round10-isolated-20261109.sock`、`CREWDESK_HOME=D:\CrewDesk\target\round10-gui`，並將 `$round10Cli` 設為 `D:\CrewDesk-verify-target\debug\crewdesk-cli.exe`。`src/ipc.rs:10` 與 `src/brand.rs:15` 顯示 endpoint 由 `CREWDESK_SOCKET` 決定；沒有該變數時才使用 per-user default。
- 台北08:50:01 曾執行 `pane send-keys p3 C-v`，08:50:35 執行 `pane send-keys p3 M-v`，08:56:35 又執行 p3 `C-v`；每個命令所屬 PowerShell 區塊均先載入上述隔離環境。09:02:41 的 `pane send-text` 迴圈也包含隔離 p3，內容是引號包住的測試圖片路徑；09:11:56 在隔離 p3 啟動 agy。不是向記錄中顯示的正式 p3 發出的命令。
- 本輪隔離 p3 所在 workspace 為 `round10-agy`／w2，第一次隔離 daemon 的 p3 root PID 41540（`evidence/probe-pane-p3.json`）；重啟隔離 daemon 後 root PID 57676、偵測 agy PID 44000（`evidence/candidate-agy-detected.json`）。隔離 p3 的 `raw-probe-p3.txt` 確實顯示1個剪貼簿圖片附件，`file-native-p3.txt` 曾顯示2個；`live-agy-final-pty.txt` 與 `shots/live-agy-attached.png` 是後一次隔離 GUI 的1個附件。這些結果證明隔離測試真的發生，不能證明正式 p3 沒有收到其他輸入。
- 測試程序的 socket/home 由 `evidence/iso-env.ps1`、`evidence/gui-build-launch.ps1` 與本輪逐次 launch 命令設定；`evidence/final-launch.json` 記錄最後隔離 GUI PID 48796、window `w-27266174`。正式 release GUI 當時是 PID 45244；`evidence/process-cleanup.json` 記錄原四個 release PID 與 creation time 保留。這是程序／設定／輸出交叉證據，並非已記錄的每筆 named-pipe 流量。

## 桌面按鍵與無法排除的界線

- 本輪真正執行的 `agent-desktop press ... ctrl+v` 均有測試 `--window-id`：早期 `w-10882736` 有六個預寫命令，但其前置 foreground PID guard 失敗而提前 throw，**六個皆未執行**（原始紀錄第2423行與工具回傳）。後續按鍵以從隔離 GUI 的 `gui-window-id.txt` 讀出的 `$w` 為目標；最終 launch 記錄該視窗為 `w-27266174`／PID 48796。`evidence/live-agy-gesture.json` 等回傳 `delivered_unverified`；`shots/live-agy-attached.png` 和隔離 p3 的 PTY 顯示期望的結果。
- 唯一找到未指定視窗的 `agent-desktop press` 是台北09:02:15 的 `cmd+tab --headed`（原始紀錄第2497行），工具將 cmd/meta 映射為 Windows 鍵；它不是 Ctrl+V／Alt+V，也不包含 `.` 或 `v` 字元。但它使用全域合成輸入且結果為 `delivered_unverified`，沒有當時正式 p3 逐鍵 readback，故不能把其實際作用假定為已驗證。
- 本輪也用過無視窗綁定的 headed `mouse-click --xy` 與 taskbar UI 操作；座標點擊作用於當時桌面，與 socket 隔離是不同邊界。有一個目標 test taskbar button 的操作回傳了 Explorer 表面，亦有焦點確認失敗；不能把所有桌面動作聲稱為逐次 PID 完整驗證。沒有找到這些操作直接輸入 `.`、`v` 或貼上鍵的命令。
- 瀏覽器 fixture 曾將 PNG 寫入 **Windows 全域剪貼簿**；隔離 socket 不會隔離剪貼簿。這使任何當時接收到貼上快捷鍵的程式都可能讀到測試 PNG，但剪貼簿有圖片本身不會證明正式 p3 收到按鍵，也不能單憑它推斷附件來源。
- 曾發生測試 GUI 中快速點 p2 後、其焦點更新前按 Ctrl+V，第二張圖片進入同一**隔離 GUI** 的 p1；紀錄在 `report.md` 與 `evidence/live-attached-initial-p1.txt`／`...p2.txt`。這證明隔離 GUI 內切換目標的時序問題，並不能當作跨 socket／跨程序誤投的證據。

## 根因與後續可區分證據

已確認的風險來源是：本輪以相同 `p3` 編號測試、使用共享系統剪貼簿，並使用了一次無視窗綁定的全域 Win+Tab，以及未能對所有桌面動作留存實際接收 PID 的工具；CLI 按鍵命令本身的記錄則均指向隔離 socket。**正式 p3 出現附件與「. v」的直接根因仍未定位，不能誠實地歸咎於某一條命令，也不能宣稱絕無誤投。**

下一步若要確定來源，需要當時正式 p3 的附件出現時間、該附件檔案或 hash，以及同時間正式 GUI 前景／輸入事件紀錄；再與本報告時間線、測試 fixture 與桌面 trace 對照。此次沒有向正式 p3 發送任何鍵、提交內容、重啟程序或修改程式；也沒有逐一稽核完整測試套件內所有可能自行改寫環境的子程序，或調查其他獨立執行者。
