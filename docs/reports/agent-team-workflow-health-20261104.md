# Agent Team Workflow 本機健康檢查報告

- 檢查日期：2026-11-04（Asia/Taipei）
- 檢查者：主代理（sigma 0.26.1，`D:\sigma\bin-6bec47a\sigma.exe`）
- 工作目錄：`D:\CrewDesk-compat-server`
- 授權範圍：唯讀檢查、套件自帶測試、`skill` 載入探測、修復本機技能目錄殘留連結
- 未執行：任何 git 寫入、任何 commit／push、任何 crew/crewdesk 連線或啟動

---

## 一、結論摘要

| 面向 | 狀態 | 說明 |
|---|---|---|
| `agent-team-workflow` 套件本體 | **PASS** | v1.0.0；294 檔校驗碼全通過；82 項自帶測試全通過 |
| `agent-team-workflow-verification-update` 套件本體 | **PASS** | v1.1.0；95 檔校驗碼通過；66 項測試通過（3 項平台 skip） |
| 82 個 `team-*` 角色（agents） | **PASS** | `.claude/agents` 83 檔、`.codex/agents` 242 檔 TOML 全部語法正確、frontmatter 齊備 |
| `catalog` 內建角色（sigma） | **PASS** | 182 項內建（82 `team:` + 100 `av:`）；`team:independent_reviewer` 等實際可派工 |
| 8 個 `atw-*` 驗證技能 | **PASS** | 8/8 實測可按名稱載入 |
| 10 個 `team-*` 技能 | **FAIL** | **0/10 可按名稱載入**（根因見第三節） |
| `team-verification-agent` 角色 | **FAIL** | 存在於 `.claude/agents`，但不在 sigma `catalog` 中，`task` 無法派工 |
| 驗證流程外部工具 | **PARTIAL** | 核心鏈完備；Java／靜態掃描／形式驗證／效能比較工具缺 |
| Python 3.14 site-packages | **FAIL（本機既有）** | 15 個套件為空殼目錄，`pytest` 在 3.14 不可用 |

**一句話**：套件檔案與角色定義都正常，但 **`team-*` 這 10 個技能目前完全載入不到**，導致 `AGENTS.md` 與全域指令裡「用 `/team-orchestrate` 走團隊流程」的入口是壞的。修法有兩條，皆為低成本（第四節）。

---

## 二、套件完整性實測

### 2.1 agent-team-workflow 1.0.0

```
python scripts/verify_checksums.py  -> {"status":"PASS","files_checked":294,"changed_or_missing":[]}
python scripts/validate_pack.py     -> {"status":"PASS","departments":18,"roles":64,"native_agents":82,
                                        "skills":10,"profiles":{"lean":11,"product":26,"full":82},
                                        "json_files":24,"errors":[]}
python scripts/unittest_gate.py --start-dir tests -> Ran 82 tests, OK
```

- `config/registry.json`：18 部門、64 職位；`agents/roles/*.agent.md` 64 檔與 registry **零缺漏、零多餘**。
- `scripts/teamctl.py` 可正常啟動（`list-agents` 回傳 18 部門 JSON；`status` 回傳 `[]`）。

### 2.2 agent-team-workflow-verification-update 1.1.0

```
python tools/verify_checksums.py   -> {"status":"PASS","checked":95,"errors":[]}
python tools/validate_package.py   -> {"status":"PASS","python":9,"json":15,"toml":1,
                                       "local_links":43,"skills":8,"errors":[]}
python tests/test_verification.py  -> Ran 66 tests, OK (skipped=3)
python tools/verify.py doctor      -> 工具探測正常（見第五節）
python tools/verify.py plan  ...   -> 正確選出 atw 技能組合
python tools/verify.py run   ...   -> 實跑成功，產出 evidence.json / REPORT.md / 原始 log
python tools/verify.py gate  ...   -> {"status":"PASS","errors":[]}
```

`verify.py run` 以真實 `cargo --version` 與 `cargo fmt --all -- --check` 作 smoke，`freshness: STABLE`，`gate` 一致通過。**CLI runner 端到端可用。**

### 2.3 全域安裝面

