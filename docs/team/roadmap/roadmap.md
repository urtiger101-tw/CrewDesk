# CrewDesk 產品路線圖

## 1. 決策基準

目標：讓主人在 Windows 10 上，以一個 native workspace 管理 Claude Code、Codex、agy、Sigma、多個帳號與幾台 LAN machines；優先降低「找錯機器、用錯帳號、漏看等待、設定靠 CLI」的成本。

**此次續查的重要更新：**目前 `docs/team/crewdesk-progress.md` 已將 **v0.8.0／Round 12 記為已發布**，記載隔離測試 1361 passed、0 failed、6 ignored，以及獨立安全審查 APPROVE。仍未完成的是本機替換、兩台實體電腦完整流程、UAC 防火牆及新對話框實測。因此 R1 是**現有功能驗收收尾**，不是重新開發 GUI LAN。上述為庫內歷史紀錄，本次未重跑。

其他依據：

- 現行為 Rust／AcmeUI-Native；daemon 擁有 PTY、VT 與 canonical layout，GUI 負責呈現與輸入。來源：`Cargo.toml`、`src/desktop_acme/mod.rs`。
- 已有多 hub、profiles 選擇、跨目前 hub 分頁的 attention navigation。來源：`src/desktop_hubs.rs`、`src/desktop_acme/host.rs`、`src/desktop_acme/tree.rs`。
- GUI LAN、配對、pinning、撤銷與完整權限模型已存在。來源：`CHANGELOG.md`、`docs/crewdesk-hub.md`、`src/net/`。
- 驗收只用 **Human／Agent／Control**，GUI 與 agent 入口共用 domain rules。來源：`docs/principles.md`。

### Assumptions 與待驗證事項

- **A1 — CPU：**2.6% 是主人提供的現況，不是本次量測；程序範圍、取樣時間與 Windows normalization 尚須對齊。新功能不得以更換量測口徑掩蓋退步。
- **A2 — Claude：**指定 JSONL 路徑是產品需求；實際版本的 schema、父子 session 對應與完成事件須以 fixtures 驗證，不以最新檔案或 mtime 猜測。
- **A3 — 多帳號：**profile 表示啟動設定，不等於已驗證登入帳號；agy、Sigma 的隔離方式不得類推 Codex。
- **A4 — Accessibility：**尚未確認 pinned AcmeUI revision 的完整 UIA 能力；不能把技能文件中的 API 當成目前可用能力。
- **A5 — 排序：**以下價值／effort 排名為產品判斷，非使用數據；round 是可驗收交付單位，不代表固定週數。

## 2. 優先順序

| 排名 | Horizon | 項目 | 主人價值／effort | UI 對應 |
|---|---|---|---|---|
| R1 | next，第 1 輪 | 完成 GUI LAN 與發布後驗收缺口 | 很高／M | UI5、UI9 |
| R2 | next，第 1 輪 | 720×440 可操作 shell 與安全互動 | 很高／M | UI1–UI3、UI8 |
| R3 | next，第 2 輪 | 每個 Claude subagent 一個 read-only pane | 很高／L；主人已指定 | UI4 |
| R4 | then，第 3 輪 | 本機 GUI profiles 與帳號隔離可見性 | 很高／L | UI6、UI7 |
| R5 | then，第 4 輪 | 跨 hub attention 與可靠狀態摘要 | 高／M | UI3、UI5、UI9 |
| R6 | then，第 4 輪 | Windows onboarding 與可驗證安裝包 | 高／M | UI7 |
| R7 | later | 現有協作能力的輕量 GUI 入口 | 中／M | UI10 |
| R8 | later，需求觸發 | 遠端 subagent／profile 操作延伸 | 中／L | UI4–UI6 |

S＝單一小範圍；M＝數個既有模組整合；L＝跨 domain、protocol 或來源格式的變更。

## 3. Next：先完成可靠的日常工作流

### R1｜GUI LAN 驗收與已知缺口收尾

