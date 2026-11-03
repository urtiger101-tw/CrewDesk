# CrewDesk

CrewDesk 是此儲存庫的獨立產品。CLI／daemon 使用 `crewdesk-cli.exe`，規劃中的原生 GUI 使用 `crewdesk.exe`；套件內 `crew.exe` 只會拒絕執行並提示新指令。設定與資料位於 `%APPDATA%\crewdesk`，socket 為 `crewdesk-*.sock`，只讀取 `CREWDESK_*` 控制設定，沒有原始 Crew/tmuxlike 遷移或探測。現有 Crew 不在操作範圍內。

CrewDesk is a separate product. Use `crewdesk-cli` for CLI/daemon commands. See [CLI isolation and W1 validation prerequisites](docs/crewdesk-cli.md) and [the CrewDesk skill](skills/crewdesk/SKILL.md). GUI, installer and runtime acceptance remain NOT_RUN at this foundation stage. Original Crew release links below are retained history, not CrewDesk downloads.

跨平台終端多工器（terminal multiplexer），以 Rust 撰寫，功能類似 tmux / herdr。主要支援 **Windows** 與 **Linux**，相容 **macOS**。

A cross-platform terminal multiplexer written in Rust, inspired by tmux and herdr. Primary targets: **Windows** and **Linux**; also works on **macOS**.

## 原始 Crew 0.6.0 歷史

