//! Event-loop wake-ups from the backend thread, and (Windows) the single-instance
//! activation hook shared with the Slint shell.
use super::state::{Controller, Wake};
use bevy::prelude::*;
use bevy::winit::{EventLoopProxyWrapper, WinitUserEvent};
use std::sync::Arc;

/// Startup: let the backend worker wake the reactive winit loop when it publishes.
pub fn install_repaint(ctrl: Res<Controller>, wake: Res<Wake>, proxy: Res<EventLoopProxyWrapper>) {
    let wake = wake.clone();
    let proxy = (**proxy).clone();
    ctrl.get().set_repaint_callback(Arc::new(move || {
        wake.raise();
        let _ = proxy.send_event(WinitUserEvent::WakeUp);
    }));
}

#[cfg(windows)]
pub use windows_activation::*;

#[cfg(windows)]
mod windows_activation {
    use super::*;
    use crate::desktop_lifecycle::PrimaryInstance;
    use bevy::window::PrimaryWindow;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Keeps the single-instance pipe alive for the life of the window.
    #[derive(Resource)]
    pub struct Instance(pub Mutex<PrimaryInstance>);

    #[derive(Resource, Clone, Default)]
    pub struct Activate(pub Arc<AtomicBool>);

    pub fn start_instance(
        instance: Res<Instance>,
        activate: Res<Activate>,
        proxy: Res<EventLoopProxyWrapper>,
    ) {
        let flag = activate.0.clone();
        let proxy = (**proxy).clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            flag.store(true, Ordering::Release);
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        });
        let mut guard = instance.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(error) = guard.start(hook) {
            bevy::log::warn!("single-instance activation unavailable: {error}");
        }
    }

    pub fn raise(activate: Res<Activate>, mut window: Single<&mut Window, With<PrimaryWindow>>) {
        if activate.0.swap(false, Ordering::AcqRel) {
            window.set_minimized(false);
            window.focused = true;
        }
    }
}
