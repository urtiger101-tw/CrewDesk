//! Bevy desktop shell (`crewdesk-bevy`), a sibling of the Slint shell. The daemon owns
//! PTYs, VT state and layout; this module renders `crewdesk-grid` frames with Bevy UI
//! and forwards input through the shared `desktop_view::controller::App`.
//!
//! Modules: `theme` (glass/metal palette), `widgets` (bundle builders), `chrome`
//! (static layout), `view` (rebuild on change), `panes` + `terminal` (grid runs),
//! `sidebar`, `dialogs`, `actions` (buttons), `input` + `keyboard` (keys/IME),
//! `pointer` (mouse), `sync` (wake-ups, viewport), `lifecycle`, `state`.
// Bevy systems take many queries by design (Bevy's own workspace allows these).
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

mod actions;
mod chrome;
mod dialogs;
mod input;
mod keyboard;
mod lifecycle;
mod panes;
mod pointer;
mod sidebar;
#[cfg(test)]
mod snapshot;
mod state;
mod sync;
mod terminal;
mod theme;
mod view;
mod widgets;
#[cfg(test)]
mod world_tests;

use crate::desktop_model::DesktopBackend;
use crate::desktop_view::controller::App as Controller;
use bevy::prelude::*;
use bevy::winit::WinitSettings;
use std::time::Duration;

pub struct Options {
    pub zh: bool,
    /// Initial logical position and size (Windows restores the Slint bounds logic).
    pub bounds: Option<([f32; 2], [f32; 2])>,
}

fn window(options: &Options) -> Window {
    let mut window = Window {
        title: "CrewDesk".into(),
        ime_enabled: true,
        resolution: (1360, 860).into(),
        ..default()
    };
    if let Some((pos, size)) = options.bounds {
        window.resolution = (size[0].max(640.0) as u32, size[1].max(400.0) as u32).into();
        window.position = WindowPosition::At(IVec2::new(pos[0] as i32, pos[1] as i32));
    }
    window
}

/// Systems and resources, without window/render plugins (tests add them to a bare app).
fn install(app: &mut bevy::app::App, controller: Controller) {
    app.insert_resource(state::Controller::new(controller))
        .init_resource::<state::Wake>()
        .insert_resource(state::ViewDirty(true))
        .init_resource::<state::ShellUi>()
        .add_systems(Startup, chrome::spawn)
        .add_systems(
            Update,
            (
                sync::poll,
                (keyboard::keys, pointer::buttons, pointer::wheel),
                (actions::on_press, actions::hover),
                sync::viewport,
                view::rebuild,
            )
                .chain(),
        );
}

fn build(backend: Box<dyn DesktopBackend>, options: &Options) -> bevy::app::App {
    let mut app = bevy::app::App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(window(options)),
        ..default()
    }))
    // Reactive: redraw on input or backend wake-up, never a continuous frame loop.
    .insert_resource(WinitSettings {
        focused_mode: bevy::winit::UpdateMode::reactive(Duration::from_millis(500)),
        unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(Duration::from_secs(2)),
    })
    .insert_resource(ClearColor(theme::hex(0x0a0f17, 0xff)));
    install(&mut app, Controller::new(backend, options.zh));
    app.add_systems(Startup, (chrome::camera, lifecycle::install_repaint));
    app
}

#[cfg(not(windows))]
pub fn run(backend: Box<dyn DesktopBackend>, options: Options) -> anyhow::Result<()> {
    exit(build(backend, &options).run())
}

#[cfg(windows)]
pub fn run(
    backend: Box<dyn DesktopBackend>,
    options: Options,
    instance: crate::desktop_lifecycle::PrimaryInstance,
) -> anyhow::Result<()> {
    let mut app = build(backend, &options);
    app.insert_resource(lifecycle::Instance(std::sync::Mutex::new(instance)))
        .init_resource::<lifecycle::Activate>()
        .add_systems(Startup, lifecycle::start_instance)
        .add_systems(Update, lifecycle::raise);
    exit(app.run())
}

fn exit(code: AppExit) -> anyhow::Result<()> {
    match code {
        AppExit::Success => Ok(()),
        AppExit::Error(code) => Err(anyhow::anyhow!("the Bevy desktop exited with code {code}")),
    }
}
