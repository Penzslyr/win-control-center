//! Scheduled tasks. Existing tasks are only switched on or off; tasks are created and
//! deleted only under this app's own name prefix.

use crate::model::{State, TaskState, Value};
use crate::{Error, Result};
use windows::core::{Interface, BSTR, HRESULT};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, E_ACCESSDENIED, VARIANT_BOOL,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;

pub const PREFIX: &str = "\\Win Control Center - ";

pub struct StartupTask {
    pub path: String,
    pub name: String,
    pub enabled: bool,
    pub command: String,
}

fn service() -> Result<ITaskService> {
    unsafe {
        // Harmless if the thread is already initialized in either mode.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none)?;
        Ok(service)
    }
}

fn is_missing(code: HRESULT) -> bool {
    code == ERROR_FILE_NOT_FOUND.to_hresult() || code == ERROR_PATH_NOT_FOUND.to_hresult()
}

fn map(path: &str, error: windows::core::Error) -> Error {
    if error.code() == E_ACCESSDENIED {
        Error::AccessDenied(format!("the scheduled task {path}"))
    } else {
        error.into()
    }
}

fn find(path: &str) -> Result<Option<IRegisteredTask>> {
    unsafe {
        let root = service()?.GetFolder(&BSTR::from("\\"))?;
        match root.GetTask(&BSTR::from(path)) {
            Ok(task) => Ok(Some(task)),
            Err(e) if is_missing(e.code()) => Ok(None),
            Err(e) => Err(map(path, e)),
        }
    }
}

pub fn read(path: &str) -> Result<State> {
    let Some(task) = find(path)? else {
        return Ok(State::absent());
    };
    unsafe {
        let is_own = path.starts_with(PREFIX);
        Ok(State::present(Value::Task(TaskState {
            enabled: task.Enabled()?.as_bool(),
            delay: if is_own { logon_delay(&task)? } else { None },
            xml: if is_own {
                Some(task.Xml()?.to_string())
            } else {
                None
            },
        })))
    }
}

pub fn write(path: &str, state: &TaskState) -> Result<()> {
    let fail = |e| map(path, e);
    let Some(xml) = &state.xml else {
        let task = find(path)?
            .ok_or_else(|| Error::Invalid(format!("the scheduled task {path} no longer exists")))?;
        return unsafe { task.SetEnabled(VARIANT_BOOL::from(state.enabled)) }.map_err(fail);
    };
    require_own(path)?;
    unsafe {
        let root = service()?.GetFolder(&BSTR::from("\\"))?;
        let none = VARIANT::default();
        root.RegisterTask(
            &BSTR::from(path),
            &BSTR::from(xml.as_str()),
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_NONE,
            &none,
        )
        .and_then(|task| task.SetEnabled(VARIANT_BOOL::from(state.enabled)))
        .map_err(fail)
    }
}

pub fn delete(path: &str) -> Result<()> {
    require_own(path)?;
    unsafe {
        let root = service()?.GetFolder(&BSTR::from("\\"))?;
        match root.DeleteTask(&BSTR::from(path), 0) {
            Err(e) if !is_missing(e.code()) => Err(map(path, e)),
            _ => Ok(()),
        }
    }
}

fn require_own(path: &str) -> Result<()> {
    if path.starts_with(PREFIX) {
        return Ok(());
    }
    Err(Error::Invalid(format!(
        "{path} was not created by this app"
    )))
}

/// Trigger types of a task, and the delay of its first sign-in trigger.
unsafe fn triggers(task: &IRegisteredTask) -> windows::core::Result<Vec<ITrigger>> {
    let list = task.Definition()?.Triggers()?;
    let mut count = 0;
    list.Count(&mut count)?;
    (1..=count).map(|i| list.get_Item(i)).collect()
}

unsafe fn logon_delay(task: &IRegisteredTask) -> Result<Option<String>> {
    for trigger in triggers(task)? {
        if let Ok(logon) = trigger.cast::<ILogonTrigger>() {
            let mut delay = BSTR::new();
            logon.Delay(&mut delay)?;
            return Ok(Some(delay.to_string()).filter(|d| !d.is_empty()));
        }
    }
    Ok(None)
}

/// Tasks of other programs that run at startup or sign-in. Windows' own are left out.
pub fn list_startup() -> Result<Vec<StartupTask>> {
    let mut found = Vec::new();
    unsafe {
        let root = service()?.GetFolder(&BSTR::from("\\"))?;
        collect(&root, &mut found)?;
    }
    Ok(found)
}

unsafe fn collect(folder: &ITaskFolder, found: &mut Vec<StartupTask>) -> Result<()> {
    if folder
        .Path()?
        .to_string()
        .eq_ignore_ascii_case("\\Microsoft\\Windows")
    {
        return Ok(());
    }
    let tasks = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
    for i in 1..=tasks.Count()? {
        // One unreadable task must not hide the others.
        if let Ok(Some(task)) = tasks.get_Item(&VARIANT::from(i)).and_then(|t| describe(&t)) {
            if !task.path.starts_with(PREFIX) {
                found.push(task);
            }
        }
    }
    let folders = folder.GetFolders(0)?;
    for i in 1..=folders.Count()? {
        if let Ok(child) = folders.get_Item(&VARIANT::from(i)) {
            let _ = collect(&child, found);
        }
    }
    Ok(())
}

unsafe fn describe(task: &IRegisteredTask) -> windows::core::Result<Option<StartupTask>> {
    let mut at_startup = false;
    for trigger in triggers(task)? {
        let mut kind = TASK_TRIGGER_TYPE2::default();
        trigger.Type(&mut kind)?;
        at_startup |= kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT;
    }
    if !at_startup {
        return Ok(None);
    }
    let actions = task.Definition()?.Actions()?;
    let mut count = 0;
    actions.Count(&mut count)?;
    let mut command = String::new();
    if count > 0 {
        if let Ok(exec) = actions.get_Item(1)?.cast::<IExecAction>() {
            let (mut path, mut arguments) = (BSTR::new(), BSTR::new());
            exec.Path(&mut path)?;
            exec.Arguments(&mut arguments)?;
            let path = path.to_string();
            command = format!("\"{}\" {arguments}", path.trim_matches('"'))
                .trim_end()
                .to_owned();
        }
    }
    Ok(Some(StartupTask {
        path: task.Path()?.to_string(),
        name: task.Name()?.to_string(),
        enabled: task.Enabled()?.as_bool(),
        command,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_create_or_delete_tasks_of_others() {
        assert!(delete("\\Microsoft\\Windows\\Defrag\\ScheduledDefrag").is_err());
        let state = TaskState {
            enabled: true,
            delay: None,
            xml: Some("<Task/>".into()),
        };
        assert!(write("\\Someone else", &state).is_err());
    }

    #[test]
    fn missing_task_is_absent() {
        assert_eq!(read("\\Wcc no such task").unwrap(), State::absent());
    }
}
