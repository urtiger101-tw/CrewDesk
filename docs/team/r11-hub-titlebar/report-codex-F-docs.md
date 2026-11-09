# F 文件與封裝交接

## 計畫與範圍

- task_id / revision：`r11-hub-titlebar-F-docs` / 1。
- actor_instance / receiver：`/root/w0_contracts` / `/root`。
- base_sha / head_sha：`e9def560c43eac0738d21d6de1911dd59b4e9f2f`；共用 dirty tree，未提交。
- acceptance：規格 §1.2 的目前文件／技能名稱更新、別名說明、舊指南三行指標、四支 exe 封裝要求、§2.10 TLS／手動防火牆說明。
- dependencies：主代理完成 F Rust 字串／測試及四支執行檔；完整封裝需要原有授權清單相符的 ConPTY runtime。
- budget / authorization：只改主代理分配的文件／封裝 slice；不使用付費／外部模型、不改版本、不執行 git mutation、swap、安裝程式、daemon 或防火牆命令。
- 計畫：先只讀盤點，收到「START F」後更新當前文件與包裝；語法／連結檢查；以真實建置四支 exe 做 staging 與 hash 核對；缺必要 runtime 時明確回報 BLOCKED。

## 變更

1. `scripts/package_crewdesk.ps1`：精確要求 `crewdesk.exe`、`crewdesk-hub.exe`、`crewdesk-cli.exe`、`crew.exe`。新增 `-DryRun`，保留原有 KnownFolder、路徑、檔案集、notice／runtime hash 驗證；寫入 payload／manifest 後，於 ZIP／Inno Setup 前返回。正常封裝仍要求 `-IsccPath`，dry-run 可省略。保留原 UTF-8 BOM。
2. 封裝 `README.txt`：改用 hub，記錄 cli 為 0.7 相容別名、預計 0.8 移除；四支 exe 同目錄；LAN 預設關閉、TLS 指紋比對、裝置完整權限／撤銷，以及系統管理員自行執行的 Private-profile `netsh` 範例。
3. `installer/crewdesk/crewdesk.iss`：只新增完成頁文字，導向安裝目錄的 README；未增加執行命令、服務控制或防火牆規則。
4. `scripts/swap-release-20261109-hub.ps1`：另存新檔，改用 hub 停止命令，行程清單加入 hub 並保留 alias；原 `swap-release-20261109.ps1` 未改。新舊 swap 均未執行。
5. `README.md`、`README.en.md`、當前 `docs/*.md`、非 inputs 的 `docs/design/` 與兩份 skill 改名，附別名一行說明。`docs/crewdesk-cli.md` 現為精確三行相容指標；完整指南移至新 `docs/crewdesk-hub.md`，加入 TLS、首次 pin 比對、LAN 限制、手動防火牆與 dry-run 用法。
6. `docs/ssh-federation.md` 明確保留 SSH 預設 `--binary crewdesk-cli`，另提供遠端升級後 `--binary crewdesk-hub` 範例。歷史 `docs/team/**`、`docs/design/inputs/**` 未做改名。

本 slice 的文件／技能修改：

```text
README.md
README.en.md
docs/agent-detection.md
docs/automation.md
docs/crewdesk-cli.md
docs/crewdesk-hub.md
docs/design/crew-car.md
docs/design/crew-car/api.md
docs/design/crew-car/schema.md
docs/design/crewdesk-spec.md
docs/inbox.md
docs/local-validation.md
docs/metadata-display.md
docs/metadata.md
docs/plugins.md
docs/ssh-federation.md
docs/windows-install.md
docs/workspace-move.md
skills/crew/SKILL.md
skills/crewdesk/SKILL.md
```

## 驗證與實際輸出

平台 Windows；cwd=`D:/crewdesk`；PowerShell 7.6.9。未佔用 Cargo。

