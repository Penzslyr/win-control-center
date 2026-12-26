//! Data locations. Known folders are used instead of environment variables,
//! because a user can override the environment of an elevated process.

use crate::Result;
use std::path::PathBuf;
use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, FOLDERID_ProgramData, SHGetKnownFolderPath,
    KF_FLAG_DEFAULT,
};

const FOLDER: &str = "WinControlCenter";

pub(crate) fn known(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let text = raw.to_hstring().to_os_string();
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(PathBuf::from(text))
    }
}

/// Debug builds only: lets tests of the running app leave the real data alone.
pub fn test_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return std::env::var_os("WCC_TEST_DIR").map(PathBuf::from);
    }
    None
}

/// Journal of system-wide changes. Only administrators can write here.
pub fn machine_dir() -> Result<PathBuf> {
    if let Some(dir) = test_dir() {
        return Ok(dir.join("machine"));
    }
    Ok(known(&FOLDERID_ProgramData)?.join(FOLDER))
}

/// Journal of per-user changes, plus settings.
pub fn user_dir() -> Result<PathBuf> {
    if let Some(dir) = test_dir() {
        return Ok(dir);
    }
    Ok(known(&FOLDERID_LocalAppData)?.join(FOLDER))
}

/// Where exported files go, so that they are easy to find.
pub fn documents() -> Result<PathBuf> {
    if let Some(dir) = test_dir() {
        return Ok(dir);
    }
    known(&FOLDERID_Documents)
}
