//! Sample daemon frame for headless shell tests.
//! Set `CREWDESK_SNAPSHOT_OUT=/path/file.ppm` to keep the image for visual review.
use crate::desktop_protocol::GridFrame;
use serde_json::{Value, json};

fn row(row: u16, text: &str, fg: Value) -> Value {
    let mut cells: Vec<Value> = Vec::new();
    for ch in text.chars() {
        let wide = unicode_width::UnicodeWidthChar::width(ch) == Some(2);
        cells.push(json!({"text": ch.to_string(), "width": if wide { 2 } else { 1 }, "fg": fg, "bg": "default",
            "attrs": {"bold": false, "dim": false, "italic": false, "underline": false, "inverse": false}}));
        if wide {
            cells.push(json!({"text": "", "width": 0, "fg": "default", "bg": "default",
                "attrs": {"bold": false, "dim": false, "italic": false, "underline": false, "inverse": false}}));
        }
    }
    json!({"row": row, "wrapped": false, "cells": cells})
}

fn pane(id: u64, rows: Vec<Value>) -> Value {
    json!({"pane_id": id, "grid_epoch": 1, "revision": 1, "rows": 20, "cols": 60,
        "cursor": {"row": 3, "col": 2, "visible": true, "shape": "block", "blink": false},
        "modes": {"alternate_screen": false, "application_cursor": false, "application_keypad": false,
                  "bracketed_paste": false, "mouse_protocol": "none", "mouse_encoding": "default"},
        "history": {"epoch": 0, "available_rows": 100}, "row_data": rows})
}

pub fn sample_frame() -> GridFrame {
    let green = json!({"indexed": 2});
    let blue = json!({"indexed": 12});
    serde_json::from_value(json!({
        "daemon_epoch": "e1", "view_revision": 1, "viewport": {"cols": 120, "rows": 36},
        "workspaces": [{"workspace_id": 1, "name": "CrewDesk"}, {"workspace_id": 2, "name": "Luna"}],
        "tabs": [{"tab_id": 1, "workspace_id": 1, "title": "build", "state": "working"},
                 {"tab_id": 2, "workspace_id": 1, "title": "review", "state": "blocked"}],
        "pane_metadata": [
            {"pane_id": 1, "title": "builder", "agent": "codex", "state": "working", "autofocus": true},
            {"pane_id": 2, "title": "reviewer", "agent": "claude", "state": "blocked", "autofocus": false}],
        "active_workspace": 1, "active_tab": 1, "active_pane": 1,
        "focus": {"autofocus": true, "composition_pane": null},
        "layouts": [{"pane_id": 1, "tab_id": 1, "row": 0, "col": 0, "rows": 36, "cols": 60},
                    {"pane_id": 2, "tab_id": 1, "row": 0, "col": 60, "rows": 36, "cols": 60}],
        "panes": [
            pane(1, vec![row(0, "$ cargo test collab", green.clone()), row(1, "running 18 tests", json!("default")),
                         row(2, "test result: ok. 18 passed", green), row(3, "$ ", json!("default"))]),
            pane(2, vec![row(0, "> review src/collab/lease.rs", blue), row(1, "等待你的核准 (blocked)", json!({"indexed": 11})),
                         // Claude Code chrome glyphs that Consolas lacks (symbol runs).
                         row(2, "⏺ Bash(cargo test)", json!("default")), row(3, "  ⎿ ok ✻ Brewing…", json!("default"))])]
    }))
    .expect("sample frame matches the grid schema")
}
