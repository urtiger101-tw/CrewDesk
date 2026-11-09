# W0 profile 與 machine 契約交接

## 任務與計畫

- task_id / revision：`r11-hub-titlebar-W0-contracts` / 1。
- actor_instance / receiver：`/root/w0_contracts` / `/root`。
- base_sha / head_sha：`e9def560c43eac0738d21d6de1911dd59b4e9f2f`；共用工作樹有既存變更，本次未提交。
- write_scopes：`src/profile.rs`、`src/profile/cli.rs`、`src/remote/store.rs`（僅 W0 型別、欄位與測試）、本報告。
- acceptance：規格 §5.1-3 的 profile 型別與 stub 簽章，以及 §5.1-6 的 machine 型別／serde 相容測試。
- dependencies：主代理負責 module／CLI／API 接線，以及 `src/remote.rs` 的 `Machine` 建構點機械更新。
- budget：限定此 W0 slice；不執行外部／付費模型，不改成本或模型，不啟動 daemon／GUI／LAN listener。
- 計畫：建立明確失敗的 profile stub；加入 machine 型別與缺欄位預設值；補純 serde 迴歸；先交付來源，再由主代理協調 Cargo 驗證與獨立審查。

## 變更與契約

`src/profile.rs` 新增：

- `AgentProfile { name, command, args, env, cwd, description }`；`name`／`command` 必填，其餘 serde default。
- `Source::{Config, Managed}`、`Loaded { profile, source }`、`Resolved { env, command, cwd, profile }`、`ShellKind::{PowerShell, Posix}`。
- `AgentProfile::validate(&self) -> Result<(), ApiError>`。
- `validate_all(&[AgentProfile]) -> Result<(), ApiError>`。
- `load_all(&Config) -> Result<Vec<Loaded>, ApiError>`。
- `resolve(&State, &str, BTreeMap<String, String>, Option<&str>, Option<String>) -> Result<Resolved, ApiError>`。
- `summaries(&State) -> Result<serde_json::Value, ApiError>`。

以上函式均回 `ApiError`、code 為 `not_implemented`，不假裝已完成 E 的驗證／載入／解析功能。`command_line` 行為留給 E。

`src/profile/cli.rs` 提供 `run(&[String]) -> anyhow::Result<i32>`，明確回尚未實作錯誤。

`src/remote/store.rs` 新增 `MachineKind::{Ssh, Lan}`（預設 Ssh、snake_case）、`LanEndpoint { host, port, hub_id }`（拒絕未知欄位），以及 `Machine.kind`／`Machine.lan`。舊 JSON 缺少兩欄時分別成 Ssh／None；None 的 lan 不序列化。既有 `validate`、版本規則及 CRUD 均未修改。

新增三個測試：

1. `legacy_catalog_defaults_to_ssh_without_lan_endpoint`：以實際舊版 v1 JSON 反序列化並執行既有 catalog 驗證，核對 Ssh／None。
2. `lan_machine_serde_round_trip_preserves_endpoint`：LAN machine JSON 往返保留 kind／endpoint。
3. `machine_contract_rejects_unknown_kind_and_endpoint_fields`：拒絕未知 kind 與 endpoint 內的非契約欄位。

## 驗證紀錄

平台：Windows，cwd=`D:/crewdesk`；指定 `CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex`。

| 狀態 | 指令 | exit code | 實際輸出 |
| --- | --- | --- | --- |
| PASS | `rustfmt +1.96.1 --check --edition 2024 src/profile.rs src/profile/cli.rs src/remote/store.rs` | 0 | 無輸出 |
| PASS | `git diff --check -- src/profile.rs src/profile/cli.rs src/remote/store.rs` | 0 | 僅 Git LF→CRLF 提示，無 whitespace error |
| NOT_RUN | `cargo +1.96.1 test --locked --lib remote::store::tests::` | — | 遵照主代理要求，先回報 source ready，再協調 Cargo 時段 |
| NOT_RUN | `cargo +1.96.1 fmt --all --check` | — | 由主代理對合併中的 W0 樹執行 |
| NOT_RUN | `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | — | 由主代理對合併中的 W0 樹執行 |
| NOT_RUN | 獨立審查 | — | 由未撰寫此 slice 的代理執行；本作者未自審批准 |
| NOT_RUN | Linux／aarch64、GUI／真實 profile／LAN 驗收、hosted CI | — | 超出本 W0 slice，未據此宣稱通過 |

可重現來源雜湊（SHA256）：

| 路徑 | SHA256 |
| --- | --- |
| `src/profile.rs` | `D8AF650E152471818F1A7643EF9119E3806D9281A1D41AAC2C7FC9BDEA5D6C26` |
| `src/profile/cli.rs` | `0FB6602051F1CED34ED52D333BDDA7069BD113739FEFBBD6DF4D047C38BE7195` |
| `src/remote/store.rs` | `CBE81C3FD949DEAC2190663C83F1FC7AD19AA6F913CE115D2D3EC771FEEB4CF2` |

## 待整合與限制

- 主代理補 `src/remote.rs` 的既有 `Machine` 建構點：`kind: store::MachineKind::Ssh, lan: None`（該檔不在本 slice 所有權）。
- D 尚須實作 LAN 欄位驗證、catalog 1／2 版本政策、CRUD；目前 LAN machine 只可 serde，既有 SSH 驗證會拒絕空 binary。
- E 尚須實作 profile 行為，之後才可將 profile 驗證接入 config 載入；目前驗證 stub 對所有輸入明確回錯誤。
- 規格 §3.1 指定 `kind` 使用 `#[serde(default)]`，因此即使純 SSH／v1 檔案也會寫出 `kind: "ssh"`。舊 binary 的 `Machine` 為 `deny_unknown_fields`，會拒絕這種新寫出的 v1；向前載入相容已涵蓋，降級相容政策仍需 D／主代理確認。
- 人／代理實際工作流程：NOT_RUN（此 slice 只交付契約）；控制邊界：未使用 git mutation、restart、外部寫入或付費模型。下一位 owner：主代理接線與排程測試，再交獨立 reviewer。

```text
Agent Role: Implementer / Rust Systems Engineer (W0 bounded contracts)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md
Assigned Task: W0 §5.1 items 3 and 6 contracts only; task_id=r11-hub-titlebar-W0-contracts
Files Modified: src/profile.rs; src/profile/cli.rs; src/remote/store.rs; docs/team/r11-hub-titlebar/report-codex-W0-contracts.md
Tests Executed: NOT_RUN; Cargo execution waits for main-agent coordination
Verification Results: PASS scoped rustfmt and diff whitespace checks (exit 0); NOT_RUN compilation, serde tests, full fmt/clippy, independent review, GUI/LAN/profile runtime and other platforms
Unresolved Issues: parent wiring and external Machine constructor; D validation/version/CRUD; E profile behavior; old-binary SSH catalog downgrade policy
Handoff Notes: SOURCE_READY; no git mutation/restart/external paid use; main runs focused store tests and shared W0 checks, then assigns independent review
```
