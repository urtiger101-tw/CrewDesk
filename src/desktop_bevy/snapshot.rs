//! Offscreen render of the shell with the sample frame (no window): the camera draws
//! into an image that is read back and written as PPM. Needs a GPU adapter, so it only
//! runs when `CREWDESK_BEVY_SNAPSHOT_OUT=/path/file.ppm` is set (build with
//! `--features bevy-gles` on machines that only have software GL).
use super::world_tests::sample_backend;
use crate::desktop_view::controller::App as Controller;
use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::ExitCondition;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SIZE: (u32, u32) = (1360, 860);

#[derive(Resource)]
struct Target(Handle<Image>);

fn camera(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let image = Image::new_target_texture(SIZE.0, SIZE.1, TextureFormat::Rgba8UnormSrgb, None);
    let handle = images.add(image);
    commands.spawn((
        Camera2d,
        IsDefaultUiCamera,
        RenderTarget::Image(handle.clone().into()),
    ));
    commands.insert_resource(Target(handle));
}

fn ppm(image: &Image) -> Option<Vec<u8>> {
    let data = image.data.as_ref()?;
    let (w, h) = (image.width(), image.height());
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for px in data.chunks_exact(4) {
        out.extend_from_slice(&px[..3]);
    }
    Some(out)
}

#[test]
fn shell_renders_sample_frame_offscreen() {
    let Ok(path) = std::env::var("CREWDESK_BEVY_SNAPSHOT_OUT") else {
        eprintln!("skipped: set CREWDESK_BEVY_SNAPSHOT_OUT to render");
        return;
    };
    let (backend, _) = sample_backend();
    let mut app = bevy::app::App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>(),
    )
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::from_millis(5)));
    super::install(&mut app, Controller::new(backend, false));
    app.add_systems(Startup, camera);
    // `App::run` normally does this; required before driving `update` by hand.
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let shot: Arc<Mutex<Option<Image>>> = Arc::default();
    for frame in 0..400 {
        app.update();
        if frame == 30 {
            let handle = app.world().resource::<Target>().0.clone();
            let slot = shot.clone();
            app.world_mut().spawn(Screenshot::image(handle)).observe(
                move |captured: On<ScreenshotCaptured>| {
                    *slot.lock().unwrap() = Some(captured.image.clone());
                },
            );
        }
        if shot.lock().unwrap().is_some() {
            break;
        }
    }
    let image = shot.lock().unwrap().take().expect("screenshot captured");
    let bytes = ppm(&image).expect("CPU image data");
    // Not a blank frame: the backdrop, glass and text produce many distinct colours.
    std::fs::write(&path, &bytes).expect("write snapshot");
    let distinct: std::collections::HashSet<&[u8]> = bytes[20..].chunks_exact(3).collect();
    assert!(distinct.len() > 64, "only {} colours", distinct.len());
}
