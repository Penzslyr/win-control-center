#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod commands;
mod gaming;
mod power;
mod shell;
mod state;
mod watcher;

use state::AppState;
use tauri::{Manager, RunEvent};

fn main() {
    let state = AppState::new().unwrap_or_else(|e| panic!("startup failed: {}", e.message));
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            shell::show_window(app)
        }))
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::history,
            commands::get_settings,
            commands::save_settings,
            commands::helper_connected,
            commands::list_restore_points,
            commands::create_restore_point,
            commands::rollback,
            commands::keep_interrupted,
            commands::revert_all,
            commands::non_default,
            commands::restore_defaults,
            commands::self_test,
            commands::startup_items,
            commands::set_startup,
            commands::autostart,
            commands::set_autostart,
            commands::power_state,
            commands::use_power_plan,
            commands::running_apps,
            commands::tweaks,
            commands::apply_tweaks,
            commands::turn_off_tweak,
            commands::open_store,
            commands::clean_scan,
            commands::clean,
            commands::drives,
            commands::analyze_folder,
            commands::cancel_analysis,
            commands::find_leftovers,
            commands::recycle_leftovers,
            commands::show_in_explorer,
            commands::open_storage_settings,
            commands::run_rescue_tool,
            commands::export_profile,
            commands::read_profile,
            commands::updates_paused_until,
            commands::pause_updates,
            commands::network_adapters,
            commands::set_acknowledge,
            commands::ping_report,
            commands::measure_ping,
            commands::use_latest_ping,
            commands::gaming_state,
            commands::pause_services,
            commands::hardware_readings,
            commands::close_hardware,
            commands::physical_drives,
            commands::drive_details,
            commands::throttling,
            commands::installed_apps,
            commands::search_apps,
            commands::app_queue,
            commands::start_apps,
            commands::stop_apps,
            commands::export_apps,
            commands::read_apps,
        ])
        .setup(|app| {
            shell::create_tray(app.handle())?;
            let state = app.state::<AppState>();
            state.power.attach(app.handle().clone());
            state.power.configure(state.settings().active_power_rules());
            state.gaming.attach(app.handle().clone());
            state.gaming.configure(state.settings().active_game_rules());
            if !shell::starts_hidden() {
                shell::show_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the application could not start")
        .run(|app, event| {
            // Without a window the WebView is gone and only this small process remains.
            match event {
                RunEvent::ExitRequested {
                    code: None, api, ..
                } if shell::keeps_running(app) => api.prevent_exit(),
                // Leaves the user's own power plan active and programs as they were.
                RunEvent::Exit => {
                    let state = app.state::<AppState>();
                    state.power.configure(None);
                    state.gaming.configure(None);
                }
                _ => {}
            }
        });
}
