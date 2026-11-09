# T3：UI refresh 四階段交付

四階段依序完成，每階段取得獨立 APPROVE 後才開始下一階段。完整共同候選經指定隔離 wrapper：1109 passed、0 failed、5 ignored，cargo exit0。Owner 的畫面接受仍為 NOT_RUN。

依據 docs/team/ui-refresh/plan.md；實際檢視參考圖 C:\Users\eda\Downloads\pixelstudio_20261109_023632.png，只採用布局與互動模式，保留 CrewDesk 品牌、字型與 palette。角色及 lease 見 ownership.md；root 為主實作，Claude 負責接受、整合、提交。

## 分階段結果

以下 production 檔案均在 src/desktop_acme/。

| 階段 | 作者／檔案 | 改動及獨立審查 |
|---|---|---|
| 1 | root：theme.rs、palette.rs、canvas.rs、chrome.rs language button | 深中性色底、較安靜 border/radius、Ghost button；accent button 使用 primary foreground。Dark/Light chrome 對比測試 >=4.5:1，language control hit regression。review-t3-phase1.md 一輪 APPROVE。 |
| 2 | t3_sidebar：sidebar.rs、sidebar_tests.rs、model.rs、host.rs、canvas.rs、chrome.rs、chrome_tests.rs | 扁平 workspace、選定 workspace 才可展開原樹；可見 pane 分 Done/Working/Idle，Blocked 保留 Working attention；Recent 收合、各區獨立捲動，layout/snap/settings/machine 入口固定底部。review-t3-phase2.md 一輪 APPROVE。 |
| 3 | root：chrome.rs、chrome_tests.rs、terminal.rs、canvas.rs、theme.rs、host.rs | compact tab glyph/state、ghost tools、保留 pN、較細且低 alpha focus ring、state hover label、Working glyph clock。初審發現 hover repaint、Unknown contrast 問題；修復及聚焦複核後 review-t3-phase3.md APPROVE。 |
| 4 | root：chrome.rs、chrome_tests.rs | 可見 pane 狀態點、保留快捷鍵提示；點數受寬度限制，有 notice 時讓位，不增加 input hit。review-t3-phase4.md 一輪 APPROVE。 |

資料邊界：GuiState 的 AgentRow 只包含可見 pane，sidebar 明示「visible · observed here」。無 agent metadata 的 PowerShell 顯示 Terminal；project 來自 workspace 名稱、snippet 來自 title。Elapsed 是本機首次觀察該 state 的時間，狀態／epoch 改變即重設，並非 daemon 工作開始時間。

PaneMeta 無 cwd／branch。依計畫「if present」條件省略 header cwd；沒有現成、不阻塞來源，故省略 branch。沒有新增 wire 欄位、daemon source 或 UI-thread Git subprocess。

## 確認缺陷與回歸

- 初版 header 繪圖測試未涵蓋 Host repaint。補 actual Host paint/pointer_moved、停止 timer 的回歸先 RED exit101。State glyph 矩形增加同一 FocusPane action 的獨立 hit 後 GREEN；header／close／grid 不互相截取。
- Unknown 原 border ink 在 inactive surface 僅約1.281:1，改 muted foreground 與 ?，納入 Dark/Light 對比測試。
- Working timer 涵蓋 sidebar 隱藏，以及 idle zoom pane 但仍有 Working tab 的情況；idle、失焦、modal 不新增 polling；既有 caret clock 保留。
- Status 測試涵蓋三狀態增加三 quads／零 hits、100狀態在420/720/1280寬度有界，以及 notice 優先。

## Gates

所有 cwd D:\CrewDesk，先清除繼承 CREW*，使用隔離環境。共同命令：cargo +1.96.1 fmt --all --check；cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings；cargo +1.96.1 test --locked --lib desktop_acme。

| 候選 | fmt/clippy exit | 非空 desktop 測試 | 證據 |
|---|---|---|---|
| Phase1 final | 0/0 | 165 passed，exit0 | evidence/t3-phase1-final-gates.json |
| Phase2 | 0/0 | 177 passed，exit0；文案微調後 sidebar18 passed | evidence/t3-phase2-gates.json；t3-phase2-implementation.md |
| Phase3 fixed | 0/0 | 180 passed，exit0 | evidence/t3-phase3-fixed-gates.json |
| Phase4 final | 0/0 | 182 passed，exit0 | evidence/t3-phase4-gates.json |
| Final full | 指定 ci_env_test.ps1 | 1109 passed / 0 failed / 5 ignored，cargo exit0 | evidence/full-suite.log、full-suite-summary.json |

Reviewer 未作者 production code，使用 Terra xhigh、read-only Odin，實際聚焦重現詳各 review。沒有 Reviewer-to-Reviewer chain；Odin diagnostics 不代替 build／GUI。

## 實際 Windows GUI

Windows10、125% DPI，agent-desktop 原生 window capture。外框1296×808／1936×1088分別產生要求的1280×800／1920×1080 PNG；resize後另核對 settled pane metadata。SHA相同的 crewdesk-round9.exe 別名用於區分正式同名視窗。

| 項目 | 實際證據／結果 |
|---|---|
| Before/after | shots/before-1280x800.png、before-1920x1080.png、after-1280x800.png、after-1920x1080.png；兩尺寸實際檢視，p1/p2、工具、state glyph、status hints可見，已觀察glyph無tofu。不是所有字元的普遍保證。 |
| Workspace | 真實點W1→W2→W1，CLI focused workspace核對；final-workspace-switch.json、final-workspace-return.json。 |
| Settings/Machine | 真實開啟各modal，Escape關閉；final-settings*.png、final-machines*.png。Machine僅CLI流程入口，沒有連線／儲存。 |
| Working/hover | final-working-fixture-1.png、final-working-hover.png；明示ui-fixture，沒有模型推論，label可見，隨後release fixture。 |
| Selection/copy/paste | p3三擊選行「ROUND9-COPY-臺灣」、Ctrl+C clipboard讀回一致，再Ctrl+V，PTY一致；final-selection.png、final-selection-clipboard.json、final-copy-paste-pty.txt。首次過早讀回空另保留initial-read記錄，未列PASS。 |
| IME | Ctrl+Space切注音，真實按鍵產生底線preedit「你好」：final-ime-second-probe.png；提交前ime-second-probe-pty.txt無中文，Return只提交後ime-after-commit-pty.txt出現「你好」未執行命令：final-ime-committed.png。隨後恢復英文，ime-mode-restored.json。 |
| Snap | on→off→on，final-snap-on.png／off.png；p1/p2始終43×21、pN不變，實際畫面無交疊：final-snap-summary.json。 |

Light僅token對比測試，沒有新UI theme toggle或Light原生截圖。Recent/tree具headless hit/layout測試，本輪未另逐項原生點擊驗收。

## 驗收與清理

Human：實際互動及兩尺寸圖已取得，owner畫面接受NOT_RUN。
Agent：四階段gates、獨立重現及最終隔離full suite PASS；5 ignored詳final-report.md，遠端CI NOT_RUN。
Control：無新依賴、protocol、daemon source、Git mutation。14個非本輪所有權既有dirty檔案hash全不變，manifest/lockfile不變，diff --check exit0。測試GUI、隔離server及自建PTY已清理；專用browser、Explorer測試視窗關閉、desktop session結束。原release四PID仍存活，見evidence/final-process-cleanup.json。

```text
Agent Role: 主實作／協調 root
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/codex-round9/brief.md
Assigned Task: T3 UI refresh phases1→4
Files Modified: 上表src/desktop_acme檔案；reports/evidence/shots
Tests Executed: 各階段fmt/clippy；final desktop182；隔離full1109；獨立重現及原生GUI
Verification Results: 四階段source APPROVE；實際snap/selection/copy/IME PASS；兩尺寸圖已存
Unresolved Issues: owner畫面接受、remote CI NOT_RUN；cwd/branch無既有資料，依條件省略
Handoff Notes: Claude接受／整合；source凍結；隔離程序已清理；無提交／推送
```