| 項目 | 數量 | 結果 |
|---|---|---|
| `~/.claude/agents/team-*.md` | 83（64 職位 + 18 部門 + `team-verification-agent`） | frontmatter `name`/`description` 全數齊備 |
| `~/.codex/agents/team_*.toml` | 242 檔（含 av-team-workflow） | `tomllib` 解析全部成功，`name`/`description`/`developer_instructions` 齊備 |
| `~/.claude/skills/team-*` | 11（含社群 `team-builder`） | `SKILL.md` 齊備、frontmatter 合法 |
| `~/.claude/skills/atw-*` | 8（junction → `~/.agents/skills/`） | 全部可解析 |
| `~/.codex/skills/team-*`、`atw-*` | 10 + 8 | 齊備 |
| 全域指令區塊 | `.claude/CLAUDE.md`、`.codex/AGENTS.md` | `agent-team-workflow:global` 與 `atw-verification:global` 兩段皆存在 |

**注意**：`agent-team-workflow` **沒有**登記在 `~/.claude/plugins/installed_plugins.json`（14 筆中無此項）。這不是故障——它是「檔案式安裝 + 全域指令區塊」而非 plugin 掛載，與 `plugin.json` 的 `extensions` 宣告方式一致。但這也意味著它的可用性完全依賴 `skills/` 與 `agents/` 目錄被宿主掃到，而這正是第三節的問題所在。

---

## 三、根因：`team-*` 技能為何 0/10 載入

### 3.1 觀測事實

`skill` 工具可按名稱載入的：

```
atw-verification-router / atw-evidence-report / atw-verify-{build-test,static,security,performance,gui,formal}   8/8 OK
```

**無法**載入的：

```
team-orchestrate, team-plan, team-work, team-review, team-ci, team-fix,
team-pr, team-release, team-incident, team-improve                              0/10 FAIL
```

錯誤訊息一致為：`沒有名為 team-orchestrate 的技能。…（共 273 個）`

### 3.2 機制

sigma 0.26.1 的技能掃描（`crates/core/src/skills/scan.rs`）：

```rust
pub const MAX_PER_ROOT: usize = 200;   // 每個根目錄最多收錄 200 個
...
found.sort_by_key(|e| e.file_name());  // 依目錄名稱排序
...
if found.len() > MAX_PER_ROOT { found.truncate(MAX_PER_ROOT); }
```

排序是**字典序**，`team-*` 落在 `t` 段，位置如下：

| 根目錄 | 合格技能數 | `team-*` 起始索引 | 結果 |
|---|---|---|---|
| `~/.agents/skills` | 420 | `team-builder` = 350 | 全部截斷 |
| `~/.claude/skills` | 252 | `team-builder` = 218 | 全部截斷 |
| `~/.codex/skills` | 288 | `team-ci` = ~279 | 全部截斷（且預設不啟用） |

`atw-*` 在 `a` 段（`~/.agents/skills` 索引 27–39），所以安然過關 —— 這解釋了為何驗證技能正常而團隊技能全滅。

### 3.3 對照驗證（32 項預測全中）

以「兩根目錄各截 200、依序去重、frontmatter 合法才收錄」重建模型：

- 預測 catalog 大小 **273** ＝ 實測錯誤訊息中的 **273**。
- 32 個探測點（15 IN + 17 OUT）**全部吻合**，`mismatches: 0`。

含 `team-*` 者：

```
team-* present: []                    ← 模型預測與實測一致
atw-* present:  ['atw-evidence-report', 'atw-verification-router', 'atw-verify-build-test',
                 'atw-verify-formal', 'atw-verify-gui', 'atw-verify-performance',
                 'atw-verify-security', 'atw-verify-static']
```

**根因確認：不是檔案缺失、不是 frontmatter 錯誤、不是權限問題，而是 `MAX_PER_ROOT = 200` 的字典序截斷把 `team-*` 排除在外。**

### 3.4 連帶影響

