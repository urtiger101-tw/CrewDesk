//! Headless render of the shell with a sample frame, using Slint's software renderer.
//! Set `CREWDESK_SNAPSHOT_OUT=/path/file.ppm` to keep the image for visual review.
use super::{Shell, ui::AppState};
use crate::desktop_model::{AgentRow, DesktopBackend, GuiAction, GuiState};
use crate::desktop_protocol::PaneState;
use crate::desktop_view::sample::sample_frame;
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
        frame: Some(Arc::new(sample_frame())),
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
    super::bridge::apply(&shell.ui, &shell.app.borrow());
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
    let distinct: std::collections::HashSet<_> = buffer.iter().map(|p| (p.r, p.g, p.b)).collect();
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
