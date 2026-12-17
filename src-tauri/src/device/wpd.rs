use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use windows::core::{PCWSTR, PROPVARIANT, PWSTR, BSTR, GUID};
use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceContent, IPortableDeviceKeyCollection,
    IPortableDeviceManager, IPortableDevicePropVariantCollection, IPortableDeviceProperties,
    IPortableDeviceValues, PortableDevice, PortableDeviceKeyCollection, PortableDeviceManager,
    PortableDevicePropVariantCollection, PortableDeviceValues,
    PORTABLE_DEVICE_DELETE_NO_RECURSION, WPD_CLIENT_DESIRED_ACCESS, WPD_CLIENT_MAJOR_VERSION,
    WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME, WPD_CLIENT_REVISION, WPD_CONTENT_TYPE_FOLDER,
    WPD_DEVICE_FRIENDLY_NAME, WPD_DEVICE_MODEL, WPD_DEVICE_OBJECT_ID, WPD_DEVICE_PROTOCOL,
    WPD_DEVICE_SERIAL_NUMBER, WPD_DEVICE_TYPE, WPD_DEVICE_TYPE_CAMERA,
    WPD_DEVICE_TYPE_MEDIA_PLAYER, WPD_DEVICE_TYPE_PHONE, WPD_DEVICE_TYPE_VIDEO,
    WPD_FUNCTIONAL_CATEGORY_STORAGE, WPD_FUNCTIONAL_OBJECT_CATEGORY, WPD_MEDIA_DURATION,
    WPD_MEDIA_HEIGHT, WPD_MEDIA_WIDTH, WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_DATE_CREATED,
    WPD_OBJECT_DATE_MODIFIED, WPD_OBJECT_NAME, WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_SIZE,
    WPD_RESOURCE_DEFAULT, WPD_RESOURCE_THUMBNAIL,
};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IStream,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Variant::{VT_BSTR, VT_DATE, VT_ERROR, VT_FILETIME, VT_LPWSTR};

use crate::device::transport::{classify_media_extension, is_excluded_media_path, make_media_id};
use crate::models::{DeviceConnectionState, DeviceInfo, MediaItem, MediaType, TransportMode};

const WPD_TRANSFER_CHUNK_BYTES: usize = 1024 * 1024;
const WPD_THUMBNAIL_CHUNK_BYTES: usize = 64 * 1024;
const WPD_THUMBNAIL_MAX_BYTES: usize = 16 * 1024 * 1024;
const WPD_ENUM_BATCH_SIZE: usize = 64;
const WPD_SCAN_BATCH_SIZE: usize = 30;
/// Thumbnail full-file pulls are refused for this long after a transfer pull or delete,
/// so a 300 MB video thumbnail fallback cannot sit in front of the upload queue.
const BACKGROUND_PULL_QUIET: Duration = Duration::from_secs(30);
const TARGET_MEDIA_FOLDERS: &[&str] = &["dcim", "pictures", "movies", "download"];

enum WpdRequest {
    ListDevices {
        reply: oneshot::Sender<Result<Vec<DeviceInfo>, String>>,
    },
    ScanMedia {
        pnp_id: String,
        serial: String,
        batch_tx: tokio_mpsc::UnboundedSender<(Vec<MediaItem>, usize, String)>,
        reply: oneshot::Sender<Result<Vec<MediaItem>, String>>,
    },
    PullFile {
        pnp_id: String,
        object_id: String,
        dest_path: PathBuf,
        background: bool,
        reply: oneshot::Sender<Result<(), String>>,
    },
    DeleteFile {
        pnp_id: String,
        object_id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    ExtractThumbnail {
        pnp_id: String,
        object_id: String,
        reply: oneshot::Sender<Result<Option<Vec<u8>>, String>>,
    },
}

/// Send + Sync client that runs all Windows Portable Devices COM operations on one dedicated STA thread.
#[derive(Clone)]
pub struct WpdClient {
    tx: Arc<Mutex<mpsc::Sender<WpdRequest>>>,
}

impl WpdClient {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<WpdRequest>();
        std::thread::Builder::new()
            .name("cabledrive-wpd-sta".to_string())
            .spawn(move || run_wpd_sta_worker(rx))
            .expect("failed to spawn WPD STA thread");
        Self {
            tx: Arc::new(Mutex::new(tx)),
        }
    }

    fn send_request(&self, req: WpdRequest) -> Result<(), String> {
        let guard = self
            .tx
            .lock()
            .map_err(|_| "WPD worker channel lock poisoned".to_string())?;
        guard
            .send(req)
            .map_err(|_| "WPD STA worker thread stopped".to_string())
    }

    pub async fn list_devices(&self) -> Result<Vec<DeviceInfo>, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_request(WpdRequest::ListDevices { reply: reply_tx })?;
        reply_rx
            .await
            .map_err(|_| "WPD STA worker dropped list_devices reply".to_string())?
    }

    pub async fn scan_media<F>(
        &self,
        pnp_id: &str,
        serial: &str,
        on_batch: F,
    ) -> Result<Vec<MediaItem>, String>
    where
        F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
    {
        let (reply_tx, mut reply_rx) = oneshot::channel();
        let (batch_tx, mut batch_rx) = tokio_mpsc::unbounded_channel();
        self.send_request(WpdRequest::ScanMedia {
            pnp_id: pnp_id.to_string(),
            serial: serial.to_string(),
            batch_tx,
            reply: reply_tx,
        })?;

        let mut batches_open = true;
        loop {
            tokio::select! {
                maybe_batch = batch_rx.recv(), if batches_open => {
                    match maybe_batch {
                        Some((batch, count, folder)) => on_batch(batch, count, &folder),
                        None => batches_open = false,
                    }
                }
                res = &mut reply_rx => {
                    while let Ok((batch, count, folder)) = batch_rx.try_recv() {
                        on_batch(batch, count, &folder);
                    }
                    return res.map_err(|_| "WPD STA worker dropped scan_media reply".to_string())?;
                }
            }
        }
    }

    pub async fn pull_file(
        &self,
        pnp_id: &str,
        object_id: &str,
        dest_path: &Path,
        background: bool,
    ) -> Result<(), String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_request(WpdRequest::PullFile {
            pnp_id: pnp_id.to_string(),
            object_id: object_id.to_string(),
            dest_path: dest_path.to_path_buf(),
            background,
            reply: reply_tx,
        })?;
        reply_rx
            .await
            .map_err(|_| "WPD STA worker dropped pull_file reply".to_string())?
    }

    pub async fn delete_file(&self, pnp_id: &str, object_id: &str) -> Result<(), String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_request(WpdRequest::DeleteFile {
            pnp_id: pnp_id.to_string(),
            object_id: object_id.to_string(),
            reply: reply_tx,
        })?;
        reply_rx
            .await
            .map_err(|_| "WPD STA worker dropped delete_file reply".to_string())?
    }

    pub async fn extract_thumbnail(
        &self,
        pnp_id: &str,
        object_id: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_request(WpdRequest::ExtractThumbnail {
            pnp_id: pnp_id.to_string(),
            object_id: object_id.to_string(),
            reply: reply_tx,
        })?;
        reply_rx
            .await
            .map_err(|_| "WPD STA worker dropped extract_thumbnail reply".to_string())?
    }
}

