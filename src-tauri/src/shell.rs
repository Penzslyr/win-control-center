//! Window and notification area.

use crate::state::AppState;
use std::os::windows::process::CommandExt;
use std::path::Path;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use wcc_core::ApiError;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const WINDOW: &str = "main";
const TRAY: &str = "main";
const TITLE: &str = "Win Control Center";

/// Brings the window forward, creating it again if it was closed to the tray.
pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let app = app.clone();
    // Creating a window inside an event handler can deadlock on Windows.
    std::thread::spawn(move || {
        let result = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::default())
            .title(TITLE)
            .inner_size(1080.0, 720.0)
            .min_inner_size(820.0, 560.0)
            .center()
            // Shown once the page has loaded, to avoid a white flash.
            .visible(false)
            .on_page_load(|window, payload| {
                if payload.event() == PageLoadEvent::Finished {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            })
            .build();
        if let Err(e) = result {
            eprintln!("could not open the window: {e}");
            app.exit(1);
        }
    });
}

pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip(TITLE)
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_window(app),
            _ => app.exit(0),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?.set_visible(keeps_running(app))
}

/// The tray icon is shown only while closing the window keeps the app running.
pub fn update_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_visible(keeps_running(app));
    }
}

pub fn keeps_running(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.settings().close_to_tray || starts_hidden() || state.apps.is_running()
}

/// Ends the app if only a finished install kept it running.
pub fn close_if_unused(app: &AppHandle) {
    update_tray(app);
    if !keeps_running(app) && app.get_webview_window(WINDOW).is_none() {
        app.exit(0);
    }
}

/// Started by Windows at sign-in, without opening the window.
pub fn starts_hidden() -> bool {
    std::env::args().any(|a| a == "--tray")
}

/// Opens an address that belongs to a part of Windows, such as Settings or the Store.
pub fn open(address: &str) -> Result<(), ApiError> {
    let address = HSTRING::from(address);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &address,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result.0 as usize > 32 {
        return Ok(());
    }
    Err(ApiError::new(
        "windows",
        format!("Windows could not open {address}."),
    ))
}

/// Shows a file or folder in Windows Explorer.
pub fn reveal(path: &Path) -> Result<(), ApiError> {
    let missing = || ApiError::new("io", format!("{} no longer exists.", path.display()));
    if !path.is_absolute() || !path.exists() {
        return Err(missing());
    }
    // A path cannot contain quotes, so nothing can break out of these.
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| ApiError::new("io", format!("Windows Explorer did not start: {e}")))
}
