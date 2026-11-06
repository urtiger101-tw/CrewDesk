//! Slint desktop shell. The daemon owns PTYs, VT state and layout; this module renders
//! `crewdesk-grid` frames and forwards input through the existing `DesktopBackend`.
//! Modules: `ui` (generated), `app` (controller), `bridge` (state -> UI), `wiring`
//! (callbacks), `grid` (cell runs), `palette`, `input` (key mapping).
mod app;
mod bridge;
mod grid;
mod input;
mod palette;
#[cfg(test)]
mod snapshot;
mod ui;
mod wiring;

use crate::desktop_model::DesktopBackend;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// Single family names per platform; CJK falls back through the system font list.
fn apply_fonts(ui: &ui::MainWindow, zh: bool) {
    let theme = ui.global::<ui::Theme>();
    let (sans, mono) = if cfg!(windows) {
        (
            if zh {
                "Microsoft JhengHei UI"
            } else {
                "Segoe UI"
            },
            "Consolas",
        )
    } else if cfg!(target_os = "macos") {
        ("Helvetica Neue", "Menlo")
    } else {
        ("Noto Sans", "DejaVu Sans Mono")
    };
    theme.set_ui_font(sans.into());
    theme.set_mono_font(mono.into());
}

#[cfg(windows)]
/// Called from another thread when a second launch asks this window to come forward.
pub type Activate = std::sync::Arc<dyn Fn() + Send + Sync>;

pub struct Shell {
    ui: ui::MainWindow,
    app: Rc<RefCell<app::App>>,
}

thread_local! {
    /// The controller lives on the UI thread; repaint wake-ups find it here.
    static APP: RefCell<Option<Rc<RefCell<app::App>>>> = const { RefCell::new(None) };
}

fn refresh(ui: &ui::MainWindow, slot: &RefCell<Option<Rc<RefCell<app::App>>>>) {
    let Some(app) = slot.borrow().clone() else {
        return;
    };
    let changed = app.borrow_mut().poll();
    if changed {
        bridge::apply(ui, &app.borrow());
    }
}

impl Shell {
    pub fn new(
        mut backend: Box<dyn DesktopBackend>,
        zh: bool,
    ) -> Result<Self, slint::PlatformError> {
        let ui = ui::MainWindow::new()?;
        apply_fonts(&ui, zh);
        // Event-driven refresh: the backend worker wakes the UI thread only when it has
        // published a new state; no frame-rate polling loop.
        let weak = ui.as_weak();
        backend.set_repaint_callback(std::sync::Arc::new(move || {
            let _ = weak.upgrade_in_event_loop(|ui| APP.with(|slot| refresh(&ui, slot)));
        }));
        let app = Rc::new(RefCell::new(app::App::new(backend, zh)));
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        wiring::connect(&ui, &app);
        app.borrow_mut().poll();
        bridge::apply(&ui, &app.borrow());
        Ok(Self { ui, app })
    }

    #[cfg(windows)]
    /// Thread-safe hook that raises and focuses the window.
    pub fn activator(&self) -> Activate {
        let weak = self.ui.as_weak();
        std::sync::Arc::new(move || {
            let _ = weak.upgrade_in_event_loop(|ui| {
                ui.window().set_minimized(false);
                let _ = ui.show();
            });
        })
    }

    #[cfg(windows)]
    pub fn window(&self) -> &slint::Window {
        self.ui.window()
    }

    pub fn run(self) -> Result<(), slint::PlatformError> {
        let result = self.ui.run();
        APP.with(|slot| slot.borrow_mut().take());
        drop(self.app);
        result
    }
}
