2026-11-20 16:01:19 +08:00 — 獨立、唯讀審查 Round 3 guardrails／attention 的完整 main...HEAD 差異。

主人，結論：**REQUEST_CHANGES**。已重現 **3 項 P1、1 項 P2**；既有測試未覆蓋這些缺口。

審查基準：`F:\CrewDesk-r3`，分支 `feat/round3-guardrails`，HEAD `24e5572be7f2617b90d0b613617b52dfbec5abe7`，main `4f255ceb11408c0056716224e04f63247acbb0ce`。完整檢視 `git diff main...HEAD` 的 36 個檔案（+3684/-26），並讀過指定 root／reviewer 規則、brief、report-A、report-B 及產品原則。本人未參與實作。初始與完成驗證時工作樹均乾淨，HEAD 未變。

**編號發現**

1. **[P1] PaneResume 完全繞過 hold 與 pause-all。**  
   位置：`src/guard.rs:235`–244（快速白名單）、`src/guard.rs:177`–178；實際寫入：`src/api/pane/resume.rs:55`–59。  
   **證據：VERIFIED。** 真實 `api::handle` + 既有 `mock_pane_state` + recording `QueuedWriter`：分別先成功執行 `Guard(Hold{pane:9})` 與 `Guard(PauseAll)`，再送 `PaneResume{pane:9}`。兩次均回 `Ok(... resume_status:"requested")`，writer 收到 `"claude --resume safe-review-session\r"`；hold 回覆中的 `held` 仍為非 null。不是人類鍵盤輸入，而是漏列的 Request API。附錄 harness 的 `resume_must_respect_hold_and_pause` 以違規數 2 對期望 0 失敗。  
   **影響：** 人類已接管或啟動 Kill Switch 後，API 仍可在恢復中的 pane 執行保存命令。  
   **建議修正：** 將 `PaneResume` 加入 admission 的兩處分派，並在 API resume 的實際寫入鎖域檢查該 pane；保留人類鍵盤的直接寫入路徑。增加 hold／pause 下 resume 零位元組的測試。

2. **[P1] Admission 放開鎖後，延遲 Enter 不再檢查 guard。**  
   位置：`src/guard.rs:246`–247、`src/api/mod.rs:451`；未受保護的後續寫入：`src/api/agent.rs:616`–633、`src/api/pane/keys.rs:173`–176。  
   **證據：VERIFIED。** 附錄 `hold_between_paste_and_enter_must_stop_enter` 以真實 API 分別執行 `AgentPrompt` 和 `PaneRun`。recording writer 收到 paste 後，另一執行緒成功完成 `Guard(Hold)`；等待原請求結束並以 FIFO receipt 排空 writer，兩種請求都回成功，最終位元組皆為 `"echo review\r"`。亦即 hold 回覆後才送出 Enter；harness 以違規數 2 對期望 0 失敗。`PaneSubmit` 和自動 compact 已有第二次檢查，這兩條路徑卻沒有。  
   **影響：** 接管當下已貼入的命令仍會被提交執行。相同鎖域缺口亦存在於 top-level admission 與最初寫入之間；不能以函式進場時的判定保證寫入時仍允許。  
   **建議修正：** API 的實際 paste／keys 寫入應與 guard 狀態檢查共用同一 State 鎖；每次放鎖等待後，於延遲 Enter 前再檢查當前 pane 的 hold／pause。使用接收 `&State`／`&mut State` 的檢查，**不可持 State 鎖再呼叫會重新 lock 的 `guard::admit`**。補上上述交錯次序的測試。

3. **[P1] Git 短選項的附接參數被當成旗標，造成漏擋與誤擋。**  
   位置：`src/guard/rules.rs:280`–295；同類誤擋：`src/guard/rules.rs:243`–245。  
   **證據：VERIFIED（直接編譯原始 rules.rs；未執行任何 git clean／push 命令）。**
   ```text
   rules::check("git clean -enode_modules -fd") == None
   rules::check("git clean -eignored -f")       == None
   rules::check("git clean -f -e node_modules")== Some("git-clean-force")
   rules::check("git push -ofoo")              == Some("git-push-force")
   rules::check("git push -ofoo --force-with-lease")
                                              == Some("git-push-force")
   ```
   `-e<pattern>` 是帶值選項；pattern 中的 `n` 不是 dry-run。當前程式卻對整段 `enode_modules`／`eignored` 搜尋 `n`，使真正帶 `-f` 的清理被放行。反方向，`-ofoo` 是 push-option 的附接值，值裡的 `f` 不是 force，卻觸發拒絕；包含 `--force-with-lease` 的安全請求也因此被擋。  
   **建議修正：** 依子命令解析短選項；遇到會消耗值的 `-e`／`-o` 時，剩餘字元為參數，不再解釋成旗標。兼顧獨立參數和合法群組；增加以上正反例回歸測試。

