//! Who a process runs as.

use windows::core::{Owned, Result, PWSTR};
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, PSID, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub fn current_user_sid() -> Result<String> {
    unsafe { user_sid(GetCurrentProcess()) }
}

unsafe fn token(process: HANDLE) -> Result<Owned<HANDLE>> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
    Ok(Owned::new(token))
}

/// # Safety
/// `process` must be a valid handle that allows querying the process.
pub unsafe fn user_sid(process: HANDLE) -> Result<String> {
    let token = token(process)?;
    let mut len = 0;
    // The first call only asks for the buffer size, so its error is expected.
    let _ = GetTokenInformation(*token, TokenUser, None, 0, &mut len);
    let mut buffer = vec![0u64; (len as usize).div_ceil(8).max(1)];
    GetTokenInformation(
        *token,
        TokenUser,
        Some(buffer.as_mut_ptr() as *mut _),
        len,
        &mut len,
    )?;
    sid_text((*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid)
}

/// # Safety
/// `sid` must point to a valid SID.
pub unsafe fn sid_text(sid: PSID) -> Result<String> {
    let mut text = PWSTR::null();
    ConvertSidToStringSidW(sid, &mut text)?;
    let result = Ok(text.to_hstring().to_string_lossy());
    let _ = LocalFree(Some(HLOCAL(text.0 as *mut _)));
    result
}

pub fn is_elevated() -> Result<bool> {
    unsafe {
        let token = token(GetCurrentProcess())?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = size_of::<TOKEN_ELEVATION>() as u32;
        GetTokenInformation(
            *token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            len,
            &mut len,
        )?;
        Ok(elevation.TokenIsElevated != 0)
    }
}