1. `/team-orchestrate`、`/team-plan` 等 slash 入口全部無法運作。
2. `AGENTS.md` 與 `CLAUDE.md` 中「需團隊流程時用 `/team-orchestrate`」的指示實際上是死路。
3. `team-verification-agent`（`.claude/agents/team-verification-agent.md`）同樣不在 catalog，`task` 無法以它派工；應改用 `team:independent_reviewer`。
4. 82 個 `team-*` **角色**本身正常（以 `catalog agent team:rust_engineer` 抽驗通過），團隊流程的「角色」與「技能」兩層目前只剩角色層可用。

---

## 四、修法（兩案，皆已驗證預測值）

### 方案 A（建議，改 3 行、零風險、不需動套件）

在 `~/.sigma/config.toml` 的 `[skills]` 加入套件技能目錄，使其成為**獨立根目錄**，各自享有 200 配額：

```toml
[skills]
dirs = ["C:/Users/eda/.claude/agent-integrations/agent-team-workflow/skills"]
```

**實測預測**：catalog 273 → **283**（+10），`team-*` **10/10** 全部出現，`atw-*` 8 個不受影響，**無任何既有技能被擠掉**（`removed: []`）。

理由：`dirs` 是 `~/.sigma/config.toml` 的使用者層級設定，`roots()` 會為它建立獨立 `Root`，`scan_root` 對每個根目錄各自套用 200 上限，因此不會與其他目錄競爭配額。這是最小、最乾淨、且不動上游程式碼的解法。

### 方案 B（僅在同時需要 codex 段 143 個技能時）

```toml
[skills]
codex_compat = true
```

**實測預測**：catalog 273 → **416**（+143），其中含 `team-*` 10 個，另補回 `playwright`、`skill-creator`、`screenshot`、`rust-slint-*`、`desktop-ui-design`、`winui-app` 等 133 個。但 `~/.agents`／`~/.claude` 仍各被截在 200，`team-*` 只是「剛好」透過 codex 段進來，屬副作用而非正解。**建議不要單獨用 B 解 team-* 問題。**

### 兩案共同限制（未解）

`MAX_PER_ROOT = 200` 仍會遮掉各根目錄第 201 名之後的技能：

| 根目錄 | 合格數 | 被截斷 |
|---|---|---|
| `~/.agents/skills` | 420 | 220 |
| `~/.claude/skills` | 252 | 52 |
| `~/.codex/skills` | 288 | 88 |

已知被遮且值得注意者：`x-api`、`verification-loop`、`tdd-workflow`、`skill-library`、`voice-ai-engine-development`、`suno-song-creator`、`xlsx`。若要根治，需調整上游常數或改採分組目錄（`<root>/<group>/<name>/SKILL.md` 支援深度 2，但配額仍是每根目錄 200）。

**上述修改屬使用者層級設定變更，依授權邊界未自行執行，待主人裁示。**

---

## 五、驗證工具安裝狀態

### 5.1 已安裝（核心鏈完備）

