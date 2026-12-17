use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransportMode {
    Adb,
    Mtp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceConnectionState {
    Disconnected,
    Unauthorized,
    Offline,
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub serial: String,
    pub model: String,
    pub transport: TransportMode,
    pub state: DeviceConnectionState,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaType {
    Photo,
    Video,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub id: String,
    pub device_serial: String,
    pub transport: TransportMode,
    pub device_path: String,
    pub filename: String,
    pub album: String,
    pub media_type: MediaType,
    pub mime_type: String,
    pub size_bytes: u64,
    pub modified_epoch: i64,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveMediaItem {
    pub id: String,
    pub folder_id: String,
    pub filename: String,
    pub media_type: MediaType,
    pub mime_type: String,
    pub size_bytes: u64,
    pub modified_epoch: i64,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumbnail_link: Option<String>,
    pub web_view_link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveMediaPage {
    pub items: Vec<DriveMediaItem>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    pub id: String,
    pub folder_id: String,
    pub drive_name: String,
    pub custom_label: Option<String>,
    pub url: String,
    pub is_shared_drive: bool,
    pub pinned: bool,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferState {
    Queued,
    Staging,
    Uploading,
    Paused,
    Verifying,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTask {
    pub id: String,
    pub device_serial: String,
    pub transport: TransportMode,
    pub device_path: String,
    pub filename: String,
    pub mime_type: String,
    pub total_bytes: u64,
    pub staged_path: Option<String>,
    pub destination_folder_id: String,
    pub destination_name: String,
    pub session_uri: Option<String>,
    pub bytes_uploaded: u64,
    pub drive_file_id: Option<String>,
    pub state: TransferState,
    pub error_message: Option<String>,
    #[serde(default)]
    pub delete_after_upload: bool,
    /// Phone file date (unix seconds), sent to Drive as `modifiedTime` so the Drive tab sorts by media date.
    #[serde(default)]
    pub media_modified_epoch: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgressEvent {
    pub task_id: String,
    pub state: TransferState,
    pub bytes_uploaded: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub error_message: Option<String>,
    pub drive_file_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressEvent {
    pub scanned: usize,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanBatchEvent {
    pub scan_id: String,
    pub items: Vec<MediaItem>,
    pub scanned: usize,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneMediaDeletedEvent {
    pub device_serial: String,
    pub device_path: String,
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub configured: bool,
    pub signed_in: bool,
    pub email: Option<String>,
    pub name: Option<String>,
    pub client_id_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedFolder {
    pub folder_id: String,
    pub name: String,
    pub web_view_link: Option<String>,
    pub is_shared_drive: bool,
    pub can_add_children: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub adb_path: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub staging_dir: Option<String>,
    pub max_concurrency: u8,
    pub skip_duplicates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            adb_path: None,
            ffmpeg_path: None,
            staging_dir: None,
            max_concurrency: 2,
            skip_duplicates: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub adb_found: bool,
    pub adb_path: Option<String>,
    pub ffmpeg_found: bool,
    pub ffmpeg_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    #[serde(default)]
    pub portable_url: Option<String>,
    #[serde(default)]
    pub portable_name: Option<String>,
    pub installer_url: Option<String>,
    pub installer_name: Option<String>,
    pub checksum_url: Option<String>,
    pub release_notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub status: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_models_camel_case_serialization() {
        let device = DeviceInfo {
            id: "dev-1".to_string(),
            serial: "R5CR123ABC".to_string(),
            model: "Pixel 9 Pro".to_string(),
            transport: TransportMode::Adb,
            state: DeviceConnectionState::Connected,
            message: Some("USB debugging active".to_string()),
        };
        let device_json = serde_json::to_value(&device).expect("serialize DeviceInfo");
        let device_obj = device_json.as_object().expect("DeviceInfo JSON object");
        assert_eq!(device_obj.get("id").and_then(|v| v.as_str()), Some("dev-1"));
        assert_eq!(device_obj.get("serial").and_then(|v| v.as_str()), Some("R5CR123ABC"));
        assert_eq!(device_obj.get("model").and_then(|v| v.as_str()), Some("Pixel 9 Pro"));
        assert_eq!(device_obj.get("transport").and_then(|v| v.as_str()), Some("adb"));
        assert_eq!(device_obj.get("state").and_then(|v| v.as_str()), Some("connected"));
        assert_eq!(
            device_obj.get("message").and_then(|v| v.as_str()),
            Some("USB debugging active")
        );

        let media = MediaItem {
            id: "media-1".to_string(),
            device_serial: "R5CR123ABC".to_string(),
            transport: TransportMode::Mtp,
            device_path: "/sdcard/DCIM/Camera/clip.mp4".to_string(),
            filename: "clip.mp4".to_string(),
            album: "Camera".to_string(),
            media_type: MediaType::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 1_048_576,
            modified_epoch: 1_760_000_000,
            duration_ms: Some(12_500),
            width: Some(3840),
            height: Some(2160),
        };
        let media_json = serde_json::to_value(&media).expect("serialize MediaItem");
        let media_obj = media_json.as_object().expect("MediaItem JSON object");
        assert!(media_obj.contains_key("deviceSerial"));
        assert!(media_obj.contains_key("devicePath"));
        assert!(media_obj.contains_key("mediaType"));
        assert!(media_obj.contains_key("mimeType"));
        assert!(media_obj.contains_key("sizeBytes"));
        assert!(media_obj.contains_key("modifiedEpoch"));
        assert!(media_obj.contains_key("durationMs"));
        assert_eq!(media_obj.get("transport").and_then(|v| v.as_str()), Some("mtp"));
        assert_eq!(media_obj.get("mediaType").and_then(|v| v.as_str()), Some("video"));

        let task = TransferTask {
            id: "task-1".to_string(),
            device_serial: "R5CR123ABC".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/Camera/clip.mp4".to_string(),
            filename: "clip.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            total_bytes: 1_048_576,
            staged_path: Some("C:\\staging\\clip.mp4".to_string()),
            destination_folder_id: "1AbC_folder".to_string(),
            destination_name: "Camera Roll".to_string(),
            session_uri: Some("https://www.googleapis.com/upload/drive/v3/files?upload_id=abc".to_string()),
            bytes_uploaded: 262_144,
            drive_file_id: None,
            state: TransferState::Uploading,
            error_message: None,
            delete_after_upload: true,
            media_modified_epoch: None,
            created_at: 1_760_000_001,
            updated_at: 1_760_000_002,
        };
        let task_json = serde_json::to_value(&task).expect("serialize TransferTask");
        let task_obj = task_json.as_object().expect("TransferTask JSON object");
        assert!(task_obj.contains_key("deviceSerial"));
        assert!(task_obj.contains_key("devicePath"));
        assert!(task_obj.contains_key("mimeType"));
        assert!(task_obj.contains_key("totalBytes"));
        assert!(task_obj.contains_key("stagedPath"));
        assert!(task_obj.contains_key("destinationFolderId"));
        assert!(task_obj.contains_key("destinationName"));
        assert!(task_obj.contains_key("sessionUri"));
        assert!(task_obj.contains_key("bytesUploaded"));
        assert!(task_obj.contains_key("driveFileId"));
        assert!(task_obj.contains_key("errorMessage"));
        assert_eq!(
            task_obj.get("deleteAfterUpload").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert!(task_obj.contains_key("createdAt"));
        assert!(task_obj.contains_key("updatedAt"));
        assert_eq!(task_obj.get("state").and_then(|v| v.as_str()), Some("uploading"));

        let progress = TransferProgressEvent {
            task_id: "task-1".to_string(),
            state: TransferState::Verifying,
            bytes_uploaded: 1_048_576,
            total_bytes: 1_048_576,
            speed_bps: 52_428_800,
            eta_seconds: Some(0),
            error_message: None,
            drive_file_id: Some("drive-file-99".to_string()),
        };
        let progress_json =
            serde_json::to_value(&progress).expect("serialize TransferProgressEvent");
        let progress_obj = progress_json
            .as_object()
            .expect("TransferProgressEvent JSON object");
        assert!(progress_obj.contains_key("taskId"));
        assert!(progress_obj.contains_key("bytesUploaded"));
        assert!(progress_obj.contains_key("totalBytes"));
        assert!(progress_obj.contains_key("speedBps"));
        assert!(progress_obj.contains_key("etaSeconds"));
        assert!(progress_obj.contains_key("errorMessage"));
        assert!(progress_obj.contains_key("driveFileId"));
        assert_eq!(progress_obj.get("state").and_then(|v| v.as_str()), Some("verifying"));

        // Round-trip deserialization check
        let decoded_device: DeviceInfo =
            serde_json::from_value(device_json).expect("deserialize DeviceInfo");
        assert_eq!(decoded_device, device);
        let decoded_media: MediaItem =
            serde_json::from_value(media_json).expect("deserialize MediaItem");
        assert_eq!(decoded_media, media);
        let decoded_task: TransferTask =
            serde_json::from_value(task_json).expect("deserialize TransferTask");
        assert_eq!(decoded_task, task);
        let decoded_progress: TransferProgressEvent =
            serde_json::from_value(progress_json).expect("deserialize TransferProgressEvent");
        assert_eq!(decoded_progress, progress);

        let update_info = UpdateInfo {
            current_version: "0.1.0".to_string(),
            latest_version: "0.2.0".to_string(),
            update_available: true,
            release_url: "https://github.com/jherobred/CableDrive/releases/tag/v0.2.0".to_string(),
            portable_url: Some("https://example.com/CableDrive-0.2.0-portable.exe".to_string()),
            portable_name: Some("CableDrive-0.2.0-portable.exe".to_string()),
            installer_url: Some("https://example.com/CableDrive_0.2.0_x64-setup.exe".to_string()),
            installer_name: Some("CableDrive_0.2.0_x64-setup.exe".to_string()),
            checksum_url: Some("https://example.com/SHA256SUMS.txt".to_string()),
            release_notes: Some("Release notes".to_string()),
        };
        let update_json = serde_json::to_value(&update_info).expect("serialize UpdateInfo");
        let update_obj = update_json.as_object().expect("UpdateInfo JSON object");
        assert!(update_obj.contains_key("currentVersion"));
        assert!(update_obj.contains_key("latestVersion"));
        assert!(update_obj.contains_key("updateAvailable"));
        assert!(update_obj.contains_key("releaseUrl"));
        assert!(update_obj.contains_key("portableUrl"));
        assert!(update_obj.contains_key("portableName"));
        assert!(update_obj.contains_key("installerUrl"));
        assert!(update_obj.contains_key("installerName"));
        assert!(update_obj.contains_key("checksumUrl"));
        assert!(update_obj.contains_key("releaseNotes"));
        assert_eq!(
            serde_json::from_value::<UpdateInfo>(update_json).expect("deserialize UpdateInfo"),
            update_info
        );

        let scan_batch = ScanBatchEvent {
            scan_id: "scan-1".to_string(),
            items: vec![media],
            scanned: 1,
            folder: "Camera".to_string(),
        };
        let scan_batch_json =
            serde_json::to_value(&scan_batch).expect("serialize ScanBatchEvent");
        let scan_batch_obj = scan_batch_json
            .as_object()
            .expect("ScanBatchEvent JSON object");
        assert!(scan_batch_obj.contains_key("scanId"));
        assert!(scan_batch_obj.contains_key("items"));
        assert!(scan_batch_obj.contains_key("scanned"));
        assert!(scan_batch_obj.contains_key("folder"));
        assert_eq!(
            serde_json::from_value::<ScanBatchEvent>(scan_batch_json)
                .expect("deserialize ScanBatchEvent"),
            scan_batch
        );

        let deleted_event = PhoneMediaDeletedEvent {
            device_serial: "R5CR123ABC".to_string(),
            device_path: "/sdcard/DCIM/Camera/clip.mp4".to_string(),
            task_id: "task-1".to_string(),
        };
        let deleted_json =
            serde_json::to_value(&deleted_event).expect("serialize PhoneMediaDeletedEvent");
        let deleted_obj = deleted_json
            .as_object()
            .expect("PhoneMediaDeletedEvent JSON object");
        assert!(deleted_obj.contains_key("deviceSerial"));
        assert!(deleted_obj.contains_key("devicePath"));
        assert!(deleted_obj.contains_key("taskId"));
        assert_eq!(
            serde_json::from_value::<PhoneMediaDeletedEvent>(deleted_json)
                .expect("deserialize PhoneMediaDeletedEvent"),
            deleted_event
        );

        let dl_progress = UpdateDownloadProgress {
            downloaded_bytes: 512,
            total_bytes: Some(1024),
            status: "downloading".to_string(),
        };
        let dl_json =
            serde_json::to_value(&dl_progress).expect("serialize UpdateDownloadProgress");
        let dl_obj = dl_json
            .as_object()
            .expect("UpdateDownloadProgress JSON object");
        assert!(dl_obj.contains_key("downloadedBytes"));
        assert!(dl_obj.contains_key("totalBytes"));
        assert!(dl_obj.contains_key("status"));
        assert_eq!(
            serde_json::from_value::<UpdateDownloadProgress>(dl_json)
                .expect("deserialize UpdateDownloadProgress"),
            dl_progress
        );

        let drive_item = DriveMediaItem {
            id: "1AbCdEfGhIjKlMnOp".to_string(),
            folder_id: "1ParentFolderId123".to_string(),
            filename: "IMG_001.jpg".to_string(),
            media_type: MediaType::Photo,
            mime_type: "image/jpeg".to_string(),
            size_bytes: 2_097_152,
            modified_epoch: 1_760_000_123,
            duration_ms: None,
            width: Some(4032),
            height: Some(3024),
            thumbnail_link: Some("https://lh3.googleusercontent.com/thumb=s220".to_string()),
            web_view_link: Some("https://drive.google.com/file/d/1AbCdEfGhIjKlMnOp/view".to_string()),
        };
        let drive_page = DriveMediaPage {
            items: vec![drive_item],
            next_page_token: Some("page-tok-2".to_string()),
        };
        let page_json = serde_json::to_value(&drive_page).expect("serialize DriveMediaPage");
        let page_obj = page_json.as_object().expect("DriveMediaPage JSON object");
        assert!(page_obj.contains_key("nextPageToken"));
        let items_arr = page_obj
            .get("items")
            .and_then(|v| v.as_array())
            .expect("DriveMediaPage items array");
        let first_item = items_arr[0].as_object().expect("DriveMediaItem JSON object");
        assert!(first_item.contains_key("folderId"));
        assert!(first_item.contains_key("mediaType"));
        assert!(first_item.contains_key("mimeType"));
        assert!(first_item.contains_key("sizeBytes"));
        assert!(first_item.contains_key("modifiedEpoch"));
        assert!(first_item.contains_key("durationMs"));
        assert!(first_item.contains_key("thumbnailLink"));
        assert!(first_item.contains_key("webViewLink"));
        assert_eq!(
            serde_json::from_value::<DriveMediaPage>(page_json)
                .expect("deserialize DriveMediaPage"),
            drive_page
        );
    }
}
