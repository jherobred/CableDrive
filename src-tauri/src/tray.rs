use std::sync::atomic::{AtomicUsize, Ordering};

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime, Wry};
use tauri_plugin_notification::NotificationExt;

use crate::AppState;

const TRAY_ID: &str = "cabledrive-tray";
const MENU_SHOW_ID: &str = "show";
const MENU_STATUS_ID: &str = "status";
const MENU_PAUSE_ALL_ID: &str = "pause_all";
const MENU_RESUME_ALL_ID: &str = "resume_all";
const MENU_QUIT_ID: &str = "quit";

/// Restores, shows, and focuses the main window from minimized or tray-hidden state.
pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Sends a best-effort desktop notification without panicking if the plugin is unavailable.
pub fn send_notification<R: Runtime>(app: &AppHandle<R>, title: &str, body: &str) {
    if app
        .try_state::<tauri_plugin_notification::Notification<R>>()
        .is_none()
    {
        return;
    }

    let _ = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .show();
}

pub fn format_status_text(active_count: usize) -> String {
    if active_count == 0 {
        "Idle — Ready".to_string()
    } else {
        format!("Uploading {active_count} active")
    }
}

pub fn format_tooltip_text(active_count: usize) -> String {
    if active_count == 0 {
        "CableDrive — Idle".to_string()
    } else {
        format!("CableDrive — Uploading {active_count} active")
    }
}

pub struct TrayController {
    app_handle: AppHandle<Wry>,
    tray: TrayIcon<Wry>,
    status_item: MenuItem<Wry>,
    last_active_count: AtomicUsize,
}

impl TrayController {
    pub fn update_active_count(&self, active_count: usize) {
        let prev = self.last_active_count.swap(active_count, Ordering::SeqCst);
        if prev == active_count {
            return;
        }

        let status_text = format_status_text(active_count);
        let tooltip_text = format_tooltip_text(active_count);
        let status_item = self.status_item.clone();
        let tray = self.tray.clone();

        let _ = self.app_handle.run_on_main_thread(move || {
            let _ = status_item.set_text(&status_text);
            let _ = tray.set_tooltip(Some(&tooltip_text));
        });
    }
}

fn load_tray_icon(app: &AppHandle<Wry>) -> Result<Image<'static>, String> {
    if let Some(icon) = app.default_window_icon() {
        return Ok(icon.clone().to_owned());
    }

    let decoded = image::load_from_memory(include_bytes!("../icons/icon.png"))
        .map_err(|e| format!("failed to decode fallback tray icon: {e}"))?
        .into_rgba8();
    let (width, height) = decoded.dimensions();
    Ok(Image::new_owned(decoded.into_raw(), width, height))
}

pub fn create_tray(app: &AppHandle<Wry>, initial_active: usize) -> Result<TrayController, String> {
    let show_item = MenuItem::with_id(app, MENU_SHOW_ID, "Show CableDrive", true, None::<&str>)
        .map_err(|e| format!("failed to create Show tray menu item: {e}"))?;
    let status_item = MenuItem::with_id(
        app,
        MENU_STATUS_ID,
        format_status_text(initial_active),
        false,
        None::<&str>,
    )
    .map_err(|e| format!("failed to create Status tray menu item: {e}"))?;
    let sep_top = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("failed to create top tray separator: {e}"))?;
    let pause_all_item = MenuItem::with_id(
        app,
        MENU_PAUSE_ALL_ID,
        "Pause All Uploads",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("failed to create Pause All tray menu item: {e}"))?;
    let resume_all_item = MenuItem::with_id(
        app,
        MENU_RESUME_ALL_ID,
        "Resume All Uploads",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("failed to create Resume All tray menu item: {e}"))?;
    let sep_bottom = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("failed to create bottom tray separator: {e}"))?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT_ID, "Quit CableDrive", true, None::<&str>)
        .map_err(|e| format!("failed to create Quit tray menu item: {e}"))?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &status_item,
            &sep_top,
            &pause_all_item,
            &resume_all_item,
            &sep_bottom,
            &quit_item,
        ],
    )
    .map_err(|e| format!("failed to build tray menu: {e}"))?;

    let icon = load_tray_icon(app)?;

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .menu(&menu)
        .tooltip(format_tooltip_text(initial_active))
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW_ID => show_main_window(app),
            MENU_PAUSE_ALL_ID => {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app_handle.try_state::<AppState>() {
                        let _ = state.transfer_manager.pause_all().await;
                        if let Some(ctrl) = app_handle.try_state::<TrayController>() {
                            ctrl.update_active_count(state.transfer_manager.active_count());
                        }
                    }
                });
            }
            MENU_RESUME_ALL_ID => {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app_handle.try_state::<AppState>() {
                        let _ = state.transfer_manager.resume_all().await;
                        if let Some(ctrl) = app_handle.try_state::<TrayController>() {
                            ctrl.update_active_count(state.transfer_manager.active_count());
                        }
                    }
                });
            }
            MENU_QUIT_ID => {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app_handle.try_state::<AppState>() {
                        let _ = state.transfer_manager.pause_all().await;
                    }
                    app_handle.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => show_main_window(tray.app_handle()),
            _ => {}
        })
        .build(app)
        .map_err(|e| format!("failed to build system tray icon: {e}"))?;

    Ok(TrayController {
        app_handle: app.clone(),
        tray,
        status_item,
        last_active_count: AtomicUsize::new(initial_active),
    })
}
