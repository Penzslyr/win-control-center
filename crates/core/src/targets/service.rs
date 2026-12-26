use crate::model::{ServiceState, StartType, State, Value};
use crate::{Error, Result};
use std::time::{Duration, Instant};
use windows::core::{Owned, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_NOT_ACTIVE,
};
use windows::Win32::System::Services::*;

const STOP_TIMEOUT: Duration = Duration::from_secs(10);

/// Opens a service, or returns `None` if it is not installed.
fn open(name: &str, access: u32) -> Result<Option<(Owned<SC_HANDLE>, Owned<SC_HANDLE>)>> {
    unsafe {
        let manager = Owned::new(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        match OpenServiceW(*manager, &HSTRING::from(name), access) {
            Ok(service) => Ok(Some((Owned::new(service), manager))),
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
            Err(e) => Err(map(name, e)),
        }
    }
}

fn map(name: &str, error: windows::core::Error) -> Error {
    if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
        Error::AccessDenied(format!("the service {name}"))
    } else {
        error.into()
    }
}

pub fn read(name: &str) -> Result<State> {
    let Some((service, _manager)) = open(name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)? else {
        return Ok(State::absent());
    };
    unsafe {
        let mut size = 0;
        // The first call only asks for the buffer size, so its error is expected.
        let _ = QueryServiceConfigW(*service, None, 0, &mut size);
        // u64 elements keep the buffer aligned for the struct.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let config = buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
        QueryServiceConfigW(*service, Some(config), size, &mut size).map_err(|e| map(name, e))?;
        let start_type = match (*config).dwStartType {
            SERVICE_BOOT_START => StartType::Boot,
            SERVICE_SYSTEM_START => StartType::System,
            SERVICE_AUTO_START => StartType::Auto,
            SERVICE_DISABLED => StartType::Disabled,
            _ => StartType::Manual,
        };

        let mut delayed = [0u8; size_of::<SERVICE_DELAYED_AUTO_START_INFO>()];
        QueryServiceConfig2W(
            *service,
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some(&mut delayed),
            &mut size,
        )
        .map_err(|e| map(name, e))?;

        Ok(State::present(Value::Service(ServiceState {
            start_type,
            // Windows keeps the flag when the start type changes, but it means nothing then.
            delayed_auto_start: start_type == StartType::Auto && i32::from_ne_bytes(delayed) != 0,
            running: Some(status(*service)? != SERVICE_STOPPED),
        })))
    }
}

unsafe fn status(service: SC_HANDLE) -> Result<SERVICE_STATUS_CURRENT_STATE> {
    let mut status = SERVICE_STATUS::default();
    QueryServiceStatus(service, &mut status)?;
    Ok(status.dwCurrentState)
}

pub fn write(name: &str, state: &ServiceState) -> Result<Option<String>> {
    let access = SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP;
    let Some((service, _manager)) = open(name, access)? else {
        return Err(Error::Invalid(format!(
            "the service {name} is not installed"
        )));
    };
    let start_type = match state.start_type {
        StartType::Boot => SERVICE_BOOT_START,
        StartType::System => SERVICE_SYSTEM_START,
        StartType::Auto => SERVICE_AUTO_START,
        StartType::Manual => SERVICE_DEMAND_START,
        StartType::Disabled => SERVICE_DISABLED,
    };
    unsafe {
        ChangeServiceConfigW(
            *service,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            start_type,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
        .map_err(|e| map(name, e))?;

        // Windows accepts the delayed flag only for services that start automatically.
        if state.start_type == StartType::Auto {
            let info = SERVICE_DELAYED_AUTO_START_INFO {
                fDelayedAutostart: BOOL::from(state.delayed_auto_start),
            };
            ChangeServiceConfig2W(
                *service,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(&info as *const _ as *const _),
            )
            .map_err(|e| map(name, e))?;
        }

        // The configuration is what matters. A service that refuses to start or stop
        // now will follow it after the next restart, so that is only a note.
        Ok(match state.running {
            Some(false) if !stop(*service)? => {
                Some("The service is still running and will stop after a restart.".into())
            }
            Some(true) if state.start_type != StartType::Disabled && !start(*service) => {
                Some("The service did not start now and will start when needed.".into())
            }
            _ => None,
        })
    }
}

/// Starts or stops a service without changing how it is configured.
pub fn set_running(name: &str, running: bool) -> Result<bool> {
    let access = SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP;
    let Some((service, _manager)) = open(name, access)? else {
        return Ok(false);
    };
    unsafe {
        if running {
            Ok(start(*service))
        } else {
            stop(*service)
        }
    }
}

unsafe fn stop(service: SC_HANDLE) -> Result<bool> {
    let mut ignored = SERVICE_STATUS::default();
    if let Err(e) = ControlService(service, SERVICE_CONTROL_STOP, &mut ignored) {
        return Ok(e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult());
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        if status(service)? == SERVICE_STOPPED {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(false)
}

unsafe fn start(service: SC_HANDLE) -> bool {
    match StartServiceW(service, None) {
        Ok(()) => true,
        Err(e) => e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_real_service() {
        // The RPC service exists and runs on every Windows installation.
        let state = read("RpcSs").unwrap();
        let Some(Value::Service(s)) = state.value else {
            panic!("expected a service state")
        };
        assert_eq!(s.start_type, StartType::Auto);
        assert_eq!(s.running, Some(true));
    }

    #[test]
    fn missing_service_is_absent() {
        assert_eq!(read("WccNoSuchService").unwrap(), State::absent());
    }
}
