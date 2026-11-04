# 三者「回數限制」對照：sigma vs Claude Code vs Codex

- 查證日期：2026-11-04
- 本機版本：sigma 0.26.1／Claude Code 2.1.318／codex-cli 0.166.0
- 資料來源：官方文件與 GitHub issue（見末節 URL）

---

## 一、先釐清：「回數限制」實為兩件不同的事

| 層次 | 意思 | 是否影響本機故障 |
|---|---|---|
| **A. 回合數上限**（turn limit） | 一次任務最多跑幾輪 agent loop（幾次工具呼叫） | 否。這是用量／成本護欄 |
| **B. 技能清單上限**（skill listing budget） | 系統提示能塞進幾個技能的「名稱＋描述」 | **是。這才是 `team-*` 載入不到的根因** |

先前診斷的 `MAX_PER_ROOT = 200` 屬 B 層，而且 sigma 的 B 層是**硬性截斷（技能直接不存在）**，另外兩家的 B 層是**軟性截斷（技能仍在，只是描述被砍或未列入初始清單）**。這個差別是關鍵。

---

## 二、A 層：回合數上限

### sigma

無固定上限。`--max-turns` 為 CLI 參數，預設依 harness（`default` 為 **200**），範圍 1–1000。另有 `[harness]`／專案設定可調，但專案層級**只能收緊、不能放大**（`max_turns` 只採使用者層級，見 `crates/cli/src/config.rs` 的 `merge_project`）。

### Claude Code 2.1.318

**預設無上限。**

> `--max-turns`：Limit the number of agentic turns (**print mode only**). **No limit by default.**
> — `code.claude.com/docs/en/cli-reference`

- 僅 `-p`／`--print`（非互動）模式有效；互動式 session 不適用。
- Agent SDK（Python／TypeScript）另有 `maxTurns` / `max_turns` 與 `maxBudgetUsd` / `max_budget_usd`，**兩者未設即無上限**。
- 觸頂時回傳 `error_max_turns`；streaming input 模式下每個排隊訊息會重新計數。

### Codex CLI 0.166.0

**設定檔中沒有回合數上限這個鍵。**

`developers.openai.com/codex/config-reference` 全表檢索 `max_turns` / `turn_limit` → **零命中**。所有 `max_*` 鍵為：

```
agents.max_concurrent_threads_per_session   agents.max_threads
background_terminal_max_timeout             goals.max_goal_token_budget
history.max_bytes                           project_doc_max_bytes
memories.max_rollout_age_days               skills.max_context_tokens
memories.max_rollouts_per_startup           memories.max_unused_days
memories.max_raw_memories_for_consolidation otel.tool_result.max_bytes
```

Codex 的護欄是 **context window + 用量額度**（5 小時／每週窗），不是回合數。

### A 層小結

| | 預設回合上限 | 可調 | 護欄形式 |
|---|---|---|---|
| sigma | 200（harness 預設） | `--max-turns` 1–1000 | 回合數 |
| Claude Code | **無** | `--max-turns`（僅 -p）、SDK `maxTurns` | 回合數／`maxBudgetUsd` |
| Codex CLI | **無此概念** | 無此鍵 | context window ＋ 額度窗 |

---

## 三、B 層：技能清單上限（本機故障所在）

### sigma —— 硬性截斷，每根目錄 200

```rust
pub const MAX_PER_ROOT: usize = 200;        // crates/core/src/skills/scan.rs
...
found.sort_by_key(|e| e.file_name());       // 字典序
if found.len() > MAX_PER_ROOT { found.truncate(MAX_PER_ROOT); }
```

**後果：第 201 名之後的技能根本不存在於 catalog，`skill` 工具連搜尋都搜不到。** 這正是 `team-*` 全滅的原因（`~/.agents/skills` 索引 350、`~/.claude/skills` 索引 218）。

### Claude Code 2.1.318 —— 軟性截斷，技能仍在

> The listing **always contains every skill name**, but if you have many skills, Claude Code **drops some descriptions** to fit the listing's character budget… The budget scales at **1% of the model's context window**. When the listing overflows, Claude Code drops descriptions starting with the skills you invoke least.
> — `code.claude.com/docs/en/skills`

- **所有技能名稱一律保留**，只砍描述。所以你仍可 `/team-orchestrate` 直接叫用，只是模型不一定會「自動想到」它。
- 預算：`skillListingBudgetFraction`（預設 `0.01`，可調如 `0.02`）或 `SLASH_COMMAND_TOOL_CHAR_BUDGET`（固定字元數）。
- 單筆描述上限 1,536 字元，可用 `skillListingMaxDescChars` 調整。
- 可用 `skillOverrides` 把低優先技能設為 `"name-only"`，保留名稱、不佔描述預算。
- 超預算時會寫 debug log 警告（`--debug` 可見）；`/doctor` 與 `/context` 可查實際佔用。

**與本機的關聯**：本機 `~/.claude/skills` 有 514 個技能、`~/.agents/skills` 496 個，遠超 1% 預算，因此**非常可能有大量描述被砍**——但技能本身**不會消失**。這與 sigma 的硬截斷是本質差異。

### Codex CLI 0.166.0 —— 軟性截斷，可個別停用

