//! App side of the connection: starts the helper through UAC and talks to it.

use crate::{pipe_path, receive, send, Reply, Request, Response, VERSION};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;
use wcc_core::ApiError;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Client {
    pipe: File,
}

impl Client {
    /// Shows the UAC prompt, then connects to the helper it started.
    pub fn launch(helper: &Path) -> Result<Self, ApiError> {
        let id = Uuid::new_v4();
        let file = HSTRING::from(helper.as_os_str());
        let args = HSTRING::from(format!("--pipe {id} --client {}", std::process::id()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
                ApiError::new(
                    "uacDeclined",
                    "Administrator approval was declined. Nothing was changed.",
                )
            } else {
                ApiError::new("helper", format!("The helper could not be started: {e}"))
            });
        }
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) };
        Self::connect(id, &process)
    }

    /// Connects to a helper that is already starting, and checks that it owns the pipe.
    pub fn connect(id: Uuid, process: &impl AsRawHandle) -> Result<Self, ApiError> {
        let process = HANDLE(process.as_raw_handle());
        let fail = |why: &str| ApiError::new("helper", why);
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let pipe = loop {
            // Identification only: the elevated side can never be impersonated through us.
            let attempt = OpenOptions::new()
                .read(true)
                .write(true)
                .security_qos_flags(SECURITY_IDENTIFICATION.0)
                .open(pipe_path(id));
            if let Ok(pipe) = attempt {
                break pipe;
            }
            if unsafe { WaitForSingleObject(process, 50) } != WAIT_TIMEOUT {
                return Err(fail("The helper closed before it was ready."));
            }
            if Instant::now() > deadline {
                return Err(fail("The helper did not respond."));
            }
        };
        let mut owner = 0;
        unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut owner) }
            .map_err(|e| fail(&e.to_string()))?;
        if owner == 0 || owner != unsafe { GetProcessId(process) } {
            return Err(fail("Another program answered instead of the helper."));
        }
        let mut client = Self { pipe };
        client.call(&Request::Hello {
            version: VERSION.to_owned(),
        })?;
        Ok(client)
    }

    /// Sends a request and waits for its answer. A `connection` error means this client
    /// is no longer usable.
    pub fn call(&mut self, request: &Request) -> Response {
        let lost = |e: std::io::Error| {
            ApiError::new(
                "connection",
                format!("The connection to the helper was lost: {e}"),
            )
        };
        send(&mut self.pipe, request).map_err(lost)?;
        receive::<Response>(&mut self.pipe).map_err(lost)?
    }

    /// Whether the helper is still there. It exits on its own when idle.
    pub fn is_alive(&self) -> bool {
        let handle = HANDLE(self.pipe.as_raw_handle());
        unsafe {
            windows::Win32::System::Pipes::PeekNamedPipe(handle, None, 0, None, None, None).is_ok()
        }
    }

    pub fn into_reply_error(reply: Reply) -> ApiError {
        ApiError::new(
            "helper",
            format!("Unexpected answer from the helper: {reply:?}"),
        )
    }
}
