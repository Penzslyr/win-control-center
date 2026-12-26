//! Reports when the front window or the power source changes. Reacts to Windows events;
//! nothing is polled. The thread behind it exists only while somebody listens.

use crate::state::lock;
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;
use wcc_core::power::RunningApp;
use windows::core::{Owned, BOOL, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::{
    PowerSettingRegisterNotification, PowerSettingUnregisterNotification,
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY,
};
use windows::Win32::System::SystemServices::GUID_ACDC_POWER_SOURCE;
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Event {
    /// Something changed, so the rules should be checked again.
    Look,
    Stop,
}

struct Hooks {
    thread: u32,
    handle: JoinHandle<()>,
}

/// Where the Windows callbacks, which cannot carry state, send their events.
static LISTENERS: Mutex<Vec<(u64, Sender<Event>)>> = Mutex::new(Vec::new());
static HOOKS: Mutex<(u64, Option<Hooks>)> = Mutex::new((0, None));

fn notify_all() {
    for (_, listener) in lock(&LISTENERS).iter() {
        let _ = listener.send(Event::Look);
    }
}

/// A worker thread that receives events until this is dropped.
pub struct Worker {
    id: u64,
    events: Sender<Event>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(work: impl FnOnce(Sender<Event>, Receiver<Event>) + Send + 'static) -> Self {
        let (events, receiver) = channel();
        let sender = events.clone();
        let handle = std::thread::spawn(move || work(sender, receiver));
        let mut hooks = lock(&HOOKS);
        hooks.0 += 1;
        let id = hooks.0;
        lock(&LISTENERS).push((id, events.clone()));
        if hooks.1.is_none() {
            let (ready, thread) = channel();
            let handle = std::thread::spawn(move || watch(&ready));
            hooks.1 = Some(Hooks {
                thread: thread.recv().unwrap_or(0),
                handle,
            });
        }
        let _ = events.send(Event::Look);
        Self {
            id,
            events,
            handle: Some(handle),
        }
    }

    pub fn look(&self) {
        let _ = self.events.send(Event::Look);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let mut hooks = lock(&HOOKS);
        let is_last = {
            let mut listeners = lock(&LISTENERS);
            listeners.retain(|(id, _)| *id != self.id);
            listeners.is_empty()
        };
        if let Some(old) = is_last.then(|| hooks.1.take()).flatten() {
            unsafe {
                let _ = PostThreadMessageW(old.thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            let _ = old.handle.join();
        }
    }
}

/// Subscribes to front window and power source changes until told to quit.
fn watch(ready: &Sender<u32>) {
    unsafe {
        let mut message = MSG::default();
        // Creates the message queue before anyone can post to it.
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let mut parameters = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_power),
            Context: std::ptr::null_mut(),
        };
        let mut registration = std::ptr::null_mut();
        let registered = PowerSettingRegisterNotification(
            &GUID_ACDC_POWER_SOURCE,
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(&mut parameters as *mut _ as *mut _),
            &mut registration,
        ) == ERROR_SUCCESS;
        let _ = ready.send(GetCurrentThreadId());
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        if registered {
            let _ = PowerSettingUnregisterNotification(HPOWERNOTIFY(registration as _));
        }
        let _ = UnhookWinEvent(hook);
    }
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    notify_all();
}

unsafe extern "system" fn on_power(
    _: *const core::ffi::c_void,
    _: u32,
    _: *const core::ffi::c_void,
) -> u32 {
    notify_all();
    0
}

/// File name of the program in front.
pub fn front_exe() -> Option<String> {
    unsafe { exe_of(GetForegroundWindow()) }
}

/// File name of the program that owns a window.
unsafe fn exe_of(window: HWND) -> Option<String> {
    let mut pid = 0;
    GetWindowThreadProcessId(window, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
    let mut buffer = vec![0u16; 1024];
    let mut len = buffer.len() as u32;
    let path = PWSTR(buffer.as_mut_ptr());
    QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, path, &mut len).ok()?;
    let path = String::from_utf16_lossy(&buffer[..len as usize]);
    path.rsplit('\\').next().map(str::to_owned)
}

/// Programs that have a visible window, other than this one.
pub fn running_apps() -> Vec<RunningApp> {
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let apps = &mut *(data.0 as *mut BTreeMap<String, RunningApp>);
        let mut title = [0u16; 256];
        let len = GetWindowTextW(window, &mut title) as usize;
        if len > 0 && IsWindowVisible(window).as_bool() {
            if let Some(exe) = exe_of(window) {
                let title = String::from_utf16_lossy(&title[..len]);
                apps.entry(exe.to_lowercase())
                    .or_insert(RunningApp { exe, title });
            }
        }
        true.into()
    }
    let mut apps = BTreeMap::<String, RunningApp>::new();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut apps as *mut _ as isize));
    }
    // Always present and never a program to make a rule for.
    for exe in [
        wcc_protocol::APP_EXE,
        "textinputhost.exe",
        "applicationframehost.exe",
    ] {
        apps.remove(exe);
    }
    apps.into_values().collect()
}
