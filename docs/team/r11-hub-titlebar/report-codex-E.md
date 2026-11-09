# Round 11 E — Agent profiles

目前狀態：實際 root 的 E 相關單元測試與真實隔離 daemon/PTYS 整合測試 **PASS**。主控已取得額外釋出並套用 shared server/snapshot patches；最終 workspace 靜態檢查與獨立 review 由主控接手。較早的 ignored candidate 證據與實際 production 樹結果分開記錄。

## 任務與所有權

- task_id: `r11-E-profiles`；actor_instance: `/root/c_primitives`；base/head: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`，shared dirty tree。
- 授權來源：`brief-codex.md`、`spec-hub.md`、`lead-codex.md` 的 B2 完成釋出，以及主控在 C gate 通過後送出的 `START E`。
- 寫入：`src/profile.rs`、`src/profile/{cli,tests}.rs`；`src/config.rs` profiles 欄與驗證／parse error；`src/workspace.rs`、經主控明確補授權的 `src/workspace/{cli,tests}.rs`；`src/api/cli/{mod,pane_cmds,tests}.rs`、`src/api/cli/tests/pane_ops.rs`；`src/api/pane/layout.rs`；`src/server/model.rs`；`src/persist/mod.rs`；`src/metadata/display.rs`；`src/desktop_protocol.rs`；`src/server/desktop.rs` 的兩個建立臂與獲准的 capability 字串；`tests/profiles.rs`；本報告。
- 主控另釋出 `src/api/mod.rs` 的 `PaneSplit.profile` 契約欄與既有 ProfileList dispatch slice；只新增所需欄位。
- 未修改 protected `src/server.rs`、`src/persist/snapshot.rs`、D 的 desktop backend/model、B2 desktop_acme、Cargo、服務或全域設定。
- 模型、預算、Git、發佈授權未改變。沒有 commit/push。

## 計畫與完成的來源變更

1. Profile schema/load/resolve：名稱／command／args／env／cwd／description 驗證；Windows USERPROFILE 拒絕；合併 config 與 managed profiles 時偵測來源衝突；每次解析重讀 managed 檔；PowerShell/Posix 的單引號與 shell metacharacters 做 literal quoting。
2. CLI：`profile add/list/remove`、force、唯讀 config 來源、PATH 缺少 executable 僅警告；managed tmp+rename/0600 共用穩定 file lock。local list 顯示 env keys，ProfileList 僅 name/description/command；profile parse errors 與 Debug 不輸出 env 值。
3. 建立與協定：workspace/tab/pane split 的 profile 名稱、command 互斥；GridAction optional profile 欄 default+skip(None)，D backend 轉發相同欄位；server side 解析並沿用既有 shell startup/submit 路徑。保留 B2 CloseTab。
4. 顯示：預設 title 加 ` · NAME`；`$profile` 模板值；None 維持原字串。
5. 持久化：E-owned restore code 依名稱重新解析 env；profile 缺失回一般 shell，保留 profile 名稱與 unavailable 標記，保留 restored_shell 行為。Snapshot DTO 與 server plumbing 由主控依額外釋出套用；本 author 未跨 scope 修改。

## 明確的 env provenance 契約

```text
Launch.env: BTreeMap<String,String>                  explicit overrides
Launch.profile: Option<String>                     profile name
Launch.profile_env: Option<BTreeMap<String,String>> runtime resolved defaults
Pane.profile: Option<String>                       name only
Pane.env: for profile panes, explicit pane overrides only
Session.env: explicit workspace overrides only
LeafSnap.profile: optional default + skip(None), prepared by main
LeafSnap.env: explicit pane overrides only
```

Runtime 合併順序：profile defaults ← Session.env ← pane explicit overrides。新 profile workspace 的顯式 env 放 Session；其首個 pane 的 explicit map 留空。一般 split 自 profile parent 繼承名稱／顯式 overrides，重新讀取目前 defaults，但不自動執行 parent agent。普通無 profile parent 的行為保留。沒有用「比較目前 profile 值」推測 env 來源。

## 測試來源與待執行命令

- `src/profile/tests.rs`：schema、quote、env/cwd 優先序、command 衝突、managed 熱載入、來源衝突、summary/Debug/parse error secret sentinel；Unix private mode 條件測試。
- Parser 測試：workspace/tab/split 旗標與互斥；remote profile list 與 remote 管理拒絕。
- Protocol 測試：None 與舊 JSON 的逐 byte 相同，以及舊欄位缺省反序列化。
- Metadata 測試：profile suffix、模板與 None 相容。
- `tests/profiles.rs`：兩項整合測試，包含 CLI CRUD／config 來源不可刪／list redaction；獨立 HOME/socket/config/state/log 的真實 daemon/PTYS，workspace/tab/split env、explicit override、title、snapshot 不含 profile secret、restore 讀新 env、缺失名稱 fallback。daemon 只用 fixture owned PID，結束前停止並清理 canonical temp 目錄。

後續補強：workspace `--profile` 不再自動把 caller cwd 當顯式 cwd，避免遮蔽 profile.cwd，並加 parser 回歸；還原缺失 profile 的 pane 仍可普通 split，驗證新 shell 不含消失 profile 的 env，而顯式指定該缺失名稱仍拒絕。主控已接受 shared split fallback patch。

以下由主控協調 Cargo slot 並在 production 或清楚標示的 candidate cwd 執行，**尚未執行，不是 PASS**：

```text
cargo +1.96.1 test --locked --lib profile
cargo +1.96.1 test --locked --lib workspace::tests
cargo +1.96.1 test --locked --lib api::cli::tests
cargo +1.96.1 test --locked --test profiles
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
```

固定 `CARGO_TARGET_DIR=D:\CrewDesk\target\r11-codex`。不執行 plain full cargo test，不連 live daemon。

已執行：scoped `rustfmt +1.96.1 --edition 2024 --config skip_children=true <E owned files>` exit **0**；scoped `git diff --check` exit **0**（Git 僅提示既有 autocrlf 政策會在下次接觸檔案時轉換換行）。production build/runtime 尚未驗證。

主控第一次 candidate headless lib check 的 `candidate-check-core.log` 回報 E-owned `server/desktop.rs` 四項 E0308：傳入 MutexGuard，而 helper 要求 `&State`。已依具體診斷在實際 E source 改為 `&state`（兩個 resolve、兩個 startup_shell）並 scoped fmt exit 0。此為首次 compiler failure 與修復紀錄；後續 candidate 結果由主控補足，production build 尚未驗證。

主控第一輪 ignored candidate profile filter：11 PASS、1 FAIL。唯一失敗為 title fixture 缺 `CREWDESK_TEST_PACKAGE_BIN`，`cli_executable()` 在 `debug/deps` 尋找封裝 binary；主控按既有測試規則補 test package bin 環境與實際 root binaries 後重跑。不改驗收期待，也不把 candidate 初輪視為 production PASS。

主控在實際 `D:\CrewDesk` 隔離環境完成（exit **0**）：

| 命令 | 實際結果 | log |
|---|---|---|
| `cargo +1.96.1 test --locked --no-default-features --lib profile` | 12 passed / 0 failed / 0 ignored；34.07 s build，0.03 s tests | `target/r11-codex/root-lib-profile.log` |
| `cargo +1.96.1 test --locked --no-default-features --lib workspace::tests` | 15 passed / 0 failed / 0 ignored；0.00 s tests | `target/r11-codex/root-lib-workspace__tests.log` |
| `cargo +1.96.1 test --locked --no-default-features --lib api::cli::tests` | 40 passed / 0 failed / 0 ignored；0.00 s tests | `target/r11-codex/root-lib-api__cli__tests.log` |

這些 filter 有重疊，不把計數相加為獨立測試總數；次要 sessions crate 的零測試不作 PASS 證據。主控也回報實際 root bins build PASS（26.62 s）。較早的四項 borrow compiler failure 與 fixture failure 均已保留，未弱化期待。

## 真實隔離整合結果

執行環境：Windows、cwd `D:\CrewDesk`、固定 target；用 `[Environment]::SetEnvironmentVariable(..., $null, 'Process')` 清除 Cargo shell 繼承 CREW*，並明確設定 `CREWDESK_TEST_PACKAGE_BIN=D:\CrewDesk\target\r11-codex\debug`。兩個 fixture 的子程序另有完整獨立 HOME/APPDATA/LOCALAPPDATA/XDG/temp/socket/config/state/log；保留 Windows OS USERPROFILE。沒有連接 live daemon。

首次 `cargo +1.96.1 test --locked --no-default-features --test profiles -- --test-threads=1` exit **101**：CRUD PASS、runtime fixture 在 PID 驗證失敗。具體原因是 doctor JSON 為 `{"result": ...}`，fixture 卻查 root pid；改用既有 `Fixture::json` 去封套後仍保留嚴格 owned PID 斷言。原始 log：`target/r11-codex/root-profiles.log`。

受影響 runtime test 首次重跑 exit **101**，已通過真實 workspace/tab/split env、顯式 override、title、snapshot secret absence 與 missing-profile restore，最後 missing-pane 搜尋使用錯誤的 `workspaces[].tabs[]`；依 `api/pane/query.rs` 改為 ApiSnapshot 的 `sessions[].windows[]`。原始 log：`root-profiles-retry1.log`。修正的是測試的 DTO 讀取，沒有弱化功能期待或改 production。

第二次受影響測試重跑 exit **0**、1 PASS、3.59 s（`root-profiles-retry2.log`）。最後在相同最終測試來源完整跑兩項，命令與原始結果：

```text
cargo +1.96.1 test --locked --no-default-features --test profiles -- --test-threads=1
exit code: 0
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.25s
     Running tests\profiles.rs (target/r11-codex\debug\deps\profiles-16222da823338013.exe)

