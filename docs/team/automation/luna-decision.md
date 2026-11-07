# CrewDesk Luna Decision 整合

`crewdesk-cli decision` 是 CrewDesk 前景 CLI 的決策層，提供六種小型 JSON 決策：選模型與 effort、選 skill、選檢索片段、找適用記憶、判斷是否記憶、判斷如何壓縮上下文。

- **預設完全離線。** 未設定 adapter 時走內建 Rust 規則，不需 Node、`luna-decision-core`、金鑰或網路。
- **Luna 只是建議。** 決策不換模型、不派工、不寫記憶、不改逐字稿、不授權任何高風險動作。是否採用由使用者或排程器的明確流程決定。
- **不需要 daemon。** 這是前景指令，不連接、不啟動、不重啟任何服務。

與 [Crew CAR](../../design/crew-car.md) 的 P3 一致：advisor 只收已過濾候選，答案再經本機規則複核。

## 三種模式

| 模式 | 行為 | 需要 adapter／金鑰 |
|---|---|---|
| `local`（預設） | 只用內建確定性規則。即使設定了 adapter 也不會啟動它。 | 否 |
| `auto` | 先請 adapter；未設定、逾時、非零退出、輸出格式錯誤時改用本機規則，並在 `error` 說明原因。 | adapter 需要 |
| `luna` | 嚴格模式。adapter 未設定或失敗即讓這次決策失敗，不退回本機規則。 | 是 |

- 模式只決定「誰回答」，不改變 `result` 形狀。
- **輸入錯誤在任何模式都不退回**：未知欄位、重複 ID、候選外的值、必要文字空白、沒有合格模型會使指令失敗。其餘候選清單可空，代表沒有可選內容。
- 決策指令成功為 `0`，用法、輸入、檔案或 adapter 錯誤為 `1`；CrewDesk 啟動時的命名空間設定錯誤為 `2`。錯誤訊息寫 stderr。

## CLI

```sh
crewdesk-cli decision status [--config FILE]
crewdesk-cli decision examples
crewdesk-cli decision route|skills|retrieve|recall|remember|compress --input FILE|- [--config FILE] [--mode local|auto|luna]
```

| 指令 | 用途 |
|---|---|
| `status` | 只讀設定並回報：`mode`、`adapter_configured`、`adapter_probed`（固定 `false`）、`local_available`、`fallback_on_adapter_failure`、`operations`、`advisory_only`。**不探測實際 adapter**、不連網、不含金鑰。 |
| `examples` | 印出六種 kind 的最小輸入 JSON（不接受任何選項）。 |
| 六種 kind | 讀 `--input` 的 JSON 並輸出決策。 |

- `--input` 為六種 kind 的必填項（`status`／`examples` 不接受）；`--input -` 從 stdin 讀；`--opt=value` 形式可用，因此看起來像選項的檔名也能當值。
- 決策 JSON 只寫 stdout，診斷寫 stderr。
- 別名：`recall`≡`memory_recall`、`remember`≡`memory_write`（`status` 的 `operations` 使用長名）。

## 設定檔

```json
{ "mode": "local", "command": [], "timeout_ms": 5000 }
```

- `mode`：`local`／`auto`／`luna`；`command`：adapter 的 **argv 陣列**（空陣列＝不使用）；`timeout_ms`：單次呼叫逾時（正整數毫秒）。
- 未知欄位一律報錯；未給 `--config` 時用上列預設值。
- `--mode` 覆蓋設定檔的 `mode`。
- 設定檔**不得存放金鑰**；決策層不讀 env 檔、不讀 `luna-decision-core` 的設定。

## 六種輸入與結果

輸入一律是 JSON 物件，未知欄位報錯。以下輸入即 `decision examples` 的內容；箭頭後是 `local` 模式的結果形狀示意（欄位名與結構以實作為準，實際輸出值依輸入而變）。

```jsonc
// route：候選模型必須明確列出；只在此清單內挑選
{"task":"fix a test","models":[{"id":"configured-model","local":true}]}
→ {"model":"configured-model","effort":"medium","fallbackChain":[],"modelProbabilities":null,"effortProbabilities":null}
```