impl Default for WpdClient {
    fn default() -> Self {
        Self::new()
    }
}

struct ComApartmentGuard;

impl ComApartmentGuard {
    fn init_sta() -> Result<Self, String> {
        // SAFETY: Called once at the entry of the dedicated WPD STA OS thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() {
            return Err(format!(
                "CoInitializeEx(COINIT_APARTMENTTHREADED) failed: {hr:?}"
            ));
        }
        Ok(Self)
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        // SAFETY: Matches successful `CoInitializeEx` on this exact STA thread;
        // declared first so all COM interfaces drop before `CoUninitialize`.
        unsafe { CoUninitialize() };
    }
}

struct CoTaskPwstr(PWSTR);

impl CoTaskPwstr {
    fn into_string_lossy(self) -> Option<String> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: Non-null `PWSTR` returned by COM (`CoTaskMemAlloc`) is NUL-terminated until Drop.
        let s = unsafe { String::from_utf16_lossy(self.0.as_wide()) };
        let trimmed = s.trim_end_matches('\0').trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

impl Drop for CoTaskPwstr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Frees COM-allocated wide string once.
            unsafe { CoTaskMemFree(Some(self.0.as_ptr() as *const c_void)) };
            self.0 = PWSTR::null();
        }
    }
}

struct OpenWpdDevice(IPortableDevice);

impl OpenWpdDevice {
    fn open(pnp_id: &str) -> Result<Self, String> {
        Self::open_with_access(pnp_id, GENERIC_READ.0)
    }

    fn open_with_access(pnp_id: &str, desired_access: u32) -> Result<Self, String> {
        // SAFETY: COM STA is initialized on this worker thread.
        let client_info: IPortableDeviceValues =
            unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(PortableDeviceValues) failed: {e}"))?;

        let app_name = to_wide("CableDrive");
        // SAFETY: `app_name` is a valid NUL-terminated UTF-16 slice for this call.
        unsafe {
            client_info
                .SetStringValue(&WPD_CLIENT_NAME, PCWSTR(app_name.as_ptr()))
                .map_err(|e| format!("SetStringValue(WPD_CLIENT_NAME) failed: {e}"))?;
            client_info
                .SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1)
                .map_err(|e| format!("SetUnsignedIntegerValue(MAJOR) failed: {e}"))?;
            client_info
                .SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0)
                .map_err(|e| format!("SetUnsignedIntegerValue(MINOR) failed: {e}"))?;
            client_info
                .SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)
                .map_err(|e| format!("SetUnsignedIntegerValue(REVISION) failed: {e}"))?;
            client_info
                .SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, desired_access)
                .map_err(|e| format!("SetUnsignedIntegerValue(DESIRED_ACCESS) failed: {e}"))?;
        }

        // SAFETY: COM STA is initialized on this worker thread.
        let device: IPortableDevice =
            unsafe { CoCreateInstance(&PortableDevice, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(PortableDevice) failed: {e}"))?;

        let pnp_wide = to_wide(pnp_id);
        // SAFETY: `pnp_wide` is NUL-terminated UTF-16 and `client_info` is a valid COM pointer.
        unsafe { device.Open(PCWSTR(pnp_wide.as_ptr()), &client_info) }
            .map_err(|e| format!("IPortableDevice::Open({pnp_id}) failed: {e}"))?;

        Ok(Self(device))
    }

    fn content(&self) -> Result<IPortableDeviceContent, String> {
        // SAFETY: `self.0` is an open `IPortableDevice` on the STA thread.
        unsafe { self.0.Content() }.map_err(|e| format!("IPortableDevice::Content failed: {e}"))
    }
}

