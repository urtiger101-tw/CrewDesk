# P1 Implementation Report: Compact Sidebar & Useful Empty States

## 1. Implementation Plan
- **Pinned footer optimization**: Reduce footer height from 3-row layout (`FOOTER_H = 110.0`) to 2-row layout (`COMPACT_FOOTER_H = 62.0`) by placing Settings and `+ Add machine` side-by-side when `col.w >= 180.0`. Preserve stacked fallback for narrow widths (`col.w < 180.0`).
- **Compact-height allocation**: In compact heights (e.g. 720x440 where body height is 352px), the 48px saved from the footer directly expands available content height from 204px to 252px. Proportional clamping preserves workspaces, agents, and recent session lists without clipping lower buttons.
- **Bilingual Recent empty state**: When `recent_groups` is empty and Recent is expanded, display clear bilingual guidance ("No recent sessions" / "尚無最近工作階段" and "Past sessions appear here to resume" / "過去的工作階段會顯示在此以供恢復"). Ensure no false `Resume` hits are registered and drawing commands stay within recent list clipping bounds.
- **Physical capacity limitation analysis**: In 720x440 with a 3-section layout, available content height (252px) cannot accommodate 4 simultaneous visible agent rows (202px alone without headers/spacing) alongside Workspaces and Recent. 1–2 rows are visible simultaneously with scrolling to reach all agents. Confirmed and tested without claiming 4 simultaneous rows.

## 2. Files and Functions Changed
- `src/desktop_acme/sidebar.rs`:
  - `footer_height(w: f32) -> f32`: computes compact footer height (62.0px) for side-by-side buttons when `w >= 180.0`, falling back to stacked (96.0px).
  - `sidebar()`: uses `footer_height`, reclaims 48px into `content_bottom`, renders Settings and `+ Add machine` side-by-side.
  - `layout_section()`: returns `y + CONTROL_H + ROW_GAP` to align layout and action controls cleanly.
  - `recent_section()`: draws bilingual empty-state guidance when `recent_groups.is_empty()`.
- `src/desktop_acme/sidebar_tests.rs`:
  - `compact_720x440_sidebar_places_settings_and_add_machine_side_by_side`: validates 720x440 bounds, horizontal side-by-side placement, hit testing in both English and zh-TW.
  - `recent_empty_state_shows_bilingual_guidance_and_no_clickable_items`: validates absence of `Resume` hits and presence of bilingual text primitives.
  - `compact_720x440_sidebar_populated_lists_scroll_and_clip_cleanly`: validates scrolling tree, agents, and recent lists without overlapping footer buttons.
  - `compact_720x440_sidebar_agent_capacity_and_four_row_limitation`: explicitly verifies and documents the 1–2 simultaneous visible row limitation in the 3-section layout.

## 3. Verification & Test Evidence
- Formatting: `cargo +1.96.1 fmt --manifest-path D:\CrewDesk\target\r14-p1\Cargo.toml --all -- --check` -> Exit Code 0.
- Focused sidebar tests: `cargo +1.96.1 test --manifest-path D:\CrewDesk\target\r14-p1\Cargo.toml --lib desktop_acme::sidebar::tests` -> 22 passed, 0 failed, 0 warnings.
  - `test desktop_acme::sidebar::tests::empty_tree_registers_no_tree_hits ... ok`
  - `test desktop_acme::sidebar::tests::collapsing_recent_keeps_its_toggle_and_refresh_but_hides_groups ... ok`
  - `test desktop_acme::sidebar::tests::scrolled_out_recent_rows_register_nothing ... ok`
  - `test desktop_acme::sidebar::tests::pending_recent_item_is_not_clickable ... ok`
  - `test desktop_acme::sidebar::tests::collapsed_workspace_hides_its_tabs_and_panes ... ok`
  - `test desktop_acme::sidebar::tests::workspace_row_registers_its_toggle_and_lower_sections ... ok`
  - `test desktop_acme::sidebar::tests::collapsed_tab_hides_its_panes_but_keeps_its_row ... ok`
  - `test desktop_acme::sidebar::tests::tab_without_panes_has_no_chevron ... ok`
  - `test desktop_acme::sidebar::tests::workspaces_are_flat_and_only_the_selected_tree_is_drawn ... ok`
  - `test desktop_acme::sidebar::tests::tab_row_switches_while_its_chevron_toggles ... ok`
  - `test desktop_acme::sidebar::tests::pane_row_focuses_and_close_button_sits_on_top ... ok`
  - `test desktop_acme::sidebar::tests::long_tree_is_clipped_above_the_lower_sections ... ok`
  - `test desktop_acme::sidebar::tests::recent_rows_below_the_list_register_nothing ... ok`
  - `test desktop_acme::sidebar::tests::state_groups_keep_blocked_and_unknown_agents_selectable_in_order ... ok`
  - `test desktop_acme::sidebar::tests::compact_720x440_sidebar_places_settings_and_add_machine_side_by_side ... ok`
  - `test desktop_acme::sidebar::tests::recent_empty_state_shows_bilingual_guidance_and_no_clickable_items ... ok`
  - `test desktop_acme::sidebar::tests::recent_group_toggle_hides_items_when_collapsed ... ok`
  - `test desktop_acme::sidebar::tests::compact_720x440_sidebar_agent_capacity_and_four_row_limitation ... ok`
  - `test desktop_acme::sidebar::tests::compact_720x440_sidebar_populated_lists_scroll_and_clip_cleanly ... ok`
  - `test desktop_acme::sidebar::tests::scrolling_the_tree_reaches_its_last_rows_and_reports_metrics ... ok`
  - `test desktop_acme::sidebar::tests::scrolling_agents_reaches_the_last_row_without_moving_bottom_entries ... ok`
  - `test desktop_acme::sidebar::tests::bottom_entries_fit_smallest_window_and_do_not_overlap_list_hits ... ok`

## 4. Remaining Limitations
- Four simultaneous visible agent rows cannot fit in the 3-section layout at 720x440 without scrolling, as 4 agent rows alone require 202px out of 252px total available content height. A single-section segmented switcher view would be required for 4 simultaneous rows, which is deferred as model/host fields are frozen. All 4 rows are cleanly accessible via scrolling (`agent_scroll`).

## 5. Shared Report Block
```text
Agent Role: Implementer (P1 agy)
Instruction File: D:/CrewDesk/agents/implementer/AGENTS.md
Assigned Task: R14 P1 Compact sidebar allocation, footer compaction (Settings/Add machine side-by-side), Recent bilingual empty-state guidance
Files Modified: src/desktop_acme/sidebar.rs, src/desktop_acme/sidebar_tests.rs, docs/team/r14-usability-subagents/p1-report.md
Tests Executed: cargo +1.96.1 fmt --all --check, cargo +1.96.1 test --lib desktop_acme::sidebar::tests
Verification Results: 22 passed; 0 failed; 0 warnings; cargo fmt clean
Unresolved Issues: None for sidebar slice
Handoff Notes: Proceeding to follow-up assignment: controller model configuration, task entry for controller assignment, and agent communication per p1-controller-brief.md and controller-contract.md.
```
