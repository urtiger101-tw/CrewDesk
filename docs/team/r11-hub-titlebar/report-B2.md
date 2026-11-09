# Report B2：標題列行為與分頁關閉（主控代存）

```text
Agent Role: implementer B2
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; spec-titlebar.md B3-B6, C2, D
Assigned Task: tab close end-to-end, frame.rs, Ctrl+Shift+Space, host.rs wiring, mod.rs WindowConfig
Files Modified: src/desktop_model.rs, src/desktop_protocol.rs, src/desktop_backend.rs, src/server/desktop.rs, src/desktop_acme/{frame.rs (new),host.rs,shortcuts.rs,mod.rs}, Cargo.toml (TEMP [patch]), Cargo.lock
Tests Executed (agent-reported, not yet re-run by the lead): test --lib desktop_acme 238 passed on re-run; close_tab tests 7 passed; clippy -D warnings exit 0
Verification Results: NOT_RUN: Win10 manual acceptance (spec D2 items 1-15), non-Windows build, real DragMove modal loop
Unresolved Issues: see below
Handoff Notes: lead removes the Cargo.toml [patch] after AcmeUI merges, then bumps 4 acme-* revs and regenerates Cargo.lock
```

## 待處理
1. `chrome::tests::tooltip_is_hidden_over_tabs_and_while_a_dialog_is_open` 曾失敗一次，重跑通過，根因未查（agent 疑為 B1 編輯中的競態）。
2. `Dialog::CloseTab` 按 Enter 為取消（與 ClosePane 一致），待裁決。
3. `can_close_tab` 固定為 true；舊 daemon 會回「not supported」提示，不會誤關。
4. 選單開啟時吞掉所有按鍵，包括 Ctrl+Shift+Space。
5. 右鍵或中鍵於 TitleDrag 的邊界行為未加測試。
