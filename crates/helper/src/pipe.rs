use crate::peer::{denied, Peer};
use std::fs::File;
use std::os::windows::io::FromRawHandle;
use uuid::Uuid;
use windows::core::{Error, Owned, Result, HSTRING};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

/// A security descriptor parsed from its text form.
pub struct Descriptor(Owned<HLOCAL>);

impl Descriptor {
    pub fn parse(sddl: &str) -> Result<Self> {
        let mut raw = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut raw,
                None,
            )?;
            Ok(Self(Owned::new(HLOCAL(raw.0))))
        }
    }

    pub fn raw(&self) -> PSECURITY_DESCRIPTOR {
        PSECURITY_DESCRIPTOR(self.0 .0)
    }

    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.raw().0,
            bInheritHandle: false.into(),
        }
    }
}

/// Waits for the app to connect. Only its user may open the pipe, and only its
/// process is accepted.
pub fn accept(id: Uuid, peer: &Peer) -> Result<File> {
    let descriptor = Descriptor::parse(&format!("D:P(A;;GRGW;;;{})(A;;GA;;;SY)", peer.sid))?;
    unsafe {
        let handle = CreateNamedPipeW(
            &HSTRING::from(wcc_protocol::pipe_path(id)),
            // Fails if another program has already created a pipe with this name.
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 * 1024,
            64 * 1024,
            0,
            Some(&descriptor.attributes()),
        );
        if handle.is_invalid() {
            return Err(Error::from_win32());
        }
        let pipe = File::from_raw_handle(handle.0);
        if let Err(e) = ConnectNamedPipe(handle, None) {
            // The app may connect before we start waiting, which is fine.
            if e.code() != ERROR_PIPE_CONNECTED.to_hresult() {
                return Err(e);
            }
        }
        let mut pid = 0;
        GetNamedPipeClientProcessId(handle, &mut pid)?;
        if pid != peer.pid {
            return Err(denied("An unknown program connected to the helper."));
        }
        Ok(pipe)
    }
}
