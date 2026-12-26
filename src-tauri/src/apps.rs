//! Installs and updates apps in the background, also while the window is closed.

use crate::shell;
use crate::state::AppState;
use tauri::{AppHandle, Emitter, Manager};
use wcc_core::ApiError;
use wcc_protocol::Request;
use wcc_winget::queue::{AppJob, AppTask, Progress};

const CHANGED: &str = "apps-changed";

pub fn start(app: &AppHandle, tasks: Vec<AppTask>) {
    let queue = app.state::<AppState>().apps.clone();
    if queue.add(tasks) {
        shell::update_tray(app);
        let app = app.clone();
        std::thread::spawn(move || {
            create_restore_point(&app.state::<AppState>());
            let handle = app.clone();
            queue.work(run, move || {
                let _ = handle.emit(CHANGED, ());
            });
            shell::close_if_unused(&app);
        });
    }
    let _ = app.emit(CHANGED, ());
}

fn create_restore_point(state: &AppState) {
    if !state.settings().restore_point_before_changes {
        return;
    }
    if let Err(e) = state.helper(&Request::CreateRestorePoint) {
        // Whoever declines wants the restore point or nothing at all.
        if e.code == "uacDeclined" {
            state.apps.stop();
        }
        state.apps.no_restore_point(e.message);
    }
}

fn run(job: &AppJob, progress: Progress) -> Result<bool, ApiError> {
    #[cfg(debug_assertions)]
    if wcc_core::paths::test_dir().is_some() {
        return pretend(job, progress);
    }
    let stop = progress.clone();
    wcc_winget::run(
        &job.id,
        job.action,
        move |p| progress.report(p),
        move || stop.should_stop(),
    )
}

/// Tests must never install anything on the PC they run on.
#[cfg(debug_assertions)]
fn pretend(job: &AppJob, progress: Progress) -> Result<bool, ApiError> {
    use wcc_winget::{AppProgress, AppStep};
    for (step, last) in [(AppStep::Downloading, 100), (AppStep::Installing, 30)] {
        for percent in (0..=last).step_by(10) {
            if progress.should_stop() {
                return Err(ApiError::new("cancelled", "Cancelled."));
            }
            progress.report(AppProgress { step, percent });
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    match job.name.len() % 3 {
        0 => Err(ApiError::new("winget", "This failure is part of a test.")),
        n => Ok(n == 1),
    }
}
