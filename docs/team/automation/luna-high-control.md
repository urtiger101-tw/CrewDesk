# GPT-6 Luna high 中控（OpenAI Responses）

`crewdesk-cli decision` 與排程器的 `router.luna` 可選擇性使用 OpenAI Responses API 的**控制模型**（預設 `gpt-6-luna`，`reasoning.effort: high`）來做六種決策。模型與推理強度可另行選擇 Sol／Terra／Astra 與 `low`…`max`，見[中控模型選擇](controller-models.md)；不設定時即維持此處敘述的預設。`orchestrator propose` 另可把自然語言需求轉成經驗證的工作 DAG，寫成供人檢查的 Plan。單獨的決策不啟動 worker、不寫記憶、不改逐字稿；`propose` 只建立新 Plan，執行仍需要另一個 `orchestrator run ... --execute` 指令。

- **預設完全離線。** 未給設定或使用 `local` 時走內建 Rust 規則，不需 Node、金鑰或網路；`auto` 未設定 adapter 時也可備援，`luna` 嚴格模式則會失敗。
- **本文件描述中控（control model）**；被選出的 worker 模型及其 effort 是另一件事，見下文〈兩種 effort〉。
- **不需要 daemon。** 這是前景指令；不連接、不啟動、不重啟任何服務。

## 兩種 effort，不可混用

| 欄位 | 意義 | 來源 |
|---|---|---|
| `controllerModel` | 中控模型，預設 `gpt-6-luna`（可選 Sol／Terra／Astra） | adapter 依**實際送出的 request** 填入 |
| `controllerEffort` | 中控推理強度，預設 `high`（可選 `low`…`max`） | 同上 |
| `result.effort`（`route`） | **worker** 模型的 effort，例如 `low` | 決策結果，Rust 依候選驗證 |

Decision 信封及 propose receipt 使用 camelCase；排程器的 `RouteDecision` 狀態使用 snake_case：`route.controller_model`／`route.controller_effort`／`route.effort`。`result.effort = "high"` 不代表中控用了 `high`；Decision 的 `controllerEffort` 才描述中控設定。模型輸出的文字**不能用來宣稱** controller 身分：這些欄位只由 host 端（adapter）填入，Rust 再核對必須正是**本次設定所選**的模型與強度（預設 `gpt-6-luna`／`high`），且 `calls >= 1`。非預設選擇若 adapter 不回報身分，Rust 視為錯誤，不靜默接受。

## 固定合約（除模型與推理強度外，不可由設定覆寫）

| 項目 | 值 |
|---|---|
| 端點 | `POST https://api.openai.com/v1/responses` |
| 模型 | 由設定選擇，預設 `gpt-6-luna`；允許 `gpt-6.1-sol`／`gpt-6.1-terra`／`gpt-6-astra` |
| 推理 | 由設定選擇，預設 `reasoning: {effort: "high"}`；允許 `low`／`medium`／`high`／`xhigh`／`max` |
| 儲存 | `store: false` |
| 串流 | `stream: false` |
| 輸出上限 | `max_output_tokens: 8192`（含 reasoning 與可見 JSON） |
| 結構化輸出 | `text.format = {type:"json_schema", strict:true}`（Responses 的 `text.format`，非 Chat 的 `response_format`） |
| 請求次數 | **1**；不自動重試、不改模型、不跟隨轉址（`redirect: "error"`） |
| 期限 | adapter 內建 40000 ms `AbortController`；Rust `timeout_ms` 建議 60000，讓 helper 先有機會自行回報 |

成功的 Responses adapter 信封中，`cost` 為 `null`：此 adapter 沒有內建中控費率，也不估算中控費用；這個值不表示免費。`calls` 為 `1`（單次 HTTP 請求，不是 adapter 啟動次數）。`tokens` 取自回應的 `usage`，使用 `inputTokens`、`cachedInputTokens`、`outputTokens`、`reasoningTokens`、`totalTokens`；缺欄位為 `null`，不補零。此處不提供模型單價；帳務以實際 API 帳戶與 provider 用量為準。

## 啟用方式

adapter 是 `scripts/luna-responses-adapter.mjs`，只依賴 Node >= 22 內建的 `fetch`，零 SDK、零 npm 依賴。呼叫端用**既有的** `Config.command` opt-in：

Windows 範例設定見 [luna-high.windows.json](luna-high.windows.json)。請先把其中的 adapter 路徑改成實際 checkout／安裝位置；它是 `auto` 設定，決策或 proposal 呼叫可能產生 API 費用。