> In Codex, the initial list also includes each skill's file path. By default, this list uses at most **2% of the model's context window, or 8,000 characters** when the context window is unknown. If many skills are installed, Codex **shortens skill descriptions first**. For large skill sets, Codex **may omit some skills from the initial list and show a warning**.
> — `developers.openai.com/codex/skills`

可用設定（Codex 這方面比另外兩家完整）：

```toml
[skills]
max_context_tokens = 10000        # 預設 2% context window，上限 10000 tokens
include_instructions = true
bundled.enabled = true

[[skills.config]]                 # 可個別啟用／停用
name = "pua"
enabled = false
```

`skills.max_context_tokens` 上限 **10,000 tokens**（`developers.openai.com/codex/config-reference`）。

已知 issue [openai/codex#24299](https://github.com/openai/codex/issues/24299) 反映：v0.133.0 上 119 個技能、預算 5,440 字元，導致 103/119 描述被截斷。**注意該 issue 說「Codex 無 `[skills]` 設定、無法停用」已過時**——現行 0.166.0 文件已有 `skills.config` 與 `skills.max_context_tokens`。

### B 層對照

| | 上限 | 超限行為 | 技能是否消失 | 可否個別停用 |
|---|---|---|---|---|
| **sigma** | 每根目錄 **200 個** | 字典序**硬截斷** | **是（致命）** | 只能靠移動目錄 |
| **Claude Code** | **1% context window**（字元） | 砍描述，**名稱全留** | 否 | `skillOverrides` |
| **Codex CLI** | **2% context window**（上限 10k tokens） | 先砍描述，過量才略過 | 可能（有警告） | `skills.config` |

---

## 四、對本機的直接意涵

1. **sigma 是三者中最嚴格的**：唯一會讓技能「徹底不存在」的實作。`team-*` 10 個技能在此完全不可用。
2. **Claude Code 不會有此問題**：514 個技能的名稱都在，`/team-orchestrate` 可手動叫用；風險只是自動觸發變弱。
3. **Codex 介於兩者之間**：288 個技能、預算 2%（上限 10k tokens），描述會被壓縮，極端時可能略過部分技能並警告。
4. 因此 `team-orchestrate` 等入口在 Claude Code 與 Codex 下**仍可用**，只有在 sigma 下是壞的。

---

## 五、可行處置（依代價排序）

| 方案 | 動作 | 適用 |
|---|---|---|
| 1 | sigma：`[skills] dirs = ["…/agent-team-workflow/skills"]`（獨立根目錄，各享 200 配額） | 修 sigma 的 `team-*`（預測 273→283，零副作用，待授權） |
| 2 | Claude Code：`skillListingBudgetFraction: 0.02` 或 `SLASH_COMMAND_TOOL_CHAR_BUDGET` | 讓描述較完整，減少自動觸發誤判 |
| 3 | Claude Code：`skillOverrides` 把冷門技能設 `"name-only"` | 低成本釋放預算，只動設定 |
| 4 | Codex：`skills.max_context_tokens = 10000` ＋ `[[skills.config]] enabled=false` | 提高預算、停用不用的技能 |
| 5 | 三家共通：減少技能總量（目前 3 個根目錄共 623 個不重複名稱） | 治本；需主人決定留哪些 |

---

## 六、來源

- Claude Code `--max-turns`（print mode only、預設無上限）
  https://code.claude.com/docs/en/cli-reference
- Claude Code 技能清單預算（1% context window、名稱全留、只砍描述）
  https://code.claude.com/docs/en/skills
- Claude Code 設定鍵 `skillListingBudgetFraction` / `skillListingMaxDescChars` / `skillOverrides`
  https://code.claude.com/docs/en/settings-reference
- Claude Code Agent SDK `maxTurns` / `maxBudgetUsd`（未設即無上限）
  https://code.claude.com/docs/en/agent-sdk/configuration
- Claude Code 非互動模式（`-p`、`--bare`）
  https://code.claude.com/docs/en/headless
- Codex 技能（2% context window／8,000 字元、先砍描述、可能略過）
  https://developers.openai.com/codex/skills
- Codex 設定參考（`skills.max_context_tokens` 上限 10000、`skills.config`、無 `max_turns`）
  https://developers.openai.com/codex/config-reference
- Codex issue #24299（描述截斷實測；其「無 [skills] 設定」之說已被 0.166.0 取代）
  https://github.com/openai/codex/issues/24299
- sigma 掃描常數 `MAX_PER_ROOT = 200` 與字典序截斷（本機原始碼）
  `D:/sigma/sigma/crates/core/src/skills/scan.rs`（commit 6bec47a）

---

## 七、未驗證

- 未在 Claude Code 與 Codex 實機以 `/team-orchestrate`、`$team-orchestrate` 逐一叫用確認 10 個 `team-*` 技能可載入（僅依官方文件與檔案存在性推論）。
- 未實測 Codex 在本機 288 個技能下實際略過幾個（需開 `--debug` 或查 log 才能取得 `omitted_skills` 實測值）。
- 未測 Claude Code 在本機 514 個技能下實際有多少描述被砍（需 `/doctor` 或 `/context` 實測）。
- sigma 的 200 上限為**實測反證**（catalog 273、32 點探測全中），可信度高；另兩家的行為僅依官方文件，未實機驗證。