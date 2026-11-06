//! Headless render of the shell with a sample frame, using Slint's software renderer.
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
            pane(2, vec![row(0, "> review src/collab/lease.rs", blue), row(1, "等待你的核准 (blocked)", json!({"indexed": 11}))])]
    }))
    .expect("sample frame matches the grid schema")
}

#[cfg(test)]
mod tests {
    use super::super::{Shell, ui::AppState};
    use crate::desktop_model::{AgentRow, DesktopBackend, GuiAction, GuiState};
    use crate::desktop_protocol::PaneState;
    use slint::ComponentHandle;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::rc::Rc;
    use std::sync::Arc;

    struct Platform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }

    struct Once(Option<GuiState>);
    impl DesktopBackend for Once {
        fn poll(&mut self) -> Option<GuiState> {
            self.0.take()
        }
        fn send(&mut self, _: GuiAction) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn shell_renders_sample_frame_headless() {
        let (w, h) = (1280u32, 800u32);
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Platform(window.clone()))).unwrap();
        let state = GuiState {
            frame: Some(Arc::new(super::sample_frame())),
            connection: crate::desktop_model::ConnectionState::Connected,
            autofocus: "blocked".into(),
            agents: vec![
                AgentRow {
                    pane_id: 1,
                    title: "builder".into(),
                    state: PaneState::Working,
                    tab_id: 1,
                },
                AgentRow {
                    pane_id: 2,
                    title: "reviewer".into(),
                    state: PaneState::Blocked,
                    tab_id: 1,
                },
            ],
            ..Default::default()
        };
        let zh = std::env::var("CREWDESK_SNAPSHOT_ZH").is_ok();
        let shell = Shell::new(Box::new(Once(Some(state))), zh).unwrap();
        shell.ui.show().unwrap();
        window.set_size(slint::PhysicalSize::new(w, h));
        // `Shell::new` already pulled the published state.
        super::super::bridge::apply(&shell.ui, &shell.app.borrow());
        assert_eq!(
            slint::Model::row_count(&shell.ui.global::<AppState>().get_panes()),
            2
        );
        if std::env::var("CREWDESK_SNAPSHOT_ABOUT").is_ok() {
            shell.ui.global::<AppState>().set_about_open(true);
        }
        slint::platform::update_timers_and_animations();
        let mut buffer = vec![slint::Rgb8Pixel::default(); (w * h) as usize];
        window.draw_if_needed(|r| {
            r.render(&mut buffer, w as usize);
        });
        let distinct: std::collections::HashSet<_> =
            buffer.iter().map(|p| (p.r, p.g, p.b)).collect();
        assert!(
            distinct.len() > 50,
            "render looks empty: {} colours",
            distinct.len()
        );
        if let Ok(path) = std::env::var("CREWDESK_SNAPSHOT_OUT") {
            let bytes: Vec<u8> = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
            std::fs::write(
                path,
                [format!("P6 {w} {h} 255\n").into_bytes(), bytes].concat(),
            )
            .unwrap();
        }
    }
}
