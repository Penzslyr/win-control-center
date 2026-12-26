//! Read-only facts shown on the dashboard. None of this needs administrator rights.

use crate::model::SystemInfo;
use crate::{power, startup, Result};
use serde::Serialize;
use ts_rs::TS;
use windows::core::Owned;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Snapshot {
    pub system: SystemInfo,
    pub power_plan: Option<String>,
    pub disabled_startup: u32,
    pub disabled_services: u32,
}

pub fn snapshot() -> Result<Snapshot> {
    Ok(Snapshot {
        system: info()?,
        power_plan: power::active().ok().and_then(power::name),
        disabled_startup: startup::disabled_count(),
        disabled_services: disabled_services(),
    })
}

pub fn info() -> Result<SystemInfo> {
    let read = || -> std::io::Result<SystemInfo> {
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")?;
        let build: String = key.get_value("CurrentBuildNumber")?;
        Ok(SystemInfo {
            os_build: build.parse().unwrap_or(0),
            edition: key.get_value("EditionID")?,
        })
    };
    read().map_err(|e| crate::Error::io("read", "the Windows version", e))
}

fn disabled_services() -> u32 {
    const WIN32_SERVICE: u32 = 0x30;
    const DISABLED: u32 = 4;
    let Ok(services) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SYSTEM\\CurrentControlSet\\Services")
    else {
        return 0;
    };
    let is_disabled = |name: &String| {
        let read = || -> std::io::Result<bool> {
            let key = services.open_subkey(name)?;
            let kind: u32 = key.get_value("Type")?;
            let start: u32 = key.get_value("Start")?;
            Ok(kind & WIN32_SERVICE != 0 && start == DISABLED)
        };
        read().unwrap_or(false)
    };
    services.enum_keys().flatten().filter(is_disabled).count() as u32
}

/// ID and file name of every running program.
pub fn processes() -> Vec<(u32, String)> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return list;
        };
        let snapshot = Owned::new(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(*snapshot, &mut entry);
        while more.is_ok() {
            let name = &entry.szExeFile;
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            list.push((entry.th32ProcessID, String::from_utf16_lossy(&name[..len])));
            more = Process32NextW(*snapshot, &mut entry);
        }
    }
    list
}

#[cfg(test)]
mod tests {
    #[test]
    fn snapshot_reads_this_machine() {
        let s = super::snapshot().unwrap();
        assert!(s.system.os_build > 10_000);
        assert!(s.power_plan.is_some_and(|p| !p.is_empty()));
    }
}