impl Drop for OpenWpdDevice {
    fn drop(&mut self) {
        // SAFETY: Best-effort close on STA thread before COM interface release.
        let _ = unsafe { self.0.Close() };
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

fn is_background_request(req: &WpdRequest) -> bool {
    matches!(
        req,
        WpdRequest::ExtractThumbnail { .. }
            | WpdRequest::PullFile {
                background: true,
                ..
            }
    )
}

/// Transfer pulls and deletes run before queued thumbnail work, so gallery thumbnails
/// cannot stall uploads on this single MTP thread.
fn run_wpd_sta_worker(rx: mpsc::Receiver<WpdRequest>) {
    let com_guard = ComApartmentGuard::init_sta();
    let mut foreground: VecDeque<WpdRequest> = VecDeque::new();
    let mut background: VecDeque<WpdRequest> = VecDeque::new();
    let mut last_transfer_io: Option<Instant> = None;

    loop {
        if foreground.is_empty() && background.is_empty() {
            match rx.recv() {
                Ok(req) => enqueue_request(req, &mut foreground, &mut background),
                Err(_) => break,
            }
        }
        while let Ok(req) = rx.try_recv() {
            enqueue_request(req, &mut foreground, &mut background);
        }

        let req = match foreground.pop_front().or_else(|| background.pop_front()) {
            Some(req) => req,
            None => continue,
        };
        let is_transfer_io = matches!(
            req,
            WpdRequest::PullFile { background: false, .. } | WpdRequest::DeleteFile { .. }
        );

        let transfers_busy = last_transfer_io.is_some_and(|t| t.elapsed() < BACKGROUND_PULL_QUIET);
        if transfers_busy {
            if let WpdRequest::PullFile {
                background: true,
                reply,
                ..
            } = req
            {
                let _ = reply.send(Err(
                    "Skipped MTP thumbnail pull while uploads are using the phone".to_string(),
                ));
                continue;
            }
        }

        handle_request(req, &com_guard);
        if is_transfer_io {
            last_transfer_io = Some(Instant::now());
        }
    }
}

fn enqueue_request(
    req: WpdRequest,
    foreground: &mut VecDeque<WpdRequest>,
    background: &mut VecDeque<WpdRequest>,
) {
    if is_background_request(&req) {
        background.push_back(req);
    } else {
        foreground.push_back(req);
    }
}

fn handle_request(req: WpdRequest, com_guard: &Result<ComApartmentGuard, String>) {
    if let Err(ref init_err) = com_guard {
        match req {
            WpdRequest::ListDevices { reply } => {
                let _ = reply.send(Err(init_err.clone()));
            }
            WpdRequest::ScanMedia { reply, .. } => {
                let _ = reply.send(Err(init_err.clone()));
            }
            WpdRequest::PullFile { reply, .. } => {
                let _ = reply.send(Err(init_err.clone()));
            }
            WpdRequest::DeleteFile { reply, .. } => {
                let _ = reply.send(Err(init_err.clone()));
            }
            WpdRequest::ExtractThumbnail { reply, .. } => {
                let _ = reply.send(Err(init_err.clone()));
            }
        }
        return;
    }

    match req {
        WpdRequest::ListDevices { reply } => {
            let _ = reply.send(sta_list_devices());
        }
        WpdRequest::ScanMedia {
            pnp_id,
            serial,
            batch_tx,
            reply,
        } => {
            let res = sta_scan_media(&pnp_id, &serial, |batch, count, folder| {
                let _ = batch_tx.send((batch, count, folder.to_string()));
            });
            let _ = reply.send(res);
        }
        WpdRequest::PullFile {
            pnp_id,
            object_id,
            dest_path,
            reply,
            ..
        } => {
            let _ = reply.send(sta_pull_file(&pnp_id, &object_id, &dest_path));
        }
        WpdRequest::DeleteFile {
            pnp_id,
            object_id,
            reply,
        } => {
            let _ = reply.send(sta_delete_file(&pnp_id, &object_id));
        }
        WpdRequest::ExtractThumbnail {
            pnp_id,
            object_id,
            reply,
        } => {
            let _ = reply.send(sta_extract_thumbnail(&pnp_id, &object_id));
        }
    }
}

fn query_manager_string<F>(mut fetch: F) -> Option<String>
where
    F: FnMut(PWSTR, *mut u32) -> windows::core::Result<()>,
{
    let mut len: u32 = 0;
    if fetch(PWSTR::null(), &mut len).is_err() || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if fetch(PWSTR(buf.as_mut_ptr()), &mut len).is_err() {
        return None;
    }
    let actual = len.min(buf.len() as u32) as usize;
    let s = String::from_utf16_lossy(&buf[..actual]);
    let trimmed = s.trim_end_matches('\0').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn get_string_prop(
    values: &IPortableDeviceValues,
    key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Option<String> {
    // SAFETY: `values` and `key` are valid on the STA thread; returned `PWSTR` is wrapped in `CoTaskPwstr`.
    let raw = unsafe { values.GetStringValue(key) }.ok()?;
    CoTaskPwstr(raw).into_string_lossy()
}

fn get_u64_prop(
    values: &IPortableDeviceValues,
    key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Option<u64> {
    // SAFETY: Valid COM pointer on STA thread.
    if let Ok(v) = unsafe { values.GetUnsignedLargeIntegerValue(key) } {
        return Some(v);
    }
    if let Ok(v) = unsafe { values.GetUnsignedIntegerValue(key) } {
        return Some(u64::from(v));
    }
    unsafe { values.GetValue(key) }
        .ok()
        .and_then(|pv| u64::try_from(&pv).ok())
}

fn get_u32_prop(
    values: &IPortableDeviceValues,
    key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Option<u32> {
    // SAFETY: Valid COM pointer on STA thread.
    if let Ok(v) = unsafe { values.GetUnsignedIntegerValue(key) } {
        return Some(v);
    }
    unsafe { values.GetValue(key) }
        .ok()
        .and_then(|pv| u32::try_from(&pv).ok())
}

fn get_guid_prop(
    values: &IPortableDeviceValues,
    key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Option<GUID> {
    // SAFETY: Valid COM pointer on STA thread.
    unsafe { values.GetGuidValue(key) }.ok()
}

fn ole_date_to_epoch(days: f64) -> i64 {
    if !days.is_finite() || days <= 0.0 {
        return 0;
    }
    // 1970-01-01 corresponds to OLE Automation date 25569.0.
    ((days - 25569.0) * 86_400.0).round() as i64
}

fn filetime_to_epoch(low: u32, high: u32) -> i64 {
    let ticks = (u64::from(high) << 32) | u64::from(low);
    let secs = (ticks / 10_000_000) as i64;
    secs.saturating_sub(11_644_473_600)
}

fn parse_wpd_date_string(raw: &str) -> Option<i64> {
    let clean = raw.trim();
    for fmt in [
        "%Y/%m/%d:%H:%M:%S%.f",
        "%Y/%m/%d:%H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(clean, fmt) {
            return Some(dt.and_utc().timestamp());
        }
    }
    chrono::DateTime::parse_from_rfc3339(clean)
        .ok()
        .map(|dt| dt.timestamp())
}

fn propvariant_to_epoch(pv: &PROPVARIANT) -> i64 {
    // SAFETY: Inspects active `vt` discriminant before reading matching union variant.
    unsafe {
        let inner = &pv.as_raw().Anonymous.Anonymous;
        if inner.vt == VT_DATE.0 {
            ole_date_to_epoch(inner.Anonymous.date)
        } else if inner.vt == VT_FILETIME.0 {
            let ft = inner.Anonymous.filetime;
            filetime_to_epoch(ft.dwLowDateTime, ft.dwHighDateTime)
        } else if inner.vt == VT_LPWSTR.0 || inner.vt == VT_BSTR.0 {
            BSTR::try_from(pv)
                .ok()
                .and_then(|b| parse_wpd_date_string(&b.to_string()))
                .unwrap_or(0)
        } else {
            0
        }
    }
}

fn get_date_prop(
    values: &IPortableDeviceValues,
    key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Option<i64> {
    // SAFETY: Valid COM pointer on STA thread; returned `PROPVARIANT` owns/clears via `Drop`.
    let pv = unsafe { values.GetValue(key) }.ok()?;
    let epoch = propvariant_to_epoch(&pv);
    if epoch > 0 {
        Some(epoch)
    } else {
        None
    }
}

/// Extracts a hardware USB serial number from a Windows PnP device ID such as `\\?\usb#vid_18d1&pid_4ee1#3A141FDH200123#{...}`.
fn extract_serial_from_pnp_id(pnp_id: &str) -> Option<String> {
    let body = pnp_id.strip_prefix("\\\\?\\").unwrap_or(pnp_id);
    let mut segments = body.split('#');
    let bus = segments.next()?;
    let _hw_id = segments.next()?;
    let instance_id = segments.next()?.trim();

    if !bus.eq_ignore_ascii_case("usb") || instance_id.is_empty() || instance_id.contains('&') {
        return None;
    }
    Some(instance_id.to_string())
}

fn create_key_collection(
    keys: &[windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY],
) -> Result<IPortableDeviceKeyCollection, String> {
    // SAFETY: COM STA is initialized on this thread.
    let col: IPortableDeviceKeyCollection =
        unsafe { CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(PortableDeviceKeyCollection) failed: {e}"))?;
    for key in keys {
        // SAFETY: `key` points to a valid `PROPERTYKEY` for the call duration.
        unsafe { col.Add(key) }
            .map_err(|e| format!("IPortableDeviceKeyCollection::Add failed: {e}"))?;
    }
    Ok(col)
}

fn enum_child_object_ids(
    content: &IPortableDeviceContent,
    parent_id: &str,
) -> Result<Vec<String>, String> {
    let parent_wide = to_wide(parent_id);
    // SAFETY: `parent_wide` is NUL-terminated UTF-16 and `content` is valid on this STA thread.
    let enumerator = unsafe { content.EnumObjects(0, PCWSTR(parent_wide.as_ptr()), None) }
        .map_err(|e| format!("IPortableDeviceContent::EnumObjects({parent_id}) failed: {e}"))?;

    let mut ids = Vec::new();
    let mut batch = [PWSTR::null(); WPD_ENUM_BATCH_SIZE];

    loop {
        batch.fill(PWSTR::null());
        let mut fetched: u32 = 0;
        // SAFETY: `batch` has capacity `WPD_ENUM_BATCH_SIZE` and `fetched` is a valid stack pointer.
        let hr = unsafe { enumerator.Next(&mut batch, &mut fetched) };
        if hr.is_err() {
            for item in &mut batch {
                if !item.is_null() {
                    let _ = CoTaskPwstr(std::mem::replace(item, PWSTR::null()));
                }
            }
            return Err(format!(
                "IEnumPortableDeviceObjectIDs::Next({parent_id}) failed: {hr:?}"
            ));
        }

        let count = (fetched as usize).min(batch.len());
        for item in batch.iter_mut().take(count) {
            let guard = CoTaskPwstr(std::mem::replace(item, PWSTR::null()));
            if let Some(id) = guard.into_string_lossy() {
                ids.push(id);
            }
        }

        if count == 0 || count < WPD_ENUM_BATCH_SIZE {
            break;
        }
    }

    Ok(ids)
}

fn is_supported_wpd_device_type(device_type: u32) -> bool {
    device_type == WPD_DEVICE_TYPE_PHONE.0 as u32
        || device_type == WPD_DEVICE_TYPE_CAMERA.0 as u32
        || device_type == WPD_DEVICE_TYPE_MEDIA_PLAYER.0 as u32
        || device_type == WPD_DEVICE_TYPE_VIDEO.0 as u32
}

fn is_excluded_wpd_pnp_id(pnp_id: &str) -> bool {
    let lower_pnp = pnp_id.to_ascii_lowercase();
    lower_pnp.contains("wpdbusenum")
        || lower_pnp.contains("usbstor")
        || lower_pnp.contains("storage#volume")
}

fn is_android_or_mtp_wpd_device(pnp_id: &str, dev_type: u32, protocol: &str) -> bool {
    if is_excluded_wpd_pnp_id(pnp_id) {
        return false;
    }

    let lower_pnp = pnp_id.to_ascii_lowercase();
    let upper_proto = protocol.to_ascii_uppercase();
    is_supported_wpd_device_type(dev_type)
        || upper_proto.contains("MTP")
        || upper_proto.contains("PTP")
        || lower_pnp.starts_with("\\\\?\\usb#")
}

fn find_storage_roots(
    content: &IPortableDeviceContent,
    properties: &IPortableDeviceProperties,
) -> Result<Vec<(String, String)>, String> {
    let children = enum_child_object_ids(content, "DEVICE")?;
    let keys = create_key_collection(&[WPD_FUNCTIONAL_OBJECT_CATEGORY, WPD_OBJECT_NAME])?;

    let mut roots = Vec::new();
    for child_id in children {
        let child_wide = to_wide(&child_id);
        let Ok(vals) = (unsafe { properties.GetValues(PCWSTR(child_wide.as_ptr()), &keys) })
        else {
            continue;
        };
        if get_guid_prop(&vals, &WPD_FUNCTIONAL_OBJECT_CATEGORY)
            == Some(WPD_FUNCTIONAL_CATEGORY_STORAGE)
        {
            let name = get_string_prop(&vals, &WPD_OBJECT_NAME).unwrap_or_else(|| child_id.clone());
            roots.push((child_id, name));
        }
    }
    Ok(roots)
}

fn sta_list_devices() -> Result<Vec<DeviceInfo>, String> {
    // SAFETY: COM STA is initialized on this worker thread.
    let manager: IPortableDeviceManager =
        unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(PortableDeviceManager) failed: {e}"))?;

    // SAFETY: Best-effort refresh so newly connected MTP devices appear immediately.
    let _ = unsafe { manager.RefreshDeviceList() };

    let mut count: u32 = 0;
    // SAFETY: Passing null buffer queries required element count.
    unsafe { manager.GetDevices(std::ptr::null_mut(), &mut count) }
        .map_err(|e| format!("IPortableDeviceManager::GetDevices(count) failed: {e}"))?;
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut raw_ids = vec![PWSTR::null(); count as usize];
    // SAFETY: `raw_ids` has length `count`; each returned `PWSTR` is wrapped in `CoTaskPwstr`.
    unsafe { manager.GetDevices(raw_ids.as_mut_ptr(), &mut count) }
        .map_err(|e| format!("IPortableDeviceManager::GetDevices(list) failed: {e}"))?;

    let pnp_ids: Vec<String> = raw_ids
        .into_iter()
        .take(count as usize)
        .filter_map(|pw| CoTaskPwstr(pw).into_string_lossy())
        .collect();

    let device_keys = create_key_collection(&[
        WPD_DEVICE_FRIENDLY_NAME,
        WPD_DEVICE_MODEL,
        WPD_DEVICE_SERIAL_NUMBER,
        WPD_DEVICE_TYPE,
        WPD_DEVICE_PROTOCOL,
    ])?;
    let storage_keys = create_key_collection(&[WPD_FUNCTIONAL_OBJECT_CATEGORY])?;

    let mut devices = Vec::new();
    for pnp_id in pnp_ids {
        if is_excluded_wpd_pnp_id(&pnp_id) {
            continue;
        }

        let pnp_wide = to_wide(&pnp_id);
        let friendly = query_manager_string(|buf, len| unsafe {
            manager.GetDeviceFriendlyName(PCWSTR(pnp_wide.as_ptr()), buf, len)
        });
        let description = query_manager_string(|buf, len| unsafe {
            manager.GetDeviceDescription(PCWSTR(pnp_wide.as_ptr()), buf, len)
        });

        let Ok(open_dev) = OpenWpdDevice::open(&pnp_id) else {
            continue;
        };
        let Ok(content) = open_dev.content() else {
            continue;
        };
        let Ok(props) = (unsafe { content.Properties() }) else {
            continue;
        };

        let dev_vals = unsafe { props.GetValues(WPD_DEVICE_OBJECT_ID, &device_keys) }.ok();
        let dev_type = dev_vals
            .as_ref()
            .and_then(|v| get_u32_prop(v, &WPD_DEVICE_TYPE))
            .unwrap_or(0);
        let protocol = dev_vals
            .as_ref()
            .and_then(|v| get_string_prop(v, &WPD_DEVICE_PROTOCOL))
            .unwrap_or_default();

        if !is_android_or_mtp_wpd_device(&pnp_id, dev_type, &protocol) {
            continue;
        }

        let has_storage = enum_child_object_ids(&content, "DEVICE")
            .unwrap_or_default()
            .into_iter()
            .any(|child_id| {
                let child_wide = to_wide(&child_id);
                unsafe { props.GetValues(PCWSTR(child_wide.as_ptr()), &storage_keys) }
                    .ok()
                    .and_then(|v| get_guid_prop(&v, &WPD_FUNCTIONAL_OBJECT_CATEGORY))
                    == Some(WPD_FUNCTIONAL_CATEGORY_STORAGE)
            });

        let prop_model = dev_vals
            .as_ref()
            .and_then(|v| get_string_prop(v, &WPD_DEVICE_MODEL));
        let prop_friendly = dev_vals
            .as_ref()
            .and_then(|v| get_string_prop(v, &WPD_DEVICE_FRIENDLY_NAME));
        let prop_serial = dev_vals
            .as_ref()
            .and_then(|v| get_string_prop(v, &WPD_DEVICE_SERIAL_NUMBER));

        let serial = prop_serial
            .or_else(|| extract_serial_from_pnp_id(&pnp_id))
            .unwrap_or_else(|| pnp_id.clone());

        let model = prop_model
            .or(friendly)
            .or(prop_friendly)
            .or(description)
            .unwrap_or_else(|| "MTP Device".to_string());

        let message = if has_storage {
            None
        } else {
            Some("Unlock your phone and set USB mode to File Transfer (MTP).".to_string())
        };

        devices.push(DeviceInfo {
            id: format!("mtp:{pnp_id}"),
            serial,
            model,
            transport: TransportMode::Mtp,
            state: DeviceConnectionState::Connected,
            message,
        });
    }

    Ok(devices)
}

fn sta_scan_media<F>(pnp_id: &str, serial: &str, mut on_batch: F) -> Result<Vec<MediaItem>, String>
where
    F: FnMut(Vec<MediaItem>, usize, &str),
{
    let open_dev = OpenWpdDevice::open(pnp_id)?;
    let content = open_dev.content()?;
    let properties = unsafe { content.Properties() }
        .map_err(|e| format!("IPortableDeviceContent::Properties failed: {e}"))?;

    let storage_roots = find_storage_roots(&content, &properties)?;
    let item_keys = create_key_collection(&[
        WPD_OBJECT_CONTENT_TYPE,
        WPD_OBJECT_NAME,
        WPD_OBJECT_ORIGINAL_FILE_NAME,
        WPD_OBJECT_SIZE,
        WPD_OBJECT_DATE_MODIFIED,
        WPD_OBJECT_DATE_CREATED,
        WPD_MEDIA_WIDTH,
        WPD_MEDIA_HEIGHT,
        WPD_MEDIA_DURATION,
    ])?;

    let mut items = Vec::new();
    let mut pending_batch = Vec::with_capacity(WPD_SCAN_BATCH_SIZE);
    for (storage_id, storage_name) in storage_roots {
        let Ok(top_children) = enum_child_object_ids(&content, &storage_id) else {
            continue;
        };

        for child_id in top_children {
            let child_wide = to_wide(&child_id);
            let Ok(vals) = (unsafe { properties.GetValues(PCWSTR(child_wide.as_ptr()), &item_keys) })
            else {
                continue;
            };
            let content_type = get_guid_prop(&vals, &WPD_OBJECT_CONTENT_TYPE);
            if content_type != Some(WPD_CONTENT_TYPE_FOLDER) {
                continue;
            }
            let folder_name = get_string_prop(&vals, &WPD_OBJECT_NAME)
                .or_else(|| get_string_prop(&vals, &WPD_OBJECT_ORIGINAL_FILE_NAME))
                .unwrap_or_default();

            if TARGET_MEDIA_FOLDERS
                .iter()
                .any(|target| folder_name.eq_ignore_ascii_case(target))
            {
                let logical_path = format!("{storage_name}/{folder_name}");
                on_batch(Vec::new(), items.len(), &folder_name);
                traverse_wpd_folder(
                    &content,
                    &properties,
                    &item_keys,
                    &child_id,
                    &folder_name,
                    &logical_path,
                    serial,
                    &mut items,
                    &mut pending_batch,
                    &mut on_batch,
                );
                if !pending_batch.is_empty() {
                    on_batch(std::mem::take(&mut pending_batch), items.len(), &folder_name);
                }
            }
        }
    }

    if !pending_batch.is_empty() {
        on_batch(std::mem::take(&mut pending_batch), items.len(), "Complete");
    }

    items.sort_by(|a, b| {
        b.modified_epoch
            .cmp(&a.modified_epoch)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    on_batch(Vec::new(), items.len(), "Complete");
    Ok(items)
}

#[allow(clippy::too_many_arguments)]
fn traverse_wpd_folder<F>(
    content: &IPortableDeviceContent,
    properties: &IPortableDeviceProperties,
    item_keys: &IPortableDeviceKeyCollection,
    folder_id: &str,
    folder_name: &str,
    logical_dir: &str,
    serial: &str,
    items: &mut Vec<MediaItem>,
    pending_batch: &mut Vec<MediaItem>,
    on_batch: &mut F,
) where
    F: FnMut(Vec<MediaItem>, usize, &str),
{
    if is_excluded_media_path(logical_dir) {
        return;
    }

    // Skip unreadable or virtual subfolders without aborting sibling folders.
    let Ok(child_ids) = enum_child_object_ids(content, folder_id) else {
        return;
    };
    for object_id in child_ids {
        let obj_wide = to_wide(&object_id);
        let Ok(vals) = (unsafe { properties.GetValues(PCWSTR(obj_wide.as_ptr()), item_keys) })
        else {
            continue;
        };

        let content_type = get_guid_prop(&vals, &WPD_OBJECT_CONTENT_TYPE);
        let obj_name = get_string_prop(&vals, &WPD_OBJECT_NAME);
        let orig_name = get_string_prop(&vals, &WPD_OBJECT_ORIGINAL_FILE_NAME);
        let filename = orig_name
            .or(obj_name.clone())
            .unwrap_or_else(|| object_id.clone());

        if content_type == Some(WPD_CONTENT_TYPE_FOLDER) {
            let sub_name = obj_name.unwrap_or_else(|| filename.clone());
            let sub_logical = format!("{logical_dir}/{sub_name}");
            if !is_excluded_media_path(&sub_logical) {
                if !pending_batch.is_empty() {
                    on_batch(std::mem::take(pending_batch), items.len(), folder_name);
                }
                on_batch(Vec::new(), items.len(), &sub_name);
                traverse_wpd_folder(
                    content,
                    properties,
                    item_keys,
                    &object_id,
                    &sub_name,
                    &sub_logical,
                    serial,
                    items,
                    pending_batch,
                    on_batch,
                );
            }
            continue;
        }

        let Some((media_type, mime_type)) = classify_media_extension(&filename) else {
            continue;
        };

        let logical_file = format!("{logical_dir}/{filename}");
        if is_excluded_media_path(&logical_file) {
            continue;
        }

        let size_bytes = get_u64_prop(&vals, &WPD_OBJECT_SIZE).unwrap_or(0);
        // Creation date first; many Android MTP servers leave it empty, so fall back to modified.
        let modified_epoch = get_date_prop(&vals, &WPD_OBJECT_DATE_CREATED)
            .or_else(|| get_date_prop(&vals, &WPD_OBJECT_DATE_MODIFIED))
            .unwrap_or(0);
        let width = get_u32_prop(&vals, &WPD_MEDIA_WIDTH).filter(|&w| w > 0);
        let height = get_u32_prop(&vals, &WPD_MEDIA_HEIGHT).filter(|&h| h > 0);
        let duration_ms = if media_type == MediaType::Video {
            get_u64_prop(&vals, &WPD_MEDIA_DURATION).filter(|&d| d > 0)
        } else {
            None
        };

        let album = if folder_name.trim().is_empty() {
            "Unknown".to_string()
        } else {
            folder_name.to_string()
        };

        let item = MediaItem {
            id: make_media_id(serial, &object_id),
            device_serial: serial.to_string(),
            transport: TransportMode::Mtp,
            device_path: object_id,
            filename,
            album,
            media_type,
            mime_type: mime_type.to_string(),
            size_bytes,
            modified_epoch,
            duration_ms,
            width,
            height,
        };
        items.push(item.clone());
        pending_batch.push(item);

        if pending_batch.len() >= WPD_SCAN_BATCH_SIZE {
            on_batch(std::mem::take(pending_batch), items.len(), folder_name);
        }
    }
}

fn open_wpd_resource_stream(
    pnp_id: &str,
    object_id: &str,
    resource_key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY,
) -> Result<(OpenWpdDevice, IStream), String> {
    let open_dev = OpenWpdDevice::open(pnp_id)?;
    let content = open_dev.content()?;
    // SAFETY: `content` is valid on this STA thread.
    let resources = unsafe { content.Transfer() }
        .map_err(|e| format!("IPortableDeviceContent::Transfer failed: {e}"))?;

    let obj_wide = to_wide(object_id);
    let mut optimal_buf: u32 = 0;
    let mut stream: Option<IStream> = None;

    // SAFETY: `obj_wide` is NUL-terminated UTF-16, pointers are valid stack locations.
    unsafe {
        resources.GetStream(
            PCWSTR(obj_wide.as_ptr()),
            resource_key,
            STGM_READ.0,
            &mut optimal_buf,
            &mut stream,
        )
    }
    .map_err(|e| format!("IPortableDeviceResources::GetStream({object_id}) failed: {e}"))?;

    let stream = stream.ok_or_else(|| {
        format!("IPortableDeviceResources::GetStream({object_id}) returned null stream")
    })?;
    Ok((open_dev, stream))
}

fn sta_pull_file(pnp_id: &str, object_id: &str, dest_path: &Path) -> Result<(), String> {
    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
        }
    }

    let (_dev_guard, stream) = open_wpd_resource_stream(pnp_id, object_id, &WPD_RESOURCE_DEFAULT)?;
    let mut file = std::fs::File::create(dest_path)
        .map_err(|e| format!("failed to create staged file {}: {e}", dest_path.display()))?;

    let mut buf = vec![0u8; WPD_TRANSFER_CHUNK_BYTES];
    let write_res = (|| -> Result<(), String> {
        loop {
            let mut bytes_read: u32 = 0;
            // SAFETY: `buf` is valid writable memory of length `WPD_TRANSFER_CHUNK_BYTES`.
            let hr = unsafe {
                stream.Read(
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    Some(&mut bytes_read),
                )
            };
            if hr.is_err() {
                return Err(format!("WPD stream Read failed for {object_id}: {hr:?}"));
            }
            if bytes_read == 0 {
                break;
            }
            file.write_all(&buf[..bytes_read as usize])
                .map_err(|e| format!("failed writing {}: {e}", dest_path.display()))?;
        }
        file.flush()
            .map_err(|e| format!("failed flushing {}: {e}", dest_path.display()))?;
        Ok(())
    })();

    if write_res.is_err() {
        drop(file);
        let _ = std::fs::remove_file(dest_path);
    }

    write_res
}

fn build_wpd_object_id_collection(
    object_id: &str,
) -> Result<IPortableDevicePropVariantCollection, String> {
    // SAFETY: COM STA is initialized on this worker thread.
    let ids: IPortableDevicePropVariantCollection = unsafe {
        CoCreateInstance(
            &PortableDevicePropVariantCollection,
            None,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|e| format!("CoCreateInstance(PortableDevicePropVariantCollection) failed: {e}"))?;

    let pv = PROPVARIANT::from(object_id);
    // SAFETY: `pv` is a valid owned `PROPVARIANT` for this call, then converted to `VT_LPWSTR`.
    unsafe {
        ids.Add(&pv)
            .map_err(|e| format!("IPortableDevicePropVariantCollection::Add failed: {e}"))?;
        ids.ChangeType(VT_LPWSTR.0).map_err(|e| {
            format!("IPortableDevicePropVariantCollection::ChangeType(VT_LPWSTR) failed: {e}")
        })?;
    }

    Ok(ids)
}

fn sta_delete_file(pnp_id: &str, object_id: &str) -> Result<(), String> {
    if object_id.trim().is_empty() {
        return Err("WPD object ID must not be empty.".to_string());
    }

    // Only open with read+write access inside `sta_delete_file`.
    let open_dev = OpenWpdDevice::open_with_access(pnp_id, GENERIC_READ.0 | GENERIC_WRITE.0)?;
    let content = open_dev.content()?;
    let ids = build_wpd_object_id_collection(object_id)?;

    let mut results: Option<IPortableDevicePropVariantCollection> = None;
    // SAFETY: `ids` is a valid COM collection on this STA thread and `results` is a valid out pointer.
    unsafe {
        content.Delete(
            PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
            &ids,
            &mut results,
        )
    }
    .map_err(|e| format!("IPortableDeviceContent::Delete({object_id}) failed: {e}"))?;

    if let Some(res_col) = results {
        let mut count: u32 = 0;
        if unsafe { res_col.GetCount(&mut count) }.is_ok() {
            for idx in 0..count {
                let mut pv = PROPVARIANT::default();
                if unsafe { res_col.GetAt(idx, &mut pv) }.is_ok() {
                    // SAFETY: Inspects active `vt` discriminant before reading `scode`.
                    unsafe {
                        let inner = &pv.as_raw().Anonymous.Anonymous;
                        if inner.vt == VT_ERROR.0 {
                            let hr = windows::core::HRESULT(inner.Anonymous.scode);
                            if hr.is_err() {
                                return Err(format!(
                                    "IPortableDeviceContent::Delete({object_id}) failed: {hr:?}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn sta_extract_thumbnail(pnp_id: &str, object_id: &str) -> Result<Option<Vec<u8>>, String> {
    let open_dev = OpenWpdDevice::open(pnp_id)?;
    let content = open_dev.content()?;
    let resources = unsafe { content.Transfer() }
        .map_err(|e| format!("IPortableDeviceContent::Transfer failed: {e}"))?;

    let obj_wide = to_wide(object_id);
    let mut optimal_buf: u32 = 0;
    let mut stream: Option<IStream> = None;

    // Missing thumbnail resources on objects are normal; return Ok(None) cleanly.
    if unsafe {
        resources.GetStream(
            PCWSTR(obj_wide.as_ptr()),
            &WPD_RESOURCE_THUMBNAIL,
            STGM_READ.0,
            &mut optimal_buf,
            &mut stream,
        )
    }
    .is_err()
    {
        return Ok(None);
    }

    let Some(stream) = stream else {
        return Ok(None);
    };

    let mut out = Vec::new();
    let mut buf = vec![0u8; WPD_THUMBNAIL_CHUNK_BYTES];
    loop {
        let mut bytes_read: u32 = 0;
        // SAFETY: `buf` is valid writable memory of length `WPD_THUMBNAIL_CHUNK_BYTES`.
        let hr = unsafe {
            stream.Read(
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                Some(&mut bytes_read),
            )
        };
        if hr.is_err() {
            return Ok(None);
        }
        if bytes_read == 0 {
            break;
        }
        if out.len().saturating_add(bytes_read as usize) > WPD_THUMBNAIL_MAX_BYTES {
            return Ok(None);
        }
        out.extend_from_slice(&buf[..bytes_read as usize]);
    }

    if out.is_empty() {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Devices::PortableDevices::WPD_DEVICE_TYPE_GENERIC;

    #[test]
    fn test_thumbnail_requests_queue_behind_transfer_pulls() {
        let pull = |background: bool| WpdRequest::PullFile {
            pnp_id: String::new(),
            object_id: String::new(),
            dest_path: PathBuf::new(),
            background,
            reply: oneshot::channel().0,
        };
        let thumb = WpdRequest::ExtractThumbnail {
            pnp_id: String::new(),
            object_id: String::new(),
            reply: oneshot::channel().0,
        };
        let (mut fg, mut bg) = (VecDeque::new(), VecDeque::new());
        for req in [thumb, pull(true), pull(false)] {
            enqueue_request(req, &mut fg, &mut bg);
        }
        assert_eq!(fg.len(), 1);
        assert!(matches!(fg[0], WpdRequest::PullFile { background: false, .. }));
        assert_eq!(bg.len(), 2);
    }

    #[test]
    fn test_wpd_pnp_serial_and_date_helpers() {
        assert_eq!(
            extract_serial_from_pnp_id(
                "\\\\?\\usb#vid_18d1&pid_4ee1#3A141FDH200123#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
            ),
            Some("3A141FDH200123".to_string())
        );
        assert_eq!(
            extract_serial_from_pnp_id("\\\\?\\usb#vid_18d1&pid_4ee1#6&1a2b3c&0&1#{guid}"),
            None
        );
        assert_eq!(
            extract_serial_from_pnp_id("\\\\?\\wpdbusenumroot#umb#2&37c186b&0&STORAGE"),
            None
        );

        assert_eq!(ole_date_to_epoch(25569.0), 0);
        assert_eq!(ole_date_to_epoch(25570.0), 86_400);
        assert_eq!(filetime_to_epoch(0xD53E_8000, 0x019D_B1DE), 0);
        assert_eq!(
            parse_wpd_date_string("2026/12/18:01:02:03"),
            Some(1_797_555_723)
        );
    }

    #[test]
    fn test_is_android_or_mtp_wpd_device_excludes_storage_volumes() {
        let generic = WPD_DEVICE_TYPE_GENERIC.0 as u32;
        let phone = WPD_DEVICE_TYPE_PHONE.0 as u32;

        // Non-phone Windows WpdFs flash drives and SD card volumes must be rejected.
        assert!(!is_android_or_mtp_wpd_device(
            "\\\\?\\wpdbusenum#umb#2&37c186b&0&STORAGE#VOLUME#_??_USBSTOR#DISK&VEN_SANDISK",
            generic,
            "",
        ));
        assert!(!is_android_or_mtp_wpd_device(
            "\\\\?\\wpdbusenumroot#umb#2&37c186b&0&STORAGE#VOLUME#",
            phone,
            "MTP: 1.00",
        ));
        assert!(!is_android_or_mtp_wpd_device(
            "\\\\?\\usbstor#disk&ven_generic&prod_flash_disk#12345#{6ac27878-a6fa-4155-ba85-f98f491d4f33}",
            generic,
            "",
        ));
        assert!(!is_android_or_mtp_wpd_device(
            "\\\\?\\swd#storage#volume#{guid}",
            generic,
            "",
        ));
        assert!(!is_android_or_mtp_wpd_device(
            "\\\\?\\acpi#pnp0a08#0",
            generic,
            "",
        ));

        // Actual Android MTP / PTP / phone devices must be accepted.
        assert!(is_android_or_mtp_wpd_device(
            "\\\\?\\usb#vid_18d1&pid_4ee1#3A141FDH200123#{6ac27878-a6fa-4155-ba85-f98f491d4f33}",
            generic,
            "",
        ));
        assert!(is_android_or_mtp_wpd_device(
            "\\\\?\\swd#wpd#android-device",
            generic,
            "MTP: 1.00",
        ));
        assert!(is_android_or_mtp_wpd_device(
            "\\\\?\\swd#wpd#camera-device",
            generic,
            "PTP/1.1",
        ));
        assert!(is_android_or_mtp_wpd_device(
            "\\\\?\\swd#wpd#phone-device",
            phone,
            "",
        ));
    }

    #[tokio::test]
    async fn test_wpd_client_sta_worker_initializes_and_lists_devices() {
        let client = WpdClient::new();
        let res = client.list_devices().await;
        assert!(res.is_ok(), "WpdClient::list_devices failed: {res:?}");
    }

    #[test]
    fn test_build_wpd_object_id_collection_populates_vt_lpwstr() {
        let _com = ComApartmentGuard::init_sta().expect("init STA for test");
        let ids = build_wpd_object_id_collection("o12345").expect("build object id collection");
        let mut count: u32 = 0;
        unsafe { ids.GetCount(&mut count) }.expect("GetCount");
        assert_eq!(count, 1);
        let vt = unsafe { ids.GetType() }.expect("GetType");
        assert_eq!(vt, VT_LPWSTR.0);
    }
}