| 工具 | 路徑 | 版本 |
|---|---|---|
| git | `C:\Program Files\Git\cmd\git` | 2.52.0.windows.1 |
| cargo / rustc | `C:\Users\eda\.cargo\bin\` | 1.96.1（符合 `rust-toolchain.toml`） |
| rustup toolchains | — | `1.96.1` active；另有 1.90/1.94.1/1.95.0/stable/nightly |
| rust components | — | `rustfmt`、`clippy`、`rust-std`、`cargo`、`rustc` 皆在 |
| python | `C:\Python314\python` | 3.14.7 |
| python (3.12) | `…\Python312\python.exe` | 3.12.0 |
| pytest | `…\Python312\Scripts\pytest.EXE` | 9.0.2（**僅 3.12**） |
| node / npm / npx | `C:\Program Files\nodejs\` | v24.20.0 / 11.17.0 |
| gh | `C:\Program Files\GitHub CLI\gh` | 2.88.1（已登入 `stevenke1981`） |
| cargo-audit | `C:\Users\eda\.cargo\bin\` | 0.22.1 |
| cargo-llvm-cov | `C:\Users\eda\.cargo\bin\` | 0.8.7 |
| jq / rg / make / cmake / ninja / bun / pnpm | 各自 PATH | 可用 |
| agent-browser / claude / codex / gemini | npm global / `.local\bin` | 可用 |

### 5.2 未安裝（依用途分級）

| 缺口 | 影響 | 是否為本專案阻塞 |
|---|---|---|
| `java` / `mvn` / `gradle` | 無法驗證 JVM 專案 | 否（本專案為 Rust） |
| `semgrep` / `trivy` | 無 SAST／容器／依賴掃描；`cargo-audit` 可部分替代 Rust 依賴面 | 否（可用 cargo-audit） |
| `z3` / `cbmc` / `kani` / `cargo-kani` | **無形式驗證能力**；`atw-verify-formal` 只能標 NOT_RUN | 否（本專案無形式驗證宣告） |
| `k6` / `hyperfine` / `criterion` | 無效能基準比較工具；無法設 regression gate | 否 |
| `cargo-nextest` / `cargo-tarpaulin` / `cargo-deny` | 用 `cargo test`、`cargo llvm-cov` 可替代 | 否 |
| `docker` / `podman` | 無隔離執行環境；`SECURITY-AND-LIMITS.md` 要求的容器隔離不可用 | **是（安全面）** |
| `shellcheck` / `actionlint` | 無法 lint shell／GitHub Actions | 輕微 |
| `playwright`（CLI／npx 快取） | `npx --no-install playwright --version` → `missing packages` | **是（GUI 驗證）** |
| `pandoc` / `pdftoppm` / `soffice` | `docx` 技能的轉檔路徑不可用 | 否 |

**GUI 驗證特別說明**：本專案 UI 為 `eframe 0.33.3`（native desktop），依 `atw-verify-gui` 規範「native desktop 應用須用原生 harness 或真實目標 OS 觀測，不可把 Playwright 當通用 Slint/JavaFX/Swing 控制器」。因此 Playwright 缺失**不阻塞**本專案的 GUI 驗收，但需以真實 Windows 視窗觀測或截圖佐證。

---

## 六、發現的本機既有故障（與本次任務無關，但影響驗證可信度）

### 6.1 Python 3.14 site-packages 有 15 個空殼套件

`C:\Users\eda\AppData\Roaming\Python\Python314\site-packages` 下：

```
_pytest  functorch  iniconfig  jinja2  markupsafe  networkx  pip
pluggy   pytest     regex      safetensors  torch  torchgen
transformers  yt_dlp
```

這些目錄**存在但遞迴 0 個檔案**（僅剩空子目錄骨架），`*.dist-info` 同樣只剩 `licenses/`。實測：

```
python -c "import pytest"        -> 成功（namespace package），但 python -m pytest 失敗：
                                    No module named pytest.__main__