- **Goal／why now：**讓「已有 GUI LAN」成為主人能在兩台真機完成並安全撤銷的工作流，而非只停留於 loopback 與測試紀錄。
- **Scope：**
  - 驗證開啟、產生／複製連線碼、貼上配對、重連、撤銷、停用與 certificate mismatch。
  - 補齊 UAC 同意／拒絕、一般／elevated 執行環境及 relay socket DACL 證據。
  - 對歷史 U1–U4 逐條核對：列出所有問題物件、啟用前檢查狀態檔、舊 `runtime.json`、不存在的 rotate 指令文案；已修者連結證據，不重複實作。
  - 修正裝置清單僅 `.take(5)`，所有 paired devices 均能查看與按 ID 撤銷。
  - 補第三方 notices，核對 rustls 等依賴。
- **Non-goals：**不重做 LAN transport、不加入 discovery broadcast、不自動修 ACL、不開 Public firewall、不自動替換正在使用的程式。
- **Modules：**`src/desktop_acme/lan.rs`、`dialogs.rs`、`src/net/setup.rs`、`src/net/server/`、`docs/crewdesk-hub.md`、`docs/team/crewdesk-progress.md`。
- **Effort／risks／dependencies：**M；風險是舊狀態與權限差異、實機網路條件。依賴可用的第二台 Windows machine；不必為測試額外開 SSH。本機替換與 UAC 操作須主人授權。

**Acceptance**
- **Human：**兩台電腦只用 GUI 完成配對、執行合成測試工作、撤銷；看得懂失敗原因與下一步；第六台以上裝置仍可管理。
- **Agent：**GUI／CLI 對同一錯誤得到一致 domain 結果；隔離 fixtures 覆蓋舊格式、unsafe ACL、過期碼、錯誤 pin 與撤銷。
- **Control：**LAN default-off、fail-closed；配對前明示「等同 hub 本機使用者完整權限」；防火牆與權限修復不偷偷執行。

來源：`docs/team/crewdesk-progress.md`、`docs/team/r11-hub-titlebar/review-sonnet-security.md`、`src/desktop_acme/lan.rs`。

### R2｜讓最小視窗真正可用

- **Goal／why now：**主人同時管理多 agent；比新增更多按鈕更重要的是所有現有操作在 720×440 都找得到、按得到。
- **Scope：**compact sidebar、bounded／scrollable menus、固定 active hub 入口、可操作的狀態詳情、鍵盤焦點順序、安全 confirmation defaults、長中英文文字。
- **Non-goals：**不換 UI framework、不重新實作已有 scroll／attention shortcuts、不改 daemon 的 canonical layout、不新增常駐動畫。
- **Modules：**`src/desktop_acme/{chrome,sidebar,menu,dialogs,host,canvas,shortcuts,paint,geometry}.rs`。
- **Effort／risks／dependencies：**M；風險為自繪 titlebar hit regions、DPI、terminal input 衝突。依賴沿用目前 geometry 與 shortcut 契約。

**Acceptance**
- **Human：**720×440、zh-TW／English、100%／150% DPI 下可到達所有 controls；長選單不出界；新增、切換、關閉與取消均可鍵盤完成。
- **Agent：**操作有穩定 action identity 與可觀察結果；新增 semantic metadata 不另造與 GUI 不一致的規則。
- **Control：**Quit、關閉最後分頁等高影響操作預設焦點為取消；按 Enter 不因 dialog 類型不同而意外結束工作；縮小視窗不丟失 pane。

來源：`src/desktop_acme/menu.rs::menu_rect`、`sidebar.rs`、`chrome.rs::statusbar`、`host.rs::dialog_key`。

### R3｜每個 Claude subagent 一個 read-only pane

- **Goal／why now：**實現主人已指定的觀察模型，分別查看各 subagent，而非混在父 terminal 或單一總 log。
- **Scope：**
  - 本機 Claude；tail `~/.claude/projects/<project>/<session>/subagents/agent-*.jsonl`。
  - 每個已識別 subagent 一個穩定 view identity 與獨立 read-only pane；顯示父 session、來源與 tail 狀態。
  - 支援跟隨、暫停自動捲動、選取／複製、返回父 pane、關閉檢視。
  - 事件驅動、增量讀取、bounded buffer；處理半行、截斷、輪替、格式未知、來源消失與大量檔案。
  - 沿用 daemon layout，但建立非 PTY 的 view kind；不啟動 shell 來執行 `tail`。
- **Non-goals：**不向 subagent 輸入、不代答 approval、不把讀取活動當成 Working／Done、不在第一版讀取遠端或其他 agent 的私有格式。
- **Modules：**新增專用來源 adapter；整合 `src/server/model.rs`、`src/server/desktop.rs`、`src/desktop_protocol.rs`、`src/desktop_model.rs`、`src/desktop_acme/`。借用 `src/desktop_sessions.rs` 與 `crates/crewdesk-sessions/src/discovery.rs` 的來源安全規則，不取消 Recent 對 `subagents` 的排除。
- **Effort／risks／dependencies：**L；依賴 R2、A2 fixtures、parent mapping 與新 view protocol。風險為 schema 漂移、敏感 transcript、檔案事件遺漏及大量 pane 的資源成本。

**Acceptance**
- **Human：**兩個 subagents 同時追加內容時各在自己的 pane 更新；暫停不跳回底部；關閉檢視不停止 Claude／subagent。
- **Agent：**合成 fixtures 驗證去重、重開、partial line、rotation、unknown schema；任何對 view 的 input／paste／submit 都由 domain 層拒絕。
- **Control：**只讀取核准的本機來源，不追越界 reparse／symlink；來源文字不執行為指令或 terminal escape。read-only 是此 view 的操作模型，**不是 paired-device 的權限隔離**。

## 4. Then：把多帳號與多機工作做順

### R4｜本機 GUI profiles 與帳號隔離

- **Goal／why now：**主人不必編 TOML 或記 CLI，就能選對 agent 與啟動設定。
- **Scope：**
  - 本機 profile 新增、複製、修改、移除；共用現有 name、command、args、env、cwd validation 與安全寫入。
  - 顯示 `hub › agent › profile`；pane header 顯示「啟動 profile」，不聲稱目前登入帳號。
  - 以已證實支援的 config/home 隔離方式建立 presets；Claude Code、Codex、agy、Sigma 均有可辨識入口，未知能力明示未驗證。
  - 補第二個真實 Codex 帳號與 agy 隔離測試；Sigma 另建驗證矩陣。
  - 將 profile 載入中、空清單、失敗與斷線分開，不再全部呈現為空。
- **Non-goals：**不做密碼庫、不登入第三方帳號、不搬移 credentials、不以不同 profile 名稱宣稱隔離成功、不先做遠端 editor。
- **Modules：**`src/profile.rs`、`src/profile/cli.rs`、`src/desktop_hubs.rs`、`src/desktop_model.rs`、`src/desktop_protocol.rs`、`src/desktop_acme/{dialogs,menu,terminal}.rs`。
- **Effort／risks／dependencies：**L；依賴 R2、各 CLI 的實證隔離方式與安全 metadata 契約。風險為同名不同 hub、共享 credential store、登入後切換帳號。

**Acceptance**
- **Human：**能由 GUI 建立兩個 profile、各啟動一次並辨認來源；失敗有原因，不能悄悄改用 default profile。
- **Agent：**GUI／CLI 共用 validation；合成 sentinel 證明 cwd／env 不串用；實際帳號驗證記錄 agent 版本與範圍。
- **Control：**env values 不進 wire、snapshot 或診斷；移除 profile 不刪第三方登入資料、不終止既有 pane；實際登入由主人完成。

來源：`src/profile.rs`、`src/api/cli/mod.rs`、`src/desktop_hubs.rs::request_profiles`。目前 remote API 提供 `ProfileList`，不代表已有 remote profile mutation。

### R5｜跨 hub attention 與可靠狀態摘要

- **Goal／why now：**其他機器等待主人時，不能因不是 active hub 而完全不可見。
- **Scope：**
  - 沿用目前所有 hubs 保持連線的模型，從已收到的 state 建立摘要。
  - Hub selector 顯示 connection、fresh／stale、待處理分頁。
  - 保留 Ctrl+Shift+A 的目前 hub 語意；新增明確「所有機器的待處理項目」入口。
  - 點擊後明確切換 hub／tab／pane；不背景奪焦。
- **Non-goals：**不新增全機器掃描、不要求遠端完整 transcript、不重做 agent detector。只有 `TabMeta.state` 時只報「待處理分頁」，不捏造精確 agent 數。
- **Modules：**`src/desktop_hubs.rs`、`src/desktop_model.rs`、`src/desktop_acme/{tree,host,chrome,sidebar}.rs`。
- **Effort／risks／dependencies：**M；依賴 R2。風險為 stale counts、重複 pane IDs、切換期間 action 誤送。

**Acceptance**
- **Human：**另一 hub 的 blocked tab 可從固定入口找到；斷線明示 stale，不能誤認為已完成。
- **Agent：**以 `(hub_id, tab_id, pane_id)` 路由；重連與切換 fixtures 證明輸入不被改送別台。
- **Control：**不因 attention 自動送字、批准或切換正在輸入／IME composition 的焦點；離線 action 不排隊自動重播。

來源：`src/desktop_hubs.rs`、`src/desktop_protocol.rs::TabMeta`、`src/desktop_acme/host.rs::attention_targets`。

### R6｜Windows onboarding 與安裝包收尾

- **Goal／why now：**讓主人在下一台 Windows 電腦從開啟程式到第一個 pane，少靠 CLI、少猜缺什麼。
- **Scope：**先完善 portable package 與首次啟動頁；檢查 bundled runtime、顯示明確缺件與修復入口；完成 ConPTY runtime／授權輸入後再完成 installer。
- **Non-goals：**不自動下載或登入 agents、不預設 autostart、不自動開 LAN／firewall、不把安裝成功當成 agent ready。
- **Modules：**Windows packaging／installer、`src/desktop_acme/{dialogs,prefs,host}.rs`、`src/desktop_sessions.rs`、`docs/crewdesk-hub.md`。
- **Effort／risks／dependencies：**M；依賴 R1 notices、R4 profiles 與 ConPTY runtime 輸入。缺輸入時先交付可驗證 portable flow，不做空殼 installer。

**Acceptance**
- **Human：**乾淨 Windows 10 環境可用 GUI 啟動一個已安裝的 agent；未安裝或缺 runtime 時知道缺項，且能跳過 LAN。
- **Agent：**package manifest／版本與 prerequisite 結果可供診斷；不靠讀取 credential store 判斷可用性。
- **Control：**下載、系統修改、取代正在使用的 binary、重啟服務均不默認授權。

## 5. Later：有證據再擴張

### R7｜現有協作能力的輕量 GUI

- **Goal／why now：**若主人實際使用 Crew CAR tasks，再減少查詢 offer、lease、handoff 的 CLI 往返。
- **Scope：**task／inbox 清單、offer 與 accepted 區分、lease／結果、人工介入；automation 先顯示 plan，再明確執行。
- **Non-goals：**不造第二套 scheduler、agent controller 或自主雲端工作流。
- **Modules：**`src/collab/{policy,tasks,human,adapters,daemon}.rs`、`src/automation/{workflow,orchestrator}.rs`、GUI adapter。
- **Effort／risks／dependencies：**M；依賴 R5 的來源識別與實際使用需求。風險為把 delivery 誤當 acceptance，或 GUI 與 daemon policy 分歧。

**Acceptance**
- **Human：**能分辨已提議、待接受、執行中及完成；能依現有規則干預。
- **Agent：**仍須 verified identity、`task accept` 與 lease；GUI 不另建任務真相。
- **Control：**沿用 human authority；執行、GitHub writes、hosted CI 仍為明確 opt-in。

