use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Mutex, RwLock};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};
use tokio::process::{Child, ChildStdout};

use crate::device::adb::{
    delete_adb_file, discover_adb_path, list_adb_devices, open_adb_file_stream, pull_adb_file,
    pull_adb_file_head, pull_adb_mediastore_thumbnail, scan_adb_media,
};
use crate::device::wpd::WpdClient;
use crate::models::{DeviceConnectionState, DeviceInfo, MediaItem, TransportMode};

fn normalize_serial(serial: &str) -> String {
    serial.trim().to_ascii_lowercase()
}

fn normalize_model(model: &str) -> String {
    model
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Keeps all ADB devices and drops any MTP device representing the same physical phone (matching serial or model).
pub fn deduplicate_devices(adb: Vec<DeviceInfo>, mtp: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
    let adb_serials: HashSet<String> = adb
        .iter()
        .map(|d| normalize_serial(&d.serial))
        .filter(|s| !s.is_empty())
        .collect();

    let adb_models: HashSet<String> = adb
        .iter()
        .map(|d| normalize_model(&d.model))
        .filter(|m| !m.is_empty())
        .collect();

    let mut combined = adb;
    for device in mtp {
        let serial_norm = normalize_serial(&device.serial);
        let model_norm = normalize_model(&device.model);

        let same_serial = !serial_norm.is_empty() && adb_serials.contains(&serial_norm);
        let same_model = !model_norm.is_empty() && adb_models.contains(&model_norm);

        if !same_serial && !same_model {
            combined.push(device);
        }
    }

    combined
}

struct KillOnDropChild(Child);

impl Drop for KillOnDropChild {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.start_kill();
        }
    }
}

type ChildWaitFuture =
    Pin<Box<dyn Future<Output = std::io::Result<std::process::ExitStatus>> + Send>>;

struct AdbChildStream {
    child: Option<KillOnDropChild>,
    stdout: ChildStdout,
    wait_fut: Option<ChildWaitFuture>,
    eof_result: Option<Result<(), String>>,
}

impl AdbChildStream {
    fn new(child: Child, stdout: ChildStdout) -> Self {
        Self {
            child: Some(KillOnDropChild(child)),
            stdout,
            wait_fut: None,
            eof_result: None,
        }
    }

    fn finish_with_status(
        &mut self,
        res: std::io::Result<std::process::ExitStatus>,
    ) -> Poll<std::io::Result<()>> {
        match res {
            Ok(status) if status.success() => {
                self.eof_result = Some(Ok(()));
                Poll::Ready(Ok(()))
            }
            Ok(status) => {
                let msg = format!("adb exec-out stream exited with status {status}");
                self.eof_result = Some(Err(msg.clone()));
                Poll::Ready(Err(std::io::Error::other(msg)))
            }
            Err(err) => {
                let msg = format!("failed to check adb stream exit status: {err}");
                self.eof_result = Some(Err(msg));
                Poll::Ready(Err(err))
            }
        }
    }
}

impl AsyncRead for AdbChildStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(ref cached) = self.eof_result {
            return match cached {
                Ok(()) => Poll::Ready(Ok(())),
                Err(msg) => Poll::Ready(Err(std::io::Error::other(msg.clone()))),
            };
        }

        if self.wait_fut.is_none() {
            let before = buf.filled().len();
            match Pin::new(&mut self.stdout).poll_read(cx, buf) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Ready(Ok(())) => {
                    if buf.filled().len() > before || buf.remaining() == 0 {
                        return Poll::Ready(Ok(()));
                    }
                }
            }

            if let Some(mut guard) = self.child.take() {
                match guard.0.try_wait() {
                    Ok(Some(status)) => return self.finish_with_status(Ok(status)),
                    Ok(None) => {
                        self.wait_fut = Some(Box::pin(async move { guard.0.wait().await }));
                    }
                    Err(e) => return self.finish_with_status(Err(e)),
                }
            } else {
                self.eof_result = Some(Ok(()));
                return Poll::Ready(Ok(()));
            }
        }

        if let Some(fut) = self.wait_fut.as_mut() {
            match fut.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(res) => {
                    self.wait_fut = None;
                    return self.finish_with_status(res);
                }
            }
        }

        Poll::Ready(Ok(()))
    }
}

