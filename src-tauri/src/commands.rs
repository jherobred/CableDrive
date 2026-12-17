use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::drive::{client, oauth};
use crate::models::{
    AppSettings, AuthStatus, Destination, DeviceInfo, MediaItem, ResolvedFolder, ScanBatchEvent,
    ScanProgressEvent, ToolStatus, TransferTask, UpdateDownloadProgress, UpdateInfo,
};
use crate::storage;
use crate::transfer::manager::available_disk_bytes;
use crate::updater;
use crate::{parse_thumb_protocol_path, thumb_url, AppState};

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolves the active staging directory from settings, falling back to `%LOCALAPPDATA%\CableDrive\staging`.
pub fn resolve_staging_dir(data_dir: &Path, settings: &AppSettings) -> PathBuf {
    settings
        .staging_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| storage::default_staging_dir(data_dir))
}

#[tauri::command]
pub async fn get_devices(state: State<'_, AppState>) -> Result<Vec<DeviceInfo>, String> {
    Ok(state.device_manager.list_devices().await)
}

#[tauri::command]
pub async fn refresh_devices(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<DeviceInfo>, String> {
    let devices = state.device_manager.refresh_devices().await;
    let _ = app.emit("device-changed", &devices);
    Ok(devices)
}

#[tauri::command]
pub async fn scan_device_media(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    scan_id: Option<String>,
) -> Result<Vec<MediaItem>, String> {
    let resolved_scan_id = scan_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    state
        .device_manager
        .scan_media(&device_id, |batch, scanned, folder| {
            if !batch.is_empty() {
                let _ = app.emit(
                    "scan-batch",
                    ScanBatchEvent {
                        scan_id: resolved_scan_id.clone(),
                        items: batch,
                        scanned,
                        folder: folder.to_string(),
                    },
                );
            }
            let _ = app.emit(
                "scan-progress",
                ScanProgressEvent {
                    scanned,
                    folder: folder.to_string(),
                },
            );
        })
        .await
}

#[tauri::command]
pub async fn request_thumbnail(
    state: State<'_, AppState>,
    item: MediaItem,
) -> Result<Option<String>, String> {
    let path = state
        .thumb_engine
        .get_or_generate(&state.device_manager, &item)
        .await?;
    Ok(path
        .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
        .map(|filename| thumb_url(&filename)))
}

#[tauri::command]
pub async fn get_preview_file(
    state: State<'_, AppState>,
    item: MediaItem,
) -> Result<String, String> {
    let preview_path = state
        .thumb_engine
        .pull_preview_media(&state.device_manager, &item)
        .await?;
    let filename = preview_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Generated preview path has an invalid filename.".to_string())?;
    let rel_path = format!("preview/{filename}");

    if parse_thumb_protocol_path(&format!("/{rel_path}")).is_none() {
        return Err(format!(
            "Preview format is not supported in the viewer: {filename}"
        ));
    }

    Ok(thumb_url(&rel_path))
}

#[tauri::command]
pub async fn transcode_preview_video(
    state: State<'_, AppState>,
    item: MediaItem,
) -> Result<String, String> {
    let preview_path = state
        .thumb_engine
        .transcode_video_preview(&state.device_manager, &item)
        .await?;
    let filename = preview_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Transcoded preview path has an invalid filename.".to_string())?;
    let rel_path = format!("preview/{filename}");

    if parse_thumb_protocol_path(&format!("/{rel_path}")).is_none() {
        return Err(format!(
            "Transcoded preview format is not supported in the viewer: {filename}"
        ));
    }

    Ok(thumb_url(&rel_path))
}

#[tauri::command]
pub fn get_auth_status(state: State<'_, AppState>) -> Result<AuthStatus, String> {
    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub fn import_oauth_client_json(
    state: State<'_, AppState>,
    json_content: String,
) -> Result<AuthStatus, String> {
    let config = oauth::parse_client_secret_json(&json_content)?;
    oauth::save_client_config(&state.db, &config)?;
    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub fn save_oauth_client_manual(
    state: State<'_, AppState>,
    client_id: String,
    client_secret: String,
) -> Result<AuthStatus, String> {
    let config = oauth::OAuthClientConfig {
        client_id: client_id.trim().to_string(),
        client_secret: client_secret.trim().to_string(),
    };
    oauth::save_client_config(&state.db, &config)?;
    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub async fn start_google_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthStatus, String> {
    let config = oauth::load_client_config(&state.db)?.ok_or_else(|| {
        "Google OAuth client is not configured. Import client_secret.json or enter your Client ID and Client Secret first.".to_string()
    })?;

    oauth::run_loopback_sign_in(&state.http, &config, &state.tokens_path, |auth_url| {
        app.opener()
            .open_url(auth_url, None::<&str>)
            .map_err(|e| format!("Failed to open browser for Google sign-in: {e}"))
    })
    .await?;

    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub fn sign_out_google(state: State<'_, AppState>) -> Result<AuthStatus, String> {
    storage::vault::clear_tokens(&state.tokens_path)?;
    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub fn reset_oauth_config(state: State<'_, AppState>) -> Result<AuthStatus, String> {
    storage::vault::clear_tokens(&state.tokens_path)?;
    oauth::clear_client_config(&state.db)?;
    oauth::get_auth_status(&state.db, &state.tokens_path)
}

#[tauri::command]
pub async fn resolve_drive_folder(
    state: State<'_, AppState>,
    url: String,
) -> Result<ResolvedFolder, String> {
    let config = oauth::load_client_config(&state.db)?.ok_or_else(|| {
        "Google OAuth client is not configured. Complete Google Drive sign-in first.".to_string()
    })?;

    let token = oauth::ensure_valid_access_token(&state.http, &config, &state.tokens_path).await?;
    match client::resolve_folder(&state.http, client::GOOGLE_API_BASE, &token, &url).await {
        Ok(folder) => Ok(folder),
        Err(err) if err.contains("authentication expired") => {
            let refreshed =
                oauth::refresh_access_token(&state.http, &config, &state.tokens_path).await?;
            client::resolve_folder(&state.http, client::GOOGLE_API_BASE, &refreshed, &url).await
        }
        Err(err) => Err(err),
    }
}

#[tauri::command]
pub fn list_destinations(state: State<'_, AppState>) -> Result<Vec<Destination>, String> {
    state.db.list_destinations()
}

#[tauri::command]
pub fn save_destination(
    state: State<'_, AppState>,
    folder_id: String,
    drive_name: String,
    custom_label: Option<String>,
    url: String,
    is_shared_drive: bool,
) -> Result<Destination, String> {
    let clean_folder_id = folder_id.trim().to_string();
    if clean_folder_id.is_empty() {
        return Err("Google Drive folder ID must not be empty.".to_string());
    }
    let clean_name = drive_name.trim().to_string();
    if clean_name.is_empty() {
        return Err("Google Drive folder name must not be empty.".to_string());
    }
    let clean_url = {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            format!("https://drive.google.com/drive/folders/{clean_folder_id}")
        } else {
            trimmed.to_string()
        }
    };

    let dest = Destination {
        id: uuid::Uuid::new_v4().to_string(),
        folder_id: clean_folder_id,
        drive_name: clean_name,
        custom_label: normalize_optional_string(custom_label),
        url: clean_url,
        is_shared_drive,
        pinned: false,
        last_used_at: None,
        created_at: chrono::Utc::now().timestamp(),
    };
    state.db.upsert_destination(&dest)
}

#[tauri::command]
pub fn delete_destination(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_destination(&id)
}

#[tauri::command]
pub fn toggle_pin_destination(
    state: State<'_, AppState>,
    id: String,
    pinned: bool,
) -> Result<(), String> {
    state.db.toggle_pin_destination(&id, pinned)
}

#[tauri::command]
pub fn list_transfers(state: State<'_, AppState>) -> Result<Vec<TransferTask>, String> {
    state.db.list_transfers()
}

#[tauri::command]
pub async fn enqueue_transfers(
    state: State<'_, AppState>,
    items: Vec<MediaItem>,
    destination_id: String,
    skip_duplicates: bool,
    delete_after_upload: Option<bool>,
) -> Result<Vec<TransferTask>, String> {
    let destination = state
        .db
        .get_destination(&destination_id)?
        .ok_or_else(|| format!("Destination not found: {destination_id}"))?;
    state
        .transfer_manager
        .enqueue_batch(
            items,
            &destination,
            skip_duplicates,
            delete_after_upload.unwrap_or(false),
        )
        .await
}

#[tauri::command]
pub async fn pause_transfer(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.transfer_manager.pause_task(&task_id).await
}

#[tauri::command]
pub async fn resume_transfer(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.transfer_manager.resume_task(&task_id).await
}

#[tauri::command]
pub async fn retry_transfer(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.transfer_manager.retry_task(&task_id).await
}

#[tauri::command]
pub async fn cancel_transfer(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    state.transfer_manager.cancel_task(&task_id).await
}

#[tauri::command]
pub async fn pause_all_transfers(state: State<'_, AppState>) -> Result<(), String> {
    state.transfer_manager.pause_all().await
}

#[tauri::command]
pub async fn resume_all_transfers(state: State<'_, AppState>) -> Result<(), String> {
    state.transfer_manager.resume_all().await
}

#[tauri::command]
pub fn clear_completed_transfers(state: State<'_, AppState>) -> Result<usize, String> {
    state.db.clear_completed_transfers()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.db.load_settings()
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let normalized = AppSettings {
        adb_path: normalize_optional_string(settings.adb_path),
        ffmpeg_path: normalize_optional_string(settings.ffmpeg_path),
        staging_dir: normalize_optional_string(settings.staging_dir),
        max_concurrency: settings.max_concurrency,
        skip_duplicates: settings.skip_duplicates,
    };
    state.db.save_settings(&normalized)?;
    let saved = state.db.load_settings()?;

    state
        .device_manager
        .set_adb_override(saved.adb_path.clone());
    state
        .thumb_engine
        .set_ffmpeg_override(saved.ffmpeg_path.clone());

    let devices = state.device_manager.refresh_devices().await;
    let _ = app.emit("device-changed", &devices);

    Ok(saved)
}

#[tauri::command]
pub fn get_staging_free_bytes(state: State<'_, AppState>) -> Result<u64, String> {
    let settings = state.db.load_settings()?;
    let staging_dir = resolve_staging_dir(&state.data_dir, &settings);
    available_disk_bytes(&staging_dir)
}

#[tauri::command]
pub async fn clear_thumbnail_cache(state: State<'_, AppState>) -> Result<u64, String> {
    let engine = Arc::clone(&state.thumb_engine);
    tokio::task::spawn_blocking(move || engine.clear_cache())
        .await
        .map_err(|e| format!("Failed to clear thumbnail cache: {e}"))?
}

#[tauri::command]
pub fn get_tool_status(state: State<'_, AppState>) -> Result<ToolStatus, String> {
    let adb = state.device_manager.adb_path();
    let ffmpeg = state.thumb_engine.ffmpeg_path();
    Ok(ToolStatus {
        adb_found: adb.is_some(),
        adb_path: adb.map(|p| p.to_string_lossy().into_owned()),
        ffmpeg_found: ffmpeg.is_some(),
        ffmpeg_path: ffmpeg.map(|p| p.to_string_lossy().into_owned()),
    })
}

#[tauri::command]
pub async fn check_for_update(state: State<'_, AppState>) -> Result<UpdateInfo, String> {
    updater::check_latest_release(
        &state.http,
        updater::GITHUB_LATEST_RELEASE_URL,
        env!("CARGO_PKG_VERSION"),
    )
    .await
}

async fn apply_in_place_update_impl(
    app: &AppHandle,
    state: &AppState,
    info: &UpdateInfo,
) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate running CableDrive executable: {e}"))?;
    let last_progress = Arc::new(Mutex::new((0u64, None::<u64>)));
    let last_progress_cb = Arc::clone(&last_progress);
    let app_for_progress = app.clone();

    let updated_exe = updater::download_and_apply_in_place_update(
        &state.http,
        info,
        &current_exe,
        move |progress| {
            if let Ok(mut guard) = last_progress_cb.lock() {
                *guard = (progress.downloaded_bytes, progress.total_bytes);
            }
            let _ = app_for_progress.emit("update-download-progress", &progress);
        },
    )
    .await?;

    let _ = state.transfer_manager.pause_all().await;

    let (downloaded_bytes, total_bytes) = last_progress
        .lock()
        .map(|g| *g)
        .unwrap_or((0, None));
    let _ = app.emit(
        "update-download-progress",
        UpdateDownloadProgress {
            downloaded_bytes,
            total_bytes,
            status: "restarting".to_string(),
        },
    );

    tauri_plugin_single_instance::destroy(app);

    std::process::Command::new(&updated_exe)
        .spawn()
        .map_err(|e| {
            format!(
                "Failed to relaunch updated CableDrive {}: {e}",
                updated_exe.display()
            )
        })?;

    std::process::exit(0);
}

#[tauri::command]
pub async fn apply_in_place_update(
    app: AppHandle,
    state: State<'_, AppState>,
    info: UpdateInfo,
) -> Result<(), String> {
    apply_in_place_update_impl(&app, &state, &info).await
}

#[tauri::command]
pub async fn download_and_launch_update(
    app: AppHandle,
    state: State<'_, AppState>,
    info: UpdateInfo,
) -> Result<(), String> {
    if info
        .portable_url
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return apply_in_place_update_impl(&app, &state, &info).await;
    }

    let updates_dir = storage::updates_dir(&state.data_dir);
    let app_for_progress = app.clone();
    let installer_path = updater::download_and_verify_installer(
        &state.http,
        &info,
        &updates_dir,
        move |progress| {
            let _ = app_for_progress.emit("update-download-progress", &progress);
        },
    )
    .await?;

    state.transfer_manager.pause_all().await?;

    std::process::Command::new(&installer_path)
        .spawn()
        .map_err(|e| format!("Failed to launch installer {}: {e}", installer_path.display()))?;

    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_staging_dir_defaults_and_override() {
        let data_dir = PathBuf::from(r"C:\Users\Test\AppData\Local\CableDrive");
        let default_expected = data_dir.join("staging");

        let default_settings = AppSettings::default();
        assert_eq!(
            resolve_staging_dir(&data_dir, &default_settings),
            default_expected
        );

        let blank_settings = AppSettings {
            staging_dir: Some("   ".to_string()),
            ..AppSettings::default()
        };
        assert_eq!(
            resolve_staging_dir(&data_dir, &blank_settings),
            default_expected
        );

        let custom_settings = AppSettings {
            staging_dir: Some(r"  D:\Scratch\CableDrive  ".to_string()),
            ..AppSettings::default()
        };
        assert_eq!(
            resolve_staging_dir(&data_dir, &custom_settings),
            PathBuf::from(r"D:\Scratch\CableDrive")
        );
    }
}