來源：`src/collab/mod.rs`、`src/collab/policy.rs`、`docs/design/crew-car.md`、`src/automation/mod.rs`。

### R8｜遠端能力延伸

- **Goal／why now：**只有本機 R3／R4 穩定且主人確實需要，才減少遠端管理往返。
- **Scope：**遠端 hub 的 subagent view，以及受 capability negotiation 保護的 profile management；來源讀取與 profile resolution 都在來源 hub。
- **Non-goals：**不掛載遠端 home、不跨 hub 複製 credentials、不引入「配對後只有 read-only 權限」的誤導角色。
- **Modules：**`src/desktop_protocol.rs`、`src/server/desktop.rs`、`src/net/`、`src/profile.rs`、R3 adapter。
- **Effort／risks／dependencies：**L；依賴 R3、R4、R5，以及獨立安全 review。風險為敏感資料傳輸、版本落差與錯 hub mutation。

**Acceptance**
- **Human：**操作前後皆能辨認遠端來源；舊 hub 顯示不支援，不偷偷在本機執行。
- **Agent：**能力協商、bounded streaming、斷線／重連與 idempotency 有混合版本 fixtures。
- **Control：**TLS／pinning／撤銷不退步；paired device 仍等同本機使用者，功能能力限制不包裝成 security boundary。

## 6. Progress checklist 的處置

| 現有缺口 | 歸屬與關閉方式 |
|---|---|
| 拖曳、貼齊、邊緣縮放、150% DPI、`▾` 實體操作 | R2；以實際 Windows 視窗證據關閉 |
| 兩台實機 LAN、UAC、新 LAN dialogs | R1；loopback 不替代實機 |
| elevated shell／relay DACL、U1–U4 | R1；核對現況與歷史 finding，不照抄舊結論 |
| 本機替換為 0.8.0 | R1 的主人授權操作；發布不等於已安裝 |
| 第二個 Codex 帳號、agy 隔離 | R4；未完成前保持「未驗證」 |
| Claude 子代理檢視 | R3 |
| 第三方 notices | R1；作為後續 package gate |
| Installer／ConPTY runtime | R6 |
| Linux／Armbian 執行 | later 的相容性驗證；不因此投入第二套桌面 UI |
| CrewDesk hosted CI | 保留需授權狀態；本機驗證不冒稱 hosted CI |
| 舊 PR #2、已上傳 OpenAI 檔案、是否開 SSH | 主人決策佇列，非產品開發依賴；不自行關閉、刪除或開放 |
| `target/r11-*`、AcmeUI／CrewDesk worktrees、cleanup script | 獨立維護工作；先盤點 ownership／未提交內容，再取得刪除授權 |

來源：`docs/team/crewdesk-progress.md`。

## 7. 建議不要做

- **不要重寫 GUI stack。**現行 AcmeUI 已承載 native shell；換 Electron、WebView、GPUI 或另一 renderer 不直接解決主人痛點。
- **不要先做泛用 agent orchestration dashboard。**現有 `collab` 與 `automation` 已有規則，新增控制平面會增加狀態分歧。
- **不要做假的 read-only LAN role。**完整 local-user 權限是明確契約；一個唯讀畫面不能限制 paired device 執行其他命令。
- **不要做 credentials 同步／統一登入。**隔離與來源識別比密碼搬運更重要；成本與風險遠高於 profile editor。
- **不要做全 home transcript 搜尋、全網 discovery 或常駐逐檔 polling。**不利隱私、CPU 與可理解性。
- **不要自動修 ACL、忽略 changed pin、擴大 CIDR 或開 Public firewall。**「少 CLI」不能變成「少授權」。
- **不要把所有 agents 的 subagent 格式一次支援。**先完成 Claude 的可驗證閉環；agy／Sigma 未知格式明示 unknown。
- **不要先加 token／費用儀表板、排行榜或永久動畫。**資料權威性不足，且不解決目前主要操作成本。
