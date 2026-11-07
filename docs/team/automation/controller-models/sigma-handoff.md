# P1 Sigma 交接 — CONTROLLER-MODELS-20261107

- 工作樹：`D:/CrewDesk-controller-models`（detached worktree）
- Base SHA：`ab543dc06844cde6bc94f0578babd32f05be3303`
- 狀態：**產品程式碼與測試完成並保留在工作樹**；未 commit、未 push、未重啟、未切 provider。
- 下一步擁有者：**Lead**（整合、最終 Human／Agent／Control 驗收、GUI／CLI dispatch／doctor／
  Sigma process detection 於 `D:/CrewDesk-binary-link`，P1 未觸及）。

## 1. 需求達成（Human 驗收）

| 需求 | 實作 | 證據 |
|---|---|---|
| `gpt-6.1-sol`／`gpt-6.1-terra`／`gpt-6-astra` 可選 | `CONTROLLER_MODELS`（`src/automation/decision/types.rs:77`） | `controller_tests.rs` 二十組組合 |
| 各支援 `low`／`medium`／`high`／`xhigh`／`max` | `CONTROLLER_EFFORTS`（同一處） | 同上 |
| 預設保持 `gpt-6-luna`／`high` | `Config::default()`（`types.rs:23`） | `the_default_selection_stays_luna_at_high_and_a_legacy_adapter_may_omit_it` |
| 設定可選、可省略 | `Config { controller_model, controller_effort }`，`#[serde(default)]` | 舊設定檔仍解析為預設（同上測試） |
| CLI 可選 | `decision ... --controller-model ID --controller-effort LEVEL` | `tests/controller_cli.rs` 6 項 |
| CLI 顯示選擇 | `decision status` 回報選擇／預設／是否預設／允許值清單 | 同上 |
| 離線可用 | 未設 adapter 時不呼叫任何模型；`controller_probed` 恆 `false` | `status_reports_the_default_controller_selection_offline` |
| 不發明 GUI 控制項 | 未新增任何 GUI 程式碼（GUI 由 lead 獨占處理） | `git diff --stat` 無 `ui/`、`desktop_*` |

## 2. 變更檔案

### 修改（13）

| 檔案 | 變更 |
|---|---|
| `src/automation/decision/types.rs` | 新增 `CONTROLLER_MODELS`／`CONTROLLER_EFFORTS`／`controller_model()`／`controller_effort()`／`is_default_controller()`；`Config` 加 `controller_model`／`controller_effort`（皆預設值，舊設定檔相容） |
| `src/automation/decision/mod.rs` | `validate()` 於啟動 adapter 前驗證選擇；`controller_selection()`（`pub(crate)`）；`external()` 請求加 `"controller"`；`provenance()` 改為對照**設定**而非硬編常數，並拒絕非預設選擇的「無身分」回報 |
| `src/automation/decision_cli.rs` | HELP 增列模型／強度；`--controller-model`／`--controller-effort`（旗標優先於設定檔）；`status` 回報實際選擇 |
| `src/automation/mod.rs` | 頂層 HELP 增列旗標與新文件指標 |
| `src/automation/orchestrator/planner.rs` | `orchestrator propose` 的 adapter 請求同樣帶 `"controller"` |
| `src/automation/decision/tests.rs` | 5 處 `Config {}` 建構補 `..Config::default()`（純機械調整，斷言未改） |
| `src/automation/orchestrator/planner/tests.rs` | 4 處同上 |
| `src/automation/orchestrator/tests.rs` | 2 處同上 |
| `src/automation/router.rs` | 2 處同上 |
| `scripts/luna-responses-adapter.mjs` | 匯出 `CONTROLLER_MODELS`／`CONTROLLER_EFFORTS`／`controllerSelection()`；以所選值送 `model`／`reasoning.effort`；`parseControllerResponse(payload, expected)` 對照實際請求；provenance 改為實際送出值；`controller` 形狀錯誤（`null`／字串／陣列／數字）明確拒絕 |
| `docs/team/automation/luna-high-control.md` | 「固定」改為「預設＋可選」，合約表、provenance、`status`、費用敘述同步 |
| `docs/team/automation/README.md` | 新增中控模型選擇入口 |
| `docs/team/automation/luna-high.windows.json` | 顯式寫出預設兩欄（仍為 Luna／high） |

### 新增（6）

| 檔案 | 內容 |
|---|---|
| `src/automation/decision/controller_tests.rs` | 5 項：二十組組合端到端、預設相容、非法選擇前置拒絕、provenance 不符、effort 分離 |
| `src/automation/orchestrator/planner/controller_tests.rs` | 3 項：propose 帶出選擇、非預設不得省略、非法選擇前置拒絕 |
| `tests/controller_cli.rs` | 6 項：status 預設／顯式／設定檔＋旗標覆寫、非法選擇、local 模式不宣稱、help |
| `scripts/luna-responses-adapter.controller.test.mjs` | 9 項：識別清單、形狀／非法選擇（含 fetch 未被呼叫）、十五新組合、Luna 五種強度、回應不符、省略身分、orchestrate、不得靜默降級 |
| `docs/team/automation/controller-models.md` | 使用者文件：設定、CLI、驗證邊界、兩種 effort、費用、離線驗證 |
| `docs/team/automation/controller-models.windows.json` | Sol／xhigh 範例 |

