//! Quick repairs that Windows itself provides. Every command line is fixed here.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use ts_rs::TS;
use windows::core::{w, Owned, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{FOLDERID_System, FOLDERID_Windows, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RescueTool {
    FlushDns,
    RestartExplorer,
    CheckSystemFiles,
    RepairImage,
    ResetWinsock,
}

fn system(file: &str) -> Result<PathBuf> {
    Ok(crate::paths::known(&FOLDERID_System)?.join(file))
}

pub fn run(tool: RescueTool) -> Result<()> {
    match tool {
        RescueTool::FlushDns => flush_dns(),
        RescueTool::RestartExplorer => restart_explorer(),
        // These take minutes and report their own progress, so they get a window.
        RescueTool::CheckSystemFiles => console("sfc.exe", "/scannow"),
        RescueTool::RepairImage => console("dism.exe", "/Online /Cleanup-Image /RestoreHealth"),
        RescueTool::ResetWinsock => console("netsh.exe", "winsock reset"),
    }
}

/// Needs elevation. Without it, Windows reports success but keeps the cache.
pub fn flush_dns() -> Result<()> {
    let status = Command::new(system("ipconfig.exe")?)
        .arg("/flushdns")
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .map_err(|e| Error::io("run", "ipconfig", e))?;
    if status.success() {
        return Ok(());
    }
    Err(Error::Invalid(
        "Windows could not clear the DNS cache".into(),
    ))
}

/// Runs a system program in an elevated console that stays open until a key is pressed.
fn console(program: &str, args: &str) -> Result<()> {
    let line = console_line(&system(program)?.display().to_string(), args);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &HSTRING::from(system("cmd.exe")?.as_os_str()),
            &HSTRING::from(line),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result.0 as usize > 32 {
        return Ok(());
    }
    let error = windows::core::Error::from_win32();
    if error.code() == ERROR_CANCELLED.to_hresult() {
        return Err(Error::Declined);
    }
    Err(error.into())
}

/// `/s` removes only the outer pair of quotes, so the inner pair protects the path.
fn console_line(program: &str, args: &str) -> String {
    format!(r#"/d /s /c ""{program}" {args} & echo. & pause""#)
}

/// Process that owns the taskbar and the desktop.
fn shell_process() -> Option<u32> {
    let mut id = 0;
    unsafe {
        let window = GetShellWindow();
        if window == HWND::default() {
            return None;
        }
        GetWindowThreadProcessId(window, Some(&mut id));
    }
    (id != 0).then_some(id)
}

fn restart_explorer() -> Result<()> {
    let old = shell_process();
    if let Some(id) = old {
        unsafe {
            let process = Owned::new(OpenProcess(
                PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                id,
            )?);
            TerminateProcess(*process, 1)?;
            WaitForSingleObject(*process, 5000);
        }
    }
    // Windows normally starts it again by itself.
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if shell_process().is_some_and(|id| Some(id) != old) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let explorer = crate::paths::known(&FOLDERID_Windows)?.join("explorer.exe");
    Command::new(explorer)
        .spawn()
        .map(|_| ())
        .map_err(|e| Error::io("start", "Windows Explorer", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_line_runs_the_program_with_its_arguments() {
        let ping = system("ping.exe").unwrap().display().to_string();
        let line = console_line(&ping, "-n 1 127.0.0.1").replace("& pause", "& echo end");
        let output = Command::new(system("cmd.exe").unwrap())
            .raw_arg(line)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            text.contains("127.0.0.1") && text.trim_end().ends_with("end"),
            "{text}"
        );
    }

    #[test]
    fn finds_the_desktop_process() {
        assert!(shell_process().is_some());
    }
}
