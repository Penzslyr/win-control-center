//! Commands available to the UI. They run off the main thread.

use crate::shell;
use crate::state::{lock, AppState};
use crate::watcher;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, State};
use uuid::Uuid;
use wcc_core::cleaner::{self, CleanItem, CleanReport, Roots};
use wcc_core::drives::{self, DriveDetails, PhysicalDrive};
use wcc_core::gaming::{self, CoreChoices, GameSession};
use wcc_core::hardware::{self, Monitor, Readings, Throttling};
use wcc_core::leftovers::{self, Leftover};
use wcc_core::model::*;
use wcc_core::network::{self, Adapter};
use wcc_core::pause::PausableService;
use wcc_core::ping::{self, PingReport};
use wcc_core::power::{PowerState, RunningApp};
use wcc_core::profile::{self, ImportedProfile};
use wcc_core::rescue::{self, RescueTool};
use wcc_core::safety::ApplyRequest;
use wcc_core::settings::Settings;
use wcc_core::startup::{self, StartupItem, StartupMode};
use wcc_core::storage::{self, Drive, FolderView};
use wcc_core::system::Snapshot;
use wcc_core::updates;
use wcc_core::ApiError;
use wcc_protocol::client::Client;
use wcc_protocol::{CreatedRestorePoint, Reply, Request, RestorePoint};
use wcc_winget::list::{self, AppList};
use wcc_winget::queue::{AppQueue, AppTask};

type Result<T> = std::result::Result<T, ApiError>;
type App<'a> = State<'a, AppState>;

const SCOPES: [Scope; 2] = [Scope::User, Scope::Machine];

#[tauri::command(async)]
pub fn snapshot() -> Result<Snapshot> {
    Ok(wcc_core::system::snapshot()?)
}

#[tauri::command(async)]
pub fn history(app: App) -> Result<History> {
    let mut history = History::default();
    for scope in SCOPES {
        let (changes, unreadable) = app.engine(scope)?.store.list()?;
        history.changes.extend(changes);
        history.unreadable.extend(unreadable);
    }
    history.changes.sort_by_key(|c| std::cmp::Reverse(c.id));
    Ok(history)
}

#[tauri::command(async)]
pub fn get_settings(app: App) -> Settings {
    app.settings()
}

