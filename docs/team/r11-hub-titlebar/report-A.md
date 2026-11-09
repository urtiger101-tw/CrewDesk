# Report A：AcmeUI 無框視窗（主控代存；實作者無法寫此檔）

狀態：PARTIAL。worktree `D:\AcmeUI-r11-frameless`，分支 `feat/frameless-window`，基底 8b2566e，未 commit。

```text
Agent Role: implementer A (desktop GUI engineer)
Instruction File: D:\CrewDesk\AGENTS.md; agents/implementer/AGENTS.md not re-read in this run
Assigned Task: spec-titlebar.md section A
Files Modified: crates/acme-platform/src/{lib.rs,waker.rs}; apps/{playground,gallery,acme-gallery}/src/main.rs
Tests Executed: agent reported fmt, cargo check, clippy -D warnings exit 0; cargo test NOT_RUN by the agent
Verification Results: manual Windows acceptance items 1-7 NOT_RUN; cross-target, sdk-consumer, acme-ui all-features NOT_RUN
Unresolved Issues: cargo test not completed by the agent (one earlier run exit 137, cause unknown)
Handoff Notes: WindowRequest no longer implements Eq (ShowSystemMenu holds f32). spec C1 errors: sdk-consumer needs no change; apps/acme-gallery/src/main.rs:1041 was the missing literal.
```

## 主控複驗（2026-11-09）

- `cargo test --locked -p acme-platform`：55 passed、0 failed、1 doctest ignored，exit 0。
- `cargo fmt --all -- --check`：exit 0。
- diff 搜尋 `unsafe`、`Command::`、`std::process`、`http`、`unwrap()`、`env::`：無新增。
- 仍未跑：Windows 實機驗收 1–7、跨平台目標、`--workspace` 全測試。獨立審查待與 B 合併進行。

## 公開 API

```rust
// acme_platform
pub struct WindowConfig { /* existing */ pub decorations: bool, pub undecorated_shadow: bool } // both default true
pub use waker::{CursorIcon, ResizeEdge, Waker, WindowRequest};
pub enum PlatformEvent { /* existing */ MaximizedChanged { window: WindowId, maximized: bool } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResizeEdge { North, South, East, West, NorthEast, NorthWest, SouthEast, SouthWest }
pub enum CursorIcon { /* existing */ ResizeNwSe, ResizeNeSw }

#[derive(Clone, Debug, PartialEq)]
pub enum WindowRequest {
    SetTitle(String), Focus, Minimize, Close, SetImeAllowed(bool), SetCursor(CursorIcon),
    ToggleMaximize, SetMaximized(bool), DragMove, DragResize(ResizeEdge),
    ShowSystemMenu { x: f32, y: f32 }, // logical client coordinates
}
```

`MaximizedChanged` 於 `Resized` 之前送出，首次觀測必送，其後僅狀態翻轉時送。
