# Sigma 原生子代理證據 — CONTROLLER-MODELS-20261107

本檔記錄 P1 Sigma（本工作階段）**實際呼叫自身 `task`／`workflow` 工具**所產生的子代理結果。
輸出由子程序回傳，非父代理改寫；每一段都附原始 tool call 參數。

## 機制

Sigma 的 `task`（單一任務）與 `workflow`（多任務、可控平行）由 `workflow` plugin 註冊
（`crates/cli/src/workflow.rs`）。每個任務啟動一個**全新的受限 sigma 子程序**：

```
sigma --restricted --output-format json --report off --max-turns N --cwd <cwd> -p -
```

- `permission: read_only` → 子程序加 `--read-only`。
- 不繼承父對話、不自動核准、不帶 `--allow-outside-cwd`；`CEILING` 只能收窄不能放寬。
- provider／model／account 自父程序沿用，未切換。

---

## 呼叫 1（單一任務，失敗，保留以防失真）

```json
{"id":"controller-probe","role":"research","permission":"read_only",
 "agent":"default",
 "prompt":"Read Cargo.toml and docs/principles.md in D:/CrewDesk. Report the package name and one principle. Do not modify files.",
 "max_turns":5,"timeout_secs":120,"require_output":["Cargo.toml"]}
```

回傳：

```
錯誤：[
  {
    "id": "controller-probe",
    "status": "failed",
    "attempts": 1,
    "output": "找不到 Catalog 項目：default"
  }
]
```

原因：`agent` 指向 `.sigma/agents/<agent>.md`，`default` 不是 catalog 項目。此欄為選填，
故移除後重試。已記為 Sigma 可用性缺陷（見 sigma-handoff.md 第 3 節）。

---

## 呼叫 2（單一任務，通過）

```json
{"id":"controller-probe","role":"research","permission":"read_only",
 "prompt":"Read Cargo.toml and docs/principles.md in D:/CrewDesk. Report the package name and one principle. Do not modify files.",
 "max_turns":5,"timeout_secs":120,"require_output":["Cargo.toml"]}
```

回傳摘錄（單元素陣列，省略一行中文翻譯；完整原始回傳見 `sigma-subagent-receipts.json`）：