running 2 tests
test profile_cli_crud_config_ownership_and_secret_redaction ... ok
test profiles_create_tabs_splits_workspaces_and_restore_current_env_by_name ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.82s
```

最終 log：`target/r11-codex/root-profiles-final.log`。該 run 的五個 warnings 是 no-desktop 模式的既有未使用項目（connect_to、ClipboardKind、paste_kind、read_paths、decode_dropfiles）；不把此 run 冒稱 clippy PASS。

之後依 lead 明確要求修復 layout 的 clippy `too_many_arguments`：新增僅承載原七個 request 欄位的 private `SplitRequest`，`split(shared, request)` 直接解構並保留原 body，不加 allow、不新增 helper chain／防禦驗證。scoped rustfmt/check/diffcheck exit **0**；最終主控 fmt/clippy 將驗證這項機械式重整。未為這個 DTO 重整增加鏡像測試。

主要 E 新檔 SHA256：

```text
3679E7B89782780EF924411D51D1E10E28CB4B6B7DBE1E455EFAE53D257C7E92  src/profile.rs
D6B312D64503C16D4CA7E268810ECEC5AF484E7450BC053F49527A36FFD4F9DE  src/profile/cli.rs
CD6D3F283994720568E86A0DF35FA99DE962FB5E873D410FA2DAFC632EA74643  src/profile/tests.rs
C8207A8CAE7FEA498AEF02AA4BDBD99DDA519631CD17CAB194CE46A0DC75EBDB  tests/profiles.rs
```

## 帳號隔離與驗收範圍

主控的 [report-codex-profile-research.md](report-codex-profile-research.md) 已實跑 agy `--version`／`models`，child-only `ANTIGRAVITY_APP_DATA_DIR` 暫存覆寫，無登入／推論；兩命令 exit 0，但 temp 沒有產生狀態，因此 **agy 多帳號隔離 UNVERIFIED**。E 沒有重複實驗。真正兩帳號 Codex、Armbian 與其他 OS **NOT_RUN**。

Human：CLI、標題與真實 PTY profile 流程 PASS，實際桌面選單操作由主控驗收。Agent：相同 CLI/parser/wire name-only schema 與 isolated tests PASS。Control：未變更 live 服務、帳號、憑證、全域設定或發佈；test daemons 僅停止／等待自己持有的 PID；protected source 由主控依釋出整合。

## 交接

下一 owner：主控 `/root` 收尾最終 fmt/clippy 與 focused independent review；有具體失敗直接回本 author 修正。D owner 持有 desktop_backend/model wiring；主控持有 shared server/snapshot 整合與外部機械式建構點。獨立 reviewer 已由主控啟動，結論尚未交給本 author；不在此冒稱 review PASS。此為 author report。

```text
Agent Role: Authorized Codex Implementer / Rust Systems Engineer (E profiles)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: r11-E-profiles
Files Modified: E-owned profile/config/workspace/API CLI+layout/model/restore/display/protocol/server-desktop slices; tests/profiles.rs; this report
Tests Executed: scoped rustfmt/check/diffcheck exit 0; main root unit groups profile12/workspace15/API40 exit 0; actual root profiles final integration exit 0 (2 passed in 3.82s); initial fixture failures/logs retained
Verification Results: PASS actual Windows no-desktop E unit+CLI/PTY/persistence tests; Unix/aarch64/real accounts NOT_RUN; final workspace fmt/clippy and independent review under main
Unresolved Issues: Await final workspace checks/review; ordinary real desktop interaction and real model accounts not claimed
Handoff Notes: Explicit provenance contract above; no profile env values serialized by intended path; independent review pending; no commits/services/global settings changes
```