python -c "import jinja2"        -> 成功，但 hasattr(jinja2,'Template') == False
python -c "import torch"         -> 成功，但 len(dir(torch)) == 7，無 Tensor
```

**這是危險的假陽性**：`import` 會成功，任何「先 import 再判斷」的檢查都會誤判為已安裝。實際功能全不可用。

影響：Python 3.14 上跑 pytest 必須改用 `C:\Users\eda\AppData\Local\Programs\Python\Python312\python.exe`（3.12，pytest 9.0.2 正常）。

### 6.2 `npm` 需經 `cmd /c` 才能執行

直接呼叫 `npm --version` → `os error 193: %1 不是有效的 Win32 應用程式`；`cmd /c "npm --version"` → `11.17.0` 正常。任何寫死 `npm` 的腳本在 brush 下會失敗。

### 6.3 npm 中的無關錯誤訊息

多個 bash 呼叫出現前置的 `錯誤：`（如 `錯誤：83`、`錯誤：== ~/.claude/agents ==`），係 npm 對非 npm 指令的雜訊輸出，非實際命令失敗——已逐項以 exit code 與實際輸出交叉確認。

---

## 七、已执行的修復

清理上一輪 PUA 移除遺留的 12 個斷鏈（皆為指向已刪除 `~/.codex/pua/` 的 junction，`lexists=True`／`exists=False`）：

```
~/.agents/skills/: mama p7 p9 p10 pro pua pua-en pua-ja pua-loop shot yes   (11 個)
~/.codex/skills/:  codex-app-icon-generator                                 (1 個)
```

全部以 `cmd /c rmdir`（**非遞迴**）移除，因目標已不存在故無資料風險。複查：

```
C:\Users\eda\.claude\skills: entries=519 dangling=0
C:\Users\eda\.agents\skills: entries=511 dangling=0
C:\Users\eda\.codex\skills:  entries=293 dangling=0
C:\Users\eda\.claude\agents: entries=142 dangling=0
C:\Users\eda\.codex\agents:  entries=242 dangling=0
```

**本次檢查未修改**：`~/.sigma/config.toml`、任何套件檔案、任何專案檔案、任何 git 狀態。`D:\CrewDesk-compat-server` 仍只有既有的 `M src/server/desktop.rs`，加上本次新增的 `docs/reports/` 與暫存 `.tmpcheck/`。

---

## 八、建議行動（依優先序）

| # | 行動 | 影響 | 需主人裁示 |
|---|---|---|---|
| 1 | 於 `~/.sigma/config.toml` 加 `[skills] dirs = ["…/agent-team-workflow/skills"]`（方案 A） | `team-*` 10/10 恢復；catalog 273→283；零副作用 | **是**（改使用者設定） |
| 2 | 驗證流程改用 `team:independent_reviewer` 而非 `team-verification-agent` | 派工可用；作者不得自審仍成立 | 否（即可行） |
| 3 | Python 驗證固定用 3.12；勿信 3.14 的 `import` 成功 | 避免假陽性 PASS | 否 |
| 4 | 腳本中 `npm` 一律走 `cmd /c "npm …"` | 避免 os error 193 | 否 |
| 5 | 如需 SAST／形式驗證／效能 gate，另裝 `semgrep`／`kani`／`hyperfine` | 補齊 `atw-verify-*` 能力 | **是**（安裝新工具需授權） |
| 6 | 重建 Python 3.14 的 15 個空殼套件（`pip install --force-reinstall`） | 修復本機環境 | **是**（動用磁碟與網路） |

---

## 九、證據路徑

| 項目 | 路徑 |
|---|---|
| 套件 | `C:/Users/eda/.claude/agent-integrations/agent-team-workflow/`（1.0.0） |
| 驗證 kit | `C:/Users/eda/.claude/agent-integrations/agent-team-workflow-verification-update/`（1.1.0） |
| Codex 側 kit | `C:/Users/eda/.codex/agent-integrations/…`（兩者皆在同位置鏡像） |
| 本次 verify run 產物 | `D:/CrewDesk-compat-server/.tmpcheck/v/out/`（evidence.json、REPORT.md、raw logs）、`.tmpcheck/v/out2/` |
| sigma 執行檔 | `D:/sigma/bin-6bec47a/sigma.exe`（0.26.1） |
| sigma 掃描原始碼 | 同 repo `crates/core/src/skills/scan.rs`、`crates/core/src/skills/tool.rs`、`crates/cli/src/config.rs` |

---

## 十、未驗證與限制

- **未**在實際 Codex／Claude Code 宿主中啟動 `team-*` 角色驗證模型是否正確載入角色全文（僅驗證檔案存在、frontmatter 合法、sigma `catalog` 可解析）。依套件 `LOCAL-CHANGES.md` 自身聲明：「Global file installation does not attest to live model execution」。
- **未**執行遠端 CI。本專案 `.github/workflows/ci.yml` 僅 `workflow_dispatch` 且需 `allow_hosted_minutes=true` 與私有 repo，未觸發。
- **未**執行真實 GUI 觀測（無 native harness 腳本、Playwright 缺失）。
- 方案 A／B 的 catalog 變化為**模型計算 + 32 點抽驗**，非修改後重跑 `skill` 工具實測（未取得改設定授權）。
- sigma 版本為 `D:/sigma/bin-6bec47a/sigma.exe` 0.26.1，與 `D:/sigma/sigma` 原始碼 HEAD（0.23.0）不同；掃描邏輯以 `work/team-resume-review` 與 commit `6bec47a` 的 `MAX_PER_ROOT = 200` 為依據，並以實測 catalog 大小 273 反證吻合。