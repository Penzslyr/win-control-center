//! Applies power rules while the app runs.

use crate::state::lock;
use crate::watcher::{front_exe, Event, Worker};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use wcc_core::power::{self, PowerRules, PowerState, Reason, Switcher, WindowsPlans};
use wcc_core::Result;

const CHANGED: &str = "power-changed";
/// Switching to another window for a moment should not change the plan back and forth.
const GRACE: Duration = Duration::from_secs(10);

type Shared = Arc<Mutex<Switcher<WindowsPlans>>>;

pub struct PowerSwitch {
    switcher: Shared,
    worker: Mutex<Option<Worker>>,
    app: OnceLock<AppHandle>,
}

impl PowerSwitch {
    pub fn new(path: PathBuf) -> Self {
        Self {
            switcher: Arc::new(Mutex::new(Switcher::new(WindowsPlans, path))),
            worker: Mutex::new(None),
            app: OnceLock::new(),
        }
    }

    pub fn attach(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    /// Replaces the running rules. `None` stops watching and returns to the user's plan.
    pub fn configure(&self, rules: Option<PowerRules>) {
        let mut worker = lock(&self.worker);
        *worker = None;
        let Some(rules) = rules else {
            if let Err(e) = lock(&self.switcher).follow(None) {
                eprintln!("could not return to the original power plan: {e}");
            }
            return;
        };
        let switcher = self.switcher.clone();
        let app = self.app.get().cloned();
        *worker = Some(Worker::start(move |_, events| {
            work(&rules, &events, &switcher, app)
        }));
    }

    /// Runs an action while the user's own plan is active, then lets the rules continue.
    pub fn with_own_plan<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let mut switcher = lock(&self.switcher);
        if switcher.is_switched() {
            switcher.follow(None)?;
        }
        let result = action();
        drop(switcher);
        if let Some(worker) = lock(&self.worker).as_ref() {
            worker.look();
        }
        result
    }

    pub fn state(&self) -> Result<PowerState> {
        Ok(PowerState {
            plans: power::list(),
            active: power::active()?,
            has_battery: power::on_battery().is_some(),
            is_switched: lock(&self.switcher).is_switched(),
        })
    }
}

fn work(rules: &PowerRules, events: &Receiver<Event>, switcher: &Shared, app: Option<AppHandle>) {
    let mut held: Option<Reason> = None;
    let mut leaving: Option<Instant> = None;
    loop {
        let event = match leaving {
            Some(until) => events.recv_timeout(until.saturating_duration_since(Instant::now())),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(Event::Look) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return,
        }
        let front = front_exe();
        let wanted = rules
            .decide(front.as_deref(), power::on_battery())
            // A plan may have been deleted since the rule was made.
            .filter(|(plan, _)| power::name(*plan).is_some());
        let reason = wanted.map(|(_, reason)| reason);
        if held == Some(Reason::App) && reason != Some(Reason::App) {
            let until = *leaving.get_or_insert_with(|| Instant::now() + GRACE);
            if Instant::now() < until {
                continue;
            }
        }
        leaving = None;
        held = reason;
        let before = power::active().ok();
        if let Err(e) = lock(switcher).follow(wanted.map(|(plan, _)| plan)) {
            eprintln!("could not switch the power plan: {e}");
        }
        if power::active().ok() != before {
            if let Some(app) = &app {
                let _ = app.emit(CHANGED, ());
            }
        }
    }
}