> `scripts/p1-verify.sh`（暫時性 CI 對照腳本）已依 steering 指示**刪除**，未納入產品。

## 3. 契約（Agent 驗收）

**值流**：設定邊界 → adapter 請求 → host 產生 provenance → Rust 核對。

1. Rust 每次 adapter 請求（六種決策 ＋ `orchestrator propose`）皆帶
   `"controller":{"model":…,"effort":…}`。
2. adapter 以該值作**實際** `model` 與 `reasoning.effort`；僅在欄位缺省時用預設。
3. `controllerModel`／`controllerEffort` 由 host 依實際送出值填入，絕不取自模型輸出。
4. Rust 以自己的設定值比對；不符即 `unexpected control model or effort`。
5. **不得靜默忽略**：非預設選擇若 adapter 未回報身分 → `did not report controller provenance
   for the selected …`。預設 Luna／high 仍接受舊 adapter（相容）。
6. 非法選擇在**任何程序啟動前**被拒（測試以不存在執行檔證明錯誤訊息不含 `nonexistent`），
   `auto` 亦不退回本機規則。
7. Responses 回應的 `model`／`reasoning.effort` 與請求不符 → adapter 失敗。
8. `result.effort`（worker）與 `controllerEffort`（中控）全程分離；以 low／max 並存驗證。

## 4. 測試結果（實際執行，非推論）

> 執行方式比照 `.github/workflows/crewdesk_ci.py` 的私有環境（私有 `CREWDESK_HOME`、
> 私有 socket、`CREWDESK_TEST_PACKAGE_BIN=target/debug`）。機器上無 `LUNA_API_KEY`／
> `OPENAI_API_KEY`，所有測試零真實 API 呼叫。

| 指令 | 結果 | Exit |
|---|---|---|
| `cargo fmt --all -- --check` | 無差異 | 0 |
| `cargo clippy --locked --lib --tests -- -D warnings` | 無警告 | 0 |
| `cargo test --locked --lib automation::` | **81 passed, 0 failed** | 0 |
| `cargo test --locked --test controller_cli` | **6 passed, 0 failed** | 0 |
| `cargo test --locked --test luna_decision` | **2 passed, 0 failed** | 0 |
| `node --test scripts/luna-responses-adapter.controller.test.mjs` | **9 pass, 0 fail** | 0 |
| `node --test scripts/luna-responses-adapter.test.mjs` | **35 pass, 0 fail**（既有合約不回歸） | 0 |

基線對照：改動前 `--lib automation::` 為 73 passed；改動後 81 passed（新增 8 項），
既有 73 項全部仍在且通過。

### 未執行（據實標示）

| 項目 | 狀態 | 原因 |
|---|---|---|
| 全套 `cargo test --locked --workspace` | **NOT_RUN**（改動後） | 依 steering 停止全套基線／CI harness 迴圈。改動前曾執行：819 passed、1 failed（`api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted`，與本任務無關的既有失敗），已記錄後不再重做。Lead 整合時應重跑。 |
| 真實 `gpt-6.1-sol`／`terra`／`astra` 付費推論 | **NOT_RUN** | 未獲授權，且不得產生真實費用 |
| Hosted CI | **NOT_RUN** | 需明確授權 GitHub-hosted minutes |
| GUI 驗收 | **N/A** | 本次僅影響既有 CLI 設定與 adapter；未新增 GUI 控制項 |

## 5. Sigma 子代理證據

**已真實呼叫**，詳見 `sigma-subagent-evidence.md`（同目錄），內含三次 tool call 的完整參數與
逐字回傳：

1. `task` + `agent: "default"` → `failed`（`找不到 Catalog 項目：default`）。保留以符事實。
2. `task`（移除 `agent`）→ `passed`，讀 `D:/CrewDesk/Cargo.toml` 與 `docs/principles.md`。
3. `workflow`，`max_parallel: 2`，兩個 `research` / `read_only`、`max_turns: 4`、
   `timeout_secs: 60`、不填 `agent` → **兩個子任務皆 `passed`**，分別讀 `Cargo.toml` 與
   `docs/principles.md`。

父代理另行以 Python 直讀同一檔案交叉核對（套件名 `crew`、edition `2024`、三個 bin、
編號原則 6 條、原則 2 全文），確認子代理輸出與檔案一致。此核對不能單獨證明 read 工具被呼叫；原始父工作階段的委派收據見 `sigma-subagent-receipts.json`，未包含子程序逐工具追蹤。機制與邊界見該檔。

## 6. Sigma 原始碼缺陷（依指示先回報，未修）

審視 `D:/sigma/sigma` 後僅一項與本次可觀察行為直接相關，**未修改** `D:/sigma/sigma` 任何檔案：

