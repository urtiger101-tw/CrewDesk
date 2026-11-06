//! ECS resources around the shared controller.
use crate::desktop_view::controller::App;
use bevy::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The shared controller. `App` is `Send` but not `Sync`, hence the mutex; only the
/// main-schedule systems touch it, so the lock is never contended.
#[derive(Resource)]
pub struct Controller(Mutex<App>);

impl Controller {
    pub fn new(app: App) -> Self {
        Self(Mutex::new(app))
    }

    pub fn get(&self) -> MutexGuard<'_, App> {
        // A panic while holding the lock already aborts the frame; keep going with
        // whatever state the controller had.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Set from the backend worker thread when a new `GuiState` is published.
#[derive(Resource, Clone, Default)]
pub struct Wake(pub Arc<AtomicBool>);

impl Wake {
    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }

    pub fn raise(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Bumped whenever the controller state changed and the view must be rebuilt.
#[derive(Resource, Default)]
pub struct ViewDirty(pub bool);

/// Shell-local UI state that is not part of the daemon frame.
#[derive(Resource, Default)]
pub struct ShellUi {
    /// IME preedit text shown at the cursor of the focused pane.
    pub preedit: String,
    /// Rename prompt buffer while the dialog is open.
    pub rename: Option<String>,
    pub about_open: bool,
}
