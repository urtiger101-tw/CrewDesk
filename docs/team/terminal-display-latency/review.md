# 終端顯示與持續使用獨立審查

Windows 實拍及聚焦測試確認顯示、Host 重繪、擷取相容性三組變更的主要路徑。重現的既有 patch staging 邊界問題已由 Capture 修正，並經獨立重測通過。

## 審查環境

- **PASS**｜Windows 隔離 worktree，基準 `36e532c`。審查者未撰寫受審原始碼。檢查原始碼、實拍截圖、MSVC 1.96.1 產生的測試執行檔與另寫的兩個驗證程式。
- **BLOCKED（Odin）**｜`codex mcp get odin` 回報 `Error: No MCP server named 'odin' found.` Odin 呼叫 0 次。Brief 許可直接讀程式碼及執行聚焦測試，本次以這些證據完成獨立審查。
- 此為首輪獨立審查，前次 finding 處置表為 **N/A**。使用現成工具鏈，安裝為 **N/A**。

## Finding 與修正結果

**P2，已重現並修正｜Hub 的 patch staging 容量判斷曾低估客戶端用量。** 原來以目前 frame 的 JSON 加上預留信封開銷的 patch wire 大小判斷，客戶端也會計入下一個 frame 的配置成本。獨立 harness 使用一個 20 × 60 格的 pane、改動上半部 10 列、4,096 位元組的訊息上限。起始 Full 成功。在原門檻 257,195 位元組時，直接送 Patch 會在第 20 筆訊息收到 `LimitExceeded`，而 Full 成功。二分搜尋客戶端取得實際最小值為 Patch 305,135 位元組、Full 226,868 位元組，均和新 hub 計算所用的 `DisplayTransaction::staging_bytes` 一致。

最終 MSVC 測試以真實 assembler 套用 Hub 選擇的交易。預算恰好足夠時 Patch 成功，少一個位元組時 Hub 選 Full，成功套用同一個 frame。少於 Full 的最小值時，協定 frame 驗證仍可成功，交易層會拒絕選擇任何交易。獨立 harness 亦驗證 Full 少一位元組收到 `LimitExceeded`。attach 的該分支直接回傳 `ResyncRequired(LimitExceeded)`。前述 Hub 分支讀自程式碼，獨立驗證走交易選擇與接收組裝入口。

| Finding | 狀態 | 依據 |
|---|---|---|
| P2，低容量客戶端可能收到無法 staging 的交易 | 已修正 | `crates/crewdesk-proto/src/desktop_protocol/transaction.rs:20`、`src/server/desktop/attach.rs:704`、`src/server/desktop/tests.rs:1221`、`target/reviewer-test-home/staging-boundary.rs` |

## 功能驗證

| 工作包 | 狀態 | 獨立檢查與結果 |
|---|---|---|
| Capture 的失效條件與 viewer 隔離 | PASS | `capture.rs` 同時對照最後已 ACK 的 metadata、pane 順序、版號及 viewer scroll offset。逐一核對 PTY 解析、重新配置、pane 插入和移除的版本入口。聚焦測試涵蓋隱藏 pane 輸出、不同 viewer 的 history、別的 metadata 變更、alternate screen、重連與控制訊息。逐列匯出比對複製畫面的參考路徑。 |
| Capture 的 ACK JSON 與圖片 | PASS（等價性） | `PreparedGrid` 將驗證時的 JSON byte count 隨收到 ACK 的 frame 一起轉入 baseline。新舊值均為相同 frame 的 compact JSON。窄預算的既有落差已修正並經 assembler 重測。26 個圖片預覽測試通過。 |
| Host viewport、scrollbar 和游標 | PASS | 256 次純輸出更新未喚起 viewport solver。分割位置、Hub 或 epoch 變更與重啟解鎖仍會重算。12 個不可見游標和 12 個歷史游標 tick 均無重繪。128 次到界限拖曳及 128 次已到界限的滾輪均無重繪，hover、送出錯誤與離開界限採各自測試。 |
| Display 字形、裝飾與程序字形 | PASS | 實字型聚焦測試涵蓋 Alpha8／RGBA8 的 atlas 左裁切及相鄰上色區。獨立 harness 驅動現行 `Painter::text_in_cells`，在 100%、125%、150%、175% 測試 8 組單格或寬格文字，共 32 例，均產生有效字形矩形且位於吸附欄界內。涵蓋 ASCII、NFD e/a、CJK 變體、單格心形及雙格 emoji。直接比對 Win 上的實拍補足正規字型是否可讀。 |

測試命令在隔離 worktree 下執行，用獨立 `CREWDESK_HOME`、socket、state 和測試 package 目錄。0 失敗。

```pwsh
& ./target/debug/deps/crew-9114cddbf45d8a38.exe server::desktop::tests::a_patch_the_client_could_not_stage_beside_its_frame_falls_back_to_a_full --exact --test-threads=1
# 1 passed; 1980 filtered out; 0.32s
& ./target/debug/deps/crew-9114cddbf45d8a38.exe server::desktop::tests desktop_acme::app::tests desktop_acme::host::tests::scrollbar desktop_acme::grid:: desktop_acme::paint:: desktop_acme::terminal:: image_preview::tests --test-threads=1 --quiet
# 197 passed; 1784 filtered out; 9.74s

$deps = 'target/debug/deps'
$scratch = 'target/reviewer-test-home'
rustc +1.96.1-x86_64-pc-windows-msvc --edition 2024 "$scratch/paint.rs" -L "dependency=$deps" --extern "acme_core=$deps/libacme_core-807a268510085716.rlib" --extern "acme_text=$deps/libacme_text-4de0e71a24607829.rlib" -o "$scratch/paint.exe"
& "./$scratch/paint.exe"
rustc +1.96.1-x86_64-pc-windows-msvc --edition 2024 --crate-name crewdesk_proto --crate-type rlib crates/crewdesk-proto/src/lib.rs -L "dependency=$deps" --extern "serde=$deps/libserde-5bcee8486fe91426.rlib" --extern "serde_json=$deps/libserde_json-f4d3c110dffbe330.rlib" --extern "vt100=$deps/libvt100-1049924d45c4ca33.rlib" -o "$scratch/libcrewdesk_proto.rlib"
rustc +1.96.1-x86_64-pc-windows-msvc --edition 2024 --cfg revised "$scratch/staging-boundary.rs" -L "dependency=$deps" --extern "crewdesk_proto=$scratch/libcrewdesk_proto.rlib" -o "$scratch/staging-boundary-revised.exe"
& "./$scratch/staging-boundary-revised.exe"
# exact_receiver_patch_min=305135, one_below=305134
# new_helper_full_min=226868, one_below_full=Err((81, LimitExceeded))

rustc +1.96.1-x86_64-pc-windows-msvc --edition 2024 --crate-name crewdesk_proto --test crates/crewdesk-proto/src/lib.rs -L "dependency=$deps" --extern "serde=$deps/libserde-5bcee8486fe91426.rlib" --extern "serde_json=$deps/libserde_json-f4d3c110dffbe330.rlib" --extern "vt100=$deps/libvt100-1049924d45c4ca33.rlib" -o "$scratch/proto-tests.exe"
& "./$scratch/proto-tests.exe" --test-threads=1 --quiet
# 42 passed; 0 filtered out; 16.10s
```

## Windows 實拍

實際查看 `target/terminal-qa` 的 1440 × 756 原生視窗，含共同的字格樣本、6,000 行輸出後的即時檢視和歷史檢視，另看 Claude、Codex 與 Antigravity 三個未送出的編輯狀態。首批 draft 有桌面通知，補拍的 `after-*-backspace.png` 均沒有通知遮擋。審查者未操作執行中視窗。數值為指定樣本的質性評分。這些實拍早於 P2 的後端預算修正。

| 維度 | 分數 | 觀察及證據（`target/terminal-qa/`） |
|---|---:|---|
| 構圖、層級、框景 | 5/5 | 終端、tabs、pane 標籤及 sidebar 對比清楚。 `after-details.png`、`after-live.png`。 |
| 字體、可讀性 | 4/5 | 中英混排、NFD 重音及 R 的邊界清楚。縮入單格的紅心明顯較小，但形狀可辨。 `before-details.png`、`after-details.png`。 |
| 色彩、對比 | 5/5 | 兩種心形都可辨，底色、底線及相鄰文字未互相蓋住。 `after-details.png`。 |
| 間距、一致性、細節 | 5/5 | 行與欄落點一致，框線接合連續，點字與區塊清楚。 `after-details.png`、`after-live.png`。 |
| 操作回饋、狀態連續 | 4/5 | 歷史 5963–5985 列連續且沒有即時 caret，回到 live 有 caret。三個草稿在退格狀態都可讀到 `ABC甲`。此項由前後狀態及 Host 測試支持，逐幀時序未量測。 `after-history.png`、`after-live.png`、`after-*-backspace.png`。 |
| 身分與用途的適配 | 5/5 | 基準前後都保有既有終端視覺樣式，三種真實 TUI 都可讀。 `before-details.png`、`after-details.png`、`after-*-backspace.png`。 |

**實拍樣本 94/100，各維度 ≥4/5，0 個觀察到的嚴重視覺缺陷。** Codex 和 Antigravity 的初稿畫面顯示 `e`，Claude 與 PowerShell 字格樣本顯示 `é`。三者上游字元內容的歸因交由主代理的 PTY 檢查，畫面可直接證實的 NFD 顯示由 PowerShell 樣本及獨立 Painter harness 覆蓋。其他系統、整窗幀時間及輸入至像素延遲為 **NOT_RUN**。

Human｜即時文字、CJK、歷史與草稿清楚，捲回歷史時未畫即時 caret。

Agent｜現有 ACK、pane、history DTO 契約及 viewer 隔離聚焦測試通過。

Control｜以獨立測試環境執行，沒有使用使用者現有工作階段或提交提示詞。

```text
Agent Role: Reviewer
Instruction File: agents/reviewer/AGENTS.md, docs/team/terminal-display-latency/brief.md
Assigned Task: 對整合後的 Capture、Host、Display 作獨立功能與視覺審查。
Files Modified: docs/team/terminal-display-latency/review.md。重現程式與執行檔位於 ignored target/reviewer-test-home。
Tests Executed: 最終組建 197 個整合聚焦測試（含圖片）、42 個協定 crate 測試、另跑容量邊界測試和兩組獨立 harness。
Verification Results: 上述測試均通過。既有窄 staging 容量問題已修正，真實 assembler 的上下邊界驗收通過。Windows 實拍樣本 94/100。
Unresolved Issues: Odin 未註冊。其他系統與實際輸入至像素延遲未驗證。整體 workspace 驗收由主代理記錄。
Handoff Notes: 修正後 Hub 採用與接收端相同的 staging 成本。審查期間無 Git 狀態變更及 GUI 操作。
```

## 第二輪獨立複核

第二輪在同一 Windows x64 隔離工作樹驗證兩項修正，使用既有 MSVC 1.96.1。Odin 仍依 brief 採用先前記錄的未註冊狀態，沒有 Odin 呼叫。

| 前次發現 | 處置 | 獨立證據 |
|---|---|---|
| 三項 pane PATH 測試把受信任 shim 目錄當成一般外掛或繼承目錄。 | 已修正測試契約。先驗證套件及私有 shim 的平台順序，再比對完整的外掛與繼承 PATH 順序。 | 核對實際 spawn 路徑及 Windows UTF-8 bootstrap。Cargo 產生的隔離整合測試 7/7 通過，另把相同測試來源用 MSVC 編譯後對複製的同版本程式組再跑，7/7 通過。其中包含確認已停用時的按鍵綁定、新 pane 的外掛順序與快照、還原後的 PATH。 |
| 偶發的 slow-body timeout 會回傳 `read failed`。 | 已修正。ureq 3.4.2 的 body reader 會以 `io::ErrorKind::Other` 包住 typed Timeout。回復具體類型後，逾時與提前斷線有各自的回傳。 | image fetch 測試 26 通過、1 個既有外網測試忽略。用單一副本同時執行慢速串流、停滯中的回應和提前斷線，連續 12 輪共 36/36 通過。維持對 `timed out` 及 `read failed` 的精確斷言。 |
| 原一輪的 patch staging 容量落差。 | 已修正的行為維持。 | 在第二輪組建重新跑接受 Patch、改送 Full 與過小預算的接收端容量測試，1/1 通過。 |

獨立測試以 `target/reviewer-test-home/invoke-round2-review.ps1` 隔離私有 Hub、設定、當次暫存與工具狀態。測試入口分別為 `target/debug/deps/plugin_pane_path-a56f47fc05978f27.exe`、複製套件用的 `target/reviewer-test-home/plugin-pane-path-round2.exe`，以及 `target/debug/deps/crew-9114cddbf45d8a38.exe image_preview::fetch::tests --test-threads=1`。慢速案例的重複測試記錄為 `target/reviewer-test-home/image-preview-round2-stress.log`。除上述聚焦測試外，完整工作區測試由主代理另行記錄。

### 推送前資料檢查

本輪掃描候選 Git 差異、未追蹤的交付文件、兩張截圖與本機證據 ZIP。文字內原先的個人工作目錄已由主代理改成一般範例，重掃沒有找到原類型的路徑或所檢測的憑證格式。兩張截圖僅含測試文字，沒有附加 PNG metadata。固定雜湊的上游授權檔含作者署名，原文保留。本機編譯的證據 ZIP 與 Setup payload 中的應用檔案含編譯機器的路徑，置於 Git 忽略的 `target/`。可公開分享的封裝應以託管環境重建或在本機重建時重新映射來源路徑。這是對候選範圍執行的有限掃描。

```text
Agent Role: Reviewer
Instruction File: agents/reviewer/AGENTS.md, docs/team/terminal-display-latency/brief.md
Assigned Task: 複核 pane PATH 與 image body deadline 修正，檢查候選推送範圍。
Files Modified: docs/team/terminal-display-latency/review.md 與 installer-review.md 的 Markdown 空白。測試副本與證據僅在 ignored target。
Tests Executed: PATH 兩次各 7 項、image fetch 26 項、body 分類 36 項重跑、staging 邊界 1 項、diff 空白與候選資料掃描。
Verification Results: 經執行的聚焦測試全部通過。image fetch 有 1 個既有需網路案例忽略。
Unresolved Issues: Odin 未註冊。工作區整合結果由主代理記錄。本機證據二進位含編譯路徑。
Handoff Notes: 最終獨立 PATH 測試使用複製的套件，以免占用共用 build 目錄。未執行 Git 寫入操作。
```

APPROVE
