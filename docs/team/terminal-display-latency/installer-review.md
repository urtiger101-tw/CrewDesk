# Windows 安裝器獨立審查

安裝器更新路徑通過隔離實測。GUI、Hub 或檔案 handle 仍在使用時，Setup 保留現有檔案及程序。釋放占用後可在原視窗重試。未註冊的可攜版資料夾可先完整改名備份，再在原路徑安裝新版本。

## 環境與範圍

- **PASS**｜Windows 11 22631 x64，MSVC 1.96.1，已安裝的 Inno Setup 6.7.3。正式 `installer/crewdesk/crewdesk.iss` 以測試 payload 編譯成功，輸出 `target/reviewer-installer/compile/production-final-compile-only.exe`。這份只供編譯證據的 Setup 並未執行。
- **PASS**｜原生執行使用兩套獨立的 v1/v2 測試安裝器。App ID、安裝資料夾、啟動捷徑與測試登錄皆有明確範圍。解除安裝後複核測試登錄及捷徑均不存在。未操作使用者的正式安裝或既有 Hub。
- **BLOCKED（Odin）**｜依本任務 brief 使用直接程式碼及測試審查。原終端審查已驗證 Odin 未註冊，安裝器審查未做 Odin 呼叫。

## 獨立驗證

| 門檻 | 結果 | 實際證據 |
|---|---|---|
| 無人值守受阻要快速失敗 | PASS | 獨立 PowerShell harness 各以 GUI-only、Hub-only、兩者並行和排他檔案 handle 擋住更新。四組均在 10 秒上限內返回 1。兩支舊 EXE 的雜湊、註冊版本及額外資料檔保留。占用程序在 Setup 結束後仍執行，由 fixture 自行退出。 |
| 原生互動取消及重試 | PASS | 最終精確來源編譯的獨立測試，在原生視窗取消仍執行中的 GUI，舊版檔案保留。重試案例看見正確 Hub 檔名，fixture 自行退出後，按同一視窗的重試，升到測試新版本。 |
| 同名程序位於其他路徑 | PASS | 獨立 fixture 位於安裝目錄以外且仍執行，升級成功。記錄顯示安裝檔寫入獨立目的目錄。 |
| 未註冊目錄及回復 | PASS | 非空目錄遭靜默拒絕，註冊及內容保持原樣。原生對話先讓使用者改名完整備份，重試後安裝成功。兩次獨立解除安裝確認額外檔案可留在原處，最新流程驗證殘留資料夾與舊備份都能安全保留。 |
| 安全停止說明 | PASS | 最新原生對話要求先核對 `doctor --json` 顯示的本機 daemon 執行路徑與 socket，再使用 `server stop`。雙語套件 README 及 runbook 一致。確認 `server stop` 在持久化開啟時儲存版面，儲存失敗會拒絕停止。4 個既有停止／存檔保護測試通過。 |
| 重新導向測試 | BLOCKED（原生案例） | 自動審查拒絕了只在 `target/reviewer-installer` 建立及移除 junction 的 PowerShell 命令，工具只回報 `blocked by policy`。沒有更換工具繞過。程式碼審查確認先比對正規安裝路徑，再檢查各層父目錄及固定的七個候選檔案是否為 reparse point。尚未獨立重現原生拒絕。 |

### 測試依據

```pwsh
$probe = Join-Path (Resolve-Path target).Path 'reviewer-installer'
$iscc = Join-Path $env:LOCALAPPDATA 'Programs/Inno Setup 6/ISCC.exe'
& $iscc /Qp '/DCrewDeskVersion=0.19.0' "/DPayloadDir=$probe/v1" "/DInstallerOutputDir=$probe/compile" '/DInstallerBaseName=production-final-compile-only' (Resolve-Path 'installer/crewdesk/crewdesk.iss').Path
& "$probe/run-silent.ps1"
python "$probe/installer-interactive-review.py" $iscc
& ./target/debug/deps/crew-9114cddbf45d8a38.exe restart_stop_ --test-threads=1
git -c core.safecrlf=false diff --check
```

靜默測試記錄為 `target/reviewer-installer/*.log`。最終獨立的原生互動重測使用既有煙霧測試加上擷取屬於測試 Setup 的視窗，全部通過，記錄為 `target/terminal-qa/installer-smoke/CrewDeskUpdateQA-5dd60ba8d3`。審查時編譯的最終 .iss SHA-256 為 `5ECEE190C92ED9351C26258DB0EEE28D8AB2A0EDF4B63EC664D58FBD4A80A26C`。

## Findings 處置

| 嚴重度 | 發現與證據 | 最終狀態 |
|---|---|---|
| P1 | 初版提示導向 GUI 的「結束全部工作階段」。程式碼會把該動作送給目前選取的 Hub，也會清除該 Hub 儲存的版面。見 `src/desktop_hubs.rs` 與 `src/server/desktop/attach.rs`。 | 已修正。最終介面及文件要求核對本機 Hub，再用 `server stop`。文件說明 GUI 結束全部工作階段會清除版面。檢查過修正後的原生對話與 runbook。 |
| P2 | 原回復步驟假定解除安裝一定移除目的資料夾。獨立實測確認解除安裝成功後，額外檔案讓資料夾繼續存在，記錄為 `reviewer-uninstall.log` 的 Windows 錯誤 145。 | 已修正。先把殘留資料夾改為同層其他名稱，再還原舊備份。最終測試驗證兩個資料夾的資料皆保留。 |

