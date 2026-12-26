use crate::gaming::GameWatch;
use crate::power::PowerSwitch;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use wcc_core::catalog::Catalog;
use wcc_core::hardware::Monitor;
use wcc_core::model::{Scope, SystemInfo};
use wcc_core::pause::{self, Pause, PauseState, WindowsControl};
use wcc_core::safety::{Engine, Store};
use wcc_core::settings::Settings;
use wcc_core::targets::Windows;
use wcc_core::{paths, ApiError};
use wcc_protocol::client::Client;
use wcc_protocol::{Reply, Request, HELPER_EXE};
use wcc_winget::queue::Queue;

pub struct AppState {
    pub catalog: Catalog,
    system: SystemInfo,
    user_sid: String,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    /// Serializes user-scope changes; the helper serializes its own.
    user_lock: Mutex<()>,
    helper: Mutex<Option<Client>>,
    pub power: PowerSwitch,
    pub gaming: GameWatch,
    pub apps: Queue,
    /// Open only while the hardware page is shown.
    pub monitor: Mutex<Option<Monitor>>,
    /// Number of the latest folder scan. An older scan stops when this moves on.
    pub scan: AtomicU64,
}

/// A panic in one command must not disable the others: everything guarded here is
/// either replaced as a whole or re-read from disk.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AppState {
    pub fn new() -> Result<Self, ApiError> {
        let dir = paths::user_dir()?;
        let settings_path = dir.join("settings.json");
        Ok(Self {
            catalog: Catalog::builtin()?,
            system: wcc_core::system::info()?,
            user_sid: wcc_core::identity::current_user_sid().map_err(wcc_core::Error::from)?,
            settings: Mutex::new(Settings::load(&settings_path)),
            settings_path,
            user_lock: Mutex::new(()),
            helper: Mutex::new(None),
            power: PowerSwitch::new(dir.join("power-session.json")),
            gaming: GameWatch::new(dir.join("game-session.json")),
            apps: Queue::default(),
            monitor: Mutex::new(None),
            scan: AtomicU64::new(0),
        })
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn save_settings(&self, new: Settings) -> Result<(), ApiError> {
        let mut settings = lock(&self.settings);
        new.save(&self.settings_path)?;
        *settings = new;
        Ok(())
    }

    /// Engine for either scope. For `Machine` it can only read; writing needs the helper.
    pub fn engine(&self, scope: Scope) -> Result<Engine<Windows>, ApiError> {
        let dir = match scope {
            Scope::Machine => paths::machine_dir()?,
            Scope::User => paths::user_dir()?,
        };
        Ok(Engine {
            backend: Windows,
            store: Store::new(dir),
            scope,
            system: self.system.clone(),
            user_sid: self.user_sid.clone(),
        })
    }

    pub fn with_user_engine<T>(
        &self,
        action: impl FnOnce(&Engine<Windows>) -> wcc_core::Result<T>,
    ) -> Result<T, ApiError> {
        let _guard = lock(&self.user_lock);
        let engine = self.engine(Scope::User)?;
        // Records must refer to the user's own plan, not to one held by a rule.
        Ok(self.power.with_own_plan(|| action(&engine))?)
    }

    /// Sends a request to the helper, starting it through UAC if necessary.
    pub fn helper(&self, request: &Request) -> Result<Reply, ApiError> {
        // The elevated helper always works on the real system, so tests must not reach it.
        if paths::test_dir().is_some() {
            return Err(ApiError::new(
                "helper",
                "The helper is turned off in tests.",
            ));
        }
        let mut slot = lock(&self.helper);
        if !slot.as_ref().is_some_and(Client::is_alive) {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.join(HELPER_EXE)))
                .filter(|p| p.exists())
                .ok_or_else(|| ApiError::new("helper", format!("{HELPER_EXE} is missing.")))?;
            *slot = None;
            *slot = Some(Client::launch(&exe)?);
        }
        let Some(client) = slot.as_mut() else {
            return Err(ApiError::new("helper", "The helper is not running."));
        };
        let reply = client.call(request);
        if reply.as_ref().is_err_and(|e| e.code == "connection") {
            *slot = None;
        }
        reply
    }

    /// Background services that can be paused. Pausing itself needs the helper.
    pub fn services(&self) -> Result<Pause<WindowsControl>, ApiError> {
        Ok(Pause {
            control: WindowsControl,
            path: paths::machine_dir()?.join(pause::FILE),
        })
    }

    /// Ends a pause when the game closes. A pause lives as long as the helper does, so
    /// this never has to start one, and never shows an administrator prompt.
    pub fn resume_services(&self) {
        let is_paused = self
            .services()
            .and_then(|s| Ok(s.state()?))
            .is_ok_and(|list| list.iter().any(|s| s.state == PauseState::Paused));
        if is_paused && self.helper_connected() {
            if let Err(e) = self.helper(&Request::ResumeServices) {
                eprintln!("could not resume services: {}", e.message);
            }
        }
    }

    pub fn helper_connected(&self) -> bool {
        match self.helper.try_lock() {
            Ok(slot) => slot.as_ref().is_some_and(Client::is_alive),
            // Busy with a request.
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Poisoned(_)) => false,
        }
    }
}
