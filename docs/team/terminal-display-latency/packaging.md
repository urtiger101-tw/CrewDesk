# Windows 發行封裝

正常的 Windows 發行工作現在會產生原名的 portable ZIP 與正式 Inno Setup 安裝程式。兩種程式包都使用同一組已驗證的 x64 ConPTY runtime。原有的 v* tag、手動入口、發布 job、權限與 checksum 步驟經結構化比對維持原設定。

## 來源與流程

- 發行工作呼叫 stage_crewdesk_windows_release.ps1。helper 從現有設計 inventory 取得 Microsoft.Windows.Console.ConPTY 版本 1.25.260930003 和官方 NuGet URL。先驗證套件 SHA-256，再選取兩個確切 x64 ZIP 成員。兩個成員的 SHA 同時比對設計與授權 inventory。
- 授權檔採逐檔 SHA 確認。工作區的原始位元組優先，若不符合，才在暫存副本嘗試 LF 與 CRLF 且必須命中既有 SHA。其餘位元組保持原樣。packager 仍會驗證授權、runtime 和精確檔案集合。
- 使用既有 package_crewdesk.ps1 與 installer/crewdesk/crewdesk.iss 建立安裝程式。portable ZIP 保留 crewdesk-0.19.0/、五個程式、四個文件／授權和 notices/crewdesk/ 配置。conpty.dll 和 OpenConsole.exe 與程式同目錄。兩種成品都進入既有 release-windows artifact，發布 job 原有的 sha256sum 和 dist/* 步驟會納入它們。
- Windows 本機採用既有 PowerShell 7.6.9、release MSVC 程式與 Inno Setup 6.7.3。CI 會從 PATH 或 Inno Setup 6 預設路徑找 ISCC.exe，本機也可指定 -IsccPath。GitHub 的 windows-2025 映像清單列有 Inno Setup 6.7.1。[GitHub Actions runner 映像清單](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)

| 驗證材料 | SHA-256 |
|---|---|
| Microsoft.Windows.Console.ConPTY 1.25.260930003 套件 | 02b07b349af66d801159bdf9e440d4a1ce78bb951f37fc8609731665afdae7ee |
| conpty.dll | feeef341d891643c62d30b6b07800bc70f0bc148f44cb8c3bee84aa557ae805a |
| OpenConsole.exe | 3d66b23d0a71bb8eed2b77edc8b9df9bf54ce6c8fb74c863a30e760997f80586 |

## 本機驗證

下面的已執行指令使用實際下載，未傳入本機 nupkg 覆寫。使用新輸出路徑重現。

~~~powershell
& './scripts/stage_crewdesk_windows_release.ps1' -Version 0.19.0 -BinaryDirectory target/release -OutputDirectory target/windows-release-proof -IsccPath "$env:LOCALAPPDATA/Programs/Inno Setup 6/ISCC.exe"
~~~

| 驗收 | 結果 |
|---|---|
| 官方 nupkg、x64 runtime 檔案與原本 packager 驗證 | PASS。nupkg 與 payload 的兩個 runtime 檔皆符合 SHA。 |
| 授權檔 | PASS。檢查全部 159 個 Git blob 時，150 原樣命中，9 須還原成 CRLF。個人 Windows checkout 的 149 須變為 LF，10 原樣命中。成品中的 159 份授權檔逐一符合 inventory。 |
| Portable ZIP 相容性 | PASS。171 個檔案的集合正好是既有檔案加兩個 runtime。既有五個執行檔與四個文件皆逐位元組等同輸入。packager 也驗證 staging hub 的版本為 0.19.0。 |
| Setup 與 checksum | PASS。正式 Inno 腳本編譯回傳 0。釋出的 Setup 與原始編譯結果逐位元組一致。用與發行 job 相同的 sha256sum 產生並驗證 SHA256SUMS，兩檔回報 OK。 |
| 拒絕錯誤輸入 | PASS。用 README 作為 nupkg，及在隔離副本改動第一份通知內文，各在 SHA 檢查終止，均未產生任何最上層 release 資產。 |
| 工作流程、程式解析與差異 | PASS。PowerShell AST、YAML 解析與 git diff --check。對照 HEAD 的觸發、權限、並行設定、metadata、verify、source、publish 和 Windows 依賴均相同，Windows 新 artifact glob 同時納入兩個成品。 |
| GitHub hosted runner、發布與 Setup 安裝行為 | NOT_RUN。實際安裝／更新 smoke 的證據由 supervisor 彙整。 |

成功輸出於 target/windows-release-proof：

| 檔案 | Bytes | SHA-256 |
|---|---:|---|
| crewdesk-0.19.0-windows-x86_64-portable.zip | 26,975,948 | 5aa1158f9f150867b5cdcb837dd5516f8ac57b4a680b961780a82e5c5bb60d13 |
| CrewDesk-0.19.0-windows-x64-setup.exe | 20,054,247 | 04efa6426bb48228f8daae58c54d38b4f71181e657a5615c8c2f8102fc680d76 |

先前直接交出 Windows checkout 授權檔時，package_crewdesk.ps1 在第一個 digest 差異停止，證實 EOL 問題。加入驗證副本後，較深的本機目錄讓 Inno 在 261 字元授權檔路徑停止。縮短 helper 暫存路徑並去除多餘目錄層後，上述通過的完整封裝完成。若在巢狀很深的 checkout 使用本機 helper，輸出根目錄應選較短的路徑。

獨立的 PTY 診斷基準僅完成 scratch 組建。supervisor 的系統／隨附 ConPTY A/B 已回答歸因，因此沒有啟動診斷 hub、Codex 或輸入任何測試字串。自動命令審核以 policy block 拒絕遞迴清除確認過的 target/raw-pty-probe；該忽略路徑保留，沒有作用中的程序。

~~~text
Agent Role: Implementer / Windows release stage
Instruction File: AGENTS.md, agents/implementer/AGENTS.md, docs/team/terminal-display-latency/brief.md, team-ci
Assigned Task: 將清冊固定雜湊的 ConPTY 與正式 Setup 接進正常 Windows 發行工作，保留 portable 檔名與配置。
Files Modified: .github/workflows/release.yml, scripts/stage_crewdesk_windows_release.ps1, docs/team/terminal-display-latency/packaging.md
Tests Executed: PowerShell AST、YAML 結構比較、全部通知 Git blob SHA、實際 download/ISCC/ZIP、錯誤 nupkg 與通知、ZIP 精確內容、GNU SHA256SUMS、git diff --check。
Verification Results: 本機封裝、拒絕異常與驗證成品通過。Setup 和 portable ZIP 均符合 workflow 新的 artifact 選擇方式。
Unresolved Issues: Hosted CI 與實際安裝 smoke 由 supervisor 分別記錄。保留無作用中程序的 raw PTY scratch。
Handoff Notes: 依賴、工具、權限與發行入口按既有設定執行，沒有 tag、push、發布或 hosted run。
~~~
