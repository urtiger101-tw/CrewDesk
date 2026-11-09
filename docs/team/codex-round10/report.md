# Round10：agent 原生圖片貼上交接

目前交接狀態：本輪8檔原始碼審查APPROVE、四項GUI主流程PASS；整體工作樹驗證BLOCKED。範圍外desktop_sessions.rs在首次full1126 passed後持續變動，後兩次fmt/clippy失敗，不能沿用首次PASS宣稱現況全綠。

本輪核心驗收完成：Claude／Codex／agy 的實際 GUI Ctrl+V 已建立附件；PowerShell 保持引用路徑。本輪凍結候選的fmt、clippy、193個桌面測試通過，首次full suite為 **1126 passed / 0 failed / 5 ignored，cargo exit0**；其後範圍外並行修改使整體gate失效，詳後段。獨立審查最終 **APPROVE**，見 review-routing.md。

## 計畫、角色與範圍

依 brief.md 使用 $team-orchestrate，先讀實際英文套件規則、角色與 handoff contract，建立 ownership.md／dispatch-plan.md 後才改 production code。本輪 root 是主實作；Claude 負責接受、整合與提交。使用共享工作樹並序列化 lease，不建立 worktree，因使用者禁止 Git 操作。

起始分支 feat/round9-ui-paste；base SHA e89cdf46c4dc22b106a9e8a57044ea7a3b7efd84，以唯讀檔案取得，未呼叫 Git CLI。候選未提交，以 evidence/source-manifest.json 的8個檔案 hash 識別；相對進場原始碼的增量為 evidence/round10-incremental.diff。完整測試涵蓋當時工作樹，包含下述範圍外 companion 檔案，不能宣稱是只有本輪8檔的隔離分支測試。

| Actor | 角色／模型 | 所有權 |
|---|---|---|
| root | 主實作／協調，沿用宿主模型 | clipboard.rs；desktop_acme/app.rs、host.rs、mod.rs；agent_detection.rs；GUI、gates、報告與清理 |
| paste_profiles10 | team_rust_engineer，GPT-6.1 Sol xhigh | desktop_acme/paste.rs、prefs.rs；後續 lease 的 desktop_backend.rs canonical lookup 與測試；profile 兩份報告 |
| reviewer | team_independent_reviewer，GPT-6.1 Terra xhigh | review-routing.md；唯讀 source／Odin／獨立重現，未作者 production code |

未靜默切換模型，未使用外部模型作檢查，沒有 Reviewer-to-Reviewer chain。實作與每項修復交同一位獨立 reviewer 聚焦複核。

## 實際變更

- clipboard.rs：ClipboardKind Text／Image／Files 與不開啟剪貼簿的 native format probe，維持 files precedence；原 PNG／DIBV5／CF_HDROP reader 保留。
- desktop_acme/paste.rs：一份7列資料表，依 canonical agent kind 決定 native key／path；未知、無已驗證鍵的 agent 與 shell 使用原路徑模式。Text 永遠維持 bracketed paste，不受 override 影響。
- app.rs：非文字貼上保留原 GridTarget，取得真實 occupant 後才決定路由；native key 使用既有 GuiAction::Key（Ctrl+V = 0x16、Alt+V = ESC v），不包成 bracketed text。失敗／空剪貼簿 notice 保留，增加實際傳送方式 notice。
- host.rs：背景執行 canonical lookup、路徑讀取；成功後顯示 image → Claude (Alt+V) 等 notice，傳送錯誤不被成功 notice 覆蓋。每筆 resolved request 立即 dispatch，避免多結果覆寫單一 pending slot。
- prefs.rs：新增 config-only 的 typed paste_overrides map，預設空；既有設定儲存時保留此 map，沒有新增 GUI control。
- mod.rs：註冊 paste 模組。
- agent_detection.rs：僅新增 exact basename agy → agy 與回歸；與 gemini 分開。實測原本 agy.exe 的 detected_agent 為 null，修後實際讀回 agy。
- desktop_backend.rs：每次非文字貼上，只在背景呼叫一次既有 FederationSnapshot。以同一 atomic reply 的 epoch／agent.agent／detected_agent.agent 決定 canonical kind；不猜測 label，不做 per-frame polling，不安裝／取代 grid stream。

