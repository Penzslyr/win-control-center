//! Applies game profiles while the app runs.

use crate::state::{lock, AppState};
use crate::watcher::{Event, Worker};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};
use wcc_core::gaming::{GameRules, GameSession, Keeper, WindowsProcesses};
use windows::core::Owned;
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};

const CHANGED: &str = "gaming-changed";

type Shared = Arc<Mutex<Keeper<WindowsProcesses>>>;

pub struct GameWatch {
    keeper: Shared,
    worker: Mutex<Option<Worker>>,
    app: OnceLock<AppHandle>,
}

impl GameWatch {
    pub fn new(path: PathBuf) -> Self {
        Self {
            keeper: Arc::new(Mutex::new(Keeper::new(WindowsProcesses, path))),
            worker: Mutex::new(None),
            app: OnceLock::new(),
        }
    }

    pub fn attach(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    /// Replaces the running rules. `None` stops watching and undoes what is in effect.
    pub fn configure(&self, rules: Option<GameRules>) {
        let mut worker = lock(&self.worker);
        *worker = None;
        let is_active = rules.is_some();
        lock(&self.keeper).set_rules(rules);
        if is_active {
            let keeper = self.keeper.clone();
            let app = self.app.get().cloned();
            *worker = Some(Worker::start(move |sender, events| {
                work(&sender, &events, &keeper, app)
            }));
        }
    }

    pub fn session(&self) -> GameSession {
        lock(&self.keeper).session()
    }
}

fn work(sender: &Sender<Event>, events: &Receiver<Event>, keeper: &Shared, app: Option<AppHandle>) {
    while let Ok(Event::Look) = events.recv() {
        let outcome = lock(keeper).look();
        for pid in outcome.started {
            look_after_exit(pid, sender.clone());
        }
        let Some(app) = &app else { continue };
        if outcome.ended {
            app.state::<AppState>().resume_services();
        }
        if outcome.changed {
            let _ = app.emit(CHANGED, ());
        }
    }
}

/// A game that closes in the background does not change the front window, so its end is
/// waited for. Where that is not allowed, the next window change will reveal it.
fn look_after_exit(pid: u32, sender: Sender<Event>) {
    std::thread::spawn(move || unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(*Owned::new(process), INFINITE);
            let _ = sender.send(Event::Look);
        }
    });
}
