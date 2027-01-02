#![cfg_attr(windows, windows_subsystem = "windows")]

mod anim_trigger;
mod behavior;
pub mod coat;
mod coat_mask;
mod coat_palette;
mod config;
mod debug_menu;
mod device_sync;
mod demo_behavior;
mod engine;
mod dragon_motion;
mod frame_clock;
mod gait;
mod turtle_motion;
mod gesture;
mod manifest;
mod pet_traits;
mod physics;
mod power;
mod pose_cache;
mod settings_channel;
mod speech;
mod sprite_map;
mod storage;
mod terrestrial_behavior;
mod user_config;
mod update;
mod drag_light;
mod vivarium;
mod weather;
mod window_tracking;

#[cfg(target_os = "macos")]
mod macos_assets;

#[cfg(target_os = "macos")]
mod macos_wm;

#[cfg(target_os = "macos")]
mod macos_runtime;

#[cfg(target_os = "windows")]
mod windows_wm;

#[cfg(target_os = "windows")]
mod windows_assets;

#[cfg(target_os = "windows")]
mod windows_runtime;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if matches!(mode.as_str(), "--cage-library" | "--sync-status" | "--vivarium-editor") {
        if let Err(e) = vivarium::library::run(
            &std::env::args().nth(2).unwrap_or_default(),
            &mode,
        ) {
            eprintln!("Cannot open window: {e}");
        }
        return;
    }
    #[cfg(windows)]
    velopack::VelopackApp::build().set_auto_apply_on_startup(false).run();
    #[cfg(target_os = "macos")]
    macos_runtime::run();

    #[cfg(target_os = "windows")]
    windows_runtime::run();
}