#[tauri::command(async)]
pub fn save_settings(handle: AppHandle, app: App, settings: Settings) -> Result<()> {
    let before = app.settings();
    app.save_settings(settings.clone())?;
    shell::update_tray(&handle);
    let power = settings.active_power_rules();
    if before.active_power_rules() != power {
        app.power.configure(power);
    }
    let games = settings.active_game_rules();
    if before.active_game_rules() != games {
        app.gaming.configure(games);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn helper_connected(app: App) -> bool {
    app.helper_connected()
}

#[tauri::command(async)]
pub fn list_restore_points(app: App) -> Result<Vec<RestorePoint>> {
    match app.helper(&Request::ListRestorePoints)? {
        Reply::RestorePoints(points) => Ok(points),
        other => Err(Client::into_reply_error(other)),
    }
}

#[tauri::command(async)]
pub fn create_restore_point(app: App) -> Result<CreatedRestorePoint> {
    match app.helper(&Request::CreateRestorePoint)? {
        Reply::Created(result) => Ok(result),
        other => Err(Client::into_reply_error(other)),
    }
}

fn helper_change(app: &AppState, request: Request) -> Result<ChangeSet> {
    match app.helper(&request)? {
        Reply::Change(change) => Ok(change),
        other => Err(Client::into_reply_error(other)),
    }
}

#[tauri::command(async)]
pub fn rollback(
    app: App,
    scope: Scope,
    id: Uuid,
    tweak_id: Option<String>,
    force: bool,
) -> Result<ChangeSet> {
    match scope {
        Scope::User => app.with_user_engine(|e| e.rollback(id, tweak_id.as_deref(), force)),
        Scope::Machine => helper_change(
            &app,
            Request::Rollback {
                id,
                tweak_id,
                force,
            },
        ),
    }
}

#[tauri::command(async)]
pub fn keep_interrupted(app: App, scope: Scope, id: Uuid) -> Result<ChangeSet> {
    match scope {
        Scope::User => app.with_user_engine(|e| e.keep_interrupted(id)),
        Scope::Machine => helper_change(&app, Request::KeepInterrupted { id }),
    }
}

#[tauri::command(async)]
pub fn revert_all(app: App, force: bool) -> Result<RevertReport> {
    // Asked first, so that a declined UAC prompt leaves everything untouched. The
    // originals, not the records, decide: a damaged record must not hide a change.
    let machine = app.engine(Scope::Machine)?.store.baseline()?;
    let mut report = RevertReport::default();
    if !machine.entries.is_empty() {
        match app.helper(&Request::RevertAll { force })? {
            Reply::Report(r) => report = r,
            other => return Err(Client::into_reply_error(other)),
        }
    }
    let user = app.with_user_engine(|e| e.revert_all(force))?;
    report.reverted += user.reverted;
    report.conflicts.extend(user.conflicts);
    report.failures.extend(user.failures);
    Ok(report)
}

/// IDs of items that differ from their Windows default.
#[tauri::command(async)]
pub fn non_default(app: App) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for scope in SCOPES {
        ids.extend(app.engine(scope)?.non_default(&app.catalog)?);
    }
    Ok(ids)
}

#[tauri::command(async)]
pub fn restore_defaults(app: App) -> Result<Vec<ChangeSet>> {
    let mut changes = Vec::new();
    let machine = app.engine(Scope::Machine)?.non_default(&app.catalog)?;
    if !machine.is_empty() {
        let restore_point = app.settings().restore_point_before_changes;
        changes.push(helper_change(
            &app,
            Request::RestoreDefaults { restore_point },
        )?);
    }
    changes.push(app.with_user_engine(|e| e.restore_defaults(&app.catalog, Default::default()))?);
    changes.retain(|c| c.status != ChangeStatus::Unchanged);
    Ok(changes)
}

/// Exercises the whole path with a harmless value of our own: change it, check it,
/// undo it, and check that nothing is left behind.
#[tauri::command(async)]
pub fn self_test(app: App, scope: Scope) -> Result<Vec<SelfTestResult>> {
    let id = match scope {
        Scope::User => "selftest.user",
        Scope::Machine => "selftest.machine",
    };
    let engine = app.engine(scope)?;
    let tweak = app.catalog.get(id)?;
    let mut results = Vec::new();
    let mut record = |step, ok, detail: Option<String>| {
        results.push(SelfTestResult { step, ok, detail });
        ok
    };
    let error_of = |c: &ChangeSet| c.operations.iter().find_map(|o| o.error.clone());

    let ids = vec![id.to_owned()];
    let trigger = Trigger::SelfTest;
    let change = match scope {
        Scope::User => app.with_user_engine(|e| {
            let request = ApplyRequest {
                ids: &ids,
                trigger,
                restore_point: Default::default(),
            };
            e.apply(&app.catalog, request)
        })?,
        Scope::Machine => helper_change(
            &app,
            Request::Apply {
                ids,
                trigger,
                restore_point: false,
            },
        )?,
    };
    let applied = change.status == ChangeStatus::Applied;
    if !record(SelfTestStep::Apply, applied, error_of(&change)) {
        return Ok(results);
    }
    record(SelfTestStep::Verify, engine.is_applied(tweak)?, None);

    let undone = rollback(app.clone(), scope, change.id, None, false)?;
    let reverted = undone.status == ChangeStatus::Reverted;
    record(SelfTestStep::Undo, reverted, error_of(&undone));

    let mut restored = true;
    for op in &change.operations {
        use wcc_core::targets::Backend;
        restored &= engine.backend.read(&op.target)? == op.before;
    }
    record(SelfTestStep::Restored, restored, None);
    Ok(results)
}

#[tauri::command(async)]
pub fn startup_items() -> Vec<StartupItem> {
    SCOPES.into_iter().flat_map(startup::list).collect()
}

#[tauri::command(async)]
pub fn set_startup(app: App, scope: Scope, id: String, mode: StartupMode) -> Result<ChangeSet> {
    match scope {
        Scope::User => app.with_user_engine(|e| {
            let item = startup::find(&id, scope)?;
            let tweak = startup::plan(&item, mode, &e.store.baseline()?, &e.user_sid)?;
            e.apply_tweaks(&[tweak], Trigger::Manual, Default::default())
        }),
        Scope::Machine => {
            let restore_point = app.settings().restore_point_before_changes;
            helper_change(
                &app,
                Request::SetStartup {
                    id,
                    mode,
                    restore_point,
                },
            )
        }
    }
}

/// Whether this app starts at sign-in.
#[tauri::command(async)]
pub fn autostart() -> bool {
    startup::is_own_entry_on()
}

#[tauri::command(async)]
pub fn set_autostart(app: App, on: bool) -> Result<ChangeSet> {
    let exe = std::env::current_exe().map_err(|e| ApiError::new("io", e.to_string()))?;
    let tweak = startup::own_entry(&exe, on);
    app.with_user_engine(|e| e.apply_tweaks(&[tweak], Trigger::Manual, Default::default()))
}

#[tauri::command(async)]
pub fn power_state(app: App) -> Result<PowerState> {
    Ok(app.power.state()?)
}

#[tauri::command(async)]
pub fn use_power_plan(app: App, id: Uuid) -> Result<ChangeSet> {
    app.with_user_engine(|e| {
        let tweak = wcc_core::power::choose(id)?;
        e.apply_tweaks(&[tweak], Trigger::Manual, Default::default())
    })
}

#[tauri::command(async)]
pub fn running_apps() -> Vec<RunningApp> {
    watcher::running_apps()
}

/// Every catalog item with its present state, except the self-test.
#[tauri::command(async)]
pub fn tweaks(app: App) -> Result<Vec<TweakInfo>> {
    let mut list = Vec::new();
    for scope in SCOPES {
        list.extend(app.engine(scope)?.status(&app.catalog)?);
    }
    list.retain(|t| t.module != "selftest");
    Ok(list)
}

#[tauri::command(async)]
pub fn apply_tweaks(app: App, ids: Vec<String>, trigger: Trigger) -> Result<Vec<ChangeSet>> {
    let mut machine = Vec::new();
    let mut user = Vec::new();
    for id in ids {
        match app.catalog.get(&id)?.scope {
            Scope::Machine => machine.push(id),
            Scope::User => user.push(id),
        }
    }
    let mut changes = Vec::new();
    // Asked first, so that a declined UAC prompt leaves everything untouched.
    if !machine.is_empty() {
        let restore_point = app.settings().restore_point_before_changes;
        let request = Request::Apply {
            ids: machine,
            trigger,
            restore_point,
        };
        changes.push(helper_change(&app, request)?);
    }
    if !user.is_empty() {
        changes.push(app.with_user_engine(|e| {
            let request = ApplyRequest {
                ids: &user,
                trigger,
                restore_point: Default::default(),
            };
            e.apply(&app.catalog, request)
        })?);
    }
    Ok(changes)
}

#[tauri::command(async)]
pub fn turn_off_tweak(app: App, id: String) -> Result<ChangeSet> {
    match app.catalog.get(&id)?.scope {
        Scope::User => app.with_user_engine(|e| e.turn_off(&app.catalog, &id, Default::default())),
        Scope::Machine => {
            let restore_point = app.settings().restore_point_before_changes;
            helper_change(&app, Request::TurnOff { id, restore_point })
        }
    }
}

/// Opens the Store page of a preinstalled app.
#[tauri::command(async)]
pub fn open_store(app: App, id: String) -> Result<()> {
    let tweak = app.catalog.get(&id)?;
    match tweak.operations.first().map(|op| &op.target) {
        Some(Target::App { family }) => {
            shell::open(&format!("ms-windows-store://pdp/?PFN={family}"))
        }
        _ => Err(ApiError::new("invalid", "This item is not a Store app.")),
    }
}

#[tauri::command(async)]
pub fn clean_scan() -> Result<Vec<CleanItem>> {
    Ok(cleaner::scan(&Roots::real()?))
}

#[tauri::command(async)]
pub fn clean(app: App, scope: Scope, ids: Vec<String>) -> Result<CleanReport> {
    match scope {
        Scope::User => Ok(cleaner::clean(&Roots::real()?, scope, &ids)?),
        Scope::Machine => match app.helper(&Request::Clean { ids })? {
            Reply::Cleaned(report) => Ok(report),
            other => Err(Client::into_reply_error(other)),
        },
    }
}

#[tauri::command(async)]
pub fn drives() -> Vec<Drive> {
    storage::drives()
}

/// Returns nothing if another scan was started or this one was cancelled.
#[tauri::command(async)]
pub fn analyze_folder(app: App, path: PathBuf) -> Result<Option<FolderView>> {
    let own = app.scan.fetch_add(1, Ordering::SeqCst) + 1;
    let is_cancelled = || app.scan.load(Ordering::Relaxed) != own;
    Ok(storage::analyze(&path, is_cancelled)?)
}

#[tauri::command(async)]
pub fn cancel_analysis(app: App) {
    app.scan.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command(async)]
pub fn find_leftovers() -> Result<Vec<Leftover>> {
    Ok(leftovers::find(&Roots::real()?))
}

#[tauri::command(async)]
pub fn recycle_leftovers(paths: Vec<String>) -> Result<()> {
    Ok(leftovers::recycle(&Roots::real()?, &paths)?)
}

#[tauri::command(async)]
pub fn show_in_explorer(path: PathBuf) -> Result<()> {
    shell::reveal(&path)
}

#[tauri::command(async)]
pub fn open_storage_settings() -> Result<()> {
    shell::open("ms-settings:storagesense")
}

#[tauri::command(async)]
pub fn run_rescue_tool(app: App, tool: RescueTool) -> Result<()> {
    if tool == RescueTool::FlushDns {
        return match app.helper(&Request::FlushDns)? {
            Reply::Done => Ok(()),
            other => Err(Client::into_reply_error(other)),
        };
    }
    Ok(rescue::run(tool)?)
}

/// Saves what is on now to the Documents folder and returns the path of the file.
#[tauri::command(async)]
pub fn export_profile(app: App) -> Result<String> {
    let text = profile::export(&tweaks(app)?)?;
    save_document("Win Control Center profile", &text)
}

fn save_document(name: &str, text: &str) -> Result<String> {
    let path = free_name(&wcc_core::paths::documents()?, name, "json");
    let name = path.display().to_string();
    std::fs::write(&path, text).map_err(|e| wcc_core::Error::io("save", &name, e))?;
    Ok(name)
}

/// Never overwrites an earlier file.
fn free_name(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({number}).{extension}"));
        number += 1;
    }
    path
}

