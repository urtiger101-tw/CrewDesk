# 中控模型選擇（Sol／Terra／Astra／Luna）

`crewdesk-cli decision`、排程器的 `router.luna` 與 `orchestrator propose --config` 使用的中控模型與推理強度**可選擇**。預設不變：`gpt-6-luna` ＋ `high`，且完全離線可用。

| 中控模型 | 狀態 |
|---|---|
| `gpt-6-luna` | **預設**，維持原合約 |
| `gpt-6.1-sol` | 可選 |
| `gpt-6.1-terra` | 可選 |
| `gpt-6-astra` | 可選 |

可選推理強度（由低至高）：`low`、`medium`、`high`（預設）、`xhigh`、`max`。三個新模型 × 五種強度 = 十五種新組合，全部以離線 mock HTTP 驗證。

- 這只影響**中控**；被選出的 worker 模型與 `result.effort` 是另一件事，見[兩種 effort](#兩種-effort不可混用)。
- 不切換 provider、不新增付費路由：端點仍是常數 `https://api.openai.com/v1/responses`。
- 未給設定即不呼叫任何模型；`controller_probed` 恆為 `false`。

## 設定

設定檔多兩個欄位，皆可省略（省略即預設值）：

```json
{
  "mode": "auto",
  "command": ["node", "D:/CrewDesk/scripts/luna-responses-adapter.mjs"],
  "timeout_ms": 60000,
  "controller_model": "gpt-6.1-sol",
  "controller_effort": "xhigh"
}
```

完整範例：[controller-models.windows.json](controller-models.windows.json)（Sol／xhigh）；預設範例仍為 [luna-high.windows.json](luna-high.windows.json)（Luna／high）。

CLI 亦可逐次覆寫（旗標優先於設定檔，與 `--mode` 同規則）：

```sh
crewdesk-cli decision status --config controller-models.windows.json
crewdesk-cli decision route --input task.json --config base.json \
  --controller-model gpt-6-astra --controller-effort max
```

`decision status` 只讀設定，**不發請求、不讀金鑰**，回報：

| 欄位 | 意義 |
|---|---|
| `controller_model` / `controller_effort` | 本次實際選擇（設定檔＋旗標） |
| `controller_default_model` / `controller_default_effort` | 文件預設 `gpt-6-luna` / `high` |
| `controller_model_is_default` / `controller_effort_is_default` | 是否仍為預設 |
| `controller_models` / `controller_efforts` | 允許值清單 |
| `controller_endpoint` | 固定端點 |
| `controller_probed` | 恆為 `false` |

## 驗證邊界（Rust 與 adapter 各自把關）

1. **設定邊界**：不在清單內的 `controller_model`／`controller_effort` 於啟動任何 adapter 程序**之前**即以錯誤拒絕（`controller_model must be one of …`）。`auto` 亦不會默默退回本機規則，因為那是設定錯誤而非 adapter 失敗。
2. **請求**：Rust 於每次 adapter 請求帶上 `"controller":{"model":…,"effort":…}`（六種決策與 `orchestrator propose` 皆同）。adapter 以該值作為實際送出的 `model` 與 `reasoning.effort`；未帶時才用預設。
3. **provenance**：adapter 以**實際送出的值**填 `controllerModel`／`controllerEffort`，絕不由模型輸出決定。Rust 再與**本次選擇**比對，不符即拒絕。
4. **不得靜默忽略**：非預設選擇若 adapter 未回報任何 controller 身分，視為錯誤（`did not report controller provenance for the selected …`），因為呼叫端無法確認付費的模型。預設 Luna／high 仍接受不回報身分的舊 adapter，保持相容。
5. **回應核對**：Responses 回傳的 `model` 或 `reasoning.effort` 若與本次請求不符，adapter 直接失敗，不寫成 caller 的選擇。

## 兩種 effort，不可混用

| 欄位 | 意義 | 來源 |
|---|---|---|
| `controllerModel` | 中控模型（預設 `gpt-6-luna`，可選 Sol／Terra／Astra） | adapter 依實際送出的 request 填入；Rust 對照設定 |
| `controllerEffort` | 中控推理強度（`low`…`max`，預設 `high`） | 同上 |
| `result.effort`（`route`） | **worker** 模型的 effort，例如 `low` | 決策結果；Rust 依候選驗證 |

`result.effort = "low"` 與 `controllerEffort = "max"` 可以並存，兩者互不影響；測試即以此組合驗證。

## 排程器與工作提案

`router.luna` 與 `orchestrator propose --config` 使用同一份 `Config`，因此同樣接受這兩個欄位；候選模型、價格與預算仍全部由 caller 設定，中控不能更動。

- `router.models` 的 worker 單價與 `estimated_microusd` 不受中控選擇影響。
- 排程器 state 仍分別保存 `route.effort`（worker）與 `route.controller_model`／`route.controller_effort`（中控）。
- propose receipt 的 `controllerModel`／`controllerEffort` 為本次選擇；`auto` 備援時退回本機規則並記錄 `fallbackReason`。

## 費用

不同中控模型可能有不同單價，本實作**不估算**中控成本：`cost` 仍為 `null`，這不代表免費。實際帳務以 provider 帳戶用量為準；失敗或逾時的嘗試也可能已計費。本次實作未執行任何真實付費推論。

## 離線驗證

```sh
cargo test --locked --lib automation::decision          # 決策邊界與二十種組合
cargo test --locked --lib automation::orchestrator      # propose 請求與 receipt
cargo test --locked --test controller_cli               # CLI status／旗標／help
node --test scripts/luna-responses-adapter.controller.test.mjs
node --test scripts/luna-responses-adapter.test.mjs     # 原有 35 項合約不回歸
```

全部使用注入的 `fetch` 與本機 fixture adapter，**零真實 API 呼叫**、不需金鑰、不開 socket。