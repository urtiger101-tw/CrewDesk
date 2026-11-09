日期時間：file-tools-only 環境未提供可讀本機時鐘，未臆造時間戳。
任務摘要：僅修正 lan_tests.rs 的 E0616，以實際 dialog hit region 保留 Copy 可用性斷言。

```text
Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: 修正 lan_tests.rs 私有 ChromeButton.action 存取，保留原斷言意義。
Files Modified: src/desktop_acme/lan_tests.rs（僅 background_poll_keeps_buttons_copy_and_layout_available）；另存本報告。
Tests Executed: 0；遵守 file-tools-only，未執行建置、fmt、clippy 或測試。
Verification Results: 改為繪製 dialog，斷言已註冊且寬高皆大於零的 UiAction::Lan(Action::Copy) hit region；不再存取 ChromeButton.action。其餘斷言保留，未改生產碼或可見性。
Unresolved Issues: 本次修改尚待主管編譯與測試確認。
Handoff Notes: 主人，請重跑原 clippy 檢查與該回歸測試；除指定測試與本報告外未改其他檔案。
```

報告：`result_r12-lan-settings-e0616.md`
