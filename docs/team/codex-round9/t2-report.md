# T2 圖片與檔案貼上

## 計畫及邊界
在 clipboard 模組新增檔案/圖片路徑讀取邊界；GUI 保持 off-thread 讀取及原 GridTarget。支援 CF_HDROP 引號路徑、CF_DIBV5，缺少可讀資料或讀取錯誤顯示 status notice。既有文字貼上、selection、IME 與 bracketed paste 保留。原始 Ctrl+V 0x16 policy 不實作。

## 初始實際重現
- 隔離 dev build：`cargo +1.96.1 build --locked --bins --target-dir D:\CrewDesk-verify-target`，exit 0，47.03s。log: evidence/baseline-build.log。
- 獨立 GUI PID 63176；socket/home 由 evidence/iso-env.ps1 設定，與 release GUI PID 45244 分離。原 release processes 45244 / 33712 / 31528 / 58548 不停止。
- PowerShell p1，Claude Code p2（實際啟動且顯示 composer，未送出任何推論 prompt）。使用 `crewdesk-cli pane read` 觀察 PTY；只改隔離 panes。
- browser-agent 的本機 fixture `file:///D:/CrewDesk/target/round9-gui/browser-clipboard.html`：Canvas PNG 經瀏覽器 Clipboard API 複製成功；PNG / Format17 (=CF_DIBV5) / Bitmap / DeviceIndependentBitmap 實際列於 evidence/browser-clipboard-formats.json。
- 原 GUI Ctrl+V 圖片可送達 PowerShell，但貼成 `"//?/D:/CrewDesk/target/round9-gui/clipboard/...png" `。evidence/baseline-browser-powershell-pty.txt；此為實際 PTY readback，不代表所有 agent 都接受該 namespace。
- 第一次 fixture 1px PNG 的 button 沒有成功寫入，未列成功；後改用瀏覽器 Canvas 產生 PNG，直接 readback copied=true/121 bytes，再核對 Windows formats。

## OWNER DECISION（未實作）
若對已知 agent CLI 轉送 raw Ctrl+V，可由該 CLI 自行讀圖，但會將 CrewDesk 路徑貼上改為依 agent/平台而異的行為。
維持儲存 PNG／引用檔案路徑較一致；是否轉送 0x16 由 owner 決定，本輪未加入。

## 歷史狀態（後續以最終結果為準）
T1 完成獨立審查前，T2 production 修改尚未開始。後續結果會補入本檔。

## 實測進度與修復追加
- t2-final gates 第一候選：fmt/clippy exit 0，desktop_acme 164 passed / 0 failed；review round1 的 PowerShell `$`/backtick 檔名展開已修、獨立重驗。
- Browser local Canvas PNG → PowerShell / Claude Code：實際 Ctrl+V，兩個 pane read 記錄已寫 t2-browser-*-pty.txt。Claude 接收的是引用路徑文字，未送 Enter/遠端推論。
- Explorer：在新開的 round9-explorer 視窗用 UI 的全選、複製取得兩個含空白檔名；clipboard-get 確認兩個 file_urls，兩個 pane read 都已出現逐一路徑引號（t2-explorer-*-pty.txt）。
- Snipping Tool：Win+Shift+S 沒有可觀察的擷取 overlay；直接啟動 System32\SnippingTool.exe 顯示系統錯誤「剪取工具現在未在電腦上運作…請重新啟動電腦…」，已存 t2-snipping-tool-error.png。兩個來源測試 BLOCKED，沒有重啟 OS、服務或更動全域設定。
- CF_DIBV5-only fixture：供應 Format17、沒有 PNG；GUI 沒產生新 PNG，實際 native ignored smoke exit101，GDI+ Save 不接受 brand::paths 的 \\?\ 路徑。保留 t2-v5-native-smoke.log，回原作者改 MemoryStream→Rust檔案寫入；當時 review round2 為 BLOCK，不能沿用 round1 APPROVE；其後已修復並取得最後 APPROVE，見最終結果。
- 空剪貼簿：GUI Ctrl+V 實際顯示 “No text, image or files could be read from the clipboard”，畫面 t2-empty-clipboard.png。Shift+Insert 於 automation 先被工具拒絕為 unsupported key，沒有送達，沒有算成功。
- 錯誤 stderr 可能有多行，controller 已將錯誤壓成單行再放入單行 status bar；既有回歸補此情況。
- GUI foreground 兩次 press 曾遭 ACTION_FAILED/not_delivered，僅在新 inventory 確認焦點後再次送出；未將失敗 receipt 算成功。

## T2 最終結果
- canonical 修復：`t2-canonical-gates.json` 的 fmt/clippy/focused 全 exit0，164 desktop tests PASS；clipboard 本身6 PASS/1 ignored，實際canonical長路徑先RED101後GREEN。
- 對仍持有的 V5-only clipboard 執行實際 production read_image smoke：t2-v5-native-smoke-fixed.log，1 PASS，exit0；實際 PNG 已保存至 brand canonical path。
- 使用 SHA256 相同的 `crewdesk-round9.exe` 別名明確區分測試/正式程序；新 PID34324 的兩個 V5 PNG，127 bytes，PowerShell和Claude的pane read皆有新引用路徑。另存 t2-v5-paste-fixed.png。headless press 在已確認foreground的測試視窗送出，避免同名GUI的focus helper誤判。
- GUI矩陣：Browser PNG × PowerShell/Claude PASS；Explorer CF_HDROP 多檔 × PowerShell/Claude PASS；真實Snipping Tool來源 × 兩pane BLOCKED（OS錯誤）；額外 V5-only native fixture × 兩pane PASS。fixture不冒充Snipping Tool。
- 空剪貼簿 notice 實際可見，正常文字及IME相關 controller/host回歸仍PASS；沒有改成raw0x16。沒有向Claude送Enter或任何推論prompt。
- 獨立review兩輪：round1 PowerShell引用finding修復；round2 GDI+canonical保存finding修復；review-t2.md 最終source APPROVE。
- 初次整合編譯曾有clipboard in-progress E0277（Err轉換）；作者已修。首次app測試log於後續執行更新，原錯誤保留在本session工具輸出，不把後續PASS當首次就通過。

## 驗收
Human：可貼瀏覽器圖片、檔案清單及純DIBV5並看見失敗提示；真實Snipping來源環境阻擋。
Agent：本機gates及獨立review PASS；最終共同candidate完整isolated suite為1109 passed / 0 failed / 5 ignored，cargo exit0；remote CI NOT_RUN。
Control：無新增依賴／protocol／daemon變更；原release程序未停止；僅重啟隔離GUI。所有Git寫入NOT_RUN。

```text
Agent Role: Lead Implementer / root
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/codex-round9/brief.md
Assigned Task: T2 clipboard paste and isolated GUI verification
Files Modified: src/clipboard.rs (t2_clipboard); src/desktop_acme/app.rs; src/desktop_acme/host.rs; reports/evidence/shots
Tests Executed: clipboard 6 + native live smoke 1; desktop 164; fmt; clippy; browser/Explorer/V5 GUI readbacks
Verification Results: PASS source gates and review; real Snipping Tool source BLOCKED
Unresolved Issues: Snipping Tool OS failure; raw Ctrl+V OWNER DECISION; remote CI NOT_RUN; final full suite PASS
Handoff Notes: T3 finished; final full suite PASS; isolated GUI/server cleaned; original release remains running; no commit/push/release restart
```