#[tauri::command(async)]
pub fn read_profile(app: App, text: String) -> Result<ImportedProfile> {
    Ok(profile::import(&app.catalog, &text)?)
}

/// End of the current pause of Windows Update.
#[tauri::command(async)]
pub fn updates_paused_until() -> Result<Option<String>> {
    Ok(updates::paused_until(time::OffsetDateTime::now_utc())?)
}

#[tauri::command(async)]
pub fn pause_updates(app: App, weeks: Option<u8>) -> Result<ChangeSet> {
    let restore_point = app.settings().restore_point_before_changes;
    let request = Request::PauseUpdates {
        weeks,
        restore_point,
    };
    helper_change(&app, request)
}

#[tauri::command(async)]
pub fn network_adapters() -> Result<Vec<Adapter>> {
    Ok(network::adapters()?)
}

#[tauri::command(async)]
pub fn set_acknowledge(app: App, adapter: Uuid, on: bool) -> Result<ChangeSet> {
    let restore_point = app.settings().restore_point_before_changes;
    let request = Request::SetAcknowledge {
        adapter,
        on,
        restore_point,
    };
    helper_change(&app, request)
}

fn ping_file() -> Result<PathBuf> {
    Ok(wcc_core::paths::user_dir()?.join("ping.json"))
}