1. **`task`／`workflow` 的 `agent` 欄位錯誤訊息不可解**
   `crates/cli/src/workflow.rs` 將 `agent` 轉為 `sigma_core::catalog::agent(&self.cwd, name)?`，
   未知名稱回 `找不到 Catalog 項目：default`。使用者無從得知可用值是 `.sigma/agents/*.md`
   的檔名，也無從得知該欄可省略。建議：錯誤訊息列出可用 agent 或說明「省略即不套用角色
   指示」，並在 `Task` 的 JSON Schema 描述補一行。

以下為觀察但**未驗證為缺陷**，僅供 Sigma 維護者參考（P1 未修改）：

- `workflow.rs` 的 `DelegatedTool::spec()` 以單行 `serde_json::json!` 內嵌整份 schema 與描述，
  可讀性低，易與 `sigma_core::workflow::Task` 的真實欄位漂移（例如 `manual_approval` 未出現在
  tool schema，雖可由 `sigma workflow` 計畫檔使用）。
- `permission: read_only` 只加 `--read-only`；文件未明確說明子程序是否仍可寫入 `CREWDESK_HOME`
  等暫存路徑。本次兩個子任務皆宣告未寫檔，行為與宣告一致，故非已證缺陷。

**未發現**需修改 Sigma 才能完成本任務的阻礙，因此未動 `D:/sigma`。

## 7. 限制與注意事項

- **`controller` 形狀嚴格**：`controller: null`／字串／陣列／數字，或非字串的 `model`／`effort`
  皆明確拒絕，不會默選 Luna。此為本輪修正項，有專門離線測試確保 fetch 未被呼叫。
- **舊 adapter 的相容邊界**：僅預設 Luna／high 可省略身分回報。若整合時有其他 adapter 也在
  非預設選擇下省略身分，會（正確地）失敗。
- **中控成本未估算**：`cost` 仍為 `null`，不代表免費。
- **`target/debug/crewdesk-cli.exe` 於 P1 環境曾出現新舊不一致**，已停止排查（依指示由 lead
  重新建置驗收）。整合時請以 `cargo build --locked --workspace --bins` 重建後再做 CLI 冒煙。
- 未改動 lead 專屬範圍：`D:/CrewDesk-binary-link`、GUI、CLI dispatch、doctor、Sigma process
  detection。
- 未改動他人變更：本工作樹改動前後皆僅含 P1 檔案（`git status` 見第 2 節）。

## 8. 給 Lead 的整合步驟

```sh
# 1) 整合（P1 未 commit，改動仍在 D:/CrewDesk-controller-models 工作樹）
cd D:/CrewDesk-controller-models && git status --short

# 2) 重建二進位後再驗收
cargo build --locked --workspace --bins
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace          # 含基線已知的 pane-submit 失敗

# 3) 專項
cargo test --locked --lib automation::
cargo test --locked --test controller_cli
node --test scripts/luna-responses-adapter.controller.test.mjs
node --test scripts/luna-responses-adapter.test.mjs

# 4) CLI 冒煙（離線，不發請求、不讀金鑰）
crewdesk-cli decision status
crewdesk-cli decision status --controller-model gpt-6.1-terra --controller-effort xhigh
```

驗收對照：Human = 第 1 節；Agent = 第 3、4 節；Control = 第 9 節。

## 9. Control 邊界（P1 實際遵守情形）

| 項目 | 狀態 |
|---|---|
| 真實中控 API 費用 | **無**（零真實呼叫；無金鑰） |
| commit／push | **未執行** |
| 服務重啟／使用者 pane 關閉 | **未執行** |
| 日誌含憑證 | **無**（adapter 失敗訊息為固定文字，從不回印金鑰；測試用假 key `offline-fixture-key-not-a-real-credential`） |
| 覆寫他人變更 | **無**（動工前後 `git status` 僅含 P1 檔案） |
| 全域設定變更 | **無** |
| provider 切換／新增付費路由 | **無**（端點仍為常數 `https://api.openai.com/v1/responses`） |

## 10. 逐項狀態

| 項目 | 狀態 |
|---|---|
| 中控模型可選（Sol／Terra／Astra，low–max） | **PASS** |
| 預設保留 Luna／high、離線可用 | **PASS** |
| 設定 → adapter request → provenance 一致 | **PASS** |
| 拒絕不支援的選擇與不符的中控身分 | **PASS** |
| 中控 effort 與 worker effort 分離 | **PASS** |
| 十五組新組合離線驗證 | **PASS**（另含 Luna 五組，共二十組） |
| CLI status／旗標／help | **PASS** |
| 文件一致 | **PASS** |
| Sigma 原生子代理真實呼叫（含設定 `max_parallel: 2` 的雙任務工作流） | **PASS**（證據：`sigma-subagent-receipts.json`；未額外觀測兩程序實際重疊時間） |
| 全套 workspace 測試（改動後） | **NOT_RUN**（由 lead 執行） |
| 真實付費推論／Hosted CI | **NOT_RUN** |
| GUI | **N/A** |