| 狀態 | 檢查／指令 | exit code | 實際結果 |
| --- | --- | --- | --- |
| PASS | PowerShell `Parser::ParseFile` 對兩份改動腳本 | 0 | `PASS PowerShell parser: scripts/package_crewdesk.ps1`；`PASS PowerShell parser: scripts/swap-release-20261109-hub.ps1` |
| PASS | `python -X utf8 -` 目前文件檢查 | 0 | `DOCS_CHANGED 20`；`RELATIVE_FILE_LINKS_CHECKED 57`；`MISSING_LINKS []`；三行指標、別名、無殘留舊命令呼叫、dry-run 返回位置、BOM 斷言通過 |
| PASS | `git diff --check --` 此 slice 的已追蹤檔案 | 0 | 無 whitespace error；僅既有 Git LF→CRLF 提示 |
| PASS | `git diff --quiet -- scripts/swap-release-20261109.ps1 docs/design/inputs` | 0 | 原 swap 與設計輸入無 diff |
| PASS | 四支實際建置 exe 複製 staging，逐一比較來源／目標 SHA256，並斷言精確檔案數 4 | 0 | `PASS four real built bins staged and source hashes matched: D:/CrewDesk/target/r11-f-docs-package-input-20261109` |
| BLOCKED | 完整 `package_crewdesk.ps1 -DryRun` | — | 未找到與既有授權 inventory 匹配的 `conpty.dll`／`OpenConsole.exe`；依主代理指示不擴大搜尋，不造假輸入 |
| NOT_RUN | ZIP／Inno Setup 編譯、installer 完成頁視覺驗收、swap、服務／防火牆操作 | — | 本次未執行，未宣稱 PASS |
| NOT_RUN | 此 slice 的獨立 reviewer | — | 待主代理交給未撰寫本部分的代理 |

主代理另提供的整體 F 證據（此代理未重跑）：預設 features 四 bin 建置 PASS；隔離 daemon 上 alias／hub 的 `--version` 同為 `crewdesk-hub 0.6.0`、stderr 空、pane list 相等，隔離 daemon 已停止。當前 Cargo 版本仍 0.6.0，0.7.0 bump 由 lead 處理；本文件中的 0.7／0.8 描述的是已核可的發版／相容政策。

## 可重現 artifacts

`target/r11-f-docs-package-input-20261109/bin/` 只有真實建置四支 exe；`four-bin-inventory.json` 記錄來源、大小、雜湊及 full package BLOCKED。這是 binary staging 證據，不是已完成的 full payload dry-run。

| Artifact | SHA256 |
| --- | --- |
| `scripts/package_crewdesk.ps1` | `580ac64821eeee724c775a475ffd675cc3a7573dbf2ad27c84393b769f0c8ed6` |
| `scripts/swap-release-20261109-hub.ps1` | `422673748c760c7460554d6e92db4cc6418f82f943231788aa0eed85cc5b3a45` |
| `installer/crewdesk/crewdesk.iss` | `a006c0733e676144156597de252b1e91ab7c676a5e0ad75d89949608ad7096f1` |
| `docs/crewdesk-hub.md` | `340dfb34f33ea5ce2e15a148a17b28f5969a7548ff479ba9594ef12bf8dbfa9a` |
| `target/r11-f-docs-package-input-20261109/four-bin-inventory.json` | `f467a4e6e01bdc67211eaa77254a3f5dc5189ecb964df3a2df868352c130ea39` |

## 下一步與限制

- 下一位 owner：主代理接續 C，並安排一次聚焦獨立審查；完整 packaging owner 待 licensed runtime 到位再跑真實 `-DryRun`。
- Human：目前文件指向 hub，舊連結可抵達新指南；實際 installer 頁面 NOT_RUN。
- Agent：原有 JSON hooks 仍可使用 alias；執行等價證據來自主代理，本站未連 live daemon。
- Control：此 slice 未執行高影響命令；`-DryRun` 會寫 staging，指南已明示；任何 swap／安裝／firewall 實際操作仍需原任務另行授權。

```text
Agent Role: Implementer / Rust Systems Engineer (F docs/package slice)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md
Assigned Task: r11-hub-titlebar-F-docs; owned docs/package/skills subset of spec §1.2 and §2.10
Files Modified: 20 docs/skills listed above; scripts/package_crewdesk.ps1; new scripts/swap-release-20261109-hub.ps1; installer/crewdesk/crewdesk.iss; this report
Tests Executed: PowerShell parser; 57-link/doc-contract audit; diff whitespace/protected-file checks; real four-bin staging/hash comparison
Verification Results: PASS scoped syntax/docs/staging (exit 0); BLOCKED full package dry-run on missing licensed runtime; NOT_RUN installer compile/visual/swap, live daemon/firewall operations and independent review
Unresolved Issues: licensed ConPTY runtime inputs unavailable; version bump remains lead-only; independent review pending
Handoff Notes: SOURCE_READY; proceed C; real staging inventory under target/r11-f-docs-package-input-20261109; no git mutation, service restart, installer execution or paid model calls
```
