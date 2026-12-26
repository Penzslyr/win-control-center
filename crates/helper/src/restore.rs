//! System Restore through WMI, the same interface that PowerShell uses.

use serde::{Deserialize, Serialize};
use wcc_core::ApiError;
use wcc_protocol::{CreatedRestorePoint, RestorePoint};
use wmi::{COMLibrary, WMIConnection, WMIError};

const DESCRIPTION: &str = "Win Control Center checkpoint";
const MODIFY_SETTINGS: i32 = 12;
const BEGIN_SYSTEM_CHANGE: i32 = 100;
const ERROR_SERVICE_DISABLED: u32 = 1058;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    sequence_number: u32,
    description: String,
    creation_time: String,
}

/// The type name selects the WMI class.
#[derive(Deserialize)]
struct SystemRestore;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct CreateInput {
    description: String,
    // WMI declares these as uint32 but only accepts them as signed 32-bit variants.
    restore_point_type: i32,
    event_type: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Output {
    return_value: u32,
}

fn failed(e: WMIError) -> ApiError {
    ApiError::new(
        "restorePoint",
        format!("System Restore is not available: {e}"),
    )
}

fn connect() -> Result<WMIConnection, WMIError> {
    WMIConnection::with_namespace_path("ROOT\\DEFAULT", COMLibrary::new()?)
}

fn query(wmi: &WMIConnection) -> Result<Vec<RestorePoint>, WMIError> {
    let rows: Vec<Row> =
        wmi.raw_query("SELECT SequenceNumber, Description, CreationTime FROM SystemRestore")?;
    let mut points: Vec<_> = rows
        .into_iter()
        .map(|r| RestorePoint {
            sequence_number: r.sequence_number,
            description: r.description,
            created_at: iso_time(&r.creation_time),
        })
        .collect();
    points.sort_by_key(|p| std::cmp::Reverse(p.sequence_number));
    Ok(points)
}

/// All restore points, newest first.
pub fn list() -> Result<Vec<RestorePoint>, ApiError> {
    connect().and_then(|wmi| query(&wmi)).map_err(failed)
}

pub fn create() -> Result<CreatedRestorePoint, ApiError> {
    let wmi = connect().map_err(failed)?;
    let newest = |wmi| query(wmi).map(|p| p.into_iter().next()).map_err(failed);
    let before = newest(&wmi)?;
    let input = CreateInput {
        description: DESCRIPTION.into(),
        restore_point_type: MODIFY_SETTINGS,
        event_type: BEGIN_SYSTEM_CHANGE,
    };
    let output: Output = wmi
        .exec_class_method::<SystemRestore, _>("CreateRestorePoint", input)
        .map_err(failed)?;
    match output.return_value {
        0 => {}
        ERROR_SERVICE_DISABLED => {
            return Err(ApiError::new(
                "restorePoint",
                "System Protection is turned off, so Windows cannot create restore points.",
            ))
        }
        code => {
            return Err(ApiError::new(
                "restorePoint",
                format!("Windows could not create a restore point (error {code})."),
            ))
        }
    }
    // Windows reports success even when it skips the request, which it does by default
    // if another restore point is less than 24 hours old. The list tells the truth.
    let old = before.map(|p| p.sequence_number);
    match newest(&wmi)? {
        Some(point) => Ok(CreatedRestorePoint {
            created: Some(point.sequence_number) != old,
            point,
        }),
        None => Err(ApiError::new(
            "restorePoint",
            "Windows reported success, but no restore point exists.",
        )),
    }
}

/// Converts `20261226051530.000000-000` to ISO 8601. System Restore uses UTC.
fn iso_time(cim: &str) -> String {
    match cim.get(..14) {
        Some(t) if t.bytes().all(|b| b.is_ascii_digit()) => format!(
            "{}-{}-{}T{}:{}:{}Z",
            &t[..4],
            &t[4..6],
            &t[6..8],
            &t[8..10],
            &t[10..12],
            &t[12..14]
        ),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_wmi_dates() {
        let iso = iso_time("20261226051530.000000-000");
        assert_eq!(iso, "2026-12-26T05:15:30Z");
        assert_eq!(iso_time("garbage"), "");
    }

    /// Creating a restore point needs elevation, so this calls a harmless method with
    /// the same parameter types to check that they are passed correctly.
    #[test]
    fn class_methods_accept_our_parameter_types() {
        #[derive(Deserialize)]
        struct StdRegProv;
        #[derive(Serialize)]
        #[allow(non_snake_case)]
        struct Input {
            hDefKey: i32,
            sSubKeyName: String,
            uRequired: i32,
        }
        #[derive(Deserialize)]
        #[allow(non_snake_case)]
        struct Access {
            ReturnValue: u32,
            bGranted: bool,
        }
        let input = Input {
            hDefKey: 0x8000_0002_u32 as i32,
            sSubKeyName: "SOFTWARE".into(),
            uRequired: 1,
        };
        let out: Access = connect()
            .unwrap()
            .exec_class_method::<StdRegProv, _>("CheckAccess", input)
            .unwrap();
        assert_eq!((out.ReturnValue, out.bGranted), (0, true));
    }
}