```jsonc
// skills：catalog 由呼叫端提供，不掃描目錄
{"task":"Rust tests","catalog":[{"name":"rust-tests","description":"Rust testing","path":"skills/rust-tests/SKILL.md"}]}
→ {"selected":[{"name":"rust-tests","path":"skills/rust-tests/SKILL.md","probability":null,"reason":"lexical"}],"considered":1}
```

```jsonc
// retrieve：chunk 由呼叫端提供；欄位是 source，不是 path
{"query":"router","candidates":[{"id":"c1","source":"src/router.rs","startLine":1,"endLine":2,"text":"router fallback rules"}]}
→ {"needed":true,"chunks":[{"id":"c1","source":"src/router.rs","startLine":1,"endLine":2,"text":"router fallback rules","probability":null}],"tokens":6,"considered":1}
```

```jsonc
// recall：memories 由呼叫端提供
{"query":"test command","memories":[{"id":"m1","type":"project","text":"Run cargo test for Rust tests"}]}
→ {"memories":[{"id":"m1","type":"project","text":"Run cargo test for Rust tests","probability":null}],"considered":1}
```

```jsonc
// remember：只回建議，永不寫入
{"observation":"Remember: this project uses Rust and Cargo","source":"user","memories":[]}
→ {"action":"save_new","type":"user","targetId":null,"text":"Remember: this project uses Rust and Cargo","applied":false,"memory":null}
```

```jsonc
// compress：段落由呼叫端提供；決策不讀逐字稿
{"window":1000,"segments":[{"id":"s1","role":"user","text":"Keep the goal","turn":1,"pinned":true}],"goal":"fix router"}
→ {"compact":false,"actions":{},"segments":null,"tokensBefore":4,"tokensAfter":4,"ratioAfter":0.004}
```

決策信封（camelCase）：`{kind, source, result, confidence, reasons, cost, tokens, calls, latencyMs, error?}`。

| 欄位 | 說明 |
|---|---|
| `source` | `rules`（本機規則）、`settled`（規則已能確定）、`luna`、`luna+rules`。 |
| `calls` | **Luna API 呼叫次數**（不是 adapter 啟動次數）。本機規則與離線情況為 `0`。 |
| `error` | 只在 `auto` 退回本機規則時出現，說明 adapter 失敗原因。 |
| `cost`／`tokens` | 來自 Luna 的用量；本機規則為 `null`。 |

補充規則：

- `route` 的 `models` 可帶 `tier`（預設 1）、`contextWindow`（預設 200000）、`capabilities`、`local`、`efforts`（預設 low…max）、`strengths`；候選另受 `contextTokens`、`requires`、`localOnly`、`candidates` 過濾，無合格模型即輸入錯誤。
- `retrieve` 的 `source` 是呼叫端給的來源標籤（通常是相對路徑）；`startLine`／`endLine` 須同時給或同時省略。
- 記憶 `type` 限 `user`、`feedback`、`project`、`reference`；`source` 限 `user`、`agent`、`tool`。
- `compress` 的段落 `role` 限 `system`、`user`、`assistant`、`tool`；`tokens` 省略時由本機估算。
- 本機記憶規則可建議新增、更新相近記憶或跳過重複內容；本機壓縮使用保留首尾的節錄式摘要，並保護 pinned、system 與近期段落。

## 可選 Node bridge

不設定即完全不使用。設定時 `command` 固定為三段絕對路徑：

```json
{
  "mode": "auto",
  "command": [
    "C:/Program Files/nodejs/node.exe",
    "D:/CrewDesk/scripts/luna-core-bridge.mjs",
    "D:/luna-decision-core"
  ],
  "timeout_ms": 5000
}
```

- 第一段是 **Node 的絕對路徑**，第二段是 `luna-core-bridge.mjs` 的**絕對路徑**（上例以 CrewDesk 安裝目錄示意），第三段是 `luna-decision-core` 套件根目錄的**絕對路徑**。三段皆須絕對路徑，argv 直接執行、不經 shell。
- stdin 收到 `{"kind":..., "input":..., "mode":...}`；stdout 必須只有一個決策 JSON。
- bridge **不讀 env 檔、不讀 core 的設定檔**，也不掃描目錄、不寫記憶、不附加 ledger；`memory_write` 一律以 `dryRun` 執行、`compress` 只回傳建議。
- `auto` 交給 core 時採嚴格 Luna 模式，失敗統一由 CrewDesk 退回本機規則，維持原有最低成本路由順序。
- `local` 模式不啟動 adapter；`auto`／`luna` 才可能連外，金鑰僅由**繼承的** `LUNA_API_KEY` 或 `OPENAI_API_KEY` 提供（`local` 模式即使有金鑰也不使用）。