```json
{
  "mode": "auto",
  "command": [
    "C:/Program Files/nodejs/node.exe",
    "C:/Program Files/CrewDesk/scripts/luna-responses-adapter.mjs"
  ],
  "timeout_ms": 60000
}
```

```sh
crewdesk-cli decision status --config luna-high.json
crewdesk-cli decision route --input task.json --config luna-high.json
```

- `command` 是 argv 陣列，第一段必須是可執行的 Node（絕對路徑最穩；只寫 `node` 則由 PATH 解析），第二段是本 adapter 的絕對路徑。argv 直接執行、不經 shell。
- 金鑰只從**繼承的** `LUNA_API_KEY`（優先）或 `OPENAI_API_KEY` 讀取。adapter 不讀 `.env`、不讀設定檔、不掃描 repo、不改金鑰、不列印金鑰；錯誤訊息是固定文字。
- 明確設定的 `OPENAI_PROJECT_ID` 會成為 `OpenAI-Project` header；`OPENAI_ORG_ID`（優先）或 `OPENAI_ORGANIZATION` 會成為 `OpenAI-Organization` header。未設定時不猜帳戶或計費專案；使用前須確認目前繼承的 key、project 與 organization 是預期對象。
- `local` 模式不啟動 adapter；被誤呼叫時 adapter 亦自行拒絕 `local`，不連網。
- `status` 只讀設定：`controller_model`／`controller_effort` 來自設定檔與旗標（預設常數 `gpt-6-luna`／`high`），另回報 `controller_default_*`、`controller_model_is_default`、`controller_effort_is_default` 與允許值清單 `controller_models`／`controller_efforts`；`controller_probed` 恆為 `false`，**不發請求、不讀金鑰**。

### 排程器（`router.luna`）

```json
{
  "router": {
    "models": [
      { "id": "worker-cheap", "input_microusd_per_million": 1000, "output_microusd_per_million": 2000 },
      { "id": "worker-strong", "input_microusd_per_million": 8000, "output_microusd_per_million": 16000 }
    ],
    "timeout_ms": 30000,
    "luna": {
      "mode": "auto",
      "command": [
        "C:/Program Files/nodejs/node.exe",
        "C:/Program Files/CrewDesk/scripts/luna-responses-adapter.mjs"
      ],
      "timeout_ms": 60000
    }
  },
  "agents": [
    {
      "id": "local-worker",
      "capabilities": ["code"],
      "command": ["node", "worker.mjs", "--model", "{model}", "--effort", "{effort}", "--task", "{task_id}"]
    }
  ],
  "tasks": [
    { "id": "implement", "capability": "code", "prompt": "fix the failing test", "cwd": ".",
      "write_scopes": ["src"], "depends_on": [], "priority": 10,
      "input_tokens": 2000, "output_tokens": 1000, "timeout_ms": 600000 }
  ]
}
```

- 傳給中控的任務文字是 `task.prompt`；候選只有設定檔中的模型，Rust 會拒絕候選外的模型。
- `{model}`／`{effort}` 是**worker** 的模型與 effort；中控本身是設定所選的模型與強度（預設 `gpt-6-luna`／`high`），不會出現在 agent argv。
- worker 估價一律取自 caller 設定的價格；`estimated_microusd` 只依 `router.models` 計算，模型不能提供價格。中控 API 費用另計，不在這份 worker ledger 內。
- `auto` 失敗時改用本機規則選出的最低成本模型，原因寫入 `fallback_reason`；`luna` 失敗時整個任務失敗。
- 任務狀態檔保留 `route.model`、`route.effort`（worker）、`route.source`、`route.fallback_reason`、`route.controller_model`、`route.controller_effort`。

## 失敗語意（由 Rust 決定，不由 adapter）

| 狀況 | `auto` | `luna` | `local` |
|---|---|---|---|
| 缺金鑰、缺 Node、`fetch` 不可用 | adapter 非零退出 → 本機規則備援，`error` 記原因 | 決策失敗 | 不呼叫 adapter |
| 網路失敗、401／403／429／5xx | 同上 | 同上 | — |
| 逾時（adapter 期限或 Rust process 逾時） | 同上 | 同上 | — |
| `refusal`、`incomplete`、非 completed、`error`、malformed JSON、模型／effort 回報不符 | 同上 | 同上 | — |
| 格式合法但選了候選外的值、越界 token、寫入記憶 | Rust `validate_result` 失敗 → 同上 | 同上 | — |
| 疑似秘密的記憶觀測 | 直接本機 skip，**不送出** | 呼叫前拒絕 | 本機 skip |

adapter 失敗時：非零退出、stdout 空、stderr 只有固定文字（不回印任務文字、模型輸出或金鑰）。

## 原始 Responses 的解析邊界

不依賴 SDK 專屬的便利屬性。只取 `output[]` 中 `type === "message"` 的 `content[]` 內 `type === "output_text"` 的 `.text`；`reasoning` item 一律忽略；多個 message 依序串接。

拒絕以下情況（即使部分 JSON 可解析）：

- `content[]` 出現 `type === "refusal"`；
- `status !== "completed"`，或存在 `incomplete_details`（`max_output_tokens` 用盡時只剩片段，仍拒絕）；
- 頂層 `error`；
- 沒有 `output_text`、只有 SDK 便利欄位 `output_text`、或內容不是 JSON 物件；
- 回應的 `model` 存在且不是**本次請求的模型**（預設 `gpt-6-luna`）；
- 回應的 `reasoning.effort` 存在且不是本次請求選定的強度（預設 `high`）。

回應未帶 `model`／`reasoning.effort` 時，adapter 不宣稱服務端已驗證該值；`controllerModel`／`controllerEffort` 仍為 host 端實際送出的值（即本次設定所選）。

## 模型只回選擇，其餘由 host 還原

| kind | 模型輸出 | host 還原／覆寫 |
|---|---|---|
| `route` | `model`、`effort`、`fallbackChain`、`modelProbabilities`、`effortProbabilities` | 依 Rust 相同規則先算 eligible；模型必須在候選內、`effort` 必須在該模型的 efforts 內、fallback 必須是更高 tier；陣列轉為 map |
| `skills` | `selected[{name, probability, reason}]`（≤ `maxSkills`） | `path` 取回原 catalog、`considered` = catalog 長度；非 catalog 名稱即失敗 |
| `retrieve` | `needed`、`chunks[{id, probability}]` | `source`／`text`／`startLine`／`endLine` 由候選原樣帶回；`tokens` 以與 Rust 相同的估算重算並套用 `budgetTokens`；`considered` = 候選數 |
| `memory_recall` | `memories[{id, probability}]` | `type`／`text` 原樣帶回；`considered` = 輸入長度；疑似秘密候選不送出 |
| `memory_write` | `action`、`type`、`targetId` | `text` = 觀測原文（skip 時 `null`）、`applied:false`、`memory:null`；`update` 的 target 必須是送出的候選，未知 target 使整次 adapter 決策失敗，不改成 `save_new`；疑似秘密觀測不送出 |
| `compress` | `compact`、`actions[{id, action}]`、`summaries[{id, text}]` | `segments` 由完整原段落重建、`tokens` 重估、`tokensBefore`／`tokensAfter`／`ratioAfter` 重算；只送有上限的候選，其餘原段落保持 `keep`，不因超過 80 段而消失；protected（pinned／system／最近兩輪）強制 `keep`；摘要未變小則降級 `keep`；無實質變更則 `compact:false` |

最終仍由 Rust 邊界複核（`validate_result`）：候選、預算、隱私、`applied:false`、`memory:null`、protected 段落、token 不得低報。語法與候選由 Rust 作最後把關，adapter 的檢查只是提早失敗。