其他系統版本的 Setup 行為尚未測試。占用探查涵蓋目前套件的五支 EXE 和兩個 ConPTY 檔案。安裝器只檢查當時的占用狀態，檢查後再開啟程式的情境未測，runbook 已要求在安裝完成前保持程式關閉。

## 套件與發行相容性

- **PASS**｜隔離工作樹的 `target/windows-release-proof` 產生 `crewdesk-0.19.0-windows-x86_64-portable.zip`（26,975,948 位元組）與 `CrewDesk-0.19.0-windows-x64-setup.exe`（20,054,247 位元組）。前者保留原有 ZIP 檔名、`crewdesk-0.19.0/` 內容根目錄、五支工具、頂層文件與 `notices/crewdesk/`，並加入 ConPTY 執行階段兩個檔案。Setup 與封裝中間目錄的產物完全相同，與套件自己的摘要相符。Setup 為未簽章的本機候選檔。
- **PASS**｜獨立以 GNU `sha256sum -c SHA256SUMS` 檢查兩個外層成品。Setup 為 `04efa6426bb48228f8daae58c54d38b4f71181e657a5615c8c2f8102fc680d76`。Portable 為 `5aa1158f9f150867b5cdcb837dd5516f8ac57b4a680b961780a82e5c5bb60d13`。實際驗證歸檔中的 159 份第三方 notices 與 Setup 的原始 payload 位元組一致。149 份本機工作樹檔案需轉換行尾，轉換後全部與版本庫 inventory 的固定摘要相符。Microsoft 官方 NuGet 檔與其中兩個 x64 runtime 檔的實際摘要也都符合兩份專案清冊。獨立檢查程式為 `target/reviewer-installer/check-release.py`。
- **PASS（來源檢查）**｜`.github/workflows/release.yml` 保留原 repo 與版本標籤檢查。Windows job 的原 portable 和新 Setup 上傳 glob 各自匹配剛產生的檔名。發布工作合併 Windows 與 source artifacts，再以 Bash `sha256sum` 產生清單。從一般分支手動啟動只會執行驗證。GitHub 的手動介面亦允許以 tag 為 ref，現有程式條件會讓符合版本的標籤進入打包及發布。 [GitHub workflow_dispatch](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#workflow_dispatch)
- **NOT_RUN**｜Hosted workflow 未觸發。官方 `windows-2025` runner 當前文件列有 Inno Setup 6.7.1，本機原生編譯為 6.7.3。 [Windows 2025 runner 軟體清單](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)


## 原生視覺驗收

首輪及修正後均檢視三種實際視窗，定稿影像位於 `target/reviewer-installer/`。測試路徑比一般安裝長，會折行。完整路徑、占用檔名、操作說明與兩個按鈕都可辨認。

| 維度 | 評分 | 觀察 |
|---|---:|---|
| 構圖、層級 | 5/5 | 先呈現阻擋原因及檔名，按鈕與說明分開。 |
| 字體與可讀性 | 4/5 | 英文說明搭配原生繁中按鈕，路徑及指令折行後仍可讀。 |
| 色彩與對比 | 5/5 | 原生高對比文字、清楚的重試焦點框。 |
| 間距與一致性 | 4/5 | 兩組檔案占用訊息位置一致，長測試路徑佔用多列。 |
| 操作回饋 | 5/5 | 取消保留安裝狀態，重試重新探查後繼續。 |
| 用途與視覺身分 | 5/5 | 保留 Windows 原生安裝對話和符合本機語系的按鈕。 |

**94/100，所有維度 ≥4/5，0 個觀察到的嚴重視覺缺陷。** 代表畫面為 `migration-retry.png`、`locked-gui-cancel.png`、`locked-hub-retry.png`。

Human｜對話指出占用的檔案與下一步，維持取消選擇。

Agent｜安裝器靜默退出碼及記錄可判斷阻擋原因。

Control｜只有使用者可結束指定 Hub。已驗證測試程序不被 Setup 強制關閉。

```text
Agent Role: Reviewer
Instruction File: agents/reviewer/AGENTS.md, docs/team/terminal-display-latency/brief.md
Assigned Task: 獨立審查 Windows 安裝器更新、原生介面、可攜版遷移與回復說明。
Files Modified: docs/team/terminal-display-latency/installer-review.md。重現程式、截圖及測試 Setup 存於 ignored target。
Tests Executed: 正式腳本編譯、獨立靜默及原生互動 Setup 執行、四個停止／存檔測試、封裝結構與摘要檢查、差異格式檢查。
Verification Results: 更新、取消、重試、未註冊目錄及回復測試通過。最終建置的原生視覺樣本為 94/100。兩項審查發現已修正。
Unresolved Issues: 原生 junction 測試被自動審查阻擋。實際正式安裝、Hosted release workflow 及其他 Windows 版本未執行。
Handoff Notes: 本機 Hub 經核對後使用 server stop。安裝時應持續關閉相關程式。已驗證測試安裝的登錄、捷徑及登入啟動項目清理完成。
```

APPROVE