```json
[
  {
    "id": "controller-probe",
    "status": "passed",
    "attempts": 1,
    "output": "## 研究報告：CrewDesk 套件名與原則\n\n**Cargo.toml（`D:\\CrewDesk\\Cargo.toml`）**\n\n- **套件名：`crew`**（version 0.6.0，edition 2024，license MIT）\n- workspace root，成員含 `crates/crewdesk-sessions`；`default-run = \"crewdesk-cli\"`\n- 三個 binary：`crewdesk`（`src/desktop_main.rs`，需 `desktop` feature）、`crewdesk-cli`（`src/main.rs`）、`crew`（`src/legacy_guard.rs`）\n- 預設 feature `desktop`（啟用 `slint` / `slint-build`）；另以 `[patch.crates-io]` 將 `vt100` 指向 `vendor/vt100`\n\n**docs/principles.md 擇一原則（第 5 條）**\n\n> Automate low-risk operations smoothly. Require appropriate human authorization for high-impact or irreversible actions. Never silently bypass permissions.\n\n另記其驗收定義：三項輕量驗收 Human／Agent／Control，且「required authorization and safety cannot be traded away for a higher score」。\n\n**備註**：本次為唯讀模式，未修改任何檔案；亦未依全域規約落盤 `result_*.md`（寫檔受限），內容逕以本回覆呈交。未執行測試或建置，故無驗證數據。"
  }
]
```

---

## 呼叫 3（`workflow`，`max_parallel: 2`，並行測試）

Tool call 參數（逐字）：

```json
{
  "max_parallel": 2,
  "tasks": [
    {
      "id": "probe-cargo-toml",
      "role": "research",
      "permission": "read_only",
      "max_turns": 4,
      "timeout_secs": 60,
      "prompt": "Read D:/CrewDesk/Cargo.toml. Report the workspace package name, the edition, and every [[bin]] name with its path. Do not modify any file. List the exact absolute path you read."
    },
    {
      "id": "probe-principles",
      "role": "research",
      "permission": "read_only",
      "max_turns": 4,
      "timeout_secs": 60,
      "prompt": "Read D:/CrewDesk/docs/principles.md. Report the number of numbered principles and quote principle 2 verbatim. Do not modify any file. List the exact absolute path you read."
    }
  ]
}
```

未填 `agent`（避免呼叫 1 的 catalog 錯誤），兩者皆 `research` / `read_only`，
`max_turns: 4`、`timeout_secs: 60`，`max_parallel: 2` 允許同時執行。

回傳（逐字，完整二元素陣列）：

```json
[
  {
    "id": "probe-cargo-toml",
    "status": "passed",
    "attempts": 1,
    "output": "## 讀取結果\n\n**Exact absolute path read:** `D:\\CrewDesk\\Cargo.toml`\n\n### Workspace package name\n- **`crew`** (`[package] name = \"crew\"`, version `0.6.0`)\n- Workspace 另含成員：`crates/crewdesk-sessions`；`default-members = [\".\", \"crates/crewdesk-sessions\"]`，resolver `\"2\"`；`default-run = \"crewdesk-cli\"`\n\n### Edition\n- **`edition = \"2024\"`**\n\n### Every `[[bin]]`\n\n| # | name | path | 備註 |\n|---|------|------|------|\n| 1 | `crewdesk` | `src/desktop_main.rs` | `required-features = [\"desktop\"]` |\n| 2 | `crewdesk-cli` | `src/main.rs` | 預設執行（default-run） |\n| 3 | `crew` | `src/legacy_guard.rs` | — |\n\n共 3 個 `[[bin]]`，路徑均相對於套件根 `D:\\CrewDesk\\`（即 `D:\\CrewDesk\\src\\desktop_main.rs`、`D:\\CrewDesk\\src\\main.rs`、`D:\\CrewDesk\\src\\legacy_guard.rs`）。\n\n### 附帶觀察（未修改任何檔案）\n- `[patch.crates-io] vt100 = { path = \"vendor/vt100\" }` — 本地 vendor 覆寫，建置需該目錄存在。\n- `default = [\"desktop\"]`，故 `crewdesk` bin 預設會被建置；`slint`/`slint-build` 皆為 optional。\n- 未執行建置或測試；本任務僅為唯讀查閱。\n\n註：本次工作階段為唯讀模式（不得寫檔），故未依全域規約另存 `result_*.md` 報告檔；內容已完整呈現於此回覆。"
  },
  {
    "id": "probe-principles",
    "status": "passed",
    "attempts": 1,
    "output": "## 研究結果\n\n**所讀取之絕對路徑（原文照錄）**：`D:/CrewDesk/docs/principles.md`\n\n**編號原則之數目**：6 條（第 1–6 條，位於「CrewDesk Principles」正文；另有「Lightweight acceptance」三項檢查與「Optional mathematical decision aid」一節，此二者不屬編號原則）。\n\n**原則 2 逐字引文**：\n\n> 2. Design the simplest natural human workflow. A GUI is not mandatory; use GUI, CLI, voice, or other interaction styles according to real users.\n\n**附記（據實）**：\n- 本次僅執行一次 `read`，未修改任何檔案，符合任務「唯讀」要求。\n- 全域規約要求將報告存為 `result_YYYYMMDD_HHMMSS.md`，然本工作階段為唯讀模式且任務明令不得修改檔案，故未寫檔；如需存檔，請切換至可寫工作階段後告知，主人一聲即可。"
  }
]
```

### 父代理獨立核對（證明子代理讀了真檔而非複述提示）

```
$ python3 -c "... Cargo.toml ..."
package name: crew
edition: 2024
bins: ['crewdesk', 'crewdesk-cli', 'crew']
=== principles ===
numbered principles: ['1', '2', '3', '4', '5', '6']
['2. Design the simplest natural human workflow. A GUI is not mandatory; use GUI, CLI, voice, or other interaction styles according to real users.']
```

兩份輸出與檔案實況逐項相符（套件名、edition、三個 bin 名稱與路徑、編號原則數 6、
原則 2 全文），可確認輸出內容與檔案一致。原始父工作階段的 tool call / tool result 證明委派實際發生；僅憑相符內容不能證明子程序呼叫過 read 工具。本證據未包含子程序的逐工具追蹤。

---

## 邊界聲明

- provider／model／account 未切換；未使用 OpenRouter、未新增付費路由、未使用未核准模型。
- 兩次成功呼叫皆為 `read_only`（子程序 `--read-only`），未修改任何檔案。
- 未 commit、未 push、未安裝、未重啟任何服務。
- 三個呼叫都只有一次嘗試（`attempts: 1`），沒有隱藏重試。若 `task`／`workflow` 未真正
  執行，工具會回報 `failed` 或錯誤，而不是以上 `passed` 結果。
