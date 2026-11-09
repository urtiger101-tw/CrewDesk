# Report B1：標題列繪製（主控代存）

```text
Agent Role: implementer B1
Instruction File: AGENTS.md; spec-titlebar.md B1-B4, D1 (agents/implementer/AGENTS.md reported absent by the agent)
Assigned Task: WT-style titlebar, caption buttons, menus, CloseTab dialog, window frame, tooltips, Face::Icon
Files Modified: src/desktop_acme/{chrome.rs,chrome_tests.rs,paint.rs} (uncommitted)
Tests Executed (agent-reported, not yet re-run by the lead): test --lib desktop_acme::chrome 46 passed; rustfmt on owned files exit 0; clippy -D warnings exit 0
Verification Results: NOT_RUN: Win10 visual check at 100%/150% DPI, both themes, widths 720/1280/1920, icon font on a real machine
Unresolved Issues: see below
Handoff Notes: paint order panes > statusbar > titlebar > caption_buttons > menu > dialog (rect from TITLEBAR_H) > window_frame
```

## 待處理
1. `chrome.rs` 1482 行，超過 800 行上限。選單區（約 150–340、560–720 行）須拆到 `menu.rs`，待 B2 完成後由主控加 `mod menu;`。
2. 無 `ButtonKind::Danger`，關閉分頁的確認鈕暫用 Accent，與關閉窗格一致。
3. 關閉分頁對話框不顯示窗格數（`Dialog::CloseTab` 僅有 `tab_id`、`title`）。
4. `host_hue` 暫有 `#[allow(dead_code)]`，host 建 `HostBadge` 時移除。

## 給 B2
- 新分頁選單列註冊 `NewTabFrom(id)`；溢出選單列註冊 `SelectMenuItem(i)`，`i` 為 `menu_items(kind, model)` 索引。
- 鍵盤移動須略過 `enabled == false` 的列。
- `Scene::with_clear` 須用主題 `background`，作用中分頁才會與內容相連。
- `EDGE`、`CORNER`、`DRAG_THRESHOLD` 定義於 `frame.rs`。