const MEDIASTORE_THUMB_MISS_LIMIT: u8 = 2;

pub struct DeviceManager {
    adb_override: RwLock<Option<String>>,
    wpd: WpdClient,
    cached_devices: RwLock<Option<Vec<DeviceInfo>>>,
    mtp_serial_to_pnp: RwLock<HashMap<String, String>>,
    mediastore_thumb_misses: Mutex<HashMap<String, u8>>,
}

impl DeviceManager {
    pub fn new(adb_override: Option<String>) -> Self {
        Self {
            adb_override: RwLock::new(adb_override),
            wpd: WpdClient::new(),
            cached_devices: RwLock::new(None),
            mtp_serial_to_pnp: RwLock::new(HashMap::new()),
            mediastore_thumb_misses: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_adb_override(&self, adb_override: Option<String>) {
        let mut guard = self
            .adb_override
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = adb_override;
        self.mediastore_thumb_misses
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    pub fn adb_path(&self) -> Option<PathBuf> {
        let guard = self
            .adb_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        discover_adb_path(guard.as_deref())
    }

    fn cache_mtp_devices(&self, mtp_devices: &[DeviceInfo], replace: bool) {
        let mut map_guard = self
            .mtp_serial_to_pnp
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if replace {
            map_guard.clear();
        }
        for dev in mtp_devices {
            if let Some(pnp_id) = dev.id.strip_prefix("mtp:") {
                let key = normalize_serial(&dev.serial);
                if !key.is_empty() {
                    map_guard.insert(key, pnp_id.to_string());
                }
            }
        }
    }

    fn should_skip_mediastore_thumb(&self, serial: &str) -> bool {
        let key = normalize_serial(serial);
        let guard = self
            .mediastore_thumb_misses
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(&key).copied().unwrap_or(0) >= MEDIASTORE_THUMB_MISS_LIMIT
    }

    fn record_mediastore_thumb_result(&self, serial: &str, found: bool) {
        let key = normalize_serial(serial);
        let mut guard = self
            .mediastore_thumb_misses
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if found {
            guard.remove(&key);
        } else {
            let entry = guard.entry(key).or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }

    fn retain_connected_adb_mediastore_state(&self, adb_devices: &[DeviceInfo]) {
        let connected: HashSet<String> = adb_devices
            .iter()
            .filter(|d| d.state == DeviceConnectionState::Connected)
            .map(|d| normalize_serial(&d.serial))
            .filter(|s| !s.is_empty())
            .collect();
        let mut guard = self
            .mediastore_thumb_misses
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|serial, _| connected.contains(serial));
    }

    pub async fn refresh_devices(&self) -> Vec<DeviceInfo> {
        let adb_future = async {
            match self.adb_path() {
                Some(path) => list_adb_devices(&path).await.unwrap_or_default(),
                None => Vec::new(),
            }
        };
        let mtp_future = async { self.wpd.list_devices().await.unwrap_or_default() };

        let (adb_devices, mtp_devices) = tokio::join!(adb_future, mtp_future);
        self.retain_connected_adb_mediastore_state(&adb_devices);
        self.cache_mtp_devices(&mtp_devices, true);

        let merged = deduplicate_devices(adb_devices, mtp_devices);
        {
            let mut cache = self
                .cached_devices
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some(merged.clone());
        }
        merged
    }

    pub async fn list_devices(&self) -> Vec<DeviceInfo> {
        let cached = {
            let guard = self
                .cached_devices
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.clone()
        };
        match cached {
            Some(devices) => devices,
            None => self.refresh_devices().await,
        }
    }

    async fn resolve_device(&self, device_id: &str) -> Option<DeviceInfo> {
        let was_cached = self
            .cached_devices
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some();
        let current = self.list_devices().await;
        if let Some(found) = current.into_iter().find(|d| d.id == device_id) {
            return Some(found);
        }
        if !was_cached {
            return None;
        }
        self.refresh_devices()
            .await
            .into_iter()
            .find(|d| d.id == device_id)
    }

    async fn resolve_mtp_pnp_id(&self, device_serial: &str) -> Result<String, String> {
        if let Some(pnp) = device_serial.strip_prefix("mtp:") {
            return Ok(pnp.to_string());
        }
        let target_key = normalize_serial(device_serial);
        {
            let guard = self
                .mtp_serial_to_pnp
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(pnp_id) = guard.get(&target_key) {
                return Ok(pnp_id.clone());
            }
        }

        let mtp_devices = self.wpd.list_devices().await?;
        self.cache_mtp_devices(&mtp_devices, false);

        mtp_devices
            .into_iter()
            .find(|d| normalize_serial(&d.serial) == target_key)
            .and_then(|d| d.id.strip_prefix("mtp:").map(ToString::to_string))
            .ok_or_else(|| format!("MTP device not found for serial {device_serial}"))
    }

    pub async fn scan_media<F>(
        &self,
        device_id: &str,
        on_batch: F,
    ) -> Result<Vec<MediaItem>, String>
    where
        F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
    {
        if let Some(device) = self.resolve_device(device_id).await {
            if device.state != DeviceConnectionState::Connected {
                return Err(device
                    .message
                    .unwrap_or_else(|| format!("Device {} is not ready", device.model)));
            }
            return match device.transport {
                TransportMode::Adb => {
                    let adb = self
                        .adb_path()
                        .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
                    scan_adb_media(&adb, &device.serial, on_batch).await
                }
                TransportMode::Mtp => {
                    let pnp_id = device
                        .id
                        .strip_prefix("mtp:")
                        .unwrap_or(&device.id)
                        .to_string();
                    self.wpd.scan_media(&pnp_id, &device.serial, on_batch).await
                }
            };
        }

        if let Some(serial) = device_id.strip_prefix("adb:") {
            let adb = self
                .adb_path()
                .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
            return scan_adb_media(&adb, serial, on_batch).await;
        }

        Err(format!("Device not connected: {device_id}"))
    }

    pub async fn delete_file(
        &self,
        device_serial: &str,
        transport: TransportMode,
        device_path: &str,
    ) -> Result<(), String> {
        match transport {
            TransportMode::Adb => {
                let adb = self
                    .adb_path()
                    .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
                delete_adb_file(&adb, device_serial, device_path).await
            }
            TransportMode::Mtp => {
                let pnp_id = self.resolve_mtp_pnp_id(device_serial).await?;
                self.wpd.delete_file(&pnp_id, device_path).await
            }
        }
    }

    pub async fn pull_file(
        &self,
        device_serial: &str,
        transport: TransportMode,
        device_path: &str,
        dest_path: &Path,
    ) -> Result<(), String> {
        self.pull_file_with_priority(device_serial, transport, device_path, dest_path, false)
            .await
    }

    /// Thumbnail pulls: over MTP they yield to transfer pulls on the shared WPD thread.
    pub async fn pull_file_background(
        &self,
        device_serial: &str,
        transport: TransportMode,
        device_path: &str,
        dest_path: &Path,
    ) -> Result<(), String> {
        self.pull_file_with_priority(device_serial, transport, device_path, dest_path, true)
            .await
    }

    async fn pull_file_with_priority(
        &self,
        device_serial: &str,
        transport: TransportMode,
        device_path: &str,
        dest_path: &Path,
        background: bool,
    ) -> Result<(), String> {
        match transport {
            TransportMode::Adb => {
                let adb = self
                    .adb_path()
                    .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
                pull_adb_file(&adb, device_serial, device_path, dest_path).await
            }
            TransportMode::Mtp => {
                let pnp_id = self.resolve_mtp_pnp_id(device_serial).await?;
                self.wpd
                    .pull_file(&pnp_id, device_path, dest_path, background)
                    .await
            }
        }
    }

    /// Pulls up to `max_bytes` from the start of a media file over ADB, or returns `Ok(None)` for MTP.
    pub async fn pull_file_head(
        &self,
        device_serial: &str,
        transport: TransportMode,
        device_path: &str,
        max_bytes: u64,
        dest_path: &Path,
    ) -> Result<Option<u64>, String> {
        match transport {
            TransportMode::Adb => {
                let adb = self
                    .adb_path()
                    .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
                let bytes =
                    pull_adb_file_head(&adb, device_serial, device_path, max_bytes, dest_path)
                        .await?;
                Ok(Some(bytes))
            }
            TransportMode::Mtp => Ok(None),
        }
    }

    pub async fn open_adb_stream(
        &self,
        device_serial: &str,
        device_path: &str,
    ) -> Result<Box<dyn AsyncRead + Unpin + Send>, String> {
        let adb = self
            .adb_path()
            .ok_or_else(|| "ADB executable not found. Configure adb.exe path in Settings.".to_string())?;
        let mut child = open_adb_file_stream(&adb, device_serial, device_path).await?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "adb exec-out child missing piped stdout".to_string())?;
        Ok(Box::new(AdbChildStream::new(child, stdout)))
    }

    pub async fn extract_thumbnail_bytes(
        &self,
        item: &MediaItem,
    ) -> Result<Option<Vec<u8>>, String> {
        match item.transport {
            TransportMode::Adb => {
                if self.should_skip_mediastore_thumb(&item.device_serial) {
                    return Ok(None);
                }
                let Some(adb) = self.adb_path() else {
                    return Ok(None);
                };
                let bytes = pull_adb_mediastore_thumbnail(
                    &adb,
                    &item.device_serial,
                    &item.device_path,
                    item.media_type,
                )
                .await?;
                self.record_mediastore_thumb_result(&item.device_serial, bytes.is_some());
                Ok(bytes)
            }
            TransportMode::Mtp => {
                let pnp_id = self.resolve_mtp_pnp_id(&item.device_serial).await?;
                self.wpd.extract_thumbnail(&pnp_id, &item.device_path).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DeviceConnectionState;

    #[test]
    fn test_deduplicate_devices_prefers_adb_over_mtp() {
        let adb = vec![DeviceInfo {
            id: "adb:ABC123".to_string(),
            serial: "ABC123".to_string(),
            model: "Pixel 8".to_string(),
            transport: TransportMode::Adb,
            state: DeviceConnectionState::Connected,
            message: None,
        }];
        let mtp = vec![
            DeviceInfo {
                id: "mtp:\\\\?\\usb#vid_18d1#abc123".to_string(),
                serial: "abc123".to_string(),
                model: "Pixel 8".to_string(),
                transport: TransportMode::Mtp,
                state: DeviceConnectionState::Connected,
                message: None,
            },
            DeviceInfo {
                id: "mtp:\\\\?\\usb#vid_04e8#xyz999".to_string(),
                serial: "XYZ999".to_string(),
                model: "Galaxy S24".to_string(),
                transport: TransportMode::Mtp,
                state: DeviceConnectionState::Connected,
                message: None,
            },
        ];

        let deduped = deduplicate_devices(adb, mtp);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].id, "adb:ABC123");
        assert_eq!(deduped[0].transport, TransportMode::Adb);
        assert_eq!(deduped[1].serial, "XYZ999");
        assert_eq!(deduped[1].model, "Galaxy S24");
        assert_eq!(deduped[1].transport, TransportMode::Mtp);
    }

    #[test]
    fn test_deduplicate_devices_matches_normalized_model_when_mtp_serial_differs() {
        let adb = vec![DeviceInfo {
            id: "adb:SER_ADB".to_string(),
            serial: "SER_ADB".to_string(),
            model: "Pixel 8 Pro".to_string(),
            transport: TransportMode::Adb,
            state: DeviceConnectionState::Connected,
            message: None,
        }];
        let mtp = vec![DeviceInfo {
            id: "mtp:pnp1".to_string(),
            serial: "PNPID_999".to_string(),
            model: "pixel_8_pro".to_string(),
            transport: TransportMode::Mtp,
            state: DeviceConnectionState::Connected,
            message: None,
        }];

        let deduped = deduplicate_devices(adb, mtp);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].id, "adb:SER_ADB");
    }

    #[cfg(windows)]
    fn spawn_cmd_stream(script: &str) -> AdbChildStream {
        use std::process::Stdio;
        let mut cmd = tokio::process::Command::new("cmd.exe");
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd
            .args(["/C", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd.exe");
        let stdout = child.stdout.take().expect("piped stdout");
        AdbChildStream::new(child, stdout)
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn test_adb_child_stream_propagates_nonzero_exit_as_error() {
        use tokio::io::AsyncReadExt;

        let mut stream = spawn_cmd_stream("echo partial_data & exit /b 2");
        let mut buf = Vec::new();
        let res = stream.read_to_end(&mut buf).await;
        assert!(res.is_err(), "non-zero child exit must fail stream read");
        assert!(
            String::from_utf8_lossy(&buf).contains("partial_data"),
            "stdout bytes prior to failure should still be read"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn test_adb_child_stream_returns_clean_eof_on_zero_exit() {
        use tokio::io::AsyncReadExt;

        let mut stream = spawn_cmd_stream("echo stream_ok");
        let mut buf = Vec::new();
        let read_bytes = stream
            .read_to_end(&mut buf)
            .await
            .expect("zero-exit stream should finish cleanly");
        assert!(read_bytes > 0);
        assert!(String::from_utf8_lossy(&buf).contains("stream_ok"));
    }

    #[tokio::test]
    async fn test_pull_file_head_returns_none_for_mtp() {
        let mgr = DeviceManager::new(None);
        let temp_dest = std::env::temp_dir().join(format!(
            "cabledrive-mtp-head-{}.bin",
            uuid::Uuid::new_v4()
        ));
        let res = mgr
            .pull_file_head(
                "SER_MTP",
                TransportMode::Mtp,
                "o123",
                1024 * 1024,
                &temp_dest,
            )
            .await;
        assert_eq!(res, Ok(None));
        assert!(!temp_dest.exists());
    }

    #[test]
    fn test_mediastore_thumb_misses_short_circuit_and_reset_on_disconnect() {
        let mgr = DeviceManager::new(None);
        assert!(!mgr.should_skip_mediastore_thumb("SER123"));

        // First miss does not skip yet; second consecutive miss triggers skip.
        mgr.record_mediastore_thumb_result("SER123", false);
        assert!(!mgr.should_skip_mediastore_thumb("SER123"));
        mgr.record_mediastore_thumb_result("SER123", false);
        assert!(mgr.should_skip_mediastore_thumb("SER123"));

        // A hit resets the consecutive miss counter.
        mgr.record_mediastore_thumb_result("SER123", true);
        assert!(!mgr.should_skip_mediastore_thumb("SER123"));

        // Two misses again -> skip, and stays skipped while SER123 remains connected.
        mgr.record_mediastore_thumb_result("SER123", false);
        mgr.record_mediastore_thumb_result("SER123", false);
        assert!(mgr.should_skip_mediastore_thumb("SER123"));
        mgr.retain_connected_adb_mediastore_state(&[DeviceInfo {
            id: "adb:SER123".to_string(),
            serial: "SER123".to_string(),
            model: "Pixel".to_string(),
            transport: TransportMode::Adb,
            state: DeviceConnectionState::Connected,
            message: None,
        }]);
        assert!(mgr.should_skip_mediastore_thumb("SER123"));

        // Disconnecting resets the skip flag so reconnecting can probe again.
        mgr.retain_connected_adb_mediastore_state(&[]);
        assert!(!mgr.should_skip_mediastore_thumb("SER123"));
    }
}