4. **[P2] 新輸出失效後重新命中同一規則，attention 漏發邊緣事件。**  
   位置：`src/attention.rs:204`–214。  
   **證據：VERIFIED。** 附錄 `attention_same_rule_output_must_emit_edges` 使用允許的 runtime 值 `busy_secs=0`、`attention_quiet_ms=0`：`Allow?` 首次 refresh 發出 active=true；更新 `last_output` 後，`active_prompt_hint` 已立即變為 None；再次 refresh 又得到有效 `allow` hint，事件總數卻仍為 1，而非 true／false／true 三筆。非零安靜視窗下，sampler 若停頓至新輸出已滿安靜視窗，也會有同樣結果。  
   **原因／影響：** `prev_rule` 只取舊的儲存 rule，未辨識舊 `output_mark` 已失效；rule 相同便省略事件及 changed_panes。事件訂閱者看不到已發生的失效與重新啟用。一般「每次失效期間都剛好有 refresh」的既有測試全過，未涵蓋這個情境。  
   **建議修正：** 比較 hint 的輸出世代與有效狀態；在採納新世代同規則的 hint 前，先結束舊世代並產生新的啟用邊緣，或以等效狀態機追蹤失效。相同 output_mark 的重複 refresh 仍不得重複發事件。

**旁路清冊與其餘核對**

| 範圍 | 獨立證據與結論 |
|---|---|
| 六個列明的輸入變體 | steady-state hold／pause、agent name resolution、拒絕時零寫入，既有 guard 測試通過；未涵蓋發現 1、2。 |
| 其他 Request API 的寫入 | `PaneSplit` → `src/api/pane/layout.rs:189`；`WorkspaceCreate`／`TabCreate` → `src/workspace.rs:569`、655。在非 native-startup 分支直接呼叫 `pane::submit`，不經新的 input admission；pause-all／命令規則亦可繞過。此項為原始碼路徑確認，未另啟動命令作 runtime 重現。Windows PowerShell native startup 分支則直接以啟動 argv 執行 command，並非 pane input；修正時應明確處理兩種模式。 |
| 其他程式化輸入 | 非 Request API 的既有 `Command::Run`／`send-keys`，經 `src/server/conn.rs:343`、371 進 `src/server/exec.rs:52`–65，仍直接 `write_pane`。靜態確認；未作 live 呼叫。與人類 `ClientMsg::Event` 的豁免路徑應分辨。 |
| 人類鍵盤／桌面輸入 | 未改動 `src/input/keys.rs` 或 desktop input 寫入，符合不阻擋人類輸入的要求；本輪未做真人桌面操作。 |
| compact／PaneSubmit | compact 在 paste 與 Enter 前均有 hold／pause 檢查，`ready` 亦檢查；等待 receipt／sleep 在 State 鎖外。普通 PaneSubmit 新增 Enter 前檢查。相關既有測試通過。 |
| 鎖／掛起 | attention 的取樣、鎖外 classify、回填三階段分開；新測試未發現持鎖再呼叫 refresh／API 的自鎖。crew lib 單執行緒完整跑完：1640 passed、5 ignored、129.05 秒；workspace 的預設平行 lib 亦跑完。**未重現 A1 先前的 30+ 分鐘掛起，不能宣稱已找到其原因。** 如再發生，需保留卡住的測試名及該 PID 的 thread stack；不要重啟或無證據重跑。 |
| MAX_HANDOFFS | 6 次 offer 後下一輪到期回 queue 時 paused；因 ready filter 排除 paused，後續 tick 不重複 TaskGuard。human resume 重設 baseline 並提供新 6 次預算。新增三測試與 collab CLI 全過。 |
| Wire／serde 相容性 | Guard 在 DryRun 前、DryRun 仍最後；舊 enum 拒絕 Guard／DryRun 的測試通過。Config 有 struct-level serde default；handoff_base default=0 且零值不序列化。舊 store 載入與既有 schema roundtrip 全過。非零 handoff_base 的 store 不保證可降版給 deny_unknown_fields 的舊 hub；「未使用新欄位的 store」才享有原格式相容性。 |
| b-v1 fixture | fixture 未被修改；`tests/inbox_cli.rs` 實際載入它的整合測試套件 7 passed。 |
| Attention | tail 六個非空列、case-insensitive、quiet/detected gating、明確 report 優先、off 清理、新輸出即時失效，既有七測試全過。事件仍有發現 4。沒有宣稱此簡單提示辨識能理解任意 prose／巢狀 shell。 |
| OSC 133 | chunked input、A/B/C/D、合法負數 exit code、垃圾拒絕與 event drain 的既有測試通過。queue 有 32 筆上限，為 report-A 已揭露的偏差；未把 parser 測試當成 ConPTY end-to-end 驗證。 |
| CHANGELOG／文件 | 新命令、error codes、預設 block 與 off 行為、責任檢查非認證、hint 與 OSC 限制均有記錄；未見額外阻擋級文件缺陷。所述 guard 保證與 edge-triggered 行為須待發現 1–4 修正後才完整成立。`CHANGELOG.md:24` 的 Press Enter 實際匹配片語為 Press Enter to continue。 |

