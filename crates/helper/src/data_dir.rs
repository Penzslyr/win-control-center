//! Protects the machine journal. Undo trusts these files, so if ordinary programs could
//! edit them, they could make the helper write anything to the registry.

use crate::peer::denied;
use crate::pipe::Descriptor;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use wcc_core::identity::sid_text;
use windows::core::{Owned, Result, HSTRING};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HLOCAL};
use windows::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT};

/// Administrators and SYSTEM may write, everyone else may only read.
const SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;GRGX;;;BU)";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const SYSTEM: &str = "S-1-5-18";

pub fn secure(dir: &Path) -> Result<()> {
    let descriptor = Descriptor::parse(SDDL)?;
    let path = HSTRING::from(dir.as_os_str());
    match unsafe { CreateDirectoryW(&path, Some(&descriptor.attributes())) } {
        Ok(()) => return Ok(()),
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
        Err(e) => return Err(e),
    }

    // Any user can create folders in ProgramData, so an existing one may be planted.
    let meta = std::fs::symlink_metadata(dir)?;
    let is_link = meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    if is_link || !meta.is_dir() || !trusted_owner(&path)? {
        return Err(denied(&format!(
            "{} was not created by this app. Delete it and try again.",
            dir.display()
        )));
    }
    unsafe {
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let (mut present, mut defaulted) = Default::default();
        GetSecurityDescriptorDacl(descriptor.raw(), &mut present, &mut dacl, &mut defaulted)?;
        SetNamedSecurityInfoW(
            &path,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
        .ok()
    }
}

fn trusted_owner(path: &HSTRING) -> Result<bool> {
    unsafe {
        let mut owner = PSID::default();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        GetNamedSecurityInfoW(
            path,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut descriptor,
        )
        .ok()?;
        let _free = Owned::new(HLOCAL(descriptor.0));
        let sid = sid_text(owner)?;
        Ok(sid == ADMINISTRATORS || sid == SYSTEM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_folder_made_by_an_ordinary_user() {
        // An elevated test run would own the folder as an administrator.
        if wcc_core::identity::is_elevated().unwrap() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        assert!(secure(dir.path()).is_err());
    }
}
