//! Elevated helper. Started on demand, serves exactly one app process, then exits.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data_dir;
mod peer;
mod pipe;
mod restore;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use wcc_core::catalog::Catalog;
use wcc_core::catalog::Tweak;
use wcc_core::model::{RestorePointRef, Scope, Trigger};
use wcc_core::pause::{self, Pause, WindowsControl};
use wcc_core::safety::{ApplyRequest, Engine, Store};
use wcc_core::startup;
use wcc_core::targets::Windows;
use wcc_core::ApiError;
use wcc_core::{cleaner, drives, network, rescue, updates};
use wcc_protocol::{receive, send, Reply, Request, Response, VERSION};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

struct Args {
    pipe: Uuid,
    client: u32,
    /// Debug builds only: run without elevation against this folder.
    test_dir: Option<PathBuf>,
}

fn parse_args() -> Option<Args> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        let index = args.iter().position(|a| a == name)?;
        args.get(index + 1)
    };
    Some(Args {
        pipe: value("--pipe")?.parse().ok()?,
        client: value("--client")?.parse().ok()?,
        test_dir: if cfg!(debug_assertions) {
            value("--test-dir").map(PathBuf::from)
        } else {
            None
        },
    })
}

fn main() {
    let Some(args) = parse_args() else {
        eprintln!("This program is started by Win Control Center and cannot be run directly.");
        std::process::exit(2);
    };
    if let Err(e) = run(args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), String> {
    let testing = args.test_dir.is_some();
    let peer = peer::Peer::open(args.client, testing).map_err(|e| e.to_string())?;
    let dir = match args.test_dir {
        Some(dir) => dir,
        None => {
            if !wcc_core::identity::is_elevated().map_err(|e| e.to_string())? {
                return Err("The helper needs administrator rights.".into());
            }
            let dir = wcc_core::paths::machine_dir().map_err(|e| e.to_string())?;
            data_dir::secure(&dir).map_err(|e| e.to_string())?;
            dir
        }
    };

    let watchdog = Watchdog::start();
    let mut pipe = pipe::accept(args.pipe, &peer).map_err(|e| e.to_string())?;
    watchdog.connected();

    let services = Pause {
        control: WindowsControl,
        path: dir.join(pause::FILE),
    };
    let engine = Engine {
        backend: Windows,
        store: Store::new(dir),
        scope: Scope::Machine,
        system: wcc_core::system::info().map_err(|e| e.to_string())?,
        user_sid: peer.sid.clone(),
    };
    let catalog = Catalog::builtin().map_err(|e| e.to_string())?;
    let mut greeted = false;
    // Left behind if an earlier helper was ended by force.
    if let Err(e) = services.resume() {
        eprintln!("{e}");
    }

    // A read error means the app has closed, which is the normal way to finish.
    while let Ok(request) = receive::<Request>(&mut pipe) {
        let _busy = watchdog.busy();
        let response = match &request {
            Request::Hello { version } if version == VERSION => {
                greeted = true;
                Ok(Reply::Ready)
            }
            _ if !greeted => Err(ApiError::new(
                "version",
                "The app and its helper have different versions. Please reinstall the app.",
            )),
            Request::PauseServices => {
                let result = services.pause();
                // Stays while something is paused, because its end resumes everything.
                watchdog.hold(services.path.exists());
                result.map(|()| Reply::Done).map_err(Into::into)
            }
            Request::ResumeServices => {
                let result = services.resume();
                watchdog.hold(services.path.exists());
                result.map(|()| Reply::Done).map_err(Into::into)
            }
            _ => handle(&engine, &catalog, request),
        };
        if send(&mut pipe, &response).is_err() {
            break;
        }
    }
    // The app has closed or crashed.
    services.resume().map_err(|e| e.to_string())
}

fn handle(engine: &Engine<Windows>, catalog: &Catalog, request: Request) -> Response {
    Ok(match request {
        Request::Hello { .. } | Request::PauseServices | Request::ResumeServices => {
            unreachable!("answered by the caller")
        }
        Request::PauseUpdates {
            weeks,
            restore_point,
        } => {
            let tweak = updates::pause(weeks, time::OffsetDateTime::now_utc())?;
            change(engine, tweak, restore_point)?
        }
        Request::SetAcknowledge {
            adapter,
            on,
            restore_point,
        } => {
            let tweak = network::acknowledge_at_once(adapter, on, &engine.store.baseline()?)?;
            change(engine, tweak, restore_point)?
        }
        Request::Apply {
            ids,
            trigger,
            restore_point,
        } => Reply::Change(engine.apply(
            catalog,
            ApplyRequest {
                ids: &ids,
                trigger,
                restore_point: restore_point_for(restore_point),
            },
        )?),
        Request::SetStartup {
            id,
            mode,
            restore_point,
        } => {
            let item = startup::find(&id, Scope::Machine)?;
            let baseline = engine.store.baseline()?;
            let tweak = startup::plan(&item, mode, &baseline, &engine.user_sid)?;
            change(engine, tweak, restore_point)?
        }
        Request::TurnOff { id, restore_point } => {
            Reply::Change(engine.turn_off(catalog, &id, restore_point_for(restore_point))?)
        }
        Request::Clean { ids } => Reply::Cleaned(cleaner::clean(
            &cleaner::Roots::real()?,
            Scope::Machine,
            &ids,
        )?),
        Request::Rollback {
            id,
            tweak_id,
            force,
        } => Reply::Change(engine.rollback(id, tweak_id.as_deref(), force)?),
        Request::RevertAll { force } => Reply::Report(engine.revert_all(force)?),
        Request::RestoreDefaults { restore_point } => {
            Reply::Change(engine.restore_defaults(catalog, restore_point_for(restore_point))?)
        }
        Request::KeepInterrupted { id } => Reply::Change(engine.keep_interrupted(id)?),
        Request::FlushDns => {
            rescue::flush_dns()?;
            Reply::Done
        }
        Request::DriveDetails => Reply::Drives(drives::details()?),
        Request::CreateRestorePoint => Reply::Created(restore::create()?),
        Request::ListRestorePoints => Reply::RestorePoints(restore::list()?),
    })
}

fn change(engine: &Engine<Windows>, tweak: Tweak, restore_point: bool) -> Response {
    let restore_point = restore_point_for(restore_point);
    let result = engine.apply_tweaks(&[tweak], Trigger::Manual, restore_point)?;
    Ok(Reply::Change(result))
}

/// The JSON record is the main protection, so a failed restore point is noted, not fatal.
fn restore_point_for(requested: bool) -> RestorePointRef {
    if !requested {
        return RestorePointRef::default();
    }
    match restore::create() {
        Ok(made) => RestorePointRef {
            requested,
            sequence_number: Some(made.point.sequence_number),
            error: None,
        },
        Err(e) => RestorePointRef {
            requested,
            sequence_number: None,
            error: Some(e.message),
        },
    }
}

/// Ends the process when nobody connects or nothing happens for a while, so that no
/// elevated process stays around unused. Never interrupts a request.
struct Watchdog {
    start: Instant,
    last: AtomicU64,
    is_connected: AtomicBool,
    is_busy: AtomicBool,
    is_held: AtomicBool,
}

struct Busy(Arc<Watchdog>);

impl Watchdog {
    fn start() -> Arc<Self> {
        let dog = Arc::new(Self {
            start: Instant::now(),
            last: AtomicU64::new(0),
            is_connected: AtomicBool::new(false),
            is_busy: AtomicBool::new(false),
            is_held: AtomicBool::new(false),
        });
        let watched = dog.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let last = Duration::from_secs(watched.last.load(Ordering::SeqCst));
            let limit = if watched.is_connected.load(Ordering::SeqCst) {
                IDLE_TIMEOUT
            } else {
                CONNECT_TIMEOUT
            };
            let is_needed =
                watched.is_busy.load(Ordering::SeqCst) || watched.is_held.load(Ordering::SeqCst);
            if !is_needed && watched.start.elapsed() - last > limit {
                std::process::exit(0);
            }
        });
        dog
    }

    fn touch(&self) {
        self.last
            .store(self.start.elapsed().as_secs(), Ordering::SeqCst);
    }

    fn connected(&self) {
        self.touch();
        self.is_connected.store(true, Ordering::SeqCst);
    }

    fn hold(&self, on: bool) {
        self.is_held.store(on, Ordering::SeqCst);
    }

    fn busy(self: &Arc<Self>) -> Busy {
        self.is_busy.store(true, Ordering::SeqCst);
        Busy(self.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.touch();
        self.0.is_busy.store(false, Ordering::SeqCst);
    }
}