沒有新相依、protocol 型別、wire 欄位或 daemon wire 變更。agent_detection 是現有共享辨識邏輯的新增項，並非宣稱完全沒有改到 daemon 使用的程式。

## Profile 與本機實測

所有 entry 在 root 實際觀察本機 composer 後才加入。安裝路徑、版本、實作位置與 source 證據見 profile-research.md；單靠 tip／字串／source 不列 live PASS。

| canonical kind／版本 | Image 預設 | 真實證據 | Files 預設 |
|---|---|---|---|
| claude 2.1.319 | Alt+V | 原生 Alt+V 出現 [Image #1]；Ctrl+V 未增加附件。最終 GUI Ctrl+V 轉 Alt+V，Alice 顯示別名仍可附圖。 | Path |
| codex 0.167.0 | Ctrl+V | raw 0x16 出現 [Image #1]；最終 GUI Ctrl+V 的 p2 marker、PTY及notice一致。 | Path |
| agy 1.5.3 | Ctrl+V | 1 media attached (clipboard, 2 KB, image/png)；最終 GUI／PTY／notice一致，程序真實辨識為 agy。 | Path |
| opencode 1.19.5 | Ctrl+V | 本機 raw-key probe 顯示 [Image 1]，未提交 prompt。 | Path |
| qwen 0.21.0（當時運行版本） | Alt+V | 本機 composer 顯示附件 clipboard-...png。啟動曾自行顯示更新成功／下次生效，未手動選擇更新；不保證未測的新版本。 | Path |
| copilot 1.0.36 | Ctrl+V | 本機 composer 顯示攝影圖示及 copilot-image-...png。 | Path |
| sigma 0.26.1 | Path，無 native key | Ctrl+V 未附圖，Alt+V 只插入 v；引用 PNG 路徑收到文字，source有 image-path parser。未送出模型請求，不能宣稱已由模型讀圖。 | Path |

CF_HDROP-only、僅一個 PNG 的額外 probe：Codex／agy／Copilot native key 能再附一張，Claude／OpenCode／Qwen未增加附件。引用路徑文字皆可收到，其中 Codex把路徑再辨識為附件。所有 Files 預設仍選 Path，以保留一般及多檔清單；這是明確選擇，不是聲稱前三者不能處理原生檔案圖片。證據 file-only-formats.json、file-native-p*.txt、file-path-p*.txt。

未加入猜測 entry：Gemini0.67.0停在 authentication choice、Grok1.0.77停在登入、Kilo7.3.41停在更新提示；沒有選擇 provider、完成登入或接受更新。Aider0.86.2的 Gitignore／文件開啟問題均拒絕，取得 composer但本輪未完成 image-native 驗證；Cursor shim缺version dirs、Kimi缺Python執行檔。這些保留 Path fallback，native能力為 BLOCKED／NOT_RUN。其他 detector 已知但本機未安裝的 agent 為 N/A。

## 設定

在 CrewDesk home 的 desktop-prefs.json 手動設定，重新開啟 GUI 後讀取：

```json
{"paste_overrides":{"claude":"path","codex":"raw"}}
```

Path 強制沿用存PNG／引用檔案清單；Raw 使用該 profile 已驗證的鍵，也可覆寫 Files 的預設 Path。Sigma及未知 agent 沒有已驗證 native key，Raw 不會憑空猜Ctrl+V，仍使用Path。Text-only永遠不改。這是設定讀入功能，沒有新增可點選選項。

## 確認失敗與修復

1. Routing regression先 RED101；agy exact-kind regression先 RED101，修後通過。
2. Reviewer發現 PaneMeta.agent 和 API display.agent 可能是 Alice 等顯示別名，甚至 shell可顯示 codex。改用既有 atomic snapshot 的 canonical occupant，驗證 epoch，不改wire。App測試刻意使用別名／偽裝label，backend四個 boundary測試驗證 precedence、正確pane、epoch與schema。
3. Reviewer發現同一 wake 的 Path→Raw 或 Path→Path 結果會覆寫 pending slot。deterministic regression先 RED101（timeout），逐筆dispatch後GREEN。
4. 該回歸第一次放入193項並行suite又失敗：測試錯誤假定worker結果一定尚留在channel；快速結果可已在同次wake被成功處理。測試改為累計實際已傳送的兩筆actions，只補收尚未消化結果，沒有放寬timeout；完整desktop193再通過。原失敗保留 final-desktop.log，修後 final-desktop-fixed.log。
5. GUI初期 SetForegroundWindow／taskbar控制無法取得焦點，未送出受拒的貼上。改用工具支援的 launch --activate 啟動自己的重建GUI後確認前景，原正式程序未變。沒有改權限、系統設定或工具實作。
6. 早期 agy-native-attachment.png實際是錯workspace，不能列agy截圖；保留 baseline-agy-wrong-workspace.png。正確最終證據是 live-agy-attached.png；目前agy-native-attachment.png也已改為該正確圖的副本，錯圖另外保留。第一次快速點p2立即送工具按鍵時焦點尚未更新，圖片入p1；不列Codex成功。確認p2 focused後的後續gesture才由p2附圖。既有非同步focus／GridTarget政策未改。

## 實際 GUI 驗收

測試使用隔離 socket/home 與 D:\CrewDesk-verify-target\debug\crewdesk-round10.exe，Windows10、125% DPI。browser fixture使用本機Canvas PNG／browser Clipboard API；沒有模型推論prompt，沒有把附件送到遠端模型。

| 驗收 | 證據／結果 |
|---|---|
| Claude GUI Ctrl+V | live-claude-attached.png、live-claude-codex-settled.png；live-claude-final-pty.txt；live-claude-alias.json證明顯示Alice、detected仍claude。PASS |
| Codex GUI Ctrl+V | live-codex-attached.png；live-codex-final-pty.txt；codex-focus-selected.json。實際 [Image #1] 及 image → Codex (Ctrl+V)。PASS |
| agy GUI Ctrl+V | live-agy-attached.png；live-agy-final-pty.txt；candidate-agy-detected.json。實際media marker及image → Antigravity (Ctrl+V)。PASS |
| PowerShell GUI Ctrl+V | live-shell-path.png、live-shell-path-pty.txt；live-shell-identity.json有顯示codex但agent/detected皆null，仍只收到引用PNG路徑及 image → shell (path)。PASS |

上述PTY檔在evidence/、PNG在shots/。工具receipt的 delivered_unverified不當作驗收；以後續marker／PTY／畫面核對。Reviewer檢視這些root操作的證據，但沒有冒稱自己操作GUI。截圖中的本機composer不證明遠端模型已讀到圖片。

## 命令與 gates

Cwd皆D:\CrewDesk，Cargo/Rust1.96.1；每個Cargo shell先清除繼承CREW*並使用隔離socket/home/package路徑。

以下表格是本輪凍結候選的實際結果，不能當作後續並行變動後的整體工作樹PASS。

| Check | 結果／exit | 完整輸出 |
|---|---|---|
| cargo +1.96.1 fmt --all --check | PASS／0 | evidence/final-fmt.log |
| cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings | PASS／0 | evidence/final-clippy.log |
| cargo +1.96.1 test --locked --lib desktop_acme | 193passed／0 | evidence/final-desktop-fixed.log |
| desktop_backend::tests::clipboard_agent_ filter | 4passed／0 | evidence/identity-backend.log |
| antigravity_has_its_own_detected_kind filter | 1passed／0 | evidence/detection-green.log |
| candidate全bins build（verify-target） | PASS／0 | evidence/candidate-build.log |
| 最終GUI build（verify-target） | PASS／0 | evidence/final-gui-build.log |
| 全bins package build（target，未用release） | PASS／0 | evidence/package-build.log |
| 指定完整隔離wrapper | 1126passed／0failed／5ignored，cargo exit0 | evidence/full-suite.log、full-suite-wrapper.log、full-suite-summary.json |
| 獨立重現 | 16passed／0failed，APPROVE | review-routing.md |

Full suite唯一入口：docs/team/codex-round9/ci_env_test.ps1 -Out D:\CrewDesk\docs\team\codex-round10\evidence\full-suite.log。另解析wrapper輸出的exit=0，沒有將wrapper本身可能遮蔽Cargo狀態的exit誤當成功。193desktop測試包含profile／override／text／canonical／queue等，其他crate空集合不算額外覆蓋。

5個ignored不計PASS：fixture_clear、fixture_swallow、fixture_wrapped（subprocess PTY fixtures）；desktop_clipboard_image_smoke（本輪未另強制執行；GUI主流程有實測）；host_and_shell_exiting_together_do_not_orphan_running_child（既有CRL29邊界）。遠端CI、付費／遠端模型內容理解、未列實測的agent版本／跨平台鍵行為NOT_RUN。正式發布／restart、形式驗證N/A於本輪範圍。


## 整體工作樹最後 gate 的阻擋

首次通過後，範圍外desktop_sessions.rs持續變動。追加refresh檢查：fmt exit1、clippy exit101，失敗在該檔約608行的collapsible_if與635／2558附近格式；package build及full suite exit0，但companion_before／after不同，不能宣稱同一候選全部通過。證據refresh-gates.json、refresh-fmt.log、refresh-clippy.log、refresh-full-suite.log。

再做最後一次settled檢查，fmt／clippy仍失敗，該檔hash又改變。此次結果保留settled-gates.json與settled-*.log，不再追跑正在變動的外部工作。本輪8檔hash仍與source-manifest.json、獨立review一致；沒有代改或回退外檔。依一檔一owner規則，Claude需先接受並凍結其改動、修正該檔格式與clippy，再執行整體gates。這是目前交接BLOCKED的原因，不是把歷史PASS當作現況PASS。
最後兩次full suite各自的Cargo exit仍為0，但因fmt/clippy失敗及前後source hash不同，不是同一凍結候選的整體PASS。精確測試數與輸出見evidence/full-suite-attempts.json；首次1126通過的歷史結果保留。

## Control、範圍外狀態與交接

未呼叫Git CLI／未做Git寫入，沒有提交、推送、PR或正式服務restart；manifest／lockfile未改，未build target/release。8個owned檔案已凍結並核對hash；一次最終增量自查與獨立review完成。

184個非owned受保護檔案中183個hash不變；**src/desktop_sessions.rs在期間hash改變**（01:14:55Z，早於package build與full suite）。本輪曾執行fmt --all，僅憑hash無法歸因；沒有對此檔實作本輪功能，也不回退他人工作。首次觀察hash為658dd5e1c4d2f535753e3a91295b1e435863677350e93f082941c294bae9977e；後續已再變動，最新擷取值見final-protected-files.json及settled-gates.json，交Claude確認。Full suite驗證的是包含該現況的工作樹；它不在本輪獨立source review8檔範圍內。詳evidence/final-protected-files.json、control-summary.json。

已停止自己的隔離GUI/server/PTY；專用browser fixture關閉、agent-desktop session結束。原release PID45244／33712／31528／58548皆仍存活且creation time一致，無verify-target程序殘留；見process-cleanup.json。沒有完成任何CLI登入或模型請求；啟動程式本身可能執行其既有更新／MCP／登入初始化，不能宣稱完全沒有網路活動。

Human：四項核心GUI貼上主流程PASS。Agent：本輪凍結版本的gates、full suite與獨立source review PASS；目前整體gate因範圍外變動BLOCKED，未驗證agent仍Path。Control：原正式程序保留、無Git與wire/dependency變更；範圍外hash差異透明交接。接手人Claude依此報告接受與整合，本報告不授權提交／推送／換版。

```text
Agent Role: 主實作／協調 root
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/codex-round10/brief.md
Assigned Task: Round10 agent原生圖片貼上、config override、獨立審查與驗收
Files Modified: 8個owned Rust檔案；docs/team/codex-round10報告／證據，見source-manifest.json
Tests Executed: fmt/clippy；desktop193；完整隔離1126passed/0failed/5ignored；獨立16項重現；原生GUI主流程
Verification Results: 本輪8檔獨立APPROVE、四項GUI PASS；首次full1126通過；現工作樹整體gate BLOCKED
Unresolved Issues: desktop_sessions.rs並行變動及fmt/clippy失敗待其owner處理；未驗證agent維持Path；remote CI NOT_RUN
Handoff Notes: 隔離程序／browser／control session已清理，原release保留；無Git操作、提交或推送
```


