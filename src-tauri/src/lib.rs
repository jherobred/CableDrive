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
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Emitter, Manager, WindowEvent};
use tokio::io::AsyncRead;

use crate::device::manager::DeviceManager;
use crate::drive::{client, oauth};
use crate::models::{DeviceInfo, TransportMode};
use crate::storage::db::Database;
use crate::thumbs::engine::{is_valid_cache_filename, ThumbnailEngine, DEFAULT_CACHE_MAX_BYTES};
use crate::transfer::manager::{
    MediaDeletedCallback, MediaSource, NotifyCallback, ProgressCallback, TransferManager,
};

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

    fn delete_file<'a>(
        &'a self,
        device_serial: &'a str,
        transport: TransportMode,
        device_path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(self.0.delete_file(device_serial, transport, device_path))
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
    DriveStream {
        file_id: String,
        content_type: &'static str,
    },
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_valid_drive_file_id(value: &str) -> bool {
    (10..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn preview_content_type(ext: &str) -> Option<&'static str> {
    match ext {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        "mp4" | "m4v" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        "mkv" => Some("video/x-matroska"),
        "3gp" | "3g2" => Some("video/3gpp"),
        "avi" => Some("video/x-msvideo"),
        "ts" | "mts" => Some("video/mp2t"),
        _ => None,
    }
}

fn drive_stream_content_type(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        "mkv" => Some("video/x-matroska"),
        "3gp" | "3g2" => Some("video/3gpp"),
        "avi" => Some("video/x-msvideo"),
        "ts" | "mts" => Some("video/mp2t"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

const MAX_RANGE_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// Strictly validates `thumb://` request paths, allowing `<64hex>.jpg`, `preview/<64hex>[-compat].<safe_ext>`, or `drive-stream/<fileId>.<safe_ext>`.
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
        let hex_stem = stem.strip_suffix("-compat").unwrap_or(stem);
        if !is_lower_hex_64(hex_stem) {
            return None;
        }
        let content_type = preview_content_type(ext)?;
        return Some(ThumbTarget::Preview {
            filename: preview_file.to_string(),
            content_type,
        });
    }

    if let Some(stream_file) = rel.strip_prefix("drive-stream/") {
        if stream_file.contains('/') {
            return None;
        }
        let (file_id, ext) = stream_file.split_once('.')?;
        if !is_valid_drive_file_id(file_id) {
            return None;
        }
        let content_type = drive_stream_content_type(ext)?;
        return Some(ThumbTarget::DriveStream {
            file_id: file_id.to_string(),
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

/// Parses an HTTP `Range: bytes=<start>-<end>` header into inclusive `(start, end)` bounds.
pub fn parse_http_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let trimmed = header.trim();
    let prefix = trimmed.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes=") {
        return None;
    }
    let spec = trimmed[6..].trim();
    let (start_str, end_str) = spec.split_once('-')?;
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() {
        if end_str.is_empty() {
            return None;
        }
        let suffix_len: u64 = end_str.parse().ok()?;
        if suffix_len == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix_len);
        return Some((start, total_len - 1));
    }

    let start: u64 = start_str.parse().ok()?;
    if start >= total_len {
        return None;
    }

    let end = if end_str.is_empty() {
        total_len - 1
    } else {
        let parsed_end: u64 = end_str.parse().ok()?;
        if parsed_end < start {
            return None;
        }
        parsed_end.min(total_len - 1)
    };

    Some((start, end))
}

fn is_bytes_range_header(header: &str) -> bool {
    header
        .trim()
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bytes="))
}

fn is_open_ended_byte_range(header: &str) -> bool {
    let trimmed = header.trim();
    if !is_bytes_range_header(trimmed) {
        return false;
    }
    let spec = trimmed[6..].trim();
    let Some((start_str, end_str)) = spec.split_once('-') else {
        return false;
    };
    !start_str.trim().is_empty() && end_str.trim().is_empty()
}

fn normalize_drive_stream_range(range_header: Option<&str>) -> Result<String, ()> {
    let Some(raw) = range_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(format!("bytes=0-{}", MAX_RANGE_CHUNK_BYTES - 1));
    };
    if !is_bytes_range_header(raw) {
        return Ok(format!("bytes=0-{}", MAX_RANGE_CHUNK_BYTES - 1));
    }

    let spec = raw[6..].trim();
    if spec.contains(',') {
        return Err(());
    }
    let (start_str, end_str) = spec.split_once('-').ok_or(())?;
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() {
        let suffix: u64 = end_str.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        return Ok(format!("bytes=-{}", suffix.min(MAX_RANGE_CHUNK_BYTES)));
    }

    let start: u64 = start_str.parse().map_err(|_| ())?;
    if end_str.is_empty() {
        let end = start.saturating_add(MAX_RANGE_CHUNK_BYTES - 1);
        return Ok(format!("bytes={start}-{end}"));
    }

    let parsed_end: u64 = end_str.parse().map_err(|_| ())?;
    if parsed_end < start {
        return Err(());
    }
    let clamped_end = parsed_end.min(start.saturating_add(MAX_RANGE_CHUNK_BYTES - 1));
    Ok(format!("bytes={start}-{clamped_end}"))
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

fn build_thumb_response_with_range(
    allow_origin: &str,
    status: StatusCode,
    content_type: Option<&str>,
    cache_control: Option<&str>,
    content_range: Option<&str>,
    content_length: Option<u64>,
    accept_ranges: bool,
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allow_origin)
        .header(header::VARY, "Origin");
    if status == StatusCode::NO_CONTENT {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range");
    }
    if accept_ranges {
        builder = builder
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                "Accept-Ranges, Content-Range, Content-Length",
            );
    }
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    if let Some(cc) = cache_control {
        builder = builder.header(header::CACHE_CONTROL, cc);
    }
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if let Some(len) = content_length {
        builder = builder.header(header::CONTENT_LENGTH, len.to_string());
    }
    builder
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn build_thumb_response(
    allow_origin: &str,
    status: StatusCode,
    content_type: Option<&str>,
    cache_control: Option<&str>,
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    build_thumb_response_with_range(
        allow_origin,
        status,
        content_type,
        cache_control,
        None,
        None,
        false,
        body,
    )
}

async fn send_drive_stream_request(
    http: &reqwest::Client,
    url: &str,
    method: &Method,
    access_token: &str,
    range_value: &str,
) -> Result<reqwest::Response, reqwest::Error> {
    let builder = if *method == Method::HEAD {
        http.head(url)
    } else {
        http.get(url)
    };
    builder
        .bearer_auth(access_token)
        .header(reqwest::header::RANGE, range_value)
        .send()
        .await
}

#[allow(clippy::too_many_arguments)]
async fn serve_drive_stream_response(
    http: &reqwest::Client,
    base_url: &str,
    db: &Database,
    tokens_path: &Path,
    allow_origin: &str,
    method: &Method,
    range_header: Option<&str>,
    file_id: &str,
    content_type: &str,
) -> Response<Vec<u8>> {
    let Ok(outbound_range) = normalize_drive_stream_range(range_header) else {
        return build_thumb_response_with_range(
            allow_origin,
            StatusCode::RANGE_NOT_SATISFIABLE,
            None,
            None,
            None,
            Some(0),
            true,
            Vec::new(),
        );
    };

    let Ok(Some(config)) = oauth::load_client_config(db) else {
        return build_thumb_response(allow_origin, StatusCode::UNAUTHORIZED, None, None, Vec::new());
    };
    let Ok(token) = oauth::ensure_valid_access_token(http, &config, tokens_path).await else {
        return build_thumb_response(allow_origin, StatusCode::UNAUTHORIZED, None, None, Vec::new());
    };

    let url = format!(
        "{}/drive/v3/files/{file_id}?alt=media&supportsAllDrives=true",
        base_url.trim_end_matches('/')
    );
    let mut resp = match send_drive_stream_request(http, &url, method, &token, &outbound_range).await
    {
        Ok(r) => r,
        Err(_) => {
            return build_thumb_response(
                allow_origin,
                StatusCode::BAD_GATEWAY,
                None,
                None,
                Vec::new(),
            );
        }
    };

    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Ok(refreshed) = oauth::refresh_access_token(http, &config, tokens_path).await {
            resp = match send_drive_stream_request(
                http,
                &url,
                method,
                &refreshed,
                &outbound_range,
            )
            .await
            {
                Ok(r) => r,
                Err(_) => {
                    return build_thumb_response(
                        allow_origin,
                        StatusCode::BAD_GATEWAY,
                        None,
                        None,
                        Vec::new(),
                    );
                }
            };
        }
    }

    let status =
        StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let upstream_content_length = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        return build_thumb_response_with_range(
            allow_origin,
            StatusCode::RANGE_NOT_SATISFIABLE,
            None,
            None,
            content_range.as_deref(),
            Some(0),
            true,
            Vec::new(),
        );
    }

    if !status.is_success() {
        return build_thumb_response(allow_origin, status, None, None, Vec::new());
    }

    if *method == Method::HEAD {
        return build_thumb_response_with_range(
            allow_origin,
            status,
            Some(content_type),
            Some("private, max-age=300"),
            content_range.as_deref(),
            upstream_content_length,
            true,
            Vec::new(),
        );
    }

    let Ok(bytes) = resp.bytes().await else {
        return build_thumb_response(allow_origin, StatusCode::BAD_GATEWAY, None, None, Vec::new());
    };
    let body = bytes.to_vec();
    let body_len = body.len() as u64;

    build_thumb_response_with_range(
        allow_origin,
        status,
        Some(content_type),
        Some("private, max-age=300"),
        content_range.as_deref(),
        Some(body_len),
        true,
        body,
    )
}

async fn handle_thumb_protocol_request<R: tauri::Runtime>(
    app_handle: &tauri::AppHandle<R>,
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

    let Some(state) = app_handle.try_state::<AppState>() else {
        return build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new());
    };

    let range_header = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    match target {
        ThumbTarget::DriveStream {
            file_id,
            content_type,
        } => {
            serve_drive_stream_response(
                &state.http,
                client::GOOGLE_API_BASE,
                &state.db,
                &state.tokens_path,
                allow_origin,
                request.method(),
                range_header.as_deref(),
                &file_id,
                content_type,
            )
            .await
        }
        ThumbTarget::Thumbnail { filename } => {
            let file_path = state.thumb_engine.cache_dir().join(filename);
            let method = request.method().clone();
            let allow = allow_origin.to_string();
            tokio::task::spawn_blocking(move || {
                serve_thumb_file_response(
                    &allow,
                    &method,
                    range_header.as_deref(),
                    &file_path,
                    "image/jpeg",
                )
            })
            .await
            .unwrap_or_else(|_| {
                build_thumb_response(
                    allow_origin,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    None,
                    None,
                    Vec::new(),
                )
            })
        }
        ThumbTarget::Preview {
            filename,
            content_type,
        } => {
            let file_path = state.thumb_engine.cache_dir().join("preview").join(filename);
            let method = request.method().clone();
            let allow = allow_origin.to_string();
            tokio::task::spawn_blocking(move || {
                serve_thumb_file_response(
                    &allow,
                    &method,
                    range_header.as_deref(),
                    &file_path,
                    content_type,
                )
            })
            .await
            .unwrap_or_else(|_| {
                build_thumb_response(
                    allow_origin,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    None,
                    None,
                    Vec::new(),
                )
            })
        }
    }
}

fn handle_thumb_protocol<R: tauri::Runtime>(
    ctx: tauri::UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    let app_handle = ctx.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let response = handle_thumb_protocol_request(&app_handle, request).await;
        responder.respond(response);
    });
}

fn serve_thumb_file_response(
    allow_origin: &str,
    method: &Method,
    range_header: Option<&str>,
    file_path: &Path,
    content_type: &str,
) -> Response<Vec<u8>> {
    let Ok(mut file) = std::fs::File::open(file_path) else {
        return build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new());
    };
    let Ok(meta) = file.metadata() else {
        return build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new());
    };
    if !meta.is_file() {
        return build_thumb_response(allow_origin, StatusCode::NOT_FOUND, None, None, Vec::new());
    }

    let total_len = meta.len();
    let is_head = *method == Method::HEAD;

    if let Some(range_header) = range_header {
        if is_bytes_range_header(range_header) {
            let Some((start, mut end)) = parse_http_range(range_header, total_len) else {
                let unsatisfiable = format!("bytes */{total_len}");
                return build_thumb_response_with_range(
                    allow_origin,
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    None,
                    None,
                    Some(&unsatisfiable),
                    Some(0),
                    true,
                    Vec::new(),
                );
            };

            if is_open_ended_byte_range(range_header) {
                end = end.min(start.saturating_add(MAX_RANGE_CHUNK_BYTES - 1));
            }
            let slice_len = end - start + 1;
            let content_range = format!("bytes {start}-{end}/{total_len}");

            let body = if is_head {
                Vec::new()
            } else {
                if file.seek(SeekFrom::Start(start)).is_err() {
                    return build_thumb_response(
                        allow_origin,
                        StatusCode::INTERNAL_SERVER_ERROR,
                        None,
                        None,
                        Vec::new(),
                    );
                }
                let mut buf = Vec::with_capacity((slice_len as usize).min(64 * 1024));
                if file.take(slice_len).read_to_end(&mut buf).is_err() {
                    return build_thumb_response(
                        allow_origin,
                        StatusCode::INTERNAL_SERVER_ERROR,
                        None,
                        None,
                        Vec::new(),
                    );
                }
                buf
            };

            let resp_len = if is_head { slice_len } else { body.len() as u64 };
            return build_thumb_response_with_range(
                allow_origin,
                StatusCode::PARTIAL_CONTENT,
                Some(content_type),
                Some("public, max-age=31536000"),
                Some(&content_range),
                Some(resp_len),
                true,
                body,
            );
        }
    }

    let body = if is_head {
        Vec::new()
    } else {
        let mut buf = Vec::new();
        if file.read_to_end(&mut buf).is_err() {
            return build_thumb_response(
                allow_origin,
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
                None,
                Vec::new(),
            );
        }
        buf
    };

    let resp_len = if is_head { total_len } else { body.len() as u64 };
    build_thumb_response_with_range(
        allow_origin,
        StatusCode::OK,
        Some(content_type),
        Some("public, max-age=31536000"),
        None,
        Some(resp_len),
        true,
        body,
    )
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
        .register_asynchronous_uri_scheme_protocol("thumb", handle_thumb_protocol)
        .setup(|app| {
            updater::cleanup_stale_old_exe();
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

            let app_for_deleted = app.handle().clone();
            let on_media_deleted: MediaDeletedCallback = Arc::new(move |event| {
                let _ = app_for_deleted.emit("phone-media-deleted", &event);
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
                on_media_deleted,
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
            commands::get_cached_thumbnails,
            commands::request_thumbnail,
            commands::get_preview_file,
            commands::transcode_preview_video,
            commands::list_drive_folder_media,
            commands::get_cached_drive_thumbnails,
            commands::request_drive_thumbnail,
            commands::get_drive_preview_file,
            commands::transcode_drive_preview_video,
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
            commands::cancel_all_transfers,
            commands::retry_all_failed_transfers,
            commands::clear_completed_transfers,
            commands::clear_cancelled_transfers,
            commands::get_settings,
            commands::save_settings,
            commands::get_staging_free_bytes,
            commands::clear_thumbnail_cache,
            commands::get_tool_status,
            commands::check_for_update,
            commands::apply_in_place_update,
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
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.mp4")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.mp4"),
                content_type: "video/mp4",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.mov")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.mov"),
                content_type: "video/quicktime",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}-compat.mp4")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}-compat.mp4"),
                content_type: "video/mp4",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.avif")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.avif"),
                content_type: "image/avif",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.mkv")),
            Some(ThumbTarget::Preview {
                filename: format!("{valid_hex}.mkv"),
                content_type: "video/x-matroska",
            })
        );

        assert_eq!(parse_thumb_protocol_path("/../secret.jpg"), None);
        assert_eq!(parse_thumb_protocol_path("/preview/../secret.png"), None);
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}.exe")),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/preview/{valid_hex}-compat-compat.mp4")),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path(&format!("/{valid_hex}-compat.jpg")),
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

    #[test]
    fn test_parse_http_range_cases_and_bounds() {
        assert_eq!(parse_http_range("bytes=0-", 10_000), Some((0, 9_999)));
        assert_eq!(parse_http_range("bytes=0-1023", 10_000), Some((0, 1023)));
        assert_eq!(parse_http_range("bytes=100-199", 10_000), Some((100, 199)));
        assert_eq!(
            parse_http_range("bytes=1024-2047", 10_000),
            Some((1024, 2047))
        );
        assert_eq!(parse_http_range("bytes=-500", 10_000), Some((9_500, 9_999)));
        assert_eq!(parse_http_range("bytes=-1024", 400), Some((0, 399)));
        assert_eq!(parse_http_range("bytes=0-99999", 500), Some((0, 499)));
        assert_eq!(parse_http_range("Bytes=5-10", 100), Some((5, 10)));

        // Out-of-bounds and invalid cases
        assert_eq!(parse_http_range("bytes=10000-", 10_000), None);
        assert_eq!(parse_http_range("bytes=12000-13000", 10_000), None);
        assert_eq!(parse_http_range("bytes=200-100", 10_000), None);
        assert_eq!(parse_http_range("bytes=-0", 10_000), None);
        assert_eq!(parse_http_range("bytes=-", 10_000), None);
        assert_eq!(parse_http_range("bytes=0-", 0), None);
        assert_eq!(parse_http_range("items=0-10", 10_000), None);
    }

    #[test]
    fn test_serve_thumb_file_response_supports_206_range_4mib_cap_and_416() {
        let temp_dir =
            std::env::temp_dir().join(format!("cabledrive-range-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let video_path = temp_dir.join("sample.mp4");

        // 5 MiB deterministic payload
        let total = 5 * 1024 * 1024usize;
        let payload: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
        std::fs::write(&video_path, &payload).expect("write 5 MiB video");

        // Full 200 OK
        let full = serve_thumb_file_response(
            "http://tauri.localhost",
            &Method::GET,
            None,
            &video_path,
            "video/mp4",
        );
        assert_eq!(full.status(), StatusCode::OK);
        assert_eq!(
            full.headers()
                .get(header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        assert_eq!(full.body().len(), total);

        // Open-ended range capped at 4 MiB
        let open = serve_thumb_file_response(
            "http://tauri.localhost",
            &Method::GET,
            Some("bytes=0-"),
            &video_path,
            "video/mp4",
        );
        assert_eq!(open.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            open.headers()
                .get(header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        assert_eq!(
            open.headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes 0-4194303/5242880")
        );
        assert_eq!(open.body().len(), 4 * 1024 * 1024);
        assert_eq!(open.body().as_slice(), &payload[..4 * 1024 * 1024]);

        // Bounded mid-file slice
        let mid = serve_thumb_file_response(
            "http://tauri.localhost",
            &Method::GET,
            Some("bytes=100-199"),
            &video_path,
            "video/mp4",
        );
        assert_eq!(mid.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            mid.headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes 100-199/5242880")
        );
        assert_eq!(mid.body().as_slice(), &payload[100..200]);

        // Out-of-bounds returns 416 Range Not Satisfiable
        let oob = serve_thumb_file_response(
            "http://tauri.localhost",
            &Method::GET,
            Some("bytes=5242880-"),
            &video_path,
            "video/mp4",
        );
        assert_eq!(oob.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            oob.headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes */5242880")
        );
        assert!(oob.body().is_empty());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_thumb_protocol_path_drive_stream_valid_and_traversal() {
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/1AbCdEfGhIjKlMnOp.mp4"),
            Some(ThumbTarget::DriveStream {
                file_id: "1AbCdEfGhIjKlMnOp".to_string(),
                content_type: "video/mp4",
            })
        );
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/1Ab_Cd-EfGhIjKlMnOp.mov"),
            Some(ThumbTarget::DriveStream {
                file_id: "1Ab_Cd-EfGhIjKlMnOp".to_string(),
                content_type: "video/quicktime",
            })
        );

        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/../secret.mp4"),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/1AbCdEfGhIjKlMnOp.exe"),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/short.mp4"),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/1AbCdEfGhIjKlMnOp/extra.mp4"),
            None
        );
        assert_eq!(
            parse_thumb_protocol_path("/drive-stream/1AbCdEfGhIjKlMnOp%2e.mp4"),
            None
        );
    }

    #[test]
    fn test_normalize_drive_stream_range_cases() {
        assert_eq!(
            normalize_drive_stream_range(None),
            Ok("bytes=0-4194303".to_string())
        );
        assert_eq!(
            normalize_drive_stream_range(Some("bytes=0-")),
            Ok("bytes=0-4194303".to_string())
        );
        assert_eq!(
            normalize_drive_stream_range(Some("bytes=10485760-")),
            Ok("bytes=10485760-14680063".to_string())
        );
        assert_eq!(
            normalize_drive_stream_range(Some("bytes=100-199")),
            Ok("bytes=100-199".to_string())
        );
        assert_eq!(
            normalize_drive_stream_range(Some("bytes=0-99999999")),
            Ok("bytes=0-4194303".to_string())
        );
        assert_eq!(
            normalize_drive_stream_range(Some("bytes=-500")),
            Ok("bytes=-500".to_string())
        );
        assert_eq!(normalize_drive_stream_range(Some("bytes=200-100")), Err(()));
        assert_eq!(normalize_drive_stream_range(Some("bytes=-0")), Err(()));
    }

    #[tokio::test]
    async fn test_serve_drive_stream_response_rewrites_range_and_handles_416() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let db = Database::open_in_memory().expect("open in-memory db");
        let cfg = oauth::OAuthClientConfig {
            client_id: "client-id-1".to_string(),
            client_secret: "client-secret-1".to_string(),
        };
        oauth::save_client_config(&db, &cfg).expect("save client config");

        let temp_dir = std::env::temp_dir().join(format!(
            "cabledrive-stream-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let tokens_path = temp_dir.join("tokens.dpapi");
        crate::storage::vault::save_tokens(
            &tokens_path,
            &crate::storage::vault::StoredTokens {
                access_token: "valid-token".to_string(),
                refresh_token: "refresh-token-1".to_string(),
                expires_at: chrono::Utc::now().timestamp() + 3600,
                account_email: None,
                account_name: None,
            },
        )
        .expect("save tokens");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock addr");
        let seen_requests = Arc::new(AtomicUsize::new(0));
        let seen_clone = Arc::clone(&seen_requests);
        let server = tokio::spawn(async move {
            let mut captured = Vec::new();
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.expect("read request");
                seen_clone.fetch_add(1, Ordering::SeqCst);
                captured.push(String::from_utf8_lossy(&buf[..n]).to_string());
                if idx == 0 {
                    let body = b"0123456789abcdef";
                    let resp = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-15/10485760\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.expect("write hdr");
                    stream.write_all(body).await.expect("write body");
                } else {
                    let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */10485760\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(resp.as_bytes()).await.expect("write 416");
                }
                let _ = stream.shutdown().await;
            }
            captured
        });

        let http = reqwest::Client::new();
        let response = serve_drive_stream_response(
            &http,
            &format!("http://{addr}"),
            &db,
            &tokens_path,
            "http://tauri.localhost",
            &Method::GET,
            Some("bytes=0-"),
            "1AbCdEfGhIjKlMnOp",
            "video/mp4",
        )
        .await;

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response
                .headers()
                .get(header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes 0-15/10485760")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("video/mp4")
        );
        assert_eq!(response.body().as_slice(), b"0123456789abcdef");

        let response_416 = serve_drive_stream_response(
            &http,
            &format!("http://{addr}"),
            &db,
            &tokens_path,
            "http://tauri.localhost",
            &Method::GET,
            Some("bytes=99999999-"),
            "1AbCdEfGhIjKlMnOp",
            "video/mp4",
        )
        .await;
        assert_eq!(response_416.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            response_416
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes */10485760")
        );
        assert!(response_416.body().is_empty());

        let captured = server.await.unwrap();
        assert_eq!(seen_requests.load(Ordering::SeqCst), 2);
        assert!(captured[0].contains("/drive/v3/files/1AbCdEfGhIjKlMnOp?alt=media&supportsAllDrives=true"));
        assert!(captured[0].to_ascii_lowercase().contains("authorization: bearer valid-token"));
        assert!(captured[0].to_ascii_lowercase().contains("range: bytes=0-4194303"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
