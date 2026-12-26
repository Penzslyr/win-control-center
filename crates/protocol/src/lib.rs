//! Typed messages between the app and its elevated helper.
//!
//! The helper only ever receives item IDs, record IDs and flags. Registry paths,
//! commands and scripts are deliberately impossible to express here.

pub mod client;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, Read, Write};
use ts_rs::TS;
use uuid::Uuid;
use wcc_core::cleaner::CleanReport;
use wcc_core::drives::DriveDetails;
use wcc_core::model::{ChangeSet, RevertReport, Trigger};
use wcc_core::startup::StartupMode;
use wcc_core::ApiError;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HELPER_EXE: &str = "wcc-helper.exe";
pub const APP_EXE: &str = "win-control-center.exe";
const MAX_MESSAGE: u32 = 8 * 1024 * 1024;

pub fn pipe_path(id: Uuid) -> String {
    format!(r"\\.\pipe\WinControlCenter-{id}")
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    Hello {
        version: String,
    },
    Apply {
        ids: Vec<String>,
        trigger: Trigger,
        restore_point: bool,
    },
    /// Changes a startup item, which the helper looks up again by its ID.
    SetStartup {
        id: String,
        mode: StartupMode,
        restore_point: bool,
    },
    TurnOff {
        id: String,
        restore_point: bool,
    },
    /// Deletes caches of the given categories, whose folders are built into the helper.
    Clean {
        ids: Vec<String>,
    },
    Rollback {
        id: Uuid,
        tweak_id: Option<String>,
        force: bool,
    },
    RevertAll {
        force: bool,
    },
    RestoreDefaults {
        restore_point: bool,
    },
    KeepInterrupted {
        id: Uuid,
    },
    /// Pauses Windows Update for some weeks, or resumes it.
    PauseUpdates {
        weeks: Option<u8>,
        restore_point: bool,
    },
    /// Changes how a network adapter, which the helper looks up again, acknowledges data.
    SetAcknowledge {
        adapter: Uuid,
        on: bool,
        restore_point: bool,
    },
    /// Stops a fixed set of services until resumed or until the app closes.
    PauseServices,
    ResumeServices,
    FlushDns,
    DriveDetails,
    CreateRestorePoint,
    ListRestorePoints,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Reply {
    Ready,
    Done,
    Change(ChangeSet),
    Report(RevertReport),
    Cleaned(CleanReport),
    Drives(Vec<DriveDetails>),
    Created(CreatedRestorePoint),
    RestorePoints(Vec<RestorePoint>),
}

pub type Response = Result<Reply, ApiError>;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RestorePoint {
    pub sequence_number: u32,
    pub description: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatedRestorePoint {
    /// False when Windows skipped the request because a recent restore point exists.
    pub created: bool,
    pub point: RestorePoint,
}

pub fn send(writer: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    let len = u32::try_from(body.len())
        .ok()
        .filter(|len| *len <= MAX_MESSAGE)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "message is too large"))?;
    let mut frame = len.to_le_bytes().to_vec();
    frame.extend(body);
    writer.write_all(&frame)
}

pub fn receive<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<T> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message is too large",
        ));
    }
    let mut body = vec![0; len as usize];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_a_round_trip() {
        let mut buffer = Vec::new();
        let id = Uuid::now_v7();
        send(
            &mut buffer,
            &Request::Rollback {
                id,
                tweak_id: None,
                force: true,
            },
        )
        .unwrap();
        let request: Request = receive(&mut buffer.as_slice()).unwrap();
        assert!(matches!(request, Request::Rollback { id: i, force: true, .. } if i == id));
    }

    #[test]
    fn oversized_and_malformed_messages_are_rejected() {
        assert!(receive::<Request>(&mut u32::MAX.to_le_bytes().as_slice()).is_err());
        // A path instead of a record ID must not get through.
        let body = br#"{"type":"rollback","id":"..\\..\\evil","tweakId":null,"force":true}"#;
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend(body);
        assert!(receive::<Request>(&mut frame.as_slice()).is_err());
    }
}