[下載 Windows 版本](https://github.com/urtiger101-tw/Crew/releases/tag/v0.6.0)：
新增明確代理續接、工具列分隔線與 F1 切換、daemon 診斷、Windows 圖片貼上、
agentcmd 外掛與持久化代理收件匣。此為原始 Crew 的歷史版本資訊。
本次採本機乾淨建置，hosted CI 未執行，CI／Release workflows 維持停用。
Claude Code 輸入區中文缺字／重疊（U1）列為已知問題，IME 即時組字未驗證；
U4 submit 與 U5 狀態語意整合延後。附 portable ZIP 與 unsigned installer；
完整安裝生命週期仍受既有 Windows App Control 阻擋，不能宣稱已完成驗收。
詳細範圍見 [0.6.0 發行說明](docs/releases/v0.6.0.md)。

## Agent 自動化（開發版）

新增可獨立執行的自動化 CLI：`crewdesk-cli orchestrator plan|run|status` 依任務依賴、
能力、檔案範圍與預算派工；透過 JSON adapter 整合外部模型路由器。
`crewdesk-cli workflow plan|advance|run` 推進 PR、獨立 review 與 CI，將證據綁定目前 head。
設定、可執行範例及限制見 [Agent 自動化](docs/team/automation/README.md)。

## 原始 Crew 0.5.0 歷史：任務呈現、跨工作區分頁與多機協作

後續 PR、CI 與 GitHub Release 位於
[urtiger101-tw/Crew](https://github.com/urtiger101-tw/Crew)。
此為原始 Crew 的歷史版本資訊。

0.5.0 延續既有 workspace、Git worktree、agent hooks、事件串流與 Inno Setup，
加入五項 Herdr 行為對齊：

- **Metadata 顯示模板**：pane／workspace 標題、agent 顯示名稱、狀態文字與
  `$token` 模板；API 與側邊欄共用結果，保留 TTL、來源序號及明確 agent 身分。
  詳見 [呈現與模板](docs/metadata-display.md)。
- **跨工作區搬移分頁**：整個 tab 連同窗格、執行中的 PTY 與 agent 搬到另一個
  workspace，保留 ID、程序與版面。詳見 [搬移規則](docs/workspace-move.md)。
- **SSH federation**：保存主機、查詢與操作遠端 API，合併查看各主機工作區與
  agent，透過互動選單進入真正的 SSH 終端。詳見 [SSH federation](docs/ssh-federation.md)。
- **外掛市場與動作**：內建離線目錄、選用 GitHub 搜尋、檢視／安裝／更新、
  本地開發連結、啟停、動作執行與日誌。詳見 [外掛](docs/plugins.md)。
  [agentcmd 逐指令模組](docs/plugins.md#agentcmd-utilities)
  可個別啟用工具，僅影響新窗格。
- **自動 agent 種類偵測**：依實際程序提供種類提示，明確 hook 回報仍優先，
  種類提示不推進 agent wait。詳見 [程序偵測](docs/agent-detection.md)。

完整範圍與其餘差異列於 [功能對齊表](docs/herdr-parity.md)。Crew 保留自己的
CLI、socket 協定與外掛格式；字串模板、federation selector 及外掛 actions 各有
明確範圍，並未實作 Herdr 的所有模板格式、遠端 pane 嵌入或外掛事件引擎。

本輪改用 [本機驗證與原生打包](docs/local-validation.md)，不啟動 GitHub-hosted
runner。發行紀錄會列出實際通過的平台；Linux 驗證不代表 Windows 安裝包或
macOS 已驗證。既有 [Windows Inno Setup 流程](docs/windows-install.md) 可由
Windows 本機執行，保留全部安裝／升級／解除安裝驗收。

```sh
crewdesk-cli workspace create backend --cwd /path/to/repo --env ROLE=backend
crewdesk-cli workspace list
crewdesk-cli tab create tests --workspace backend --command "cargo test"
crewdesk-cli worktree create --repo /path/to/repo --path /path/to/repo-review --branch review
crewdesk-cli pane list
crewdesk-cli integration list
crewdesk-cli integration doctor
crewdesk-cli events list --limit 100
```

已取得資源 ID 後，可以排序與回報標記：

```sh
crewdesk-cli workspace move w3 --index 0
crewdesk-cli tab move t4 --index 0 --workspace w1
crewdesk-cli pane report-metadata p1 --source task:hook --token "task=修正登入" --seq 1 --ttl-ms 60000
crewdesk-cli workspace report-metadata w1 --source build:ci --token build=running --seq 1
crewdesk-cli tab move t4 --workspace w1 --to-workspace w2 --index 0
crewdesk-cli pane report-metadata p1 --source task:hook --title '登入修正' --seq 2
crewdesk-cli set sidebar-pane-template '$title · $task'
crewdesk-cli plugin marketplace list
crewdesk-cli plugin install crew.workspaces --yes
crewdesk-cli plugin action invoke list --plugin crew.workspaces
```

同層排序的 `--index` 是移動前清單的插入槽（`0..數量`），尾槽表示移到最後；
原位置前後兩個槽都是 no-op。跨工作區搬移使用目的工作區的插入槽；省略時附加
至最後。ID 僅為範例，實際請使用建立或查詢回應中的 ID。

設定好 OpenSSH alias、host key、驗證方式與已啟動的遠端 Crew 後：

```sh
crewdesk-cli machine add buildbox --label Build --binary /opt/crewdesk/bin/crewdesk-cli
crewdesk-cli --machine Build workspace list
crewdesk-cli federation
```

`federation` 中用方向鍵選工作區、Enter attach、`r` 更新、`q` 離開；遠端終端
沿用 `Ctrl-b d` detach。Crew 不會自動部署、啟動或重啟遠端 daemon。

建立 workspace／tab／worktree 預設不切換使用者焦點；加 `--focus` 才切換。
`workspace` 與 `tab` 的穩定 ID 為 `wN` 和 `tN`，重新命名及重啟後保留；
`pN` 窗格 ID 則需在重啟後重新查詢。`worktree remove` 拒絕 dirty、untracked、
ignored、locked、primary 與 Crew 已知使用中的 checkout，保留 Git branch。
Linux 另檢查窗格當前前景行程與 shell 的目錄；Windows／macOS 使用已知啟動目錄。
其他程序或檢查後的目錄切換仍由使用者協調，Git 不提供跨程序使用鎖。

### CrewDesk 隔離

使用 `CREWDESK_HOME` 可指定絕對路徑的私有根目錄；其他路徑覆寫也必須為絕對路徑。原始 Crew 的 roaming/local 資料與 release 執行檔目錄及其別名會被拒絕。CrewDesk 不探測、不沿用舊設定或狀態，不需要停止既有 Crew。詳見 [CLI 邊界](docs/crewdesk-cli.md)。

### 給工具與 agent 的 JSON 串流

`crewdesk-cli api serve` 在 stdin/stdout 使用逐行 JSON。每個回覆保留 `id`；等待中的請求
不會阻擋其他請求。`params.args` 使用 CLI 的參數陣列，沒有 shell 二次解析。
這是 Crew 的版本化介面，與 Herdr 的原生 socket 協定不同。

```json
{"id":1,"method":"workspace.list","params":{"args":[]}}
{"id":2,"method":"pane.read","params":{"args":["p1","--lines","40"]}}
{"id":3,"method":"events.wait","params":{"args":["--after","12","--timeout","30000"]}}
```

執行 `crewdesk-cli api schema` 列出支援方法。事件的 `cursor` 用於讀取下一頁；`epoch`
識別一次 server 執行。`events_lost: true` 表示超過 512 筆保留範圍，應重新取得
snapshot；舊 epoch 會回 `server_restarted`。事件 `pane.output` 只提供位元組數，
讀取內容請使用 `pane read`。更多範例見 [自動化說明](docs/automation.md)。

## 功能 Features

- 伺服器／客戶端架構：工作階段（session）在背景持續執行，可 detach / attach
  Client/server architecture: sessions keep running in the background; detach and re-attach anytime
- 多個視窗（分頁）＋狀態列 · Multiple windows (tabs) with a status bar
- 水平／垂直分割窗格、切換焦點、調整大小、縮放、關閉 · Horizontal/vertical splits, focus movement, resize, zoom, close
- tmux 風格前綴鍵（預設 `Ctrl-b`）· tmux-style prefix key (default `Ctrl-b`)
- 捲動回溯（scrollback）與捲動模式 · Scrollback with scroll mode
- 滑鼠：點選聚焦窗格（含側邊欄列與窗格標題列）、點狀態列切換視窗、點 session 名稱開啟選單、點計數跳到需要處理的窗格、滾輪捲動；點擊會取消等待中的前綴鍵 · Mouse: click to focus panes (including sidebar rows and pane title rows), click a window label to switch windows, click the session name to open the chooser, click the counters to jump to the next pane needing attention, wheel to scroll; any click cancels a pending prefix
- Agent 狀態處處可見：▲ 等待你（blocked）、◆ 完成未查看（done）、● 執行中（working）、○ 閒置（idle）；顯示於狀態列計數、視窗標籤、窗格標題列、側邊欄與選單，每種狀態都有符號與文字，不只靠顏色（見下方「狀態符號」）
  Agent status everywhere: ▲ blocked, ◆ done, ● working, ○ idle — in the status-bar counts, window labels, pane title rows, the sidebar and the chooser; every state has a glyph and a word, not just a color (see Status glyphs below)
- 側邊欄（studio：`prefix b`；Aurora：`prefix B`）：依 session 分組列出每個窗格的狀態與 blocked 訊息，適合同時監看多個 AI agent；終端機太窄時自動隱藏
  Sidebar (studio: `prefix b`; Aurora: `prefix B`): panes grouped by session with their state and blocked message, handy for watching several AI agents; hidden automatically when the terminal is too narrow
- 需要處理的窗格：`prefix Tab` / `prefix BTab` 跳到下一個／上一個等待你或完成未查看的窗格（blocked 優先，跨 session）；背景窗格變為 blocked 時顯示提示
  Next attention: `prefix Tab` / `prefix BTab` jump to the next / previous pane that needs you (blocked first, then done, across sessions); a background pane turning blocked shows a toast
- 窗格標題列：分割視窗中，有 agent 回報或標籤的窗格顯示狀態與窗格 ID，例如 `▲ claude · blocked`（`pane-titles`）
  Pane title rows: in split windows, panes with an agent report or label show their state and pane ID, e.g. `▲ claude · blocked` (`pane-titles`)
- 頂列功能鍵工具列：最上一列顯示 `F1`–`F12` 按鈕（標籤依語言切換），點擊或以 `prefix` + `F<n>` 執行；`toolbar` 可關閉，`[[toolbar_buttons]]` 可自訂
  Function-key toolbar: a top row of `F1`–`F12` buttons (labels follow the language), run by clicking or with `prefix` + `F<n>`; `toolbar` turns it off and `[[toolbar_buttons]]` customizes it
- 按鍵提示列（which-key）：按下前綴鍵後，狀態列列出常用按鍵，內容取自目前的按鍵設定
  Which-key bar: after the prefix, the status bar lists the common keys, taken from your current bindings
- 確認提示：互動式 `x`、`&` 與選單中 session／視窗列的 `x` 會先以 y/n 確認（`confirm-close`）；指令列、CLI 與 API 仍立即執行
  Confirmations: interactive `x`, `&` and the chooser's `x` on session and window rows ask y/n first (`confirm-close`); typed commands, the CLI and the API still run at once
- 主題與無色模式：`[theme]` 提供 studio / terminal / dark / light / mono 預設並可逐項覆寫顏色；支援 `NO_COLOR`、`TERM=dumb` 與 `CREWDESK_ASCII=1`（改用 ASCII 字元）
  Themes: `[theme]` presets studio / terminal / dark / light / mono with per-token color overrides; honors `NO_COLOR`, `TERM=dumb` and `CREWDESK_ASCII=1` (ASCII glyphs)
- 複製模式：vi 風格游標移動與選取（`v` 字元 / `V` 整行），`y` 複製；滑鼠拖曳選取自動複製；`prefix ]` 貼上；同時透過 OSC 52 寫入系統剪貼簿
  Copy mode with vi-style movement and selection (`v` / `V`, `y` to yank), mouse-drag selection, `prefix ]` to paste, system clipboard via OSC 52
- `:` 指令列，支援 tmux 風格指令 · `:` command prompt with tmux-style commands
- 自訂按鍵（config.toml 的 `[bind]` / `unbind`，或執行期 `bind-key` / `unbind-key`）· Custom key bindings
- Session／視窗／窗格選單（`prefix s` / `g`），可依狀態篩選；`prefix w` 為類似 Alt+Tab 的視窗切換器 · Interactive session/window/pane tree chooser (`prefix s` / `g`), filterable by state; `prefix w` is an Alt+Tab-like window switcher
- 重新命名視窗（`prefix ,`）與 session（`prefix $`）；視窗名稱自動依前景程式命名（手動命名後停止）
  Rename window / session; windows auto-named after the foreground process (Linux/macOS) until renamed manually
- 不需重啟即可重新載入設定（`prefix r` 或 `source-file`）· Reload config without restarting (`prefix r` / `source-file`)
- TOML 設定檔；側邊欄與狀態列支援中日韓全形字寬 · TOML config; CJK-width-aware sidebar/status bar
- 平台後端：Windows 使用 ConPTY + Named Pipe；Linux/macOS 使用 PTY + Unix socket
  Backends: ConPTY + named pipes on Windows; PTY + unix sockets on Linux/macOS
- JSON 自動化 API：`crewdesk-cli pane|agent|session|api ...` 以 JSON 列出／分割／輸入／讀取窗格，回報與等待 agent 狀態（見下節）
  JSON automation API: `crewdesk-cli pane|agent|session|api ...` lists, splits, types into and reads panes, and reports and waits on agent state (see below)
- 版面保存：伺服器重啟後還原 session、視窗、分割與窗格目錄（Linux 為即時目錄，其他平台為啟動目錄）（`persist`）
  Layout persistence: sessions, windows, splits and pane directories are restored after a server restart (live directories on Linux, start directories elsewhere) (`persist`)

## 狀態符號 Status glyphs

| 狀態 State | 符號 Glyph | ASCII | 意義 Meaning | 預設顏色 Default color |
|---|---|---|---|---|
| working | `●` | `@` | 執行中 Busy | 黃 yellow |
| blocked | `▲` | `!` | 等待核准或提問 Waiting for approval or a question | 紅 red |
| done | `◆` | `+` | 閒置，且有尚未查看的輸出 Idle, output not yet viewed | 綠 green |
| idle | `○` | `-` | 閒置 Idle | 灰 gray |
| unknown | `?` | `?` | 無法判斷，不代表已完成 Cannot classify; does not mean finished | 灰 gray |

- 符號形狀各不相同，不靠顏色區分；側邊欄與窗格標題列另附狀態文字。介面顏色可用 `[theme]` 覆寫；`terminal` 預設跟隨終端機配色。
  The shapes differ, so color is not needed to tell them apart; the sidebar and pane titles also print the word. Chrome colors can be changed with `[theme]`; the `terminal` preset follows your terminal palette.
- 視窗標籤顯示其窗格中最需要注意的狀態（▲ > ◆ > ● > ?；全部閒置時不顯示）；狀態列計數只列 ▲ ◆ ●，零不顯示。標籤旗標：`*` 目前視窗、`Z` 已縮放、`!` 有尚未查看的輸出。
  A window label shows its most urgent pane state (▲ > ◆ > ● > ?; hidden when all panes are idle). The status-bar counts list ▲ ◆ ● only; zeros are hidden. Label flags: `*` current window, `Z` zoomed, `!` output not yet viewed.

## 安裝 Install

CrewDesk 套件與安裝驗收尚未執行。開發套件必須同時包含 `crewdesk-cli.exe` 與 refusal-only `crew.exe` guard；未來 GUI 為 `crewdesk.exe`。舊的 Crew releases／Inno Setup 文件僅保留作歷史參考，不適用於此 fork。建置與測試先遵循 [W1 前置條件](docs/crewdesk-cli.md#w1-validation-prerequisites)。

## 使用 Usage

```sh
crewdesk-cli                        # 連到最近的 session，沒有則建立 / attach last session or create one
crewdesk-cli new -s work            # 建立名為 work 的 session / new session "work"
crewdesk-cli attach -t work         # 重新連線 / re-attach (alias: a)
crewdesk-cli ls                     # 列出 sessions / list sessions
crewdesk-cli kill-session -t work   # 關閉 session
crewdesk-cli kill-server            # 關閉伺服器與所有 session
crewdesk-cli keys                   # 顯示快捷鍵 / show key bindings
crewdesk-cli new -d -s bg           # 在背景建立 session / create a session without attaching
crewdesk-cli send-keys -t bg 'echo hi' Enter   # 輸入文字或按鍵 / type text or keys
crewdesk-cli capture-pane -p -t bg  # 印出窗格內容 / print the pane's visible text
crewdesk-cli source-file            # 重新載入設定 / reload config in the running server
crewdesk-cli set mouse off          # 任何伺服器指令皆可從命令列執行 / run any server command from the shell
```

## 快捷鍵 Key bindings

先按前綴鍵 `Ctrl-b`，再按 / Press the prefix `Ctrl-b`, then:

| 按鍵 Key | 動作 Action |
|---|---|
| `c` | 新視窗 New window |
| `n` / `p` | 下一個／上一個視窗 Next / previous window |
| `0`–`9` | 選擇視窗 Select window |
| `%` or `\|` | 左右分割 Split left/right |
| `"` or `-` | 上下分割 Split top/bottom |
| 方向鍵 Arrows / `h j k l` | 移動焦點 Move focus |
| `Ctrl`/`Alt`+方向鍵, `H J K L` | 調整窗格大小 Resize pane |
| `o` | 下一個窗格 Next pane |
| `{` / `}` | 與前一個／下一個窗格交換位置 Swap with previous / next pane |
| `Shift+Left` / `Shift+Right` | 將目前分頁往左／右移一格 Move current tab left / right |
| `Tab` / `BTab` | 下一個／上一個需要處理的窗格（blocked 優先，再 done，跨 session）Next / previous pane needing you (blocked first, then done; across sessions) |
| `z` | 縮放（最大化）窗格 Zoom pane |
| `Space` | 輪換五種版面 Cycle five layouts (`next-layout`) |
| `M-1`…`M-5` | 等寬直欄、等高橫列、主橫列、主直欄、方格 Equal columns, equal rows, main row, main column, tiled |
| `x` | 關閉窗格（y/n 確認）Kill pane (asks y/n) |
| `&` | 關閉視窗（y/n 確認）Kill window (asks y/n) |
| `[` / `PgUp` | 複製模式 Copy mode（見下 see below）|
| `]` | 貼上緩衝區 Paste buffer |
| `:` | 指令列 Command prompt |
| `,` | 重新命名視窗 Rename window |
| `$` | 重新命名 session Rename session |
| `s` / `g` | Session／視窗／窗格選單（見下節）Session/window/pane chooser (see below); `g` is an alias |
| `w` | 視窗切換器（類似 Alt+Tab）：只列視窗，預設選上一個用過的視窗，`w`／`Tab` 下一個、`Shift+Tab` 上一個、`Enter` 切換；`C-b w Enter` 即在最近兩個視窗間來回 Window switcher (Alt+Tab-like): window rows only, opens on the last-used window; `w`/`Tab` next, `Shift+Tab` previous, `Enter` switches, so `C-b w Enter` toggles the last two windows |
| `(` `)` | 上一個／下一個 session Previous / next session |
| `a` | 手動跳到需要處理的窗格 Next attention |
| `b` | studio：側邊欄；Aurora：工作區樹 Studio sidebar / Aurora workspace tree |
| `B` | Aurora：切換側邊欄 Aurora status sidebar |
| `F` | 自動焦點 off/on 切換 Toggle auto-focus |
| `;` | 回到自動／attention 跳轉前的窗格 Return to previous pane (`last-pane`) |
| `r` | 重新載入設定 Reload config |
| `?` | 列出按鍵 List key bindings (`j/k/Space` 捲動 scroll) |
| `d` | 離開（detach）Detach |
| `Ctrl-b` | 傳送前綴鍵給程式 Send prefix to the program |

按下前綴鍵後，狀態列改為「按鍵提示列」（which-key bar），列出常用按鍵與用途，內容取自目前的按鍵設定，改綁後會跟著變。沒有逾時：下一個按鍵、`Esc` 或點擊會結束它。未綁定的按鍵會顯示 `C-b X is not bound (C-b ? lists keys)`。`confirm-close` 開啟時，`x` 與 `&` 會詢問 `kill pane p2 (…)? (y/n)`，按 `y` 執行，其他鍵取消。
After the prefix, the status bar becomes a which-key bar listing the common keys and their uses, taken from your current bindings, so rebinding is reflected. It does not time out: the next key, `Esc` or a click ends it. An unbound key shows `C-b X is not bound (C-b ? lists keys)`. With `confirm-close` on, `x` and `&` ask `kill pane p2 (…)? (y/n)`: `y` runs it, any other key cancels.

工具列按鈕（頂列）：`prefix` 後按 `F1`–`F12` 執行第 n 個按鈕；若該鍵已有自訂綁定（`bind`），以綁定為準。`toolbar_fkeys = true` 時，不加前綴的 `F2`–`F12` 直接執行按鈕，不再送到窗格內的程式。點擊按鈕亦會執行（輸入列開啟時點擊無作用）。`F10`（關閉）與 `x` 相同：`confirm-close` 開啟時先以 y/n 詢問。
Toolbar buttons: `prefix` then `F1`–`F12` runs button n; a custom binding (`bind`) on that key wins. With `toolbar_fkeys = true`, plain `F2`–`F12` run the buttons directly and no longer reach the program in the pane. Clicking a button runs it too (not while a prompt is open). F10 (close) works like `x`: with `confirm-close` on it asks y/n first.

不按前綴也能回看輸出：`Shift+↑`／`Shift+↓` 逐行捲動目前窗格的先前輸出，`Shift+PgUp`／`Shift+PgDn` 整頁捲動；捲離底部即進入捲動模式（可接著用複製模式按鍵），捲回底部自動結束。不加 Shift 的方向鍵仍交給 shell（指令歷史）。全螢幕程式（alternate screen，如 vim）照常收到按鍵；唯一例外是複製模式中已有選取範圍時，按鍵仍歸複製模式。`scroll_keys = false` 可關閉。
Browse earlier output without the prefix: `Shift+Up`/`Shift+Down` scroll the active pane one line, `Shift+PgUp`/`Shift+PgDn` one page. Scrolling off the bottom enters scroll mode (copy-mode keys then work); scrolling back to the bottom leaves it. Plain arrows still go to the shell (history). Full-screen apps (alternate screen, e.g. vim) still receive the keys, except while a copy-mode selection is active, which keeps them. Turn off with `scroll_keys = false`.

### 複製模式 Copy mode

| 按鍵 Key | 動作 Action |
|---|---|
| `h j k l` / 方向鍵 arrows | 移動游標 Move cursor（到頂/底自動捲動 scrolls at edges）|
| `w` / `b` | 下一個／上一個字 Next / previous word |
| `0` / `$` | 行首／行尾 Line start / end |
| `H` / `L` | 畫面頂／底 Top / bottom of screen |
| `PgUp` `PgDn` / `C-b` `f` / `u` `d` | 翻頁／半頁 Page / half page |
| `g` / `G` | 最舊／最新 Oldest / newest |
| `v` or `Space` | 開始字元選取 Start character selection |
| `V` | 整行選取 Line selection |
| `y` / `Enter` | 複製並離開 Copy and exit |
| `Esc` | 取消選取（再按離開）Clear selection (again to exit) |
| `q` | 離開 Exit |

滑鼠：在窗格內拖曳即選取，放開時自動複製（含 OSC 52 系統剪貼簿）。
Mouse: drag inside a pane to select; releasing copies (also to the system clipboard via OSC 52).

拖曳窗格**標題列**到同一分頁的另一個窗格，放開即交換位置；拖曳底部的**分頁標籤**可調整順序（放在目標標籤左半部為插入其前、右半部為插入其後）。移動至少兩個字元格才算拖曳；`Esc` 或放到有效區域外可取消。窗格 ID、執行中的程序與 shell 狀態保留，版面比例不變，焦點跟著原窗格。標題列隱藏時可用 `prefix {`／`prefix }` 或 `crewdesk-cli pane swap p1 p2`。

Drag a pane **title** onto another pane in the same tab to swap their positions on release. Drag a bottom **tab label** to reorder it: the target label's left half inserts before it, and its right half inserts after it. Move at least two cells to start a drag; Escape or dropping outside a valid target cancels it. Pane IDs, running processes, shell state, split ratios and pane focus are preserved. With titles hidden, use `prefix {` / `prefix }` or `crewdesk-cli pane swap p1 p2`.

### 剪貼簿圖片 Clipboard images

在 Windows 本機附加的 Crew 視窗按 **Ctrl+Alt+V**，即可將系統剪貼簿中的圖片保存成 PNG，並把帶引號的完整路徑貼入目前窗格，不會自動送出 Enter。若外層終端機有把 **Ctrl+V** 傳給 Crew，也支援直接貼圖；Windows Terminal 可能先攔截 Ctrl+V，此時使用 Ctrl+Alt+V。純文字貼上與 `prefix ]` 的文字緩衝區功能維持不變。

Press **Ctrl+Alt+V** in a locally attached Windows Crew client to save the clipboard image as a PNG and paste its quoted absolute path into the focused pane, without submitting Enter. **Ctrl+V** also handles images when the terminal delivers that key to Crew. If Windows Terminal intercepts it, use Ctrl+Alt+V. Ordinary text paste and `prefix ]` keep their existing behavior.

圖片保留在 Windows `%LOCALAPPDATA%\crew\clipboard`；使用完畢後可自行清理。CLI agent 能否顯示附件預覽由該 agent 決定，Crew 負責保存與貼入路徑。遠端 SSH 主機無法直接讀取這些本機檔案，須另外傳送圖片。剪貼簿為空或讀取失敗會顯示提示，不會中斷 Crew。

Images are retained under `%LOCALAPPDATA%\crew\clipboard` on Windows. Native PNG data is preserved directly, including transparency; Bitmap conversion uses built-in Windows PowerShell and .NET. No additional package is required. Linux/macOS image paste is not implemented. Attachment previews depend on the receiving CLI agent. Remote SSH hosts need a separate file transfer. An empty clipboard or read failure displays a notice without ending Crew.

### 選單 Chooser（`prefix s` / `w` / `g`）

`prefix w` 開啟同一個選單，但只列視窗、預設選上一個用過的視窗（Alt+Tab 會被 Windows 攔截，終端機收不到，故以此替代）；在其中按 `w` 也會前進一列、按 `a` 回到完整樹狀。
`prefix w` opens the same chooser with window rows only, on the last-used window (Windows itself takes Alt+Tab, so terminals never see it); there `w` also steps forward and `a` returns to the full tree.

| 按鍵 Key | 動作 Action |
|---|---|
| `j` `k` / `↑` `↓` | 移動選取 Move selection |
| `Tab` / `Shift+Tab` | 移動選取，到頭尾時循環 Move selection, wrapping at either end |
| `Enter` | 跳到該列：session、視窗或窗格（窗格列會聚焦該窗格）Jump to the row (a pane row focuses that pane) |
| `b` `w` `d` `i` | 只顯示 blocked／working／done／idle 的窗格（連同上層列）Show only panes in that state, with their parent rows |
| `a` | 取消篩選 Show all |
| `x` | 關閉選取的 session 或視窗（y/n 確認）Kill the selected session or window (asks y/n); on a pane row use `C-b x` |
| `Esc` / `q` | 關閉 Close |

其他按鍵會被忽略，選單保持開啟。滑鼠點擊會關閉選單，滾輪移動選取。
Other keys are ignored and the chooser stays open. A mouse click closes it; the wheel moves the selection.

### 指令列與改名輸入 Prompt editing（`:` `,` `$`）

| 按鍵 Key | 動作 Action |
|---|---|
| `←` `→` / `Ctrl-b` `Ctrl-f` | 移動游標 Move cursor |
| `Home` / `Ctrl-a`，`End` / `Ctrl-e` | 行首／行尾 Start / end of line |
| `Backspace` / `Ctrl-h`，`Delete` | 刪除游標前／後的字元 Delete before / after the cursor |
| `Ctrl-w` | 刪除前一個詞 Delete the previous word |
| `Ctrl-k` / `Ctrl-u` | 刪到行尾／行首 Delete to end / start of line |
| `↑` `↓` | `:` 指令歷史（最近 50 筆）Command history, last 50 (`:` prompt only) |
| `Enter` / `Esc` | 執行／取消 Run / cancel |

## 指令 Commands

可在 `prefix :`、`bind`、`commands = [...]`、文字設定檔或命令列（`crewdesk-cli <command>`）使用。
Usable from `prefix :`, key bindings, `commands = [...]`, plain command files, or the shell (`crewdesk-cli <command>`).

```
split-window [-h|-v] [--command TEXT]   new-window [-n NAME] [--command TEXT]   rename-window [NAME]
rename-session [NAME]         kill-pane   kill-window     kill-session   kill-server
select-pane -L|-R|-U|-D|-t :.+                            resize-pane -L|-R|-U|-D [N] | -Z
select-layout even-horizontal|even-vertical|main-horizontal|main-vertical|tiled
next-layout
next-window  previous-window  select-window -t N          copy-mode [-u]   paste-buffer
choose-tree  switch-client -n|-p  detach-client           toggle-sidebar   command-prompt
source-file [PATH]            set OPTION VALUE            display-message TEXT   list-keys
bind-key KEY COMMAND...       unbind-key KEY | -a         send-prefix
next-attention [-p]           confirm-before [-p TEXT] CMD
kill-session -t NAME          kill-window -t SESSION:IDX
```

- `next-attention [-p]`：跳到下一個（`-p`：上一個）需要處理的窗格。從 CLI 執行時印出如 `p2 blocked` 並聚焦該窗格；沒有時 exit 1。Jump to the next (`-p`: previous) pane needing attention. From the CLI it prints e.g. `p2 blocked` and focuses the pane; with none it exits 1.
- `confirm-before [-p TEXT] CMD`：先以 y/n 詢問，再執行 CMD；`-p` 指定提問文字，省略時說明目標與其狀態。`confirm-close off`，或沒有連線的客戶端時，直接執行。Ask y/n, then run CMD; `-p` sets the question (otherwise it names the target and its state). It runs at once when `confirm-close` is off or no client is attached.
- `kill-session -t NAME`；`kill-window -t SESSION:IDX`（只給 `SESSION` 時為其目前視窗）。`kill-session -t NAME`; `kill-window -t SESSION:IDX` (with only `SESSION`, its current window).

按鍵名稱 Key names: `c`, `%`, `C-a`, `M-x`, `C-M-Left`, `Up`, `PageUp`, `F5`, `Space`, `Enter`, `Escape`, `BSpace`, `^A`…

### 測試用 debug-frame Test hook: debug-frame

`debug-frame -t S` 以不連線的假客戶端渲染 session S 的畫面，供測試與畫面比對使用，不是日常指令。`--text` 印出純文字列（無跳脫碼）。
`debug-frame -t S` renders session S with a throwaway client, for tests and frame comparisons; it is not a day-to-day command. `--text` prints plain text rows with no escape codes.

| 旗標 Flag | 效果 Effect |
|---|---|
| `--text` | 純文字列 Plain text rows |
| `--prefix` | 顯示按鍵提示列 Show the which-key bar |
| `--prompt KIND:TEXT` | 開啟提示，KIND 為 `command`、`rename-window`、`rename-session` 或 `confirm` Open a prompt |
| `--chooser[=N]` | 開啟選單，N 為選取列 Open the chooser with row N selected |
| `--popup` | 開啟按鍵列表 Open the key list |
| `--message TEXT` / `--error` | 狀態列訊息（`--error` 為錯誤樣式）Status-bar message (error style) |
| `--copy` | 以複製模式渲染 Render in copy mode |

```sh
crewdesk-cli debug-frame -t demo --prefix --text   # 按下前綴鍵後的狀態列 / bar after the prefix
```

## 自動化 API Automation API (herdr-style)

以 JSON 指令透過同一個本機 socket 操作伺服器，讓 script 或 coding agent 可以列出、分割、輸入與讀取窗格，並回報與等待 agent 狀態。不需要另外啟動程式。
A JSON command interface over the same local socket, so scripts and coding agents can list, split, type into and read panes, and report and wait on agent state. No extra process is needed.

### 慣例 Conventions

- 成功：stdout 印出 `{"result": ...}`，exit 0；`pane read` 與 `agent read` 直接印出純文字。
  Success: `{"result": ...}` on stdout with exit 0; `pane read` and `agent read` print raw text.
- 失敗：stderr 印出 `{"error": {"code": "...", "message": "..."}}`，exit 1。命令語法錯誤（例如未知選項）exit 2。
  Failure: `{"error": {"code", "message"}}` on stderr with exit 1. Syntax errors (for example an unknown option) exit 2.
- 常見錯誤代碼 Common codes: `pane_not_found`, `agent_not_found`, `session_not_found`, `server_not_running`, `invalid_argument`, `timeout`, `agent_blocked`, `name_taken`, `no_neighbor`, `spawn_failed`, `internal`.
- 窗格 ID 為 `p<N>`，同一次伺服器執行期間不變；伺服器重啟後請重新以 `pane list` 查詢。也接受 tmux 風格的 `%N`。
  Pane IDs are `p<N>` (also accepts tmux-style `%N`). They are stable while one server runs; query `pane list` again after a restart.
- 每個窗格的環境變數 `CREWDESK_PANE_ID` 即是該窗格的 ID；`--current` 指向呼叫者所在窗格。省略 ID 時，目標為最近使用之 session 的焦點窗格。
  Each pane has `CREWDESK_PANE_ID` set to its own ID; `--current` targets the calling pane. An omitted ID means the focused pane of the most recently used session.
- `workspace create` 與 `worktree` 指令會按需啟動伺服器；其他需要連線的 API 在伺服器未執行時，在 stderr 印出 `{"error":{"code":"server_not_running","message":"..."}}` 並 exit 1。
  `workspace create` and `worktree` commands start the server when needed. Other connected API commands, with no server running, print `{"error":{"code":"server_not_running","message":"..."}}` on stderr and exit 1.
- `crewdesk-cli <group> --help`（例如 `crewdesk-cli pane --help`）把說明印到 stdout 並以 exit 0 結束，不需要伺服器；`crewdesk-cli pane` 不帶子指令時亦同。
  `crewdesk-cli <group> --help` (for example `crewdesk-cli pane --help`) prints the help to stdout and exits 0 without a server; `crewdesk-cli pane` with no subcommand behaves the same.
- `pane wait-output` 以邏輯行比對：自動換行（soft wrap）的列會先接合再比對，因此超過窗格寬度的字串仍可符合。`--match` 為字面子字串，`--regex` 為正規表示式。
  `pane wait-output` matches logical lines: soft-wrapped rows are joined before matching, so a string wider than the pane still matches. `--match` is a literal substring; `--regex` is a regular expression.

### 指令 Commands

| 群組 Group | 指令 Command | 說明 Description |
|---|---|---|
| pane | `pane list [--session S]` | 列出窗格 List panes |
| pane | `pane get <id>` | 單一窗格資料 One pane |
| pane | `pane current [--pane ID \| --current]` | 查詢目前窗格 Current pane |
| pane | `pane split [ID] --direction right\|down [--ratio F] [--cwd P] [--focus\|--no-focus] [--command TEXT]` | 分割窗格，預設不改變焦點；TEXT 為單一 shell 指令字串 Split; focus unchanged by default; TEXT is one shell command string |
| pane | `pane swap SOURCE TARGET` | 交換同分頁兩窗格的位置，保留程序與焦點 Swap positions within one tab, preserving processes and focus |
| pane | `pane focus <id>` / `pane focus --direction D` | 移動焦點 Move focus |
| pane | `pane zoom [ID] [--toggle\|--on\|--off]` | 縮放 Zoom |
| pane | `pane layout NAME [--window N] [--session S]` | 套用五種版面，保留窗格／程序／焦點，解除多窗格 zoom Apply a preset without replacing panes/processes/focus; unzoom split windows |
| pane | `pane auto-focus ID on\|off` | 此窗格參與／退出自動焦點 Opt a pane in/out of auto-focus |
| pane | `pane rename <id> <label>` / `--clear` | 設定窗格標籤 Pane label |
| pane | `pane close <id>` | 關閉窗格 Close pane |
| pane | `pane read <id> [--source visible\|recent] [--lines N]` | 讀取文字 Read text |
| pane | `pane send-text <id> <text>` | 輸入文字，不送出 Enter Type text, no Enter |
| pane | `pane send-keys <id> <key>...` | 送出按鍵，例如 `enter`、`ctrl+c`、`esc`、`up`、`f1` Send keys |
| pane | `pane run <id> <cmd>` | 輸入指令並按 Enter Type a command and press Enter |
| pane | `pane wait-output <id> --match T \| --regex R [--lines N] [--timeout MS]` | 等待輸出出現 Wait for output |
| pane | `pane report-agent <id> --source S --agent L --state S [--message T] [--seq N] [-- RESUME...]` | 回報 agent 狀態 Report agent state |
| pane | `pane release-agent <id> --source S --agent L` | 釋放回報的 agent 狀態 Release reported state |
| agent | `agent list` | 列出 agent List agents |
| agent | `agent get\|read\|send-keys\|focus <target>` | 查詢、讀取、送鍵、聚焦 Inspect, read, send keys, focus |
| agent | `agent rename <target> <name>` / `--clear` | 設定唯一名稱；窗格須已有回報，名稱符合 `[a-z][a-z0-9_-]{0,31}` 且不可像窗格 ID（如 `p12`）Set a unique name; the pane must already have a report, and the name must match `[a-z][a-z0-9_-]{0,31}` and not look like a pane ID (such as `p12`) |
| agent | `agent wait <target> [--until S]... [--timeout MS]` | 等待狀態 Wait for a state |
| agent | `agent prompt <target> <text> [--wait] [--until S] [--timeout MS]` | 送出提示；被 blocked 時回傳 `agent_blocked` Submit a prompt |
| session / server | `session list` | 列出 session List sessions |
| session / server | `api snapshot` | 完整快照 Full snapshot |
| session / server | `server stop` | 保存版面後停止伺服器 Save layout, then stop the server |
| session / server | `kill-server` | 關閉所有 session 並刪除保存的版面 Close everything and delete the saved layout |

`<target>` 可以是窗格 ID 或唯一的 agent 名稱。`<target>` is a pane ID or a unique agent name.

`pane layout` 的 `NAME` 為 `even-horizontal`（並排直欄）、`even-vertical`（上下橫列）、
`main-horizontal`（第一窗格在上方占 60%，其餘並排）、`main-vertical`（第一窗格在左側占 60%，其餘上下排列）或 `tiled`。
維持目前 leaf 順序；多窗格套用版面時解除 zoom，單窗格完全不變。`--window` 是從 0 起算的視窗 index；
省略目標時使用呼叫窗格的視窗，否則使用最近 session 的目前視窗。`--session` 指定精確 session 名稱。
窄尺寸會省略必要分隔線，優先保留每個窗格的內容格。自訂 `bind` 仍優先於新增預設鍵。

Layouts retain leaf order. Main layouts reserve 60% for the first pane; tiled uses near-square rows.
Selection unzooms split windows and leaves a single-pane window unchanged. `--window` is a zero-based
index; omitted targets use the caller's window, else the most recently used session's active window.
`--session` is an exact name. Tight dimensions omit necessary separators before sacrificing pane cells.
Custom bindings override the new defaults. See [snapshot and layout details](docs/automation.md#layout-selection-and-snapshots).

### Agent 狀態 Agent status

| 狀態 State | 符號 | 意義 Meaning |
|---|---|---|
| working | ● | 執行中 Busy |
| blocked | ▲ | 等待核准或提問 Waiting for approval or a question |
| done | ◆ | 閒置，且有尚未查看的輸出 Idle, with output not yet viewed |
| idle | ○ | 閒置 Idle |
| unknown | ? | 無法可靠判斷，不代表已完成 Cannot classify; does not mean finished |

- 有回報時以回報為準：`pane report-agent` 的 `--seq` 必須較新才會套用，過期的回報回傳 `applied: false`。
  Reported state wins: `pane report-agent` applies only a newer `--seq`; a stale report returns `applied: false`.
- 沒有回報時以輸出活動推定：`busy-secs` 內有輸出為 working，否則有未查看的輸出為 done，其餘為 idle。crewdesk-cli 不會自動偵測 agent 種類。
  Without a report, status is inferred from output activity: output within `busy-secs` means working, unseen output means done, otherwise idle. crewdesk-cli does not detect agent kinds automatically.

### 範例 Examples

1. 分割、執行並等待輸出 Split, run, and wait for output：

```sh
pane=$(crewdesk-cli pane split --current --direction right --cwd "$PWD" --no-focus | jq -r .result.pane.pane_id)
crewdesk-cli pane run "$pane" "cargo test"
crewdesk-cli pane wait-output "$pane" --regex "test result" --timeout 120000
crewdesk-cli pane read "$pane" --source recent --lines 60
```

   Windows PowerShell：`$pane = (crewdesk-cli pane split --current --direction right --no-focus | ConvertFrom-Json).result.pane.pane_id`

2. Agent 回報 hook Agent report hook（在 agent 窗格內執行 run inside the agent's pane）：

```sh
crewdesk-cli pane report-agent "$CREWDESK_PANE_ID" --source my-hook --agent claude --state working --seq "$SEQ"
# 另一個 script 等待它閒置 another script waits for idle
crewdesk-cli agent wait "$CREWDESK_PANE_ID" --until idle --timeout 600000
```

3. 送出提示並等待 Prompt and wait：

```sh
crewdesk-cli agent rename p4 reviewer
crewdesk-cli agent prompt reviewer "review the diff" --wait --until idle --timeout 300000
crewdesk-cli agent read reviewer --source recent --lines 80
```

### 版面保存 Session persistence

- 保存：session 與視窗結構、分割方向與比例、窗格目錄（cwd）、agent 名稱與 resume 指令。版面改變時自動寫入。
  Saved: session and window structure, split directions and ratios, pane directories (cwd), agent names and resume commands. Written automatically when the layout changes.
- 工作目錄 Working directory：Linux 保存版面與檢查 worktree 占用時會讀取窗格程序目前的目錄；一般 pane JSON 的 `cwd` 仍是啟動時記錄的目錄。Windows 與 macOS 目前使用啟動目錄，之後的 `cd` 不會反映在保存的目錄中。
  On Linux, layout persistence and worktree occupancy checks read the pane process's current directory; ordinary pane JSON still reports the directory recorded at startup. Windows and macOS currently use the start directory, so later `cd` commands are not reflected in the saved directory.
- 不保存：執行中的程式與行程、螢幕內容與捲動回溯、shell 變數與歷程。還原時每個窗格會在保存的 cwd 重新啟動 shell。
  Not saved: running processes, screen contents and scrollback, shell variables and history. On restore each pane starts a new shell in its saved cwd.
- Resume 指令：`pane report-agent ... -- RESUME...` 給的指令只會保存，還原時不自動執行。代理窗格會顯示「已還原，尚未執行」與保存的 argv；選取窗格後按 `prefix R`，或執行 `crewdesk-cli pane resume pN`，才會在該窗格的 shell 中送出指令。同一個還原窗格重複要求不會再次送出，`resume-requested` 只代表已要求續接，仍須等待代理的即時回報。`new -s NAME` 遇到已還原的同名 session 會提示使用 `crewdesk-cli attach -t NAME`。
  Resume commands: argv saved after `--` in `pane report-agent` is retained without execution during restore. Restored agent panes show that the agent is not running and display the saved argv. Focus the pane and press `prefix R`, or run `crewdesk-cli pane resume pN`, to submit it once. Repeated requests do not send another command; `resume-requested` awaits a live agent report. A duplicate `new -s NAME` gives an attach hint.
  指令依 POSIX shell 與 PowerShell 的引號規則組成，不支援 cmd.exe。第一個參數必須是程式名稱，不可為路徑；參數不可含單引號（含 PowerShell 的全形引號）或控制字元。不符合時回傳 `resume_unavailable`，仍可查看保存的 argv 並手動啟動。
  Commands use POSIX shell and PowerShell quoting; cmd.exe is unsupported. The first argument must be a program name without a path, and arguments cannot contain apostrophes (including PowerShell's typographic ones) or control characters. Rejected commands return `resume_unavailable`; the saved argv remains available for manual launch.
- 位置：`$CREWDESK_STATE`；未設定時使用資料目錄。停用：設定檔 `persist = false`，或執行期 `crewdesk-cli set persist off`（會立即刪除保存檔）。
  Location: `$CREWDESK_STATE`, or the data directory if unset. Disable with `persist = false` in the config, or `crewdesk-cli set persist off` at runtime, which deletes the state file immediately.
- 何時刪除保存檔：關閉最後一個 session（例如 `kill-session`，或 `pane close` 關掉最後一個窗格）時，伺服器會刪除保存檔並結束，因此不會還原。只有 `crewdesk-cli server stop`，或伺服器異常結束／重新開機，會留下可還原的版面。
  When the file is deleted: closing the last session (for example with `kill-session`, or `pane close` on the last pane) deletes the state file and the server exits, so nothing is restored. Only `crewdesk-cli server stop`, or a crash or reboot, leaves a layout to restore.
- 損毀的保存檔：無法讀取或解析的檔案會移到 `<file>.bad`，伺服器以空白版面啟動；檔案不會被覆寫，供手動檢查。若只還原了部分 session，原始檔會複製為 `<file>.partial.bad`。
  Damaged state: a file that cannot be read or parsed is moved to `<file>.bad`, and the server starts with an empty layout. The file is never overwritten, so it can be inspected. If only some sessions could be restored, the original is copied to `<file>.partial.bad`.
- `crewdesk-cli server stop`：保存後停止伺服器，下次啟動會還原。`crewdesk-cli kill-server`：關閉所有 session 並刪除保存檔，下次不會還原。
  `server stop` saves and stops the server, so the next start restores the layout. `kill-server` closes everything and deletes the saved file, so nothing is restored.

## 設定 Configuration

路徑 Path: `$CREWDESK_CONFIG`，或 or
- Linux: `~/.config/crewdesk/config.toml`
- macOS: `~/Library/Application Support/crewdesk/config.toml`
- Windows: `%APPDATA%\crew\config.toml`

```toml
prefix = "C-a"          # 前綴鍵 prefix key
shell = "pwsh -NoLogo"  # 自訂 shell（Windows 預設 powershell.exe -NoLogo，Unix 為 $SHELL）
pane_utf8 = true        # Windows 新窗格使用 UTF-8；false 沿用原本的編碼 / UTF-8 in new Windows panes
scrollback = 10000      # 回溯行數 scrollback lines
mouse = true            # 滑鼠支援 mouse support
sidebar = false         # 啟動時顯示側邊欄 show sidebar on start
sidebar_width = 28
busy_secs = 1.5         # 最後輸出後幾秒內視為 working / seconds after output counted as "working"
automatic_rename = true # 依前景程式自動命名視窗 / auto-name windows
osc52 = true            # 複製時寫入系統剪貼簿 / copy to system clipboard via OSC 52
persist = true          # 保存並還原版面 / save and restore the layout across server restarts
hints = true            # 狀態列的 "? help"、側邊欄提示與首次連線提示（which-key 不受影響）/ status-bar help, sidebar hint and first-attach tip (not the which-key bar)
confirm_close = true    # x 與 & 先以 y/n 確認 / ask y/n before x and &
pane_titles = "always"    # 窗格標題列：off | auto | always / pane title rows
auto_focus = "off"       # off | blocked | on；預設關閉 / disabled by default
auto_focus_scope = "session" # window | session | all
auto_focus_idle_ms = 2500 # 最近輸入後的保護時間 / recent-input guard
auto_focus_dwell_ms = 4000 # 自動跳轉後停留時間 / minimum dwell after an auto jump
toolbar = true          # 頂列功能鍵工具列 / function-key toolbar on the top row
toolbar_fkeys = false   # F2..F12 直接執行按鈕 / plain F1..F12 run the buttons
scroll_keys = true      # Shift+方向鍵/PgUp/PgDn 捲動先前輸出 / Shift+arrows/PgUp/PgDn scroll back

unbind = ["x"]          # 移除預設按鍵；"all" 移除全部 / remove defaults ("all" = every default)
commands = ["set busy-secs 2"]   # 載入後執行的指令 / commands run after loading

[bind]                  # prefix 後的自訂按鍵 / custom keys after the prefix
"C-k" = "kill-pane"
v = "split-window -h"
"M-1" = "select-window -t 1"

[theme]                 # 顏色與字元 / colors and glyphs
preset = "studio"       # studio（預設）| terminal | dark | light | mono
ascii_glyphs = "auto"   # auto | "true" | "false"
[theme.colors]          # 逐項覆寫 token / per-token overrides
accent = "74"
border_active = "#e5c07b"
```

`[theme.colors]` 的值必須是字串，色碼要加引號（例如 `accent = "74"`）；其他設定依上例使用 TOML 數字、布林值、字串或陣列。設定檔無法解析時（例如 `accent = 74` 忘了引號），啟動時會印出 `config error` 並改用全部預設值；執行中的 `source-file` 則回報錯誤並保留原設定。
Values under `[theme.colors]` must be strings, so quote color values (for example `accent = "74"`). Other settings use the TOML number, boolean, string or array types shown above. If the file cannot be parsed (for example `accent = 74` without quotes), startup prints `config error` and uses all defaults; a running `source-file` reports the error and keeps the current settings.

`pane_utf8` 預設為 `true`，讓 Windows 新窗格的主控台輸入與輸出碼頁使用 UTF-8（65001），shell 與其子程序皆受影響；設為 `false` 保留原本的碼頁。已執行的窗格不受影響，Linux／macOS 不變。
`pane_utf8` defaults to `true`, setting the console input and output code pages to UTF-8 (65001) for new Windows panes, their shells and child processes. Set it to `false` to retain the original code pages. Existing panes and Linux/macOS are unchanged.

`set` 可用選項 options: `prefix`, `shell`, `pane-utf8`（僅影響 Windows 新窗格 new Windows panes only）, `mouse`, `sidebar`, `sidebar-width`, `scrollback`/`history-limit`（僅影響新窗格 new panes only）, `busy-secs`, `automatic-rename`, `osc52`/`set-clipboard`, `persist`, `hints on|off`, `confirm-close on|off`, `toolbar on|off`, `toolbar-fkeys on|off`, `scroll-keys on|off`, `pane-titles off|auto|always`, `auto-focus off|blocked|on`, `auto-focus-scope window|session|all`, `auto-focus-idle-ms`, `auto-focus-dwell-ms`, `theme studio|terminal|dark|light|mono`, `ascii-glyphs auto|on|off`.

窗格環境：每個新窗格都會設定 `TERM=xterm-256color` 與 `COLORTERM=truecolor`，並**移除**從伺服器繼承來的 `NO_COLOR`，以免啟動伺服器的那個 shell 剛好帶著 `NO_COLOR` 時，讓所有窗格的程式都失去顏色。要讓某個窗格不顯示顏色，請明確指定：`crewdesk-cli workspace create … --env NO_COLOR=1`（`tab create` 同理）。Crew 自身介面（狀態列、側邊欄）仍依各客戶端自己的 `NO_COLOR` 決定是否上色。已在執行的窗格保有原本的環境，需重啟伺服器或開新窗格才會套用。
Pane environment: every new pane gets `TERM=xterm-256color` and `COLORTERM=truecolor`, and an inherited server `NO_COLOR` is **removed**, so a shell that happened to start the server with `NO_COLOR` no longer strips color from every pane. Opt a pane out explicitly with `--env NO_COLOR=1` on `workspace create` or `tab create`. Crew's own chrome still follows each client's `NO_COLOR`. Running panes keep their environment; restart the server or open new panes to pick this up.

重新載入 Reload: `prefix r`、`:source-file [PATH]` 或 `crewdesk-cli source-file`。`.toml` 檔會整個取代設定；其他副檔名視為每行一條指令（類似 `.tmux.conf`）。
A `.toml` file replaces the whole config; any other file is run line by line as commands (like `.tmux.conf`).

環境變數 Env: `CREWDESK_SOCKET` 可指定 socket 名稱（預設 `crewdesk-<user>.sock`）以執行多個獨立伺服器 / set to run independent servers (default `crewdesk-<user>.sock`); `CREWDESK_STATE` 指定版面保存檔路徑 / path of the saved-layout file.

### 窗格標題 Pane titles

- `pane-titles`（預設 `always`）：`auto` 只在分割視窗（≥ 2 個窗格）、未縮放、窗格高度 ≥ 6 列，且該窗格有 agent 回報或標籤時顯示；`always` 在所有高度 ≥ 2 列的窗格顯示（含單一與縮放窗格）；`off` 關閉。
  Default `always`. `auto` is shown only in split windows that are not zoomed, for panes at least 6 rows tall that have an agent report or a label. `always` shows them in every pane at least 2 rows tall, including single and zoomed panes. `off` hides them.
- 標題佔用窗格的第一列：有標題的窗格，PTY 少 1 列，`pane list` 的 `rows` 也少 1。標題格式為 `符號 名稱 · 狀態`，窗格 ID 在右側；焦點窗格反白。點擊標題會聚焦該窗格。
  A title takes the pane's first row, so a titled pane has 1 row less: its PTY is 1 row shorter and `pane list` reports `rows` 1 smaller. The title reads `glyph name · state`, with the pane ID on the right; the focused title is highlighted. Clicking a title focuses its pane.

說明按鍵：`prefix ?`。Help: `prefix ?`.

### 工具列 Toolbar

- `toolbar`（預設 `true`）：在最上一列（第 0 列）顯示功能鍵按鈕，只覆蓋窗格欄位，不覆蓋側邊欄；第 1 列顯示細分隔線，窗格從第 2 列開始。F1 切換工具列與分隔線；不足 5 列時自動隱藏。
  Default `true`: function-key buttons on row 0, over the pane columns only (not the sidebar); a thin separator occupies row 1, and panes start at row 2. F1 toggles both rows. They hide below 5 terminal rows; narrow layouts show at most six buttons.
- `toolbar_fkeys`（預設 `false`）：`true` 時不加前綴的 `F2`–`F12` 直接執行按鈕，不再送到窗格內的程式；需同時開啟 `toolbar`。
  Default `false`: with `true`, plain `F2`–`F12` run their buttons and no longer reach the program in the pane; `toolbar` must be on.

未設定 `[[toolbar_buttons]]` 時的預設按鈕 Default buttons (when no `[[toolbar_buttons]]` is set)：

| 按鍵 Key | 標籤 Label | 繁中標籤 zh-TW | 指令 Command |
|---|---|---|---|
| F1 | hide | 隱藏 | `set toolbar off`（再次按 F1 可顯示 / press F1 again to show） |
| F2 | new | 新視窗 | `new-window` |
| F3 | split│ | 左右分割 | `split-window -h` |
| F4 | split─ | 上下分割 | `split-window -v` |
| F5 | zoom | 縮放 | `resize-pane -Z` |
| F6 | next | 切換 | `next-pane` |
| F7 | copy | 複製 | `copy-mode` |
| F8 | paste | 貼上 | `paste-buffer` |
| F9 | tree | 選單 | `choose-tree` |
| F10 | close | 關閉 | `kill-pane`（經 `confirm-before`） |
| F11 | sidebar | 側欄 | `toggle-sidebar` |
| F12 | detach | 離開 | `detach-client` |

```toml
toolbar = true          # 頂列功能鍵工具列 / function-key toolbar on the top row
toolbar_fkeys = false   # F2..F12 直接執行按鈕 / plain F1..F12 run the buttons
scroll_keys = true      # Shift+方向鍵/PgUp/PgDn 捲動先前輸出 / Shift+arrows/PgUp/PgDn scroll back

[[toolbar_buttons]]     # 依序對應 F1、F2 … / in order: F1, F2 …
label = "說明"
command = "list-keys"

[[toolbar_buttons]]
label = "build"
command = "split-window -v"
```

- 自訂：任一筆 `[[toolbar_buttons]]` 即整組取代預設按鈕。校驗（載入時）：最多 12 個（F1–F12）；`label` 不可空白，寬 1–24 欄（中文字計 2 欄），不可含控制字元、雙向文字控制字元或零寬／分行等不可見字元；`command` 必須能解析；`[[toolbar_buttons]]` 的未知欄位會被拒絕。校驗失敗與其他設定錯誤相同：印出錯誤並改用預設值。
  Custom: any `[[toolbar_buttons]]` entry replaces the whole default set. Validation (at load): at most 12 buttons (F1–F12); `label` must be non-blank, 1–24 display columns (CJK counts 2), with no control, bidi-control or invisible separator characters; `command` must parse; unknown fields in a `[[toolbar_buttons]]` entry are rejected. A failure is handled like other config errors: it is reported and the defaults are used.
- 排版：按鈕由左至右、間隔 1 欄排列；放不下的按鈕整顆省略（標籤不會被切斷），並在其後以 `…` 標示（ASCII 模式為 `~`）。
  Layout: buttons run left to right with one column between them. A button that does not fit is dropped whole, never cut, and `…` (`~` in ASCII mode) marks the drop.
- 高度：session 少於 4 列時隱藏工具列，窗格回到第 0 列；隱藏（或 `toolbar = false`）時 F 鍵照常送到窗格，`prefix` + `F<n>` 視為未綁定。
  Height: with fewer than 4 rows the toolbar is hidden and panes start at row 0. While it is hidden (or `toolbar = false`), F-keys reach the pane as usual and `prefix` + `F<n>` is unbound.
- ASCII：`CREWDESK_ASCII=1` 或 `ascii_glyphs` 生效時，內建的分割標籤改為 `split|` 與 `split-`。
  ASCII: when ASCII glyphs are in effect, the built-in split labels become `split|` and `split-`.
- 關閉類指令：`kill-pane`、`kill-window`、`kill-session`、`kill-server` 會自動以 `confirm-before` 包裝（與 `x` 相同），自訂按鈕亦然。
  Kill commands `kill-pane`, `kill-window`, `kill-session` and `kill-server` are wrapped in `confirm-before` automatically, as with `x`, including custom buttons.

### 主題 Theme

#### Aurora（開發中 opt-in）

Aurora 沿用 v0.6.0 版面，將近黑底色、膠囊分頁與 agent 狀態晶片放在既有底列。
左側工作區樹與檔案面板預設關閉；右側 agent 欄沿用原本預設，不新增常駐列或欄。
只有 session 品牌標籤使用六色漸層；agent 名稱的顏色依穩定名稱雜湊決定，
可在 `[theme.agent_accents]` 覆寫。分頁可拖曳排序，窗格標題可拖曳交換位置。
窄視窗會縮成數字分頁，保留目前分頁。點擊狀態晶片可直接聚焦 agent；
`prefix n` 跳至下一個需要注意的 agent，`prefix N` 切換下一個視窗。
自訂按鍵優先。`prefix b` 切換左側工作區樹，`prefix B` 切換原本的右側 agent 欄；
`prefix a` 改為優先跳到 AF 排隊目標，再尋找其他需處理的窗格。
`F1` 顯示／隱藏工具列。

```toml
sidebar = false
workspace_tree = false
toolbar = true
pane_titles = "always"
dim_inactive = true
changed_files = false       # 可選的唯讀 git status 面板
changed_files_width = 28
[theme]
preset = "aurora"
ascii_glyphs = "auto"
[theme.agent_accents]
claude = "mint"
codex = "pink"
```

Aurora only styles Crew chrome: child output, including default and explicit colors,
remains untouched. It supports truecolor, 256/16-color fallback, `NO_COLOR`,
`TERM=dumb` and ASCII glyphs. Body text meets 4.5:1 contrast and muted text 3:1
against the preset chrome surfaces. Studio remains the default.

| 語意 Semantic state | Unicode / ASCII | Aurora 顏色 Color |
|---|---|---|
| working 工作中 | ◐ / `@` | sky `#8ab4f8` |
| needs input 待回應（blocked） | ● / `!` | peach `#f5c08a`，粗體 bold |
| idle 閒置 | ○ / `-` | muted |
| just done 剛完成 | ✓ / `+` | mint `#8fd9a8` |
| host lost 主程序中斷 | ! / `!` | pink `#f2a7c3`，粗體 bold |
| unknown 未知 | ? / `?` | muted |

狀態同時保留文字與不同符號。完成色在完成回報五秒後（無回報時依最後輸出）轉為閒置色，不改變
API 的 canonical status、未讀注意狀態或等待條件。`agent list` 的
`display.semantic` 提供同一份語意；`display.identity_accent` 提供穩定身份色。
底部 `[N]` 表示 inbox 尚未 done 的訊息數（包括已 read 的項目）。
`! doctor` 可點開版本或顏色環境提示。可選的 changed-files 面板在背景讀取 Git，
約每兩秒更新；錯誤明確顯示，不把讀取失敗當成乾淨工作樹。面板明確標示
「窗格起始目錄」與路徑；目前不追蹤 shell 內的 `cd`，內容只適用於該路徑。
Aurora 設定省略 `toolbar` 時預設顯示功能列；切換主題會保留工具列的顯示狀態，F1 可隱藏或恢復。

還原的空白 shell 標為「已還原 shell」，不列入活躍 agent 晶片；聚焦後用
`prefix x` 關閉（沿用關閉確認），或開始輸入以清除標記。真實 agent 回報也會接管標記。

`crewdesk-cli pane submit pN "text" [--settle-ms 2000]` 使用既有貼上行為，等待
0–10000 ms 後只送一次 Enter。回覆 `submitted` 僅代表已辨識的單行輸入框
在畫面上清空，不保證 agent 已接受或完成任務；無法辨識、吞鍵或 pane 已關閉時
回覆 `unconfirmed`，並附 `stage`／`evidence`。不會自動重送 Enter。

`set` 另支援 `theme aurora`、`dim-inactive on|off`、`changed-files on|off`、
`changed-files-width N`。這些選項僅影響 Crew 介面。

| preset | 說明 Description |
|---|---|
| `studio`（預設 default） | 深灰色介面、柔和工具列與細邊框 Charcoal chrome, quiet toolbar and thin separators |
| `aurora` | 近黑色介面、粉彩身份色、工作區樹與 agent 狀態晶片 Near-black chrome with pastel identities and attention chips |
| `terminal` | ANSI 16 色，跟隨終端機配色 ANSI-16 colors that follow your terminal theme |
| `dark` | 真彩色深色配色 Truecolor, for dark backgrounds |
| `light` | 真彩色淺色配色 Truecolor, for light backgrounds |
| `mono` | 不輸出彩色；焦點以反白或粗體、次要文字以淡色（DIM）表示 No colors: focus uses reverse video or bold, muted text uses DIM |

`[theme.colors]` 可覆寫的 token（名稱與 `src/theme.rs` 相同）：`accent` `muted` `border` `border_active` `working` `blocked` `done` `idle` `unknown` `bar_bg` `bar_fg` `sidebar_bg` `sidebar_fg` `pane_bg` `pane_fg` `selection` `warn`。值為 `0-255`（256 色索引）、`"#rrggbb"` 或 `"reset"`；無法解析的值與未知的 token 會被忽略。
Overridable tokens (names as in `src/theme.rs`): `accent` `muted` `border` `border_active` `working` `blocked` `done` `idle` `unknown` `bar_bg` `bar_fg` `sidebar_bg` `sidebar_fg` `pane_bg` `pane_fg` `selection` `warn`. Values are `0-255` (256-color index), `"#rrggbb"` or `"reset"`; unparsable values and unknown tokens are ignored.

優先順序：明確指定的 `dark`、`light` 或 `mono` 優先於環境變數；`NO_COLOR` 與 `TERM=dumb` 在 `studio` 和 `terminal` 時使主題進入無色模式。
Precedence: an explicit `dark`, `light` or `mono` wins over the environment; `NO_COLOR` and `TERM=dumb` switch `studio` and `terminal` to no color, but do not affect `dark` or `light`.

`studio` 為窗格的預設文字與背景套用深色底色；程式明確指定的 ANSI／RGB 顏色不受影響。要顯示既有代理側欄，可設定 `sidebar = true` 或按 `prefix b`。
`studio` supplies dark defaults for pane text and background; explicit ANSI/RGB application colors remain unchanged. To show the existing agent sidebar, set `sidebar = true` or press `prefix b`.

### 無色與 ASCII 字元 Color and ASCII glyphs

| 環境變數 Variable | 效果 Effect |
|---|---|
| `NO_COLOR`（非空值 non-empty） | `studio` 與 `terminal` 主題改為無色，保留 Unicode 符號與粗體、反白、淡色 No chrome colors; Unicode shapes and bold/reverse/DIM are kept |
| `TERM=dumb` | 無色，並改用 ASCII 字元 No colors, and ASCII glyphs |
| `CREWDESK_ASCII=1` | 改用 ASCII 字元：狀態 `@ ! + - ?`、框線 `\|` `-`、焦點框 `#` `=`；Linux／macOS 上非 UTF-8 的 locale 也會自動如此 ASCII glyphs; also automatic on a non-UTF-8 locale on Linux and macOS |

- 環境變數由**連線的客戶端**讀取，因此每次連線可各自設定，例如 `NO_COLOR=1 crewdesk-cli attach -t work`。`NO_COLOR` 本身不會改用 ASCII 字元。
  These variables are read by the attaching client, so set them per attach, e.g. `NO_COLOR=1 crewdesk-cli attach -t work`. `NO_COLOR` alone does not switch to ASCII glyphs.
- `[theme] ascii_glyphs = "true"` 或 `"false"` 會覆寫環境變數；`"auto"`（預設）才依環境變數決定。
  `ascii_glyphs = "true"` or `"false"` overrides the environment; `"auto"` (the default) follows it.
## 語言 Language

介面語言可選 `en`（英文，原始語言）與 `zh-TW`（繁體中文）。The interface is available in English (`en`, the source language) and Traditional Chinese (`zh-TW`).

- 設定檔 `lang = "auto" | "en" | "zh-TW"`（預設 `auto`）；執行期可用 `set lang zh-TW` 或 `set lang en` 切換，已連線的畫面會改用新語言。
  Config: `lang = "auto" | "en" | "zh-TW"` (default `auto`). At runtime, `set lang zh-TW` or `set lang en` switches; attached clients show the new language on their next redraw.
- `auto` 的偵測順序：依序讀取 `LC_ALL`、`LC_MESSAGES`、`LANG`、`LANGUAGE`，第一個可辨識的值勝出；都無法辨識時，在 Windows 讀取使用者地區設定（例如 `zh-TW`）；仍無法辨識則用英文。Git Bash 等環境會設定 `LANG`，此時以 `LANG` 為準，會蓋過 Windows 地區設定。
  Detection order for `auto`: `LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE` in that order, and the first recognised value wins; if none is recognised, the Windows user locale is read (for example `zh-TW`); otherwise English. Git Bash sets `LANG`, which then wins over the Windows locale.
- 所有 `zh` locale（`zh-CN`、`zh_SG`、`zh-Hans` 等）目前都使用 zh-TW 文字；其他語言一律使用英文。
  Every `zh` locale (`zh-CN`, `zh_SG`, `zh-Hans`, ...) currently uses the zh-TW text; other languages use English.
- `CREWDESK_LANG=en` 或 `CREWDESK_LANG=zh-TW` 可覆寫命令列的語言，優先於 locale 偵測。它只影響 `--help`、`keys`、`pane --help`，以及連線、離開與錯誤等客戶端訊息；TUI 畫面仍依 `lang` 設定。
  `CREWDESK_LANG=en` or `CREWDESK_LANG=zh-TW` overrides detection for the command line. It affects only `--help`, `keys`, `pane --help` and the client's connection, exit and error messages; the TUI still follows `lang`.
- 不翻譯的內容：JSON API 輸出（`{"result"}`、`{"error":{"code","message"}}`、狀態值如 `working`）、命令與選項名稱（`split-window`、`--direction`）、按鍵名稱（`C-b`、`Esc`）、設定鍵名與值、窗格與工作階段 ID、檔案路徑、除錯紀錄，以及用法錯誤訊息。
  Never translated: JSON API output (`{"result"}`, `{"error":{"code","message"}}`, status values such as `working`), command, option and key names (`split-window`, `--direction`, `C-b`, `Esc`), config keys and values, pane and session IDs, file paths, log lines and usage errors.
- 新增語言：在 `src/i18n/mod.rs` 的 `Lang` 加入變體，並補上 `code()` 與 `from_locale()` 的對應；再於 `src/i18n/catalog/*.rs` 的每個條目 `(key, en, zh-TW)` 加一欄該語言的譯文。測試會檢查 key 唯一、各欄非空，且 `{placeholder}` 在各語言中一致。
  Adding a language: add a variant to `Lang` in `src/i18n/mod.rs` with its `code()` and `from_locale()` entries, then add one translation column to every entry `(key, en, zh-TW)` in `src/i18n/catalog/*.rs`. The tests check that keys are unique, every column is non-empty and `{placeholder}` names match across languages.

## 限制 Limitations

- 視窗自動命名僅支援 Linux / macOS；Windows 使用 shell 名稱 / Automatic window naming works on Linux/macOS only; Windows uses the shell name
- OSC 52 需要外層終端支援（Windows Terminal、iTerm2、kitty、WezTerm 等）；不支援時仍可用內部緩衝區 `prefix ]`
  OSC 52 requires a supporting outer terminal; the internal buffer (`prefix ]`) always works
- 只有一個按鍵表（prefix 表），尚無 `-n` 免前綴綁定、複製模式內搜尋、多個貼上緩衝區
  Single key table (prefix only): no `-n` root bindings, no search in copy mode, single paste buffer
- 窗格內程式的滑鼠事件不會轉送（滾輪在全螢幕程式中轉為方向鍵）/ Mouse events are not forwarded to apps (wheel becomes arrow keys in full-screen apps)
- 終端模擬由 `vt100` crate 提供，少數進階序列可能不支援 / Terminal emulation via the `vt100` crate; some advanced sequences may be unsupported
- 窗格工作目錄只有 Linux 即時追蹤；Windows／macOS 保存與回報的 `cwd` 是窗格啟動目錄 / Live working-directory tracking is Linux only; on Windows and macOS the saved and reported `cwd` is the pane's start directory
- 還原的 resume 指令只依 POSIX shell 與 PowerShell 的引號規則組成，不支援 cmd.exe / Restored resume commands are quoted for POSIX shells and PowerShell only; cmd.exe is not supported
- SSH 目前支援 POSIX 遠端主機與 federation selector；不跨主機搬移 PTY，也不將遠端 pane 嵌入同一本地版面 / SSH uses POSIX remote hosts and a federation selector; cross-host PTY transfer and embedded remote panes are not implemented
- 外掛使用 Crew 自有 manifest 與 argv actions；尚無 Herdr 外掛相容、啟動事件、畫面渲染或 pane extension 引擎 / Plugins use Crew manifests and argv actions; Herdr compatibility, startup/event hooks and pane renderers are not implemented
- 自動偵測僅提供程序種類提示；可靠的 working／blocked／idle 與 wait 仍需 `pane report-agent`。Windows 使用 child tree，macOS／Windows 不解析 Node/Python package arguments / Detection supplies process-kind hints; lifecycle waits still need explicit reports, and evidence varies by platform
- Herdr 的完整功能對照與差異請見 [功能對齊表](docs/herdr-parity.md)。Crew 保留自己的本機 wire protocol。 / See the [alignment matrix](docs/herdr-parity.md); Crew retains its own native wire protocol.
- 選單不接受滑鼠選取列，任何點擊都會關閉它；請用鍵盤（`↑↓` `Enter`）/ The chooser does not take mouse selection: any click closes it; use the keys (`↑↓` `Enter`)
- 終端機寬度不超過 `sidebar-width` + 20 欄（預設即 48 欄）時，側邊欄會直接隱藏，沒有提示 / When the terminal is not wider than `sidebar-width` + 20 columns (48 by default), the sidebar is hidden without a message
- 前綴鍵等待沒有逾時設定 / The prefix key waits without a timeout (there is no prefix-timeout option yet)
- 不明寬度（Ambiguous）字元：`● ▲ ◆ ○ │ ─ ▸ …` 在 CJK 寬字元的終端機（例如 CJK 代碼頁的 conhost）可能錯位；可設 `CREWDESK_ASCII=1` 或 `ascii_glyphs = "true"` 改用 ASCII 字元 / Ambiguous-width glyphs such as `● ▲ ◆ ○ │ ─ ▸ …` may misalign on CJK-wide terminals (for example a CJK-codepage conhost); use `CREWDESK_ASCII=1` or `ascii_glyphs = "true"` for ASCII glyphs
- 螢幕閱讀器無法可靠朗讀 TUI（字元格重繪，順序不是閱讀順序）；請改用 `crewdesk-cli capture-pane -p`、`pane read` 或 `api snapshot` 取得純文字或 JSON / Screen readers cannot reliably follow a TUI (characters are repainted in a grid, not in reading order); use `capture-pane -p`, `pane read` or `api snapshot` for plain text or JSON

## 疑難排解 Troubleshooting

窗格主機中斷：Windows 的每個窗格由各自的 `conhost.exe` 承載，它偶爾會當掉（例如調整視窗大小時）。此時若窗格裡仍有程式在執行，Crew 會保留窗格並在頂端顯示「窗格主機已中斷」橫幅，列出仍在執行的程式；按 `prefix x` 關閉窗格時會一併結束它們。`crewdesk-cli pane get` 的 `host_lost` 欄位回報同一資訊，事件為 `pane.host_lost`。
Pane host lost: each Windows pane is served by its own `conhost.exe`, which can crash (for example during a resize). If programs under the pane are still running, Crew keeps the pane with a "pane host ended" banner listing them; closing it with `prefix x` ends them too. `crewdesk-cli pane get` reports the same in `host_lost`, and the event is `pane.host_lost`.

Ctrl-C：Windows 窗格中的 `C-c` 會中斷原生程式（例如 `ping -t`）；舊版因伺服器的程序群組設定而無效。
Ctrl-C: `C-c` in a Windows pane now interrupts native programs such as `ping -t`; older versions ignored it because of the server's process-group flag.

設定 `CREWDESK_LOG=路徑` 後啟動，伺服器會寫入除錯紀錄（窗格啟動、讀到的輸出等）。
Set `CREWDESK_LOG=/path/to/file` before starting to get a server debug log (pane spawns, pty output, etc).

## 測試 Testing

> CrewDesk: the upstream smoke/installer validation commands below are historical and **NOT_RUN for this fork**. Do not execute or merely retarget them: their old binary/environment assumptions require migration. Use the reviewed [Windows guardian](docs/team/crewdesk/w1/guardian.md) and private CrewDesk test roots; namespace/cleanup prerequisites and a built CLI+refusal guard are required. Full local packaging/installer validation is tracked for W4.

> CrewDesk：以下舊版 smoke／installer 指令屬歷史參考，不能直接執行或僅替換 binary；請先使用 guardian 與獨立測試根目錄。


在已提交的 checkout 執行完整原生驗證：

```sh
python3 scripts/validate_local.py --offline --output ../Crew-local-evidence --target-dir ../Crew-local-target
python3 scripts/package_local.py --evidence ../Crew-local-evidence/validation.json --output ../Crew-local-dist
```

需預先備妥 Rust／Python／Git 與離線依賴。Linux 的 SSH smoke 另需 OpenSSH server、
loopback 及 PTY 權限；Windows 會實際建立 Inno 安裝包並執行全部 lifecycle 檢查。
完整指令、依賴與容器 fixture 選項見 [本機驗證](docs/local-validation.md)。結果記錄
source commit／tree、binary 與 log hashes，未執行的平台列為 `NOT_RUN`。
GitHub workflow 只保留明確授權的手動入口，推送、PR 與 tag 不會自動執行。

## License

MIT

`crewdesk-cli doctor`（或 `crewdesk-cli doctor --json`）唯讀查詢目前 socket 的 daemon 版本、執行檔、啟動時間與顏色環境風險；不會啟動或重啟 daemon。啟動時間以 Unix 毫秒表示。舊版 daemon 不支援時會回報錯誤，需更新 daemon。
`crewdesk-cli doctor [--json]` reports the connected daemon version, executable, start time (Unix milliseconds), and color environment hazards without starting or restarting it. Older daemons report an unsupported-request/transport error until updated.