啟用 `auto`／`luna` 後，候選文字的摘要可能送往 core 預設的 OpenAI Decisions API 並產生費用。路由器的失敗嘗試成本不計入工作模型預算；fallback 的 `calls: 0` 表示本機規則本身沒有 API 呼叫，不能證明失敗的 adapter 沒有費用。本次驗證全程離線。

決策層會複核 adapter 的答案，不符即視為失敗（`auto` 降級並記錄原因，`luna` 直接失敗）：`kind` 不符、`source` 不合法、`confidence` 超出 0–1、候選外的模型／skill／chunk／記憶／segment、被改動的 chunk 或記憶文字、`applied: true` 或非 null 的 `memory`、疑似秘密出現在記憶結果文字、動到 pinned／system／最近段落的壓縮、低報本機估計的 token 數或壓縮總數不一致。

## 安全邊界

1. **記憶只建議。** `remember` 回傳 `action` 與 `applied`；決策層不建立、不更新、不刪除任何記憶，`applied` 恆為 `false`、`memory` 恆為 `null`。
2. **壓縮只建議。** `compress` 回傳 `actions` 與（壓縮時的）建議 `segments`；不寫回 `--input`、不改任何逐字稿。
3. **候選即邊界。** 只在呼叫端給的候選內挑選，不掃描工作目錄、不索引 repo、不讀記憶庫、不讀對話歷史。
4. **疑似秘密不儲存為記憶。** 觀測內容疑似金鑰／權杖（PEM、`sk-`、`ghp_`、`Bearer`、`password=` 等）時 `remember` 直接 `skip`，文字不進決策結果。
   疑似秘密不送給 adapter：`auto` 直接回本機 skip 與通用原因；`luna` 在呼叫前明確拒絕，不回退成本機結果。
5. **建議不等於授權。** push、merge、刪除、部署與模型執行仍走既有授權；`source: luna` 不會改變任何授權邊界。
6. **不操作服務。** 不啟動、不重啟、不連接 daemon。

## 排程器整合（`router.luna`）

`router` 可選擇性掛上決策層，作為既有成本路由之上的建議層：

```json
"router": {
  "models": [{ "id": "configured-model", "input_microusd_per_million": 1000, "output_microusd_per_million": 2000 }],
  "timeout_ms": 30000,
  "luna": { "mode": "auto", "command": ["C:/Program Files/nodejs/node.exe", "D:/CrewDesk/scripts/luna-core-bridge.mjs", "D:/luna-decision-core"], "timeout_ms": 5000 }
}
```

- `router.luna` 的型別與 `decision` 的設定相同；**與 `router.command` 互斥**，同時設定會驗證失敗。
- 傳給決策層的任務文字是 `task.prompt`；候選**只有設定檔中的模型**，因此不可能選到未設定的模型。
- 估價一律取自已設定的價格，決策層不影響帳務；`effort`、`source`、`fallback_reason` 會寫入任務狀態。
- `auto` 失敗時改用本機規則選出的模型繼續，並把原因寫入 `fallback_reason`；`luna` 失敗時整個任務失敗。
- agent command 支援 `{model}`、`{effort}`、`{prompt}`、`{task_id}`（整段比對，不經 shell；`{effort}` 無值時用 `medium`）；stdin 另提供完整任務 JSON，含 `effort`（有值時）。

## 驗證狀態

本文件描述 CLI 與輸入契約。實際測試證據見 [驗收報告](luna-acceptance.md)。

尚未執行的項目不作通過宣稱：**live Luna 呼叫未執行**（未使用真實金鑰、未產生費用），因此 `source: luna` 的線上行為未經驗證；`adapter_probed` 恆為 `false`，`status` 不證明 adapter 可用。
