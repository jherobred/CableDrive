pub mod commands;
pub mod device;
pub mod drive;
pub mod models;
pub mod storage;
pub mod thumbs;
pub mod transfer;
pub mod tray;
pub mod updater;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Emitter, Manager, WindowEvent};
use tokio::io::AsyncRead;

use crate::device::manager::DeviceManager;
use crate::models::{DeviceInfo, TransportMode};
use crate::storage::db::Database;
use crate::thumbs::engine::{is_valid_cache_filename, ThumbnailEngine, DEFAULT_CACHE_MAX_BYTES};
use crate::transfer::manager::{MediaSource, NotifyCallback, ProgressCallback, TransferManager};

pub struct AppState {
    pub data_dir: PathBuf,
    pub tokens_path: PathBuf,
    pub db: Arc<Database>,
    pub http: reqwest::Client,
    pub device_manager: Arc<DeviceManager>,
    pub thumb_engine: Arc<ThumbnailEngine>,
    pub transfer_manager: Arc<TransferManager>,
}

pub struct DeviceMediaSource(pub Arc<DeviceManager>);

impl MediaSource for DeviceMediaSource {
    fn pull_to_file<'a>(
        &'a self,
        device_serial: &'a str,
        transport: TransportMode,
        device_path: &'a str,
        dest_path: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(
            self.0
                .pull_file(device_serial, transport, device_path, dest_path),
        )
    }

    fn open_adb_stream<'a>(
        &'a self,
        device_serial: &'a str,
        device_path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>>
    {
        Box::pin(self.0.open_adb_stream(device_serial, device_path))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThumbTarget {
    Thumbnail {
        filename: String,
    },
    Preview {
        filename: String,
        content_type: &'static str,
    },
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Strictly validates `thumb://` request paths, allowing only `<64hex>.jpg` or `preview/<64hex>.<safe_ext>`.
pub fn parse_thumb_protocol_path(raw_path: &str) -> Option<ThumbTarget> {
    if raw_path.contains('\\')
        || raw_path.contains("..")
        || raw_path.contains(':')
        || raw_path.contains('\0')
        || raw_path.contains('%')
    {
        return None;
    }

    let rel = raw_path.strip_prefix('/')?;
    if let Some(preview_file) = rel.strip_prefix("preview/") {
        if preview_file.contains('/') {
            return None;
        }
        let (stem, ext) = preview_file.split_once('.')?;
        if !is_lower_hex_64(stem) {
            return None;
        }
        let content_type = match ext {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => return None,
        };
        return Some(ThumbTarget::Preview {
            filename: preview_file.to_string(),
            content_type,
        });
    }

    if is_valid_cache_filename(rel) {
        Some(ThumbTarget::Thumbnail {
            filename: rel.to_string(),
        })
    } else {
        None
    }
}

pub fn thumb_url(relative_path: &str) -> String {
    let trimmed = relative_path.trim_start_matches('/');
    if cfg!(windows) {
        format!("http://thumb.localhost/{trimmed}")
    } else {
        format!("thumb://localhost/{trimmed}")
    }
}

const ALLOWED_THUMB_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://localhost:1420",
];
const DEFAULT_THUMB_ORIGIN: &str = "http://tauri.localhost";

fn resolve_thumb_allow_origin(request_origin: Option<&str>) -> &'static str {
    match request_origin.map(str::trim) {
        Some(origin) => ALLOWED_THUMB_ORIGINS
            .iter()
            .copied()
            .find(|allowed| origin.eq_ignore_ascii_case(allowed))
            .unwrap_or(DEFAULT_THUMB_ORIGIN),
        None => DEFAULT_THUMB_ORIGIN,
    }
}

fn build_thumb_response(
    allow_origin: &str,
    status: StatusCode,
    content_type: Option<&str>,
    cache_control: Option<&str>,
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allow_origin)
        .header(header::VARY, "Origin");
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    if let Some(cc) = cache_control {
        builder = builder.header(header::CACHE_CONTROL, cc);
    }
    builder
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn handle_thumb_protocol<R: tauri::Runtime>(
    ctx: tauri::UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let allow_origin = resolve_thumb_allow_origin(
        request
            .headers()
            .get(header::ORIGIN)
            .and_then(|value| value.to_str().ok()),
    );

    if request.method() == Method::OPTIONS {
        return build_thumb_response(allow_origin, StatusCode::NO_CONTENT, None, None, Vec::new());
    }
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return build_thumb_response(
            allow_origin,
            StatusCode::METHOD_NOT_ALLOWED,
            None,
            None,
            Vec::new(),
        );
    }

    if let Some(host) = request.uri().host() {
        if !host.eq_ignore_ascii_case("localhost") && !host.eq_ignore_ascii_case("thumb.localhost") {
            return build_thumb_response(
                allow_origin,
                StatusCode::BAD_REQUEST,
                None,
                None,
                Vec::new(),
            );
        }
    }

    let Some(target) = parse_thumb_protocol_path(request.uri().path()) else {
        return build_thumb_response(allow_origin, StatusCode::BAD_REQUEST, None, None, Vec::new());
    };

    let Some(state) = ctx.app_handle().try_state::<AppState>() else {
        return build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new());
    };

    let cache_dir = state.thumb_engine.cache_dir();
    let (file_path, content_type) = match target {
        ThumbTarget::Thumbnail { filename } => (cache_dir.join(filename), "image/jpeg"),
        ThumbTarget::Preview {
            filename,
            content_type,
        } => (cache_dir.join("preview").join(filename), content_type),
    };

    match std::fs::read(&file_path) {
        Ok(bytes) => {
            let body = if request.method() == Method::HEAD {
                Vec::new()
            } else {
                bytes
            };
            build_thumb_response(
                allow_origin,
                StatusCode::OK,
                Some(content_type),
                Some("public, max-age=31536000"),
                body,
            )
        }
        Err(_) => build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new()),
    }
}

pub fn has_quit_flag<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|a| a.as_ref() == "--quit")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if has_quit_flag(&args) {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app_handle.try_state::<AppState>() {
                        let _ = state.transfer_manager.pause_all().await;
                    }
                    app_handle.exit(0);
                });
            } else {
                tray::show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .register_uri_scheme_protocol("thumb", handle_thumb_protocol)
        .setup(|app| {
            let data_dir = storage::app_data_dir()?;
            let tokens_path = storage::tokens_path(&data_dir);
            let db = Arc::new(Database::open(&storage::db_path(&data_dir))?);

            // Recover any mid-flight transfers before starting background tasks or tray status.
            let _ = db.recover_interrupted_transfers()?;

            let settings = db.load_settings().unwrap_or_default();
            let http = reqwest::Client::builder()
                .user_agent(concat!("CableDrive/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(30))
                .build()?;

            let device_manager = Arc::new(DeviceManager::new(settings.adb_path.clone()));
            let thumb_engine = Arc::new(ThumbnailEngine::new(
                storage::thumbs_dir(&data_dir),
                DEFAULT_CACHE_MAX_BYTES,
                settings.ffmpeg_path.clone(),
            ));

            let app_for_progress = app.handle().clone();
            let on_progress: ProgressCallback = Arc::new(move |event| {
                let _ = app_for_progress.emit("transfer-progress", &event);
                if let (Some(state), Some(tray_ctrl)) = (
                    app_for_progress.try_state::<AppState>(),
                    app_for_progress.try_state::<tray::TrayController>(),
                ) {
                    tray_ctrl.update_active_count(state.transfer_manager.active_count());
                }
            });

            let app_for_notify = app.handle().clone();
            let on_notify: NotifyCallback = Arc::new(move |title, body| {
                tray::send_notification(&app_for_notify, &title, &body);
            });

            let media_source: Arc<dyn MediaSource> =
                Arc::new(DeviceMediaSource(Arc::clone(&device_manager)));
            let transfer_manager = TransferManager::new(
                Arc::clone(&db),
                tokens_path.clone(),
                storage::default_staging_dir(&data_dir),
                media_source,
                http.clone(),
                on_progress,
                on_notify,
            );

            let initial_active = transfer_manager.active_count();

            app.manage(AppState {
                data_dir,
                tokens_path,
                db,
                http,
                device_manager: Arc::clone(&device_manager),
                thumb_engine,
                transfer_manager,
            });

            let tray_controller = tray::create_tray(app.handle(), initial_active)?;
            app.manage(tray_controller);

            let poller_app = app.handle().clone();
            let poller_devices = Arc::clone(&device_manager);
            tauri::async_runtime::spawn(async move {
                let mut previous: Option<Vec<DeviceInfo>> = None;
                let mut interval = tokio::time::interval(Duration::from_secs(2));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                loop {
                    interval.tick().await;
                    let current = poller_devices.refresh_devices().await;
                    let changed = match &previous {
                        Some(prev) => prev != &current,
                        None => true,
                    };
                    if changed {
                        let _ = poller_app.emit("device-changed", &current);
                        previous = Some(current);
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let active = window
                        .app_handle()
                        .try_state::<AppState>()
                        .map(|s| s.transfer_manager.active_count())
                        .unwrap_or(0);
                    if active > 0 {
                        api.prevent_close();
                        let _ = window.hide();
                        tray::send_notification(
                            window.app_handle(),
                            "CableDrive",
                            "CableDrive is still uploading in the background",
                        );
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_devices,
            commands::refresh_devices,
            commands::scan_device_media,
            commands::request_thumbnail,
            commands::get_preview_file,
            commands::get_auth_status,
            commands::import_oauth_client_json,
            commands::save_oauth_client_manual,
            commands::start_google_sign_in,
            commands::sign_out_google,
            commands::reset_oauth_config,
            commands::resolve_drive_folder,
            commands::list_destinations,
            commands::save_destination,
            commands::delete_destination,
            commands::toggle_pin_destination,
            commands::list_transfers,
            commands::enqueue_transfers,
            commands::pause_transfer,
            commands::resume_transfer,
            commands::retry_transfer,
            commands::cancel_transfer,
            commands::pause_all_transfers,
            commands::resume_all_transfers,
            commands::clear_completed_transfers,
            commands::get_settings,
            commands::save_settings,
            commands::get_staging_free_bytes,
            commands::clear_thumbnail_cache,
            commands::get_tool_status,
            commands::check_for_update,
            commands::download_and_launch_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building CableDrive");

    if has_quit_flag(std::env::args()) {
        tauri_plugin_single_instance::destroy(&app);
        std::process::exit(0);
    }

    app.run(|_, _| {});
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_thumb_protocol_path_accepts_valid_and_blocks_traversal() {
        let valid_hex = "0123456789abcdef".repeat(4);

        assert_eq!(
            parse_thumb_protocol_path(&format!("/{valid_hex}.jpg")),
            Some(ThumbTarget::Thumbnail {
                filename: format!("{valid_hex}.jpg"),
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.png")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.png"),
                content_type: "image/png",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.webp")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.webp"),
                content_type: "image/webp",
            })
        );

        assert_eq!(parse_thumb_protocol_path("/../secret.jpg"), None);
        assert_eq!(parse_thumb_protocol_path("/preview/../secret.png"), None);
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.exe")),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/{valid_hex}.png")),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{}.png", valid_hex.to_ascii_uppercase())),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview\\{valid_hex}.png")),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}%2e.png")),
            None
        );
    }

    #[test]
    fn test_resolve_thumb_allow_origin_enforces_allowlist() {
        assert_eq!(
            resolve_thumb_allow_origin(Some("http://tauri.localhost")),
            "http://tauri.localhost"
        );
        assert_eq!(
            resolve_thumb_allow_origin(Some("https://tauri.localhost")),
            "https://tauri.localhost"
        );
        assert_eq!(
            resolve_thumb_allow_origin(Some("tauri://localhost")),
            "tauri://localhost"
        );
        assert_eq!(
            resolve_thumb_allow_origin(Some("http://localhost:1420")),
            "http://localhost:1420"
        );
        assert_eq!(
            resolve_thumb_allow_origin(Some("https://evil.example")),
            "http://tauri.localhost"
        );
        assert_eq!(
            resolve_thumb_allow_origin(Some("http://tauri.localhost.evil.com")),
            "http://tauri.localhost"
        );
        assert_eq!(resolve_thumb_allow_origin(None), "http://tauri.localhost");

        let resp = build_thumb_response(
            resolve_thumb_allow_origin(Some("https://evil.example")),
            StatusCode::OK,
            Some("image/jpeg"),
            None,
            Vec::new(),
        );
        assert_eq!(
            resp.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("http://tauri.localhost")
        );
    }

    #[test]
    fn test_has_quit_flag() {
        assert!(!has_quit_flag(["CableDrive.exe"]));
        assert!(has_quit_flag(["CableDrive.exe", "--quit"]));
        assert!(!has_quit_flag(["CableDrive.exe", "--quit-later"]));
    }
}