六種 CLI 的完整輸入範例見 [Luna Decision：六種輸入與結果](luna-decision.md#六種輸入與結果)；也可離線執行 `crewdesk-cli decision examples` 取得 JSON，或 `decision status` 檢視設定。這兩個指令不呼叫中控。

## 隱私與授權

1. 送往中控的文字只有呼叫端提供的候選與任務描述（`route` 的 `task`、`retrieve` 的 `query`、`skills` 的 `task`、proposal 的 `objective`…），不掃描工作目錄、不索引 repo、不讀記憶庫與對話歷史。
2. 疑似秘密（PEM、`sk-`、`github_pat_`／`ghp_`、`Bearer`、`password=`、`token=`、`secret=`…）的記憶觀測**不送出**；`memory_recall` 的候選亦先過濾。
3. 建議不等於授權：push、merge、刪除、部署與模型執行仍走既有授權；`source: luna` 不改變任何授權邊界。
4. adapter 不寫任何檔案、不附加 ledger、不改記憶、不改逐字稿；`memory_write` 一律 `dryRun`。
5. 端點是程式常數，無法以 env 或設定改成非官方 URL，因此金鑰不會被送往他處。

送出前的 payload 複本會遮蔽已辨識的 secret span，例如 `api_key=secret-value`、`"api_key": "secret value"`、`token='secret value'`。只遮蔽符合規則的片段，保留一般 `task-1`／`task-based` 文字；caller 的原候選不會被改寫，回傳片段仍由 host 從原候選重建。這是樣式遮蔽，無法保證辨識所有秘密，請勿在輸入放入憑證。

## 費用

啟用 `auto`／`luna` 後，候選文字與任務描述可能送往所選的中控模型（預設 `gpt-6-luna`）並產生費用；此實作不估算中控成本，`cost` 保留 `null`。失敗的嘗試也可能計費（逾時亦可能已計費）；備援結果的 `calls: 0` 只描述本機規則，不能證明前一次失敗的 adapter 沒有費用。`router.models` 的 worker 單價與排程預算另行計算，未涵蓋中控 API 費用。

## 自然語言產生工作計畫

```powershell
crewdesk-cli orchestrator propose REQUEST.json --config CONTROLLER.json --out PLAN.json
crewdesk-cli orchestrator plan PLAN.json
```

`--config` 可省略，此時只用本機規則。`--out` 必填；成功時只建立一個新 Plan JSON，stdout 印出 receipt。`propose --execute` 會被拒絕，既有 agent argv 不會執行，也不建立工作樹或啟動 daemon。檢查 Plan 後，使用者仍須另外明確授權 `orchestrator run PLAN.json --execute` 才會派工。

| 模式 | Proposal 行為 |
|---|---|
| 未給設定或 `local` | 產生一個 `task-1`：使用第一個非空 capability、完整 objective、所有核准 scopes、無依賴、priority 0，以及 caller 的 defaults。不需要 Node 或 key。 |
| `auto` | 請 adapter 拆工；adapter、格式、候選、scope 或 DAG 驗證失敗時，整份提案退回上列單一工作，receipt 的 `fallbackReason` 說明原因。 |
| `luna` | 嚴格模式；adapter 或提案驗證失敗即失敗，不輸出備援 Plan。 |

無效的 REQUEST、template、cwd、state 或輸出路徑在所有模式都會失敗，不是模型備援的適用情況。
caller 的排程設定與 task defaults 會先以本機 Plan 驗證，已存在的 out 也會在呼叫 adapter 前拒絕，避免已知無法產出結果時仍送出需求。`--config` 檔案同樣套用原 Crew 保護路徑邊界。

### REQUEST 與模型權限

完整 Windows 範例見 [luna-high-proposal.windows.json](luna-high-proposal.windows.json)。REQUEST 使用 snake_case：

| 欄位 | 規則 |
|---|---|
| `objective` | 必填且不可空白的自然語言需求。 |
| `cwd` | 必填、已存在的工作目錄；相對路徑以 REQUEST 所在目錄為基準。 |
| `write_scopes` | 必填且非空；每項為 cwd 相對路徑，不接受絕對路徑或 `..`。 |
| `max_tasks` | 可省略，預設 12；host 把有效上限限制在 1–12。模型回覆超過有效上限時整份拒絕，不截掉多出的工作。 |
| `task_defaults` | 可省略；`input_tokens`／`output_tokens` 各預設 1000，`timeout_ms` 預設 60000。這些是 caller 的估計值與執行期限。 |
| `template` | 既有排程器 Plan 結構，`tasks` 必須為空。caller 決定 `state_file`、`max_parallel`、`budget_microusd`、`router` 與 `agents`。 |

模型只提供 task 的 `id`、`capability`、`prompt`、`dependsOn`、`writeScopes`、`priority`。host 套入 cwd、token／timeout defaults 與完整 template；模型不能提供或更改 agent argv、worker 模型、價格、預算或 state 路徑。每個 task 至少選一個**完整的**已核准 scope，不接受模型自行新增子路徑。task ID 必須非空且唯一，prompt 不可空白；capability 必須由已設定 agent 提供，依賴不得未知、自我依賴、重複或成環。

產出的 Plan 使用既有 snake_case DTO：頂層為 `state_file`、`max_parallel`、`budget_microusd`、`router`、`agents`、`tasks`；task 為 `id`、`capability`、`prompt`、`cwd`、`write_scopes`、`depends_on`、`priority`、`input_tokens`、`output_tokens`、`timeout_ms`。Plan 不含 receipt 的來源或中控欄位。

### 路徑與新狀態

- `cwd` 與 `template.state_file` 先依 REQUEST 目錄解析，寫入 Plan 時為絕對路徑。把 `--out` 放在不同資料夾不會改變兩者的意思；相對的 `--out` 則依目前 CLI 工作目錄解析。
- cwd、state 的父目錄及 out 的父目錄都必須已存在。state_file 必須是尚未存在的新路徑；propose 不沿用或刪除舊 state，也不建立 state 或 lock。
- out 必須不同於 REQUEST 及 state，Windows 比對不分大小寫。Plan 以 `create_new` 建立，拒絕覆寫現有檔案；原 Crew 的保護資料與執行檔路徑仍受既有 `brand::external_path` 邊界限制。
- 後續 scheduler 將 state 綁定 Plan 的原始 bytes 與解析後路徑。執行後修改 Plan（甚至只改格式）須改用新 state，或恢復原 Plan；不能刪除 state 假裝工作尚未執行。
- `write_scopes` 是排程時的 lexical 衝突宣告，**不是 OS sandbox**；不限制子程序的實際檔案權限，也不解析 scope 下的 symlink。

### Receipt

本機結果示意如下；`out` 為本次實際產出的絕對路徑，JSON 只印 receipt，Plan 存於 out：

```json
{
  "out": "D:/example-run/plans/plan.json",
  "mode": "local",
  "source": "rules",
  "calls": 0,
  "tasks": ["task-1"],
  "executionRequested": false
}
```

成功採用中控提案時另有 `controllerModel`／`controllerEffort`；有備援原因時另有 `fallbackReason`。這些是 camelCase receipt 欄位，與排程器 state 的 snake_case `RouteDecision` 不同。`source` 只表示提案來源，不是程式實作或驗收已完成的證據。

### 離線 Windows fixture：只提案與預覽

以下從 repo 根目錄執行，使用包含 propose 功能的已建置 CLI。每次建立新的暫存資料夾、REQUEST、out 與尚未使用的 state 路徑，且刻意把 Plan 放進另一層資料夾，示範 REQUEST-relative 路徑保持固定。沒有 `--config`，因此不呼叫 Node、key 或 API；最後只執行 `orchestrator plan` 預覽。

```powershell
$cli = (Resolve-Path -LiteralPath 'target/debug/crewdesk-cli.exe').Path
$sample = Get-Content -Raw -LiteralPath 'docs/team/automation/luna-high-proposal.windows.json' | ConvertFrom-Json
$runDir = Join-Path ([System.IO.Path]::GetTempPath()) ('crewdesk-proposal-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $runDir | Out-Null
New-Item -ItemType Directory -Path (Join-Path $runDir 'plans') | Out-Null
$sample.cwd = '.'
$sample.template.state_file = 'state.json'
$requestPath = Join-Path $runDir 'request.json'
$planPath = Join-Path $runDir 'plans/plan.json'
[System.IO.File]::WriteAllText($requestPath, ($sample | ConvertTo-Json -Depth 20), [System.Text.UTF8Encoding]::new($false))
& $cli orchestrator propose $requestPath --out $planPath
if ($LASTEXITCODE -ne 0) { throw 'proposal failed' }
& $cli orchestrator plan $planPath
if ($LASTEXITCODE -ne 0) { throw 'preview failed' }
```

範例的 `fixture-code-worker` 只宣告 `code`，`fixture-review-worker` 只宣告 `review`；兩者都是**假的 PowerShell worker**，若另外明確執行，只會回傳測試 JSON，沒有實作、測試或審查能力，回報的 usage 也不是模型實測。上列步驟不啟動它們。本機 fallback 只產生一個 code task，不代表已拆出 review 工作；使用中控時也要檢查是否有 review task 及其對作者工作的依賴。實際工作若要求獨立審查，請使用不同 agent 與不重疊的 code／review capability；同一 agent 同時宣告兩者不會自動變成獨立審查。

## 驗證狀態

離線測試：`node --test scripts/luna-responses-adapter.test.mjs`（注入 `fetch` 或 preload 替換，**零真實 API**，不需金鑰、不開 socket）。涵蓋六種決策的固定 request、host 還原、provenance、`refusal`／`incomplete`／malformed、401／429／timeout、無 key、模型越界、token 低估、秘密不外送。

本文不代替[交接與驗證紀錄](luna-high-dispatch.md)。離線 fixture 只驗證合約，不證明真實 worker 完成工作。真實 `gpt-6-luna` 付費推論、live API 與 hosted CI 的實際執行狀態由本次交接證據記錄；未執行時必須標示 `NOT_RUN`。`status` 的 `controller_probed: false` 不證明 adapter 可用。
