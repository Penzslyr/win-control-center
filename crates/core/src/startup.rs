//! Everything that starts with Windows, and how to turn it off, on, or delay it.
//!
//! Items are found on the PC, so they cannot be in the catalog. The helper is given only
//! an item's ID; it searches again itself and builds the change from what it finds.

use crate::catalog::{Tweak, TweakOp};
use crate::model::*;
use crate::targets::{registry, task};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use ts_rs::TS;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsForUserW;
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::RegKey;

const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_ONCE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
const RUN32: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
const BLOCKED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Blocked";
const FOLDER: &str = "Microsoft\\Windows\\Start Menu\\Programs\\Startup";
const APP_MODEL: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel";
/// Name of this app's own entry in the user's Run key.
pub const OWN_ENTRY: &str = "WinControlCenter";
pub const MAX_DELAY: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum StartupSource {
    RunUser,
    RunMachine,
    RunMachine32,
    RunOnceUser,
    RunOnceMachine,
    FolderUser,
    FolderMachine,
    Task,
    StoreApp,
    ShellExtension,
}

impl StartupSource {
    pub fn scope(self) -> Scope {
        match self {
            Self::RunMachine
            | Self::RunMachine32
            | Self::RunOnceMachine
            | Self::FolderMachine
            | Self::Task => Scope::Machine,
            _ => Scope::User,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::RunUser => "runUser",
            Self::RunMachine => "runMachine",
            Self::RunMachine32 => "runMachine32",
            Self::RunOnceUser => "runOnceUser",
            Self::RunOnceMachine => "runOnceMachine",
            Self::FolderUser => "folderUser",
            Self::FolderMachine => "folderMachine",
            Self::Task => "task",
            Self::StoreApp => "storeApp",
            Self::ShellExtension => "shellExtension",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum StartupMode {
    On,
    Off,
    Delayed { minutes: u32 },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StartupItem {
    pub id: String,
    pub name: String,
    pub source: StartupSource,
    pub scope: Scope,
    pub command: String,
    pub publisher: Option<String>,
    /// The program this entry points to no longer exists.
    pub is_missing: bool,
    pub mode: StartupMode,
    pub can_change: bool,
    pub can_delay: bool,
    pub risk: Risk,
    #[serde(skip)]
    #[ts(skip)]
    switch: Option<Target>,
    #[serde(skip)]
    #[ts(skip)]
    launch: Option<(PathBuf, String)>,
}

impl StartupItem {
    fn new(source: StartupSource, key: &str, name: &str, command: String) -> Self {
        let scope = source.scope();
        let launch = resolve(&command, scope);
        let publisher = launch.as_ref().and_then(|(path, _)| company(path));
        Self {
            id: format!("startup.{}.{key}", source.key()),
            name: name.to_owned(),
            source,
            scope,
            is_missing: !command.is_empty() && launch.is_none(),
            publisher,
            command,
            mode: StartupMode::On,
            can_change: false,
            can_delay: false,
            // Entries for all users often belong to drivers or security software.
            risk: match scope {
                Scope::User => Risk::Safe,
                Scope::Machine => Risk::Caution,
            },
            switch: None,
            launch,
        }
    }

    fn switched_by(mut self, target: Target, enabled: bool) -> Self {
        self.switch = Some(target);
        self.can_change = true;
        self.mode = if enabled {
            StartupMode::On
        } else {
            StartupMode::Off
        };
        self
    }

    fn delay_task(&self) -> Target {
        // FNV-1a keeps names unique even if they differ only in replaced characters.
        let hash = self.id.bytes().fold(0x811c_9dc5_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        let safe: String = self
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " .-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(60)
            .collect();
        Target::Task {
            path: format!("{}{}-{hash:08x}", task::PREFIX, safe.trim()),
        }
    }
}

/// All items of one scope. A source that cannot be read is left out.
pub fn list(scope: Scope) -> Vec<StartupItem> {
    use StartupSource::*;
    let mut items = Vec::new();
    match scope {
        Scope::User => {
            run_entries(RunUser, RUN, "Run", &mut items);
            run_entries(RunOnceUser, RUN_ONCE, "", &mut items);
            if let Ok(base) = std::env::var("APPDATA") {
                folder_entries(FolderUser, &Path::new(&base).join(FOLDER), &mut items);
            }
            store_apps(&mut items);
            shell_extensions(&mut items);
        }
        Scope::Machine => {
            run_entries(RunMachine, RUN, "Run", &mut items);
            run_entries(RunMachine32, RUN32, "Run32", &mut items);
            run_entries(RunOnceMachine, RUN_ONCE, "", &mut items);
            if let Some(base) = crate::paths::machine_dir()
                .ok()
                .as_deref()
                .and_then(Path::parent)
            {
                folder_entries(FolderMachine, &base.join(FOLDER), &mut items);
            }
            for t in task::list_startup().unwrap_or_default() {
                let target = Target::Task {
                    path: t.path.clone(),
                };
                let item = StartupItem::new(Task, &t.path, &t.name, t.command);
                items.push(item.switched_by(target, t.enabled));
            }
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

pub fn find(id: &str, scope: Scope) -> Result<StartupItem> {
    list(scope)
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| Error::UnknownTweak(id.to_owned()))
}

/// Entries that are turned off, not counting context menu extensions.
pub fn disabled_count() -> u32 {
    let is_off =
        |i: &StartupItem| i.mode == StartupMode::Off && i.source != StartupSource::ShellExtension;
    [Scope::User, Scope::Machine]
        .into_iter()
        .map(|s| list(s).iter().filter(|i| is_off(i)).count() as u32)
        .sum()
}

fn hive(scope: Scope) -> Hive {
    match scope {
        Scope::User => Hive::HKCU,
        Scope::Machine => Hive::HKLM,
    }
}

fn root(scope: Scope) -> RegKey {
    RegKey::predef(match scope {
        Scope::User => HKEY_CURRENT_USER,
        Scope::Machine => HKEY_LOCAL_MACHINE,
    })
}

fn registry_target(hive: Hive, key: String, name: &str) -> Target {
    Target::Registry {
        hive,
        key,
        name: name.to_owned(),
        view: View::Bit64,
    }
}

/// Without a record, or with an even first byte, Windows starts the entry.
fn is_approved(state: &State) -> bool {
    match &state.value {
        Some(Value::Registry(RegData::Raw { hex, .. })) => hex
            .get(..2)
            .and_then(|b| u8::from_str_radix(b, 16).ok())
            .is_none_or(|b| b & 1 == 0),
        _ => true,
    }
}

fn approval(source: StartupSource, list: &str, name: &str) -> (Target, bool) {
    let hive = hive(source.scope());
    let key = format!("{APPROVED}\\{list}");
    let state = registry::read(hive, View::Bit64, &key, name);
    (
        registry_target(hive, key, name),
        state.is_ok_and(|s| is_approved(&s)),
    )
}

fn run_entries(source: StartupSource, path: &str, list: &str, items: &mut Vec<StartupItem>) {
    let Ok(key) = root(source.scope()).open_subkey(path) else {
        return;
    };
    for (name, value) in key.enum_values().flatten() {
        let Ok(command) = String::from_reg_value(&value) else {
            continue;
        };
        if name.is_empty() || command.trim().is_empty() {
            continue;
        }
        let mut item = StartupItem::new(source, &name, &name, command);
        // RunOnce entries belong to unfinished installations and are only shown.
        if !list.is_empty() {
            let (target, enabled) = approval(source, list, &name);
            item = item.switched_by(target, enabled);
            item.can_delay = item.launch.is_some() && name != OWN_ENTRY;
            if let (StartupMode::Off, Some(minutes)) = (item.mode, delay_of(&item)) {
                item.mode = StartupMode::Delayed { minutes };
            }
        }
        items.push(item);
    }
}

fn delay_of(item: &StartupItem) -> Option<u32> {
    let Target::Task { path } = item.delay_task() else {
        return None;
    };
    match task::read(&path).ok()?.value? {
        Value::Task(TaskState {
            enabled: true,
            delay: Some(delay),
            ..
        }) => delay.strip_prefix("PT")?.strip_suffix('M')?.parse().ok(),
        _ => None,
    }
}

fn folder_entries(source: StartupSource, folder: &Path, items: &mut Vec<StartupItem>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let name = file.strip_suffix(".lnk").unwrap_or(&file).to_owned();
        let (target, enabled) = approval(source, "StartupFolder", &file);
        let command = format!("\"{}\"", entry.path().display());
        items.push(StartupItem::new(source, &file, &name, command).switched_by(target, enabled));
    }
}

/// Startup tasks declared by Store apps. State 2 is on, 0 and 1 are off, 3 and 4 are
/// set by an organization.
fn store_apps(items: &mut Vec<StartupItem>) {
    let user = root(Scope::User);
    let data = format!("{APP_MODEL}\\SystemAppData");
    let Ok(families) = user.open_subkey(&data) else {
        return;
    };
    let installed: Vec<String> = user
        .open_subkey(format!("{APP_MODEL}\\Repository\\Packages"))
        .map(|k| k.enum_keys().flatten().collect())
        .unwrap_or_default();
    for family in families.enum_keys().flatten() {
        // The family is "Name_Publisher", a package "Name_Version_Architecture__Publisher".
        let Some((name, publisher)) = family.rsplit_once('_') else {
            continue;
        };
        let (start, end) = (format!("{name}_"), format!("_{publisher}"));
        if !installed
            .iter()
            .any(|p| p.starts_with(&start) && p.ends_with(&end))
        {
            continue;
        }
        let Ok(tasks) = families.open_subkey(&family) else {
            continue;
        };
        for task in tasks.enum_keys().flatten() {
            let state = tasks.open_subkey(&task).and_then(|k| k.get_value("State"));
            let Ok(state): std::io::Result<u32> = state else {
                continue;
            };
            let id = format!("{family}\\{task}");
            // Most names start with the publisher, as in "Contoso.Player".
            let short = name.split_once('.').map_or(name, |(_, rest)| rest);
            let mut item = StartupItem::new(StartupSource::StoreApp, &id, short, String::new());
            item.command = task.clone();
            let target = registry_target(Hive::HKCU, format!("{data}\\{id}"), "State");
            item = item.switched_by(target, matches!(state, 2 | 4));
            item.can_change = state <= 2;
            items.push(item);
        }
    }
}

/// Context menu extensions of other programs. Those inside the Windows folder are left out.
fn shell_extensions(items: &mut Vec<StartupItem>) {
    const CLASSES: [&str; 7] = [
        "*",
        "AllFilesystemObjects",
        "Directory",
        "Directory\\Background",
        "Folder",
        "Drive",
        "DesktopBackground",
    ];
    let classes = RegKey::predef(HKEY_CLASSES_ROOT);
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let windows = format!("{}\\", windows.to_lowercase());
    let mut seen = std::collections::HashSet::new();
    for class in CLASSES {
        let Ok(handlers) = classes.open_subkey(format!("{class}\\shellex\\ContextMenuHandlers"))
        else {
            continue;
        };
        for handler in handlers.enum_keys().flatten() {
            let value: String = handlers
                .open_subkey(&handler)
                .and_then(|k| k.get_value(""))
                .unwrap_or_default();
            let Some(clsid) = [value.trim(), handler.trim()]
                .into_iter()
                .find(|c| is_clsid(c))
                .map(str::to_uppercase)
            else {
                continue;
            };
            let Ok(class) = classes.open_subkey(format!("CLSID\\{clsid}")) else {
                continue;
            };
            let library = class
                .open_subkey("InprocServer32")
                .and_then(|k| k.get_value::<String, _>(""));
            let Ok(library) = library else {
                continue;
            };
            let library = expand(library.trim().trim_matches('"'), Scope::User);
            if library.is_empty()
                || !library.contains('\\')
                || library.to_lowercase().starts_with(&windows)
                || !seen.insert(clsid.clone())
            {
                continue;
            }
            let title: String = class.get_value("").unwrap_or_default();
            let name = [handler.trim(), title.trim()]
                .into_iter()
                .find(|n| !n.is_empty() && !is_clsid(n))
                .unwrap_or(&clsid)
                .to_owned();
            let blocked =
                |hive| registry::read(hive, View::Bit64, BLOCKED, &clsid).is_ok_and(|s| s.exists);
            let for_all = blocked(Hive::HKLM);
            let target = registry_target(Hive::HKCU, BLOCKED.into(), &clsid);
            let command = format!("\"{library}\"");
            let item = StartupItem::new(StartupSource::ShellExtension, &clsid, &name, command);
            let mut item = item.switched_by(target, !for_all && !blocked(Hive::HKCU));
            item.can_change = !for_all;
            items.push(item);
        }
    }
}

fn is_clsid(text: &str) -> bool {
    text.len() == 38
        && text.starts_with('{')
        && text.ends_with('}')
        && uuid::Uuid::try_parse(text).is_ok()
}

/// Builds the change that brings an item into the given mode.
pub fn plan(
    item: &StartupItem,
    mode: StartupMode,
    baseline: &Baseline,
    sid: &str,
) -> Result<Tweak> {
    let Some(switch) = item.switch.clone().filter(|_| item.can_change) else {
        return Err(Error::Invalid(format!("{} cannot be changed", item.name)));
    };
    let on = mode == StartupMode::On;
    let kind = |state: &State| match item.source {
        StartupSource::Task => matches!(&state.value, Some(Value::Task(t)) if t.enabled),
        StartupSource::StoreApp => *state == State::dword(2) || *state == State::dword(4),
        StartupSource::ShellExtension => !state.exists,
        _ => is_approved(state),
    };
    // Going back to the recorded original exactly means nothing of ours remains.
    let original = baseline.entries.get(&switch.id()).map(|e| &e.value);
    let state = match original {
        Some(state) if kind(state) == on => state.clone(),
        _ => match item.source {
            StartupSource::Task => State::present(Value::Task(TaskState {
                enabled: on,
                delay: None,
                xml: None,
            })),
            StartupSource::StoreApp => State::dword(if on { 2 } else { 1 }),
            StartupSource::ShellExtension if on => State::absent(),
            StartupSource::ShellExtension => {
                State::present(Value::Registry(RegData::Sz(item.name.clone())))
            }
            _ => approval_value(on),
        },
    };
    let mut operations = Vec::new();
    // Rewriting an entry that is already off would only change its timestamp.
    if (item.mode == StartupMode::On) != on {
        operations.push(TweakOp::new(switch, state));
    }
    if item.can_delay || matches!(item.mode, StartupMode::Delayed { .. }) {
        let state = match mode {
            StartupMode::Delayed { minutes } => delayed_task(item, minutes, sid)?,
            _ => State::absent(),
        };
        operations.push(TweakOp::new(item.delay_task(), state));
    } else if matches!(mode, StartupMode::Delayed { .. }) {
        return Err(Error::Invalid(format!("{} cannot be delayed", item.name)));
    }
    let mut tweak = Tweak::found("startup", item.id.clone(), item.name.clone(), operations);
    tweak.scope = item.scope;
    tweak.risk = item.risk;
    if item.source == StartupSource::ShellExtension {
        tweak.requires = Requires::SignOut;
    }
    Ok(tweak)
}

/// Starts this app at sign-in, in the notification area.
pub fn own_entry(exe: &Path, on: bool) -> Tweak {
    let command = format!("\"{}\" --tray", exe.display());
    let run = registry_target(Hive::HKCU, RUN.into(), OWN_ENTRY);
    let value = State::present(Value::Registry(RegData::Sz(command)));
    let mut operations = vec![TweakOp::new(run, if on { value } else { State::absent() })];
    if on {
        // The entry may have been turned off in Task Manager earlier.
        let target = registry_target(Hive::HKCU, format!("{APPROVED}\\Run"), OWN_ENTRY);
        operations.push(TweakOp::new(target, State::absent()));
    }
    let name = "Win Control Center".to_owned();
    Tweak::found("startup", "startup.self".into(), name, operations)
}

/// Whether Windows will start this app at sign-in.
pub fn is_own_entry_on() -> bool {
    registry::read(Hive::HKCU, View::Bit64, RUN, OWN_ENTRY).is_ok_and(|s| s.exists)
        && approval(StartupSource::RunUser, "Run", OWN_ENTRY).1
}

/// The same 12 bytes that Task Manager writes: a flag and the time it was turned off.
fn approval_value(on: bool) -> State {
    const TICKS_TO_1970: u64 = 116_444_736_000_000_000;
    let mut bytes = [0u8; 12];
    if on {
        bytes[0] = 2;
    } else {
        bytes[0] = 3;
        let ticks = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| (d.as_nanos() / 100) as u64 + TICKS_TO_1970);
        bytes[4..].copy_from_slice(&ticks.to_le_bytes());
    }
    State::present(Value::Registry(RegData::Raw {
        vtype: REG_BINARY as u32,
        hex: bytes.iter().map(|b| format!("{b:02x}")).collect(),
    }))
}

fn delayed_task(item: &StartupItem, minutes: u32, sid: &str) -> Result<State> {
    let Some((program, arguments)) = &item.launch else {
        return Err(Error::Invalid(format!(
            "the program of {} was not found",
            item.name
        )));
    };
    if !(1..=MAX_DELAY).contains(&minutes) {
        return Err(Error::Invalid(format!(
            "a delay of {minutes} minutes is not supported"
        )));
    }
    let delay = format!("PT{minutes}M");
    // Either way the program runs without elevation, as it did before.
    let (trigger, principal) = match item.scope {
        Scope::User => (
            format!("<UserId>{sid}</UserId>"),
            format!("<UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType>"),
        ),
        Scope::Machine => (String::new(), "<GroupId>S-1-5-32-545</GroupId>".to_owned()),
    };
    let folder = program.parent().unwrap_or(program);
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Delayed start of {name}, created by Win Control Center.</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled>{trigger}<Delay>{delay}</Delay></LogonTrigger></Triggers>
<Principals><Principal id="Author">{principal}<RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings>
<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
<Priority>5</Priority>
</Settings>
<Actions Context="Author"><Exec><Command>{program}</Command><Arguments>{arguments}</Arguments><WorkingDirectory>{folder}</WorkingDirectory></Exec></Actions>
</Task>"#,
        name = escape(&item.name),
        program = escape(&program.display().to_string()),
        arguments = escape(arguments),
        folder = escape(&folder.display().to_string()),
    );
    // An empty element would be rejected.
    let xml = xml.replace("<Arguments></Arguments>", "");
    Ok(State::present(Value::Task(TaskState {
        enabled: true,
        delay: Some(delay),
        xml: Some(xml),
    })))
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .fold(String::new(), |mut out, c| {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                c => out.push(c),
            }
            out
        })
}

/// Expands %VARIABLES%. For machine items only system variables count, because a user
/// can set their own ones to redirect a path.
fn expand(text: &str, scope: Scope) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    match scope {
        Scope::Machine => {
            let mut buffer = vec![0u16; 32_768];
            let source = HSTRING::from(text);
            match unsafe { ExpandEnvironmentStringsForUserW(None, &source, &mut buffer) } {
                Ok(()) => {
                    let end = buffer.iter().position(|c| *c == 0).unwrap_or(0);
                    String::from_utf16_lossy(&buffer[..end])
                }
                Err(_) => text.to_owned(),
            }
        }
        Scope::User => {
            let mut parts = text.split('%');
            let mut out = parts.next().unwrap_or_default().to_owned();
            let mut rest: Vec<&str> = parts.collect();
            let tail = if rest.len() % 2 == 1 {
                rest.pop()
            } else {
                None
            };
            for pair in rest.chunks(2) {
                match std::env::var(pair[0]) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => out.push_str(&format!("%{}%", pair[0])),
                }
                out.push_str(pair[1]);
            }
            if let Some(tail) = tail {
                out.push('%');
                out.push_str(tail);
            }
            out
        }
    }
}

/// Splits a command line into an existing program and its arguments, following the same
/// rules as Windows for unquoted paths with spaces.
fn resolve(command: &str, scope: Scope) -> Option<(PathBuf, String)> {
    let command = expand(command.trim(), scope);
    let existing = |path: &str| {
        [path.to_owned(), format!("{path}.exe")]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_absolute() && p.is_file())
    };
    if let Some(rest) = command.strip_prefix('"') {
        let (path, arguments) = rest.split_once('"').unwrap_or((rest, ""));
        return existing(path).map(|p| (p, arguments.trim().to_owned()));
    }
    let ends = command.match_indices(' ').map(|(i, _)| i);
    for end in ends.chain(std::iter::once(command.len())) {
        if let Some(path) = existing(&command[..end]) {
            return Some((path, command[end..].trim().to_owned()));
        }
    }
    // Programs in the Windows folder are often given by name only.
    let (name, arguments) = command.split_once(' ').unwrap_or((&command, ""));
    if name.contains(['\\', '/', ':']) {
        return None;
    }
    let windows = expand("%SystemRoot%", scope);
    existing(&format!("{windows}\\System32\\{name}")).map(|p| (p, arguments.trim().to_owned()))
}

/// Company name from the version information of a program.
fn company(path: &Path) -> Option<String> {
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let query = |path: &str| {
            let mut value = std::ptr::null_mut();
            let mut len = 0;
            let path = HSTRING::from(path);
            VerQueryValueW(
                data.as_ptr() as *const _,
                PCWSTR(path.as_ptr()),
                &mut value,
                &mut len,
            )
            .as_bool()
            .then_some((value, len))
            .filter(|(_, len)| *len > 0)
        };
        let (table, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let [language, codepage] = *(table as *const [u16; 2]);
        let (text, _) = query(&format!(
            "\\StringFileInfo\\{language:04x}{codepage:04x}\\CompanyName"
        ))?;
        let text = PWSTR(text as *mut u16).to_string().ok()?;
        Some(text.trim().to_owned()).filter(|t| !t.is_empty())
    }
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