#[tauri::command(async)]
pub fn ping_report() -> Result<Option<PingReport>> {
    Ok(ping::load(&ping_file()?))
}

#[tauri::command(async)]
pub fn measure_ping(host: String) -> Result<PingReport> {
    Ok(ping::measure(&ping_file()?, &host)?)
}

#[tauri::command(async)]
pub fn use_latest_ping() -> Result<Option<PingReport>> {
    Ok(ping::use_latest(&ping_file()?)?)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GamingState {
    cores: CoreChoices,
    session: GameSession,
    services: Vec<PausableService>,
    never_slowed: Vec<&'static str>,
}

#[tauri::command(async)]
pub fn gaming_state(app: App) -> Result<GamingState> {
    Ok(GamingState {
        cores: gaming::core_choices(),
        session: app.gaming.session(),
        services: app.services()?.state()?,
        never_slowed: gaming::NEVER_SLOWED.to_vec(),
    })
}

/// Pauses background services until resumed, until the game ends, or until this app closes.
#[tauri::command(async)]
pub fn pause_services(app: App, paused: bool) -> Result<()> {
    let request = if paused {
        Request::PauseServices
    } else {
        Request::ResumeServices
    };
    match app.helper(&request)? {
        Reply::Done => Ok(()),
        other => Err(Client::into_reply_error(other)),
    }
}

#[tauri::command(async)]
pub fn hardware_readings(app: App) -> Result<Readings> {
    let mut slot = lock(&app.monitor);
    if slot.is_none() {
        *slot = Some(Monitor::new()?);
        // Load and speed are averages, so they need some time between two readings.
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let Some(monitor) = slot.as_mut() else {
        return Err(ApiError::new("unavailable", "No hardware readings."));
    };
    Ok(monitor.read()?)
}

#[tauri::command(async)]
pub fn close_hardware(app: App) {
    *lock(&app.monitor) = None;
}

#[tauri::command(async)]
pub fn physical_drives() -> Result<Vec<PhysicalDrive>> {
    Ok(drives::list()?)
}

#[tauri::command(async)]
pub fn drive_details(app: App) -> Result<Vec<DriveDetails>> {
    match app.helper(&Request::DriveDetails)? {
        Reply::Drives(details) => Ok(details),
        other => Err(Client::into_reply_error(other)),
    }
}

#[tauri::command(async)]
pub fn throttling() -> Result<Vec<Throttling>> {
    Ok(hardware::throttling()?)
}

#[tauri::command(async)]
pub fn installed_apps() -> Result<Vec<wcc_winget::App>> {
    wcc_winget::installed()
}

#[tauri::command(async)]
pub fn search_apps(text: String) -> Result<Vec<wcc_winget::App>> {
    wcc_winget::search(&text)
}

#[tauri::command(async)]
pub fn app_queue(app: App) -> AppQueue {
    app.apps.state()
}

/// Returns at once; the queue reports its progress through an event.
#[tauri::command(async)]
pub fn start_apps(handle: AppHandle, tasks: Vec<AppTask>) {
    crate::apps::start(&handle, tasks);
}

#[tauri::command(async)]
pub fn stop_apps(app: App) {
    app.apps.stop();
}

/// Saves a list of apps to the Documents folder and returns the path of the file.
#[tauri::command(async)]
pub fn export_apps(ids: Vec<String>) -> Result<String> {
    save_document("Installed apps", &list::write(ids)?)
}

#[tauri::command(async)]
pub fn read_apps(text: String) -> Result<AppList> {
    list::read(&text)
}
