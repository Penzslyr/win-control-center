//! Tries service changes on a service that exists only for this check. Run elevated:
//! `service_check.exe <result file>`. Services that belong to Windows are not touched.

use std::fmt::Write;
use std::path::Path;
use std::sync::OnceLock;
use wcc_core::catalog::{Catalog, Supported, Tweak, TweakOp};
use wcc_core::model::*;
use wcc_core::safety::{ApplyRequest, Engine, Store};
use wcc_core::targets::{Backend, Windows};
use windows::core::{w, Owned, HSTRING, PCWSTR, PWSTR};
use windows::Win32::System::Services::*;

const NAME: &str = "WccServiceCheck";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--service") => serve(),
        Some(file) => {
            let mut log = String::new();
            let outcome = check(&mut log);
            let _ = match outcome {
                Ok(()) => writeln!(log, "finished"),
                Err(e) => writeln!(log, "FAIL stopped early: {e}"),
            };
            print!("{log}");
            std::fs::write(file, log).unwrap();
        }
        None => eprintln!("usage: service_check <result file>"),
    }
}

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Deletes the service again, whatever happens in between.
struct Temporary(Owned<SC_HANDLE>);

impl Drop for Temporary {
    fn drop(&mut self) {
        let mut status = SERVICE_STATUS::default();
        unsafe {
            let _ = ControlService(*self.0, SERVICE_CONTROL_STOP, &mut status);
            let _ = DeleteService(*self.0);
        }
    }
}

fn create() -> Outcome<Temporary> {
    let exe = std::env::current_exe()?;
    let command = HSTRING::from(format!("\"{}\" --service", exe.display()));
    unsafe {
        let manager = Owned::new(OpenSCManagerW(None, None, SC_MANAGER_CREATE_SERVICE)?);
        let service = CreateServiceW(
            *manager,
            &HSTRING::from(NAME),
            w!("Win Control Center service check"),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            &command,
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )?;
        let service = Temporary(Owned::new(service));
        StartServiceW(*service.0, None)?;
        Ok(service)
    }
}

fn state(start_type: StartType, delayed: bool, running: Option<bool>) -> State {
    State::present(Value::Service(ServiceState {
        start_type,
        delayed_auto_start: delayed,
        running,
    }))
}

fn check(log: &mut String) -> Outcome {
    let dir = std::env::temp_dir().join(format!("wcc-service-check-{}", std::process::id()));
    let service = create()?;
    let result = run(log, &dir);
    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
    let left = Windows.read(&target())?.exists;
    expect(log, "the check service is gone afterwards", !left, "");
    result
}

fn target() -> Target {
    Target::Service { name: NAME.into() }
}

fn expect(log: &mut String, what: &str, ok: bool, detail: &str) {
    let _ = writeln!(log, "{} {what} {detail}", if ok { "PASS" } else { "FAIL" });
}

/// Waits for a state, because services take a moment to start.
fn settles(wanted: &State) -> Outcome<bool> {
    for _ in 0..50 {
        if Windows.read(&target())? == *wanted {
            return Ok(true);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(false)
}

fn run(log: &mut String, dir: &Path) -> Outcome {
    let engine = Engine {
        backend: Windows,
        store: Store::new(dir.into()),
        scope: Scope::Machine,
        system: wcc_core::system::info()?,
        user_sid: wcc_core::identity::current_user_sid()?,
    };
    let tweak = |id: &str, name: &str| Tweak {
        id: id.into(),
        module: "check".into(),
        string_key: id.into(),
        label: None,
        risk: Risk::Safe,
        reversibility: Reversibility::Full,
        scope: Scope::Machine,
        requires: Requires::None,
        supported: Supported {
            min_build: 0,
            max_build: None,
            editions: vec!["*".into()],
        },
        operations: vec![TweakOp {
            target: Target::Service { name: name.into() },
            apply: state(StartType::Disabled, false, Some(false)),
            windows_default: Some(state(StartType::Auto, true, Some(true))),
            absent_is_default: false,
        }],
    };
    let catalog = Catalog::new(vec![
        tweak("check.own", NAME),
        tweak("check.missing", "WccNotInstalled"),
    ])?;
    let original = state(StartType::Auto, false, Some(true));
    let off = state(StartType::Disabled, false, Some(false));
    let default = state(StartType::Auto, true, Some(true));
    let apply = |id: &str| {
        engine.apply(
            &catalog,
            ApplyRequest {
                ids: &[id.to_owned()],
                trigger: Trigger::Manual,
                restore_point: Default::default(),
            },
        )
    };

    expect(
        log,
        "starts out automatic and running",
        settles(&original)?,
        "",
    );
    let change = apply("check.own")?;
    let ok = change.status == ChangeStatus::Applied && settles(&off)?;
    expect(
        log,
        "turned off and stopped",
        ok,
        &format!("{:?}", change.operations[0].error),
    );
    let undone = engine.rollback(change.id, None, false)?;
    let ok = undone.status == ChangeStatus::Reverted && settles(&original)?;
    expect(log, "undo restores start type and starts it", ok, "");

    apply("check.own")?;
    let change = engine.turn_off(&catalog, "check.own", Default::default())?;
    let ok = change.status == ChangeStatus::Reverted && settles(&original)?;
    expect(log, "restoring it from the page does the same", ok, "");

    engine.restore_defaults(&catalog, Default::default())?;
    expect(
        log,
        "Windows default sets the delayed start",
        settles(&default)?,
        "",
    );
    let change = apply("check.own")?;
    let ok = change.status == ChangeStatus::Applied && settles(&off)?;
    expect(
        log,
        "a delayed service can be turned off",
        ok,
        &format!("{:?}", change.operations[0].error),
    );
    let report = engine.revert_all(false)?;
    let ok = report.failures.is_empty() && report.conflicts.is_empty() && settles(&original)?;
    expect(log, "reverting everything restores the original", ok, "");

    let change = apply("check.missing")?;
    let ok = change.status == ChangeStatus::Unchanged;
    expect(log, "a service that is not installed is left alone", ok, "");
    Ok(())
}

// ---- The service itself: does nothing until it is told to stop.

static STOP: OnceLock<std::sync::mpsc::Sender<()>> = OnceLock::new();

fn serve() {
    let mut name: Vec<u16> = NAME.encode_utf16().chain([0]).collect();
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    let _ = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let (sender, receiver) = std::sync::mpsc::channel();
    let _ = STOP.set(sender);
    let Ok(handle) = RegisterServiceCtrlHandlerW(&HSTRING::from(NAME), Some(control)) else {
        return;
    };
    let report = |state| {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: SERVICE_ACCEPT_STOP,
            ..Default::default()
        };
        let _ = SetServiceStatus(handle, &status);
    };
    report(SERVICE_RUNNING);
    let _ = receiver.recv();
    report(SERVICE_STOPPED);
}

unsafe extern "system" fn control(code: u32) {
    if code == SERVICE_CONTROL_STOP {
        if let Some(stop) = STOP.get() {
            let _ = stop.send(());
        }
    }
}
