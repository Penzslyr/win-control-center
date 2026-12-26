//! Data written to disk by the Safety Engine.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "UPPERCASE")]
#[ts(export)]
pub enum Risk {
    Safe,
    Caution,
    Expert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "UPPERCASE")]
#[ts(export)]
pub enum Reversibility {
    Full,
    Reinstall,
    None,
}

/// `Machine` changes need the elevated helper; `User` changes do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Scope {
    Machine,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Requires {
    None,
    SignOut,
    Reboot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub enum Hive {
    HKLM,
    HKCU,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub enum View {
    #[default]
    #[serde(rename = "64")]
    Bit64,
    #[serde(rename = "32")]
    Bit32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum Target {
    Registry {
        hive: Hive,
        key: String,
        name: String,
        #[serde(default)]
        view: View,
    },
    Service {
        name: String,
    },
    /// A scheduled task, by its full path.
    Task {
        path: String,
    },
    /// The active power plan.
    PowerPlan,
    /// A Store app of the current user, by its package family name.
    App {
        family: String,
    },
}

impl Target {
    /// Stable identity of the target. Windows compares these names case-insensitively.
    pub fn id(&self) -> String {
        match self {
            Self::Registry {
                hive,
                key,
                name,
                view,
            } => {
                let view = if *view == View::Bit64 { 64 } else { 32 };
                format!("registry:{hive:?}:{view}:{key}:{name}").to_lowercase()
            }
            Self::Service { name } => format!("service:{name}").to_lowercase(),
            Self::Task { path } => format!("task:{path}").to_lowercase(),
            Self::PowerPlan => "powerPlan".to_owned(),
            Self::App { family } => format!("app:{family}").to_lowercase(),
        }
    }

    /// Whether a state describes this kind of target.
    pub fn fits(&self, state: &State) -> bool {
        matches!(
            (self, &state.value),
            (Self::Registry { .. }, None | Some(Value::Registry(_)))
                | (Self::Service { .. }, Some(Value::Service(_)))
                | (Self::Task { .. }, None | Some(Value::Task(_)))
                | (Self::PowerPlan, Some(Value::PowerPlan(_)))
                | (Self::App { .. }, None | Some(Value::App(_)))
        )
    }
}

/// A registry value. Anything that would not survive a round trip is kept as `Raw`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum RegData {
    #[serde(rename = "REG_DWORD")]
    Dword(u32),
    #[serde(rename = "REG_QWORD")]
    Qword(u64),
    #[serde(rename = "REG_SZ")]
    Sz(String),
    #[serde(rename = "REG_EXPAND_SZ")]
    ExpandSz(String),
    #[serde(rename = "REG_MULTI_SZ")]
    MultiSz(Vec<String>),
    #[serde(rename = "RAW")]
    Raw { vtype: u32, hex: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartType {
    Boot,
    System,
    Auto,
    Manual,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceState {
    pub start_type: StartType,
    #[serde(default)]
    pub delayed_auto_start: bool,
    /// `None` in the catalog means "leave the service running or stopped as it is".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskState {
    pub enabled: bool,
    /// Delay of the sign-in trigger, as an ISO 8601 duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<String>,
    /// Full definition. Only kept for tasks that this app created itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanState {
    pub scheme: Uuid,
    /// Only for display; plans can be renamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPackage {
    /// Full package name, which includes the version.
    pub package: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Registry(RegData),
    Service(ServiceState),
    Task(TaskState),
    PowerPlan(PlanState),
    App(AppPackage),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawState")]
pub struct State {
    pub exists: bool,
    #[serde(flatten)]
    pub value: Option<Value>,
}

#[derive(Deserialize)]
struct RawState {
    exists: bool,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

impl TryFrom<RawState> for State {
    type Error = String;

    /// Rejects unreadable data instead of silently treating it as "missing".
    fn try_from(raw: RawState) -> Result<Self, String> {
        match (raw.exists, raw.rest.is_empty()) {
            (false, true) => Ok(Self::absent()),
            (false, false) => Err("a missing item cannot carry a value".into()),
            (true, _) => serde_json::from_value(raw.rest.into())
                .map(Self::present)
                .map_err(|e| format!("unrecognized value: {e}")),
        }
    }
}

impl State {
    pub fn absent() -> Self {
        Self {
            exists: false,
            value: None,
        }
    }

    pub fn present(value: Value) -> Self {
        Self {
            exists: true,
            value: Some(value),
        }
    }

    pub fn dword(value: u32) -> Self {
        Self::present(Value::Registry(RegData::Dword(value)))
    }

    /// Compares what matters: services start and stop on their own, Windows reformats
    /// the XML of scheduled tasks, and Store apps update themselves.
    pub fn matches(&self, other: &Self) -> bool {
        match (&self.value, &other.value) {
            (Some(Value::Service(a)), Some(Value::Service(b))) => {
                a.start_type == b.start_type && a.delayed_auto_start == b.delayed_auto_start
            }
            (Some(Value::Task(a)), Some(Value::Task(b))) => {
                a.enabled == b.enabled && a.delay == b.delay
            }
            (Some(Value::PowerPlan(a)), Some(Value::PowerPlan(b))) => a.scheme == b.scheme,
            (Some(Value::App(_)), Some(Value::App(_))) => true,
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OpStatus {
    /// Written to the journal, outcome unknown. Survives only if the app was interrupted.
    Pending,
    Applied,
    /// The system already had the requested value, so nothing was written.
    Unchanged,
    Failed,
    Reverted,
    /// Something else changed the value after us; the user has to decide.
    Conflict,
}

impl OpStatus {
    /// Whether the system may still carry our value.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Applied | Self::Conflict)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ChangeStatus {
    Pending,
    Applied,
    Unchanged,
    Partial,
    Failed,
    Reverted,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Operation {
    pub seq: u32,
    pub tweak_id: String,
    /// Name of items that are found on the PC rather than listed in the catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    pub risk: Risk,
    pub reversibility: Reversibility,
    pub requires: Requires,
    pub target: Target,
    #[ts(type = "{ exists: boolean } & Record<string, unknown>")]
    pub before: State,
    #[ts(type = "{ exists: boolean } & Record<string, unknown>")]
    pub after: State,
    /// Topmost registry key that did not exist before, removed again on rollback if empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub created_key: Option<String>,
    pub status: OpStatus,
    pub error: Option<String>,
    pub reverted_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Trigger {
    Manual,
    QuickOptimize,
    Profile,
    SelfTest,
    RestoreDefaults,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Origin {
    pub module: String,
    pub trigger: Trigger,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SystemInfo {
    pub os_build: u32,
    pub edition: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RestorePointRef {
    pub requested: bool,
    pub sequence_number: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangeSet {
    pub schema_version: u32,
    pub id: Uuid,
    pub created_at: String,
    pub app_version: String,
    pub scope: Scope,
    pub user_sid: String,
    pub origin: Origin,
    pub system: SystemInfo,
    pub restore_point: RestorePointRef,
    pub status: ChangeStatus,
    pub operations: Vec<Operation>,
}

impl ChangeSet {
    pub fn refresh_status(&mut self) {
        let has = |s: OpStatus| self.operations.iter().any(|o| o.status == s);
        let all = |list: &[OpStatus]| self.operations.iter().all(|o| list.contains(&o.status));
        use OpStatus::*;
        self.status = if has(Pending) {
            ChangeStatus::Pending
        } else if all(&[Unchanged]) {
            ChangeStatus::Unchanged
        } else if all(&[Applied, Conflict, Unchanged]) {
            ChangeStatus::Applied
        } else if all(&[Failed, Unchanged]) {
            ChangeStatus::Failed
        } else if all(&[Reverted, Failed, Unchanged]) {
            ChangeStatus::Reverted
        } else {
            ChangeStatus::Partial
        };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineEntry {
    pub first_seen_at: String,
    pub journal_id: Uuid,
    pub target: Target,
    pub value: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Baseline {
    pub schema_version: u32,
    pub entries: std::collections::BTreeMap<String, BaselineEntry>,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            entries: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TweakState {
    On,
    Off,
    /// The service or app is not installed, so there is nothing to change.
    Missing,
}

/// A catalog item together with its present state on this PC.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TweakInfo {
    pub id: String,
    pub module: String,
    pub scope: Scope,
    pub risk: Risk,
    pub reversibility: Reversibility,
    pub requires: Requires,
    pub state: TweakState,
    /// False when neither the original nor a Windows default is known.
    pub can_turn_off: bool,
    pub target: Target,
    #[ts(type = "{ exists: boolean } & Record<string, unknown>")]
    pub current: State,
}

/// Result of undoing several changes at once.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RevertReport {
    pub reverted: u32,
    pub conflicts: Vec<String>,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
pub struct History {
    /// Newest first.
    pub changes: Vec<ChangeSet>,
    /// One message per record that cannot be read.
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SelfTestStep {
    Apply,
    Verify,
    Undo,
    Restored,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SelfTestResult {
    pub step: SelfTestStep,
    pub ok: bool,
    pub detail: Option<String>,
}