**驗收與未執行項目**

- Human：CLI human／JSON／bridge、usage exit 2 的既有測試通過；真人操作 NOT_RUN。
- Agent：既有定向流程通過；發現 1、2、4 使完整驗收未達成。
- Control：發現 1–3 已證實可繞過或錯誤拒絕 guard，未達成。
- Odin：本會話可用工具中沒有 Odin；`project_analysis`、`find_symbol`、`find_referencing_symbols`、`call_hierarchy`、`get_diagnostics_for_file` 全為 **NOT_RUN**，實際呼叫 **0 次**。未把 rg／原始碼推論冒稱為 Odin 結果。
- `atw-verification-router` 未在可用技能／檢查的本機入口找到；專案無 `.team-verification/WORKFLOW.md`，指定的 `C:/Users/eda/.codex/agent-integrations/agent-team-workflow-verification-update/WORKFLOW.md` 亦不存在。套件工作流 **NOT_RUN**，未安裝或更改全域設定。
- 未另啟指定模型／subagent，也不宣稱本會話經 Odin 或特定模型的額外驗證。
- 舊掛起的根因、真實 ConPTY OSC 傳遞、被略過的 5 個 lib 測試和 1 個整合測試、Linux／macOS runtime：**NOT_RUN**／未重現。各 crate 的 doc-tests 為 0，沒有可據以宣稱通過的 doctest 覆蓋。
- 找不到先前的本輪審查報告；本輪為首次審查，previous-findings disposition：**N/A**。

**實際執行指令與結果**

所有 cargo 呼叫均由 Git Bash 執行以下固定前綴，沒有直接執行 cargo：

```bash
R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/review bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh
```

| 依執行順序接在前綴後的完整 args | 實際結果 |
|---|---|
| `test --locked -p crew --lib attention::tests -- --nocapture` | 7 passed；0 failed；0.01 秒（首次編譯約 80 秒）。 |
| `fmt --all --check` | PASS，exit 0。 |
| `test --locked -p crew --lib guard -- --nocapture` | 初次 28 passed／2 failed；兩失敗是 brand／plugin process guard 測試缺少本 target 的 packaged hub，當時 bins 尚未 build。這次結果不列 PASS。 |
| `build --locked --workspace --bins` | PASS，exit 0；35.35 秒。建立缺少的隔離 binaries。 |
| `test --locked -p crew --lib -- --test-threads=1` | PASS，1640 passed／0 failed／5 ignored；129.05 秒。前述兩項缺 binary 的測試也通過。 |
| `clippy --locked --workspace --all-targets -- -D warnings` | PASS，exit 0；50.45 秒。 |
| `test --locked --workspace --no-fail-fast` | **FAIL，僅簡報允許的 baseline 三失敗**；最終 `error: 1 target failed: -p crew --test plugin_pane_path`。guard_cli 4 passed、inbox_cli 7 passed、proto 30 passed、sessions 20+2+4+13 passed；其餘 target 無失敗。 |
| `git diff --check main...HEAD` | PASS，無輸出。 |
| 附錄 Rust 原碼 harness | 0 passed／3 failed，exit 101，0.31 秒；三個預期應被守住的性質均失敗，分別重現發現 1、2、4。 |
| 附錄 rules 原碼 harness | 編譯與執行 exit 0；輸出重現發現 3。 |

workspace 三個基線失敗均實際觀察到：
`fresh_panes_get_enabled_paths_and_record_their_own_snapshots`（`tests/plugin_pane_path.rs:777`）、
`confirm_before_bindings_prepare_paths_when_confirmation_is_disabled`（751）、
`restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides`（991）。
皆為實際 PATH 列表多出 guard shim 前綴而與舊期望不符；本輪 diff 未改該測試。此處依 brief 分類為已知基線，沒有宣稱在 main 另跑過基線。

手寫 harness 的設定嘗試曾先後因錯選 windows-sys 0.52 rlib、未啟 desktop cfg，以及缺 native windows.0.52.0.lib 搜尋路徑而編譯／連結失敗，均是 harness 設定問題（第一版亦有 Option／borrow 編譯錯誤）。已依 fingerprint／編譯診斷修正；下列最終版本成功編譯。未將設定失敗列為產品缺陷，也未修改專案原始碼。

**附錄：不修改專案原始碼的重現**

以下只從 stdin 編譯既有 lib.rs／rules.rs，編譯產物位於已忽略的 `target/review`；API 測試使用 in-memory fixture 和 recording writer，不執行保存命令。

先以 PowerShell 執行（需要上列 build 已完成）：

```powershell
$reviewSource = @'
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
include!("F:/CrewDesk-r3/src/lib.rs");
#[cfg(test)]
mod r3_review_only {
 use crate::api::{Request, AgentInfo, Status};
 use crate::server::{Shared, input_writer::QueuedWriter};
 use std::{sync::{Arc, Mutex}, io::Write, time::{Duration, Instant}};
 struct Recording(Arc<Mutex<Vec<u8>>>);
 impl Write for Recording {
  fn write(&mut self,b:&[u8])->std::io::Result<usize>{self.0.lock().unwrap().extend_from_slice(b);Ok(b.len())}
  fn flush(&mut self)->std::io::Result<()>{Ok(())}
 }
 fn fixture(restored:bool)->(Shared,Arc<Mutex<Vec<u8>>>){
  let(mut st,_,_)=crate::server::mock_pane_state();
  let bytes=Arc::new(Mutex::new(Vec::new()));
  st.cfg.shell=Some("powershell.exe".into());
  let p=st.panes.get_mut(&9).unwrap();p.copy=None;
  p.writer=QueuedWriter::new(Box::new(Recording(bytes.clone()))).unwrap();
  p.agent=Some(AgentInfo{instance:42,source:if restored{crate::api::RESTORE_SOURCE}else{"test"}.into(),agent:"claude".into(),state:Status::Idle,message:None,seq:None,name:None,resume:vec!["claude".into(),"--resume".into(),"safe-review-session".into()]});
  (Arc::new(Mutex::new(st)),bytes)
 }
 fn flush(sh:&Shared){crate::api::lock(sh).panes[&9].writer.submit(Vec::new()).unwrap().wait_timeout(Duration::from_secs(2)).unwrap();}
 #[test]fn resume_must_respect_hold_and_pause(){
  let mut violations=0;
  for paused in [false,true]{
   let(sh,bytes)=fixture(true);
   let guard=if paused{crate::guard::Request::PauseAll{reason:None,caller:None}}else{crate::guard::Request::Hold{pane:9,reason:None,caller:None}};
   crate::api::handle(&sh,Request::Guard(guard)).unwrap();
   let result=crate::api::handle(&sh,Request::PaneResume{pane:9});flush(&sh);
   println!("paused={paused}, reply={result:?}, written={:?}",String::from_utf8_lossy(&bytes.lock().unwrap()));
   violations+=usize::from(result.is_ok());
  }
  assert_eq!(violations,0,"PaneResume bypassed active guards");
 }
 #[test]fn hold_between_paste_and_enter_must_stop_enter(){
  let mut violations=0;
  for run in [false,true]{
   let(sh,bytes)=fixture(false);let worker_sh=sh.clone();
   let worker=std::thread::spawn(move||crate::api::handle(&worker_sh,if run{Request::PaneRun{pane:9,command:"echo review".into()}}else{Request::AgentPrompt{target:crate::api::Target::Pane(9),text:"echo review".into(),wait:None}}));
   let deadline=Instant::now()+Duration::from_secs(2);
   while bytes.lock().unwrap().is_empty() && Instant::now()<deadline{std::thread::sleep(Duration::from_millis(1));}
   assert!(!bytes.lock().unwrap().is_empty());
   crate::api::handle(&sh,Request::Guard(crate::guard::Request::Hold{pane:9,reason:None,caller:None})).unwrap();
   let result=worker.join().unwrap();flush(&sh);let actual=bytes.lock().unwrap().clone();
   println!("run={run}, reply={result:?}, written={:?}",String::from_utf8_lossy(&actual));
   violations+=usize::from(actual.ends_with(b"\r"));
  }
  assert_eq!(violations,0,"Enter delivered after hold returned");
 }
 #[test]fn attention_same_rule_output_must_emit_edges(){
  let(sh,_)=fixture(false);
  {
   let mut st=crate::api::lock(&sh);st.cfg.busy_secs=0.0;st.cfg.attention_quiet_ms=0;
   let p=st.panes.get_mut(&9).unwrap();p.agent=None;
   p.detected_agent=Some(crate::agent_detection::Detection{agent:"claude".into(),process_id:42,executable:"claude.exe".into(),evidence:"test"});
   p.parser.process(b"\x1b[2J\x1b[HAllow?");p.last_output=Instant::now()-Duration::from_secs(5);
  }
  crate::attention::refresh(&sh);
  {let mut st=crate::api::lock(&sh);st.panes.get_mut(&9).unwrap().last_output=Instant::now();assert_eq!(st.panes[&9].active_prompt_hint(&st.cfg),None);}
  crate::attention::refresh(&sh);
  let reply=crate::events::handle(&sh,crate::events::Request::Read{after:0,limit:100,epoch:None,timeout_ms:0,kinds:vec!["pane.attention".into()],pane:None}).unwrap();
  println!("same-rule output events: {reply:?}");let crate::api::Reply::Json(v)=reply else{panic!()};
  assert_eq!(v["events"].as_array().unwrap().len(),3,"missing inactive/active events");
 }
}
'@
$reviewArgs = @('+1.96.1-x86_64-pc-windows-msvc','--edition=2024','--crate-name','r3_review_harness','--cfg','feature="desktop"','--test','-','-o','F:\CrewDesk-r3\target\review\review-harness.exe','-L','dependency=F:\CrewDesk-r3\target\review\debug\deps')
foreach ($reviewDep in @('anyhow','crossterm','dirs','interprocess','png','portable_pty','regex','serde','serde_json','sha2','toml','unicode_width','vt100','crewdesk_sessions','crewdesk_proto','rustls','rcgen','hmac','subtle','getrandom','windows_sys','acme_core','acme_text','acme_theme','acme_platform')) {
 if ($reviewDep -eq 'windows_sys') { $reviewLib=Get-Item F:\CrewDesk-r3\target\review\debug\deps\libwindows_sys-35c2cd9c7b564455.rlib }
 else { $reviewLib=Get-ChildItem -LiteralPath F:\CrewDesk-r3\target\review\debug\deps -Filter "lib$reviewDep-*.rlib" | Select-Object -First 1 }
 $reviewArgs+=@('--extern',"$reviewDep=$($reviewLib.FullName)")
}
Get-ChildItem F:\CrewDesk-r3\target\review\debug\build -Directory | ForEach-Object { $reviewNative=Join-Path $_.FullName out; if (Test-Path $reviewNative) { $reviewArgs+=@('-L',"native=$reviewNative") } }
$reviewArgs+=@('-L','native=C:\Users\steven\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\windows_x86_64_msvc-0.52.6\lib')
$reviewPsi=New-Object System.Diagnostics.ProcessStartInfo
$reviewPsi.FileName='C:\Users\steven\.cargo\bin\rustc.exe'
$reviewPsi.Arguments=($reviewArgs|ForEach-Object{'"'+$_.Replace('"','\"')+'"'}) -join ' '
$reviewPsi.UseShellExecute=$false
$reviewPsi.RedirectStandardInput=$true
foreach($reviewPair in @{CARGO_MANIFEST_DIR='F:\CrewDesk-r3';CARGO_PKG_VERSION='0.14.0';CARGO_PKG_VERSION_MAJOR='0';CARGO_PKG_VERSION_MINOR='14';CARGO_PKG_VERSION_PATCH='0'}.GetEnumerator()) { $reviewPsi.EnvironmentVariables[$reviewPair.Key]=$reviewPair.Value }
$reviewProc=[System.Diagnostics.Process]::Start($reviewPsi)
$reviewProc.StandardInput.Write($reviewSource);$reviewProc.StandardInput.Close();$reviewProc.WaitForExit()
exit $reviewProc.ExitCode
```

再以隔離 process environment 執行：

```powershell
$reviewRun = New-Object System.Diagnostics.ProcessStartInfo
$reviewRun.FileName='F:\CrewDesk-r3\target\review\review-harness.exe'
$reviewRun.Arguments='r3_review_only --nocapture --test-threads=1'
$reviewRun.UseShellExecute=$false
foreach($reviewKey in @($reviewRun.EnvironmentVariables.Keys)) {if($reviewKey -match '^(CREW|CREWDESK|TMUXLIKE)(_|$)'){$reviewRun.EnvironmentVariables.Remove($reviewKey)}}
$reviewPrivate='F:\CrewDesk-r3\target\review\private'
foreach($reviewPair in @{CREWDESK_HOME="$reviewPrivate\home";CREWDESK_CONFIG="$reviewPrivate\config.toml";CREWDESK_STATE="$reviewPrivate\state.json";CREWDESK_PLUGIN_HOME="$reviewPrivate\plugins";CREWDESK_LOG="$reviewPrivate\review-harness.log";CREWDESK_SOCKET='crewdesk-r3-review-harness.sock';HOME="$reviewPrivate\home";APPDATA="$reviewPrivate\roaming";LOCALAPPDATA="$reviewPrivate\local";TEMP="$reviewPrivate\tmp";TMP="$reviewPrivate\tmp";CODEX_HOME="$reviewPrivate\codex";CLAUDE_CONFIG_DIR="$reviewPrivate\claude"}.GetEnumerator()) {$reviewRun.EnvironmentVariables[$reviewPair.Key]=$reviewPair.Value}
$reviewChild=[System.Diagnostics.Process]::Start($reviewRun)
$reviewChild.WaitForExit()
exit $reviewChild.ExitCode
```

規則重現指令（只檢查字串）：

```powershell
@'
#[path = "F:/CrewDesk-r3/src/guard/rules.rs"]
mod rules;
fn main() {
    for cmd in [
        "git clean -enode_modules -fd",
        "git clean -eignored -f",
        "git push -oci.skip",
        "git push -ofoo",
        "git push --force-with-lease origin main",
        "echo safe \\; rm -rf build",
        "echo x # harmless ; rm -rf build",
        "git push -ofoo --force-with-lease",
        "rm -rf build",
        "git clean -f -e node_modules",
        "git push --repo=origin -f",
        "cmd /c rd /s /q dist",
        "powershell -Command \"Remove-Item -Recurse -Force dist\"",
    ] {
        println!("{:?} => {:?}", cmd, rules::check(cmd));
    }
}
'@ | & rustc +1.96.1-x86_64-pc-windows-msvc --edition=2024 --crate-name r3_rules_review -o F:\CrewDesk-r3\target\review\rules-review.exe -
& F:\CrewDesk-r3\target\review\rules-review.exe
```

**交接**

僅本報告為手動編輯；測試與編譯產物留在 `F:\CrewDesk-r3\target\review`。未 commit、stash、切分支、push，未改已安裝 binaries、重啟或停止正式 hub。請 supervisor 將發現 1–4 交回實作者，增加有實際交錯次序與選項參數的回歸測試；修正後重驗受影響行為即可，既有單測通過不足以解除本次發現。

```text
Agent Role: Reviewer（獨立、唯讀）
Instruction File: F:\CrewDesk\AGENTS.md；F:\CrewDesk\agents\reviewer\AGENTS.md
Assigned Task: 審查 feat/round3-guardrails 的 main...HEAD 完整差異
Files Modified: 僅指定審查報告；未修改專案原始碼
Tests Executed: 隔離 fmt、clippy、build、workspace 測試及定向 harness
Verification Results: 4 項缺陷已重現；既有測試僅 3 項已知基線失敗
Unresolved Issues: 3 項 P1、1 項 P2；舊掛起原因未重現
Handoff Notes: REQUEST_CHANGES；修正與提交交回 supervisor，未操作正式服務
```

REQUEST_CHANGES

