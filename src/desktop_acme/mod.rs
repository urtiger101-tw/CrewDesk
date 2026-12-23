//! AcmeUI-Native desktop shell. The daemon owns PTYs, VT state and layout; this module
//! paints `crewdesk-grid` frames with AcmeUI and forwards input through `DesktopBackend`.
//! Modules: `app` (controller), `view` (frame -> view model), `paint` (text/shape
//! painting), `canvas` (chrome widgets + hit regions), `theme` (AcmeUI semantic tokens),
//! `grid` (cell runs), `palette`, `input` (key mapping), `selection`, `caret`.

mod agent_session_float;
mod app;
mod attention_flash;
mod canvas;
mod caption;
mod caret;
mod chrome;
mod controller;
mod dialogs;
mod drag;
mod frame;
mod geometry;
mod grid;
mod host;
pub mod image_float;
mod input;
mod lan;
mod launch;
mod menu;
mod model;
mod paint;
mod palette;
mod pane_resize;
mod paste;
mod prefs;
mod selection;
mod shortcuts;
mod sidebar;
#[cfg(test)]
mod snapshot;
mod subagent_float;
mod terminal;
mod theme;
mod tree;
mod view;

use crate::desktop_model::DesktopBackend;

#[cfg(windows)]
/// Called from another thread when a second launch asks this window to come forward.
pub type Activate = std::sync::Arc<dyn Fn() + Send + Sync>;

pub struct Shell {
    host: host::Host,
    remote: host::Remote,
}

impl Shell {
    pub fn new(mut backend: Box<dyn DesktopBackend>, zh: bool) -> anyhow::Result<Self> {
        let remote = host::Remote::default();
        // Event-driven refresh: the backend worker wakes the UI thread only when it has
        // published a new state; no frame-rate polling loop.
        let wake = remote.clone();
        backend.set_repaint_callback(std::sync::Arc::new(move || wake.wake()));
        let mut app = app::App::new(backend, zh);
        app.poll();
        let config = acme_platform::WindowConfig {
            title: "CrewDesk".into(),
            width: 1280.0,
            height: 800.0,
            min_width: Some(720.0),
            min_height: Some(440.0),
            // Windows draws its own titlebar (host.rs `custom_caption`); the other platforms
            // keep the native one and CrewDesk's caption and edge code stays off.
            decorations: !cfg!(windows),
            undecorated_shadow: true,
            ..acme_platform::WindowConfig::default()
        };
        Ok(Self {
            host: host::Host::new(app, remote.clone(), config).with_prefs(prefs::path()),
            remote,
        })
    }

    /// Restore saved window bounds (logical outer position and size).
    pub fn set_bounds(&mut self, position: [f32; 2], size: [f32; 2]) {
        self.host.set_bounds(
            (f64::from(position[0]), f64::from(position[1])),
            (f64::from(size[0]), f64::from(size[1])),
        );
    }

    #[cfg(windows)]
    /// Thread-safe hook that raises and focuses the window.
    pub fn activator(&self) -> Activate {
        let remote = self.remote.clone();
        std::sync::Arc::new(move || remote.activate())
    }

    pub fn run(self) -> anyhow::Result<()> {
        acme_platform::run(self.host)
            .map_err(|error| anyhow::anyhow!("could not open the native desktop: {error}"))
    }
}
