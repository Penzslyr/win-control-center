//! Identifies the app process that asked for the helper.

use std::path::{Path, PathBuf};
use wcc_core::identity::user_sid;
use windows::core::{Error, Owned, Result, HRESULT, PWSTR};
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

pub struct Peer {
    pub pid: u32,
    pub sid: String,
    /// Keeping the process open prevents Windows from reusing its ID.
    _process: Owned<HANDLE>,
}

impl Peer {
    /// Accepts only the app executable that is installed next to this helper.
    pub fn open(pid: u32, testing: bool) -> Result<Self> {
        unsafe {
            let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
            let expected = std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.join(wcc_protocol::APP_EXE)));
            let same = expected.is_some_and(|e| same_file(&e, &image_path(*process)));
            if !same && !testing {
                return Err(denied("The helper was started by an unknown program."));
            }
            let sid = user_sid(*process)?;
            Ok(Self {
                pid,
                sid,
                _process: process,
            })
        }
    }
}

pub fn denied(message: &str) -> Error {
    Error::new(HRESULT(E_ACCESSDENIED.0), message)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

unsafe fn image_path(process: HANDLE) -> PathBuf {
    let mut buffer = vec![0u16; 32_768];
    let mut len = buffer.len() as u32;
    let result = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buffer.as_mut_ptr()),
        &mut len,
    );
    match result {
        Ok(()) => String::from_utf16_lossy(&buffer[..len as usize]).into(),
        Err(_) => PathBuf::new(),
    }
}
