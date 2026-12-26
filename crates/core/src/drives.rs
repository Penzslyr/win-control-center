//! Health of the physical drives, as Windows itself judges it from their S.M.A.R.T. data.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use wmi::{COMLibrary, WMIConnection, WMIError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DriveKind {
    Ssd,
    HardDisk,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DriveHealth {
    Healthy,
    Warning,
    Failing,
    Unknown,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct PhysicalDrive {
    pub id: String,
    pub name: String,
    pub kind: DriveKind,
    pub health: DriveHealth,
    pub size: u64,
}

/// Facts that Windows shows to administrators only. Many drives report just some of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DriveDetails {
    pub id: String,
    pub temperature: Option<u8>,
    /// Used part of the expected lifetime of an SSD, in percent.
    pub wear: Option<u8>,
    pub hours_on: Option<u32>,
    /// Data that could not be read or written even after retries.
    pub errors: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename = "MSFT_PhysicalDisk", rename_all = "PascalCase")]
struct Disk {
    device_id: String,
    friendly_name: Option<String>,
    media_type: Option<u16>,
    health_status: Option<u16>,
    size: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename = "MSFT_StorageReliabilityCounter", rename_all = "PascalCase")]
struct Counter {
    device_id: String,
    temperature: Option<u8>,
    wear: Option<u8>,
    power_on_hours: Option<u32>,
    read_errors_uncorrected: Option<u64>,
    write_errors_uncorrected: Option<u64>,
}

fn connect() -> std::result::Result<WMIConnection, WMIError> {
    WMIConnection::with_namespace_path("ROOT\\Microsoft\\Windows\\Storage", COMLibrary::new()?)
}

fn failed(e: WMIError) -> Error {
    Error::Unavailable(format!(
        "Windows did not report the state of the drives: {e}"
    ))
}

pub fn list() -> Result<Vec<PhysicalDrive>> {
    let disks: Vec<Disk> = connect().and_then(|wmi| wmi.query()).map_err(failed)?;
    let mut drives: Vec<_> = disks.into_iter().map(describe).collect();
    drives.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(drives)
}

fn describe(disk: Disk) -> PhysicalDrive {
    PhysicalDrive {
        name: disk.friendly_name.unwrap_or_default().trim().to_owned(),
        kind: match disk.media_type {
            Some(3) => DriveKind::HardDisk,
            Some(4) => DriveKind::Ssd,
            _ => DriveKind::Other,
        },
        health: match disk.health_status {
            Some(0) => DriveHealth::Healthy,
            Some(1) => DriveHealth::Warning,
            Some(2) => DriveHealth::Failing,
            _ => DriveHealth::Unknown,
        },
        size: disk.size.unwrap_or(0),
        id: disk.device_id,
    }
}

/// Needs elevation.
pub fn details() -> Result<Vec<DriveDetails>> {
    let counters: Vec<Counter> = connect().and_then(|wmi| wmi.query()).map_err(failed)?;
    if counters.is_empty() {
        let message = "Windows has no detailed data about the drives of this PC.";
        return Err(Error::Unavailable(message.into()));
    }
    Ok(counters.into_iter().map(summarize).collect())
}

fn summarize(counter: Counter) -> DriveDetails {
    let errors = (
        counter.read_errors_uncorrected,
        counter.write_errors_uncorrected,
    );
    DriveDetails {
        id: counter.device_id,
        // Drives without a sensor report zero.
        temperature: counter.temperature.filter(|t| *t > 0),
        wear: counter.wear.filter(|w| *w <= 100),
        hours_on: counter.power_on_hours,
        errors: match errors {
            (None, None) => None,
            (read, write) => Some(read.unwrap_or(0) + write.unwrap_or(0)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_drives_of_this_machine() {
        let drives = list().unwrap();
        assert!(!drives.is_empty());
        assert!(drives.iter().all(|d| d.size > 0 && !d.name.is_empty()));
    }

    #[test]
    fn leaves_out_what_a_drive_does_not_report() {
        let counter = Counter {
            device_id: "0".into(),
            temperature: Some(0),
            wear: Some(255),
            power_on_hours: Some(12),
            read_errors_uncorrected: None,
            write_errors_uncorrected: Some(2),
        };
        let details = summarize(counter);
        assert_eq!((details.temperature, details.wear), (None, None));
        assert_eq!((details.hours_on, details.errors), (Some(12), Some(2)));
    }
}
