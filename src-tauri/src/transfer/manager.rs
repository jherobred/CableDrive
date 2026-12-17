use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncRead;
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::drive::client::{find_duplicate_in_folder, verify_uploaded_file, GOOGLE_API_BASE};
use crate::drive::oauth::{
    ensure_valid_access_token, load_client_config, refresh_access_token,
};
use crate::drive::resumable::{ResumableUploader, TransferError, UploadControl};
use crate::models::{
    Destination, MediaItem, PhoneMediaDeletedEvent, TransferProgressEvent, TransferState,
    TransferTask, TransportMode,
};
use crate::storage::db::Database;
use crate::storage::vault::load_tokens;

pub trait MediaSource: Send + Sync {
    fn pull_to_file<'a>(
        &'a self,
        device_serial: &'a str,
        transport: TransportMode,
        device_path: &'a str,
        dest_path: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

    fn open_adb_stream<'a>(
        &'a self,
        device_serial: &'a str,
        device_path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>>;

    fn delete_file<'a>(
        &'a self,
        device_serial: &'a str,
        transport: TransportMode,
        device_path: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

pub const STAGING_SAFETY_MARGIN_BYTES: u64 = 1024 * 1024 * 1024;
const PROGRESS_THROTTLE_MS: u64 = 250;
const CTRL_RUN: u8 = 0;
const CTRL_PAUSE: u8 = 1;
const CTRL_CANCEL: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagingDecision {
    StageToDisk,
    StreamAdbDirect,
    FailMtpLowSpace(String),
}

pub fn decide_staging_strategy(
    transport: TransportMode,
    file_size: u64,
    free_bytes: u64,
) -> StagingDecision {
    if free_bytes >= file_size.saturating_add(STAGING_SAFETY_MARGIN_BYTES) {
        StagingDecision::StageToDisk
    } else if transport == TransportMode::Adb {
        StagingDecision::StreamAdbDirect
    } else {
        StagingDecision::FailMtpLowSpace(
            "Not enough free space in staging folder. Change the staging folder in Settings or switch to ADB Fast Mode.".to_string(),
        )
    }
}

pub fn available_disk_bytes(path: &Path) -> Result<u64, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let fallback_cwd;
    let target = match path
        .ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.exists())
    {
        Some(existing) => existing,
        None => {
            fallback_cwd = std::env::current_dir().map_err(|e| {
                format!(
                    "failed to resolve existing directory for {}: {e}",
                    path.display()
                )
            })?;
            fallback_cwd.as_path()
        }
    };

    let mut wide: Vec<u16> = target.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut free_bytes_available: u64 = 0;
    // SAFETY: `wide` is a valid null-terminated UTF-16 path and `free_bytes_available`
    // is a valid aligned stack `u64` pointer for the call duration.
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free_bytes_available),
            None,
            None,
        )
    }
    .map_err(|e| format!("failed to query disk space for {}: {e}", target.display()))?;

    Ok(free_bytes_available)
}

pub type ProgressCallback = Arc<dyn Fn(TransferProgressEvent) + Send + Sync>;
pub type NotifyCallback = Arc<dyn Fn(String, String) + Send + Sync>;
pub type MediaDeletedCallback = Arc<dyn Fn(PhoneMediaDeletedEvent) + Send + Sync>;
type DiskFreeProvider = Arc<dyn Fn(&Path) -> Result<u64, String> + Send + Sync>;

struct TaskEntry {
    /// Queue position: upload slots are handed out in ticket order.
    ticket: u64,
    ctrl: AtomicU8,
    bulk_handled: AtomicBool,
    finished: AtomicBool,
    ctrl_notify: Notify,
    done_notify: Notify,
}

impl TaskEntry {
    fn new(ticket: u64) -> Self {
        Self {
            ticket,
            ctrl: AtomicU8::new(CTRL_RUN),
            bulk_handled: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            ctrl_notify: Notify::new(),
            done_notify: Notify::new(),
        }
    }

    fn control(&self) -> UploadControl {
        match self.ctrl.load(Ordering::SeqCst) {
            CTRL_PAUSE => UploadControl::Pause,
            CTRL_CANCEL => UploadControl::Cancel,
            _ => UploadControl::Run,
        }
    }

    fn is_bulk_handled(&self) -> bool {
        self.bulk_handled.load(Ordering::SeqCst)
    }

    fn set_control(&self, value: u8) {
        self.ctrl.store(value, Ordering::SeqCst);
        self.ctrl_notify.notify_waiters();
    }

    fn set_bulk_control(&self, value: u8) {
        self.bulk_handled.store(true, Ordering::SeqCst);
        self.ctrl.store(value, Ordering::SeqCst);
        self.ctrl_notify.notify_waiters();
    }

    async fn wait_done(&self) {
        loop {
            if self.finished.load(Ordering::SeqCst) {
                return;
            }
            let notified = self.done_notify.notified();
            if self.finished.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }

    async fn wait_control_stop(&self) {
        loop {
            let notified = self.ctrl_notify.notified();
            if self.ctrl.load(Ordering::SeqCst) != CTRL_RUN {
                return;
            }
            notified.await;
        }
    }
}

struct TaskEntryGuard {
    manager: Arc<TransferManager>,
    task_id: String,
    entry: Arc<TaskEntry>,
}

impl Drop for TaskEntryGuard {
    fn drop(&mut self) {
        self.manager.leave_queue(self.entry.ticket);
        self.entry.finished.store(true, Ordering::SeqCst);
        if let Ok(mut map) = self.manager.controls.lock() {
            if let Some(current) = map.get(&self.task_id) {
                if Arc::ptr_eq(current, &self.entry) {
                    map.remove(&self.task_id);
                }
            }
        }
        self.entry.done_notify.notify_waiters();
    }
}

/// FIFO upload slots. Tokio's semaphore serves waiters in first-poll order, which is
/// random across 1000+ spawned tasks, so slots are handed out by ticket instead.
#[derive(Default)]
struct UploadQueue {
    next_ticket: u64,
    waiting: BTreeSet<u64>,
    running: usize,
}

struct UploadSlot {
    manager: Arc<TransferManager>,
}

impl Drop for UploadSlot {
    fn drop(&mut self) {
        if let Ok(mut q) = self.manager.upload_queue.lock() {
            q.running = q.running.saturating_sub(1);
        }
        self.manager.upload_queue_notify.notify_waiters();
    }
}

struct SpeedTracker {
    samples: VecDeque<(Instant, u64)>,
    last_emit: Option<Instant>,
}

impl SpeedTracker {
    fn new(initial_bytes: u64) -> Self {
        let mut samples = VecDeque::with_capacity(16);
        samples.push_back((Instant::now(), initial_bytes));
        Self {
            samples,
            last_emit: None,
        }
    }

    fn record(&mut self, bytes: u64) -> (u64, bool) {
        let now = Instant::now();
        if let Some((_, prev_bytes)) = self.samples.back() {
            if bytes < *prev_bytes {
                self.samples.clear();
            }
        }
        self.samples.push_back((now, bytes));
        while self.samples.len() > 2 {
            let second_age = now.duration_since(self.samples[1].0);
            if second_age >= Duration::from_secs(5) {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        let should_emit = match self.last_emit {
            None => true,
            Some(prev) => now.duration_since(prev) >= Duration::from_millis(PROGRESS_THROTTLE_MS),
        };
        if should_emit {
            self.last_emit = Some(now);
        }
        (self.speed_bps(), should_emit)
    }

    fn speed_bps(&self) -> u64 {
        if self.samples.len() < 2 {
            return 0;
        }
        let Some(&(t0, b0)) = self.samples.front() else {
            return 0;
        };
        let Some(&(t1, b1)) = self.samples.back() else {
            return 0;
        };
        if b1 <= b0 {
            return 0;
        }
        let dt = t1.duration_since(t0).as_secs_f64();
        if dt <= 0.001 {
            return 0;
        }
        ((b1 - b0) as f64 / dt).round() as u64
    }
}

pub struct TransferManager {
    db: Arc<Database>,
    tokens_path: PathBuf,
    default_staging_dir: PathBuf,
    media_source: Arc<dyn MediaSource>,
    http: reqwest::Client,
    drive_base_url: String,
    backoff_base_ms: u64,
    disk_free_fn: DiskFreeProvider,
    usb_pull_lock: Arc<AsyncMutex<()>>,
    auth_refresh_lock: AsyncMutex<()>,
    controls: Mutex<HashMap<String, Arc<TaskEntry>>>,
    upload_queue: Mutex<UploadQueue>,
    upload_queue_notify: Notify,
    on_progress: ProgressCallback,
    on_notify: NotifyCallback,
    on_media_deleted: MediaDeletedCallback,
}

impl TransferManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Database>,
        tokens_path: PathBuf,
        default_staging_dir: PathBuf,
        media_source: Arc<dyn MediaSource>,
        http: reqwest::Client,
        on_progress: ProgressCallback,
        on_notify: NotifyCallback,
        on_media_deleted: MediaDeletedCallback,
    ) -> Arc<Self> {
        Self::with_options(
            db,
            tokens_path,
            default_staging_dir,
            media_source,
            http,
            on_progress,
            on_notify,
            on_media_deleted,
            GOOGLE_API_BASE.to_string(),
            2000,
            Arc::new(available_disk_bytes),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_drive_base_url(
        db: Arc<Database>,
        tokens_path: PathBuf,
        default_staging_dir: PathBuf,
        media_source: Arc<dyn MediaSource>,
        http: reqwest::Client,
        on_progress: ProgressCallback,
        on_notify: NotifyCallback,
        drive_base_url: String,
        backoff_base_ms: u64,
    ) -> Arc<Self> {
        Self::with_options(
            db,
            tokens_path,
            default_staging_dir,
            media_source,
            http,
            on_progress,
            on_notify,
            Arc::new(|_| {}),
            drive_base_url,
            backoff_base_ms,
            Arc::new(available_disk_bytes),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_options(
        db: Arc<Database>,
        tokens_path: PathBuf,
        default_staging_dir: PathBuf,
        media_source: Arc<dyn MediaSource>,
        http: reqwest::Client,
        on_progress: ProgressCallback,
        on_notify: NotifyCallback,
        on_media_deleted: MediaDeletedCallback,
        drive_base_url: String,
        backoff_base_ms: u64,
        disk_free_fn: DiskFreeProvider,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            tokens_path,
            default_staging_dir,
            media_source,
            http,
            drive_base_url: drive_base_url.trim_end_matches('/').to_string(),
            backoff_base_ms,
            disk_free_fn,
            usb_pull_lock: Arc::new(AsyncMutex::new(())),
            auth_refresh_lock: AsyncMutex::new(()),
            controls: Mutex::new(HashMap::new()),
            upload_queue: Mutex::new(UploadQueue::default()),
            upload_queue_notify: Notify::new(),
            on_progress,
            on_notify,
            on_media_deleted,
        })
    }

    pub async fn enqueue_batch(
        self: &Arc<Self>,
        items: Vec<MediaItem>,
        destination: &Destination,
        skip_duplicates: bool,
        delete_after_upload: bool,
    ) -> Result<Vec<TransferTask>, String> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let now = chrono::Utc::now().timestamp();
        let dest_name = destination
            .custom_label
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| destination.drive_name.clone());

        // Upload newest media first by the phone's date, whatever order the UI sent.
        let mut items = items;
        items.sort_by(|a, b| b.modified_epoch.cmp(&a.modified_epoch));

        let mut active_keys = self.db.list_active_dedup_keys(&destination.folder_id)?;
        let mut created = Vec::with_capacity(items.len());
        let mut entries = Vec::with_capacity(items.len());

        for item in items {
            let dedup_key = (item.device_serial.clone(), item.device_path.clone());
            if !active_keys.insert(dedup_key) {
                continue;
            }
            let task = TransferTask {
                id: uuid::Uuid::new_v4().to_string(),
                device_serial: item.device_serial,
                transport: item.transport,
                device_path: item.device_path,
                filename: item.filename,
                mime_type: item.mime_type,
                total_bytes: item.size_bytes,
                staged_path: None,
                destination_folder_id: destination.folder_id.clone(),
                destination_name: dest_name.clone(),
                session_uri: None,
                bytes_uploaded: 0,
                drive_file_id: None,
                state: TransferState::Queued,
                error_message: None,
                delete_after_upload,
                media_modified_epoch: (item.modified_epoch > 0).then_some(item.modified_epoch),
                created_at: now,
                updated_at: now,
            };
            let entry = self.new_entry();
            entries.push((task.id.clone(), entry));
            created.push(task);
        }

        if created.is_empty() {
            return Ok(Vec::new());
        }

        if let Err(e) = self.db.insert_transfers_batch(&created) {
            for (_, entry) in &entries {
                self.leave_queue(entry.ticket);
            }
            return Err(e);
        }

        {
            let mut map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            for (id, entry) in &entries {
                map.insert(id.clone(), Arc::clone(entry));
            }
        }

        let _ = self.db.touch_destination(&destination.id, now);

        for (task_id, entry) in entries {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                mgr.run_task(task_id, entry, skip_duplicates).await;
            });
        }

        Ok(created)
    }

    pub async fn pause_task(&self, task_id: &str) -> Result<(), String> {
        let task = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;

        if !is_active_state(task.state) {
            return Ok(());
        }

        if task.state == TransferState::Verifying {
            self.wait_for_existing_worker(task_id).await?;
            return Ok(());
        }

        let active_entry = {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            map.get(task_id).cloned()
        };

        if let Some(entry) = active_entry {
            entry.set_control(CTRL_PAUSE);
            self.wait_for_existing_worker(task_id).await?;
        }

        if let Some(current) = self.db.get_transfer(task_id)? {
            if is_pausable_state(current.state) {
                self.db.update_transfer_progress(
                    &current.id,
                    TransferState::Paused,
                    current.bytes_uploaded,
                    current.session_uri.as_deref(),
                    current.staged_path.as_deref(),
                    current.drive_file_id.as_deref(),
                    current.error_message.as_deref(),
                )?;
                self.emit_progress(TransferProgressEvent {
                    task_id: current.id,
                    state: TransferState::Paused,
                    bytes_uploaded: current.bytes_uploaded,
                    total_bytes: current.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: current.error_message,
                    drive_file_id: current.drive_file_id,
                });
            }
        }

        Ok(())
    }

    pub async fn resume_task(self: &Arc<Self>, task_id: &str) -> Result<(), String> {
        let task = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;

        if is_active_state(task.state) {
            return Ok(());
        }
        if task.state != TransferState::Paused {
            return Err(format!(
                "Cannot resume transfer in state {:?}",
                task.state
            ));
        }

        self.wait_for_existing_worker(task_id).await?;

        let refreshed = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;
        if refreshed.state != TransferState::Paused {
            return Ok(());
        }

        self.spawn_requeued_task(&refreshed, false)
    }

    pub async fn retry_task(self: &Arc<Self>, task_id: &str) -> Result<(), String> {
        let task = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;

        if task.state != TransferState::Failed && task.state != TransferState::Paused {
            return Err(format!(
                "Cannot retry transfer in state {:?}",
                task.state
            ));
        }

        self.wait_for_existing_worker(task_id).await?;

        let refreshed = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;
        if refreshed.state != TransferState::Failed && refreshed.state != TransferState::Paused {
            return Ok(());
        }

        let skip_dups = self
            .db
            .load_settings()
            .map(|s| s.skip_duplicates)
            .unwrap_or(false);
        self.spawn_requeued_task(&refreshed, skip_dups)
    }

    pub async fn cancel_task(&self, task_id: &str) -> Result<(), String> {
        let task = self
            .db
            .get_transfer(task_id)?
            .ok_or_else(|| format!("Transfer task not found: {task_id}"))?;

        if matches!(
            task.state,
            TransferState::Completed | TransferState::Skipped
        ) {
            return Ok(());
        }

        {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            if let Some(entry) = map.get(task_id) {
                entry.set_control(CTRL_CANCEL);
            }
        }

        self.wait_for_existing_worker(task_id).await?;

        if let Some(current) = self.db.get_transfer(task_id)? {
            if matches!(
                current.state,
                TransferState::Completed | TransferState::Skipped
            ) {
                return Ok(());
            }
            remove_staged_file(current.staged_path.as_deref());
            if current.state != TransferState::Cancelled || current.staged_path.is_some() {
                self.db.update_transfer_progress(
                    &current.id,
                    TransferState::Cancelled,
                    current.bytes_uploaded,
                    None,
                    None,
                    None,
                    None,
                )?;
                self.emit_progress(TransferProgressEvent {
                    task_id: current.id,
                    state: TransferState::Cancelled,
                    bytes_uploaded: current.bytes_uploaded,
                    total_bytes: current.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: None,
                    drive_file_id: None,
                });
            }
        }

        Ok(())
    }

    pub async fn pause_all(&self) -> Result<(), String> {
        let active_entries: Vec<Arc<TaskEntry>> = {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            map.values()
                .map(|entry| {
                    entry.set_bulk_control(CTRL_PAUSE);
                    Arc::clone(entry)
                })
                .collect()
        };

        for entry in active_entries {
            entry.wait_done().await;
        }

        self.db.bulk_pause_transfers()?;
        Ok(())
    }

    pub async fn cancel_all(&self) -> Result<usize, String> {
        let active_entries: Vec<Arc<TaskEntry>> = {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            map.values()
                .map(|entry| {
                    entry.set_bulk_control(CTRL_CANCEL);
                    Arc::clone(entry)
                })
                .collect()
        };

        for entry in active_entries {
            entry.wait_done().await;
        }

        let (cancelled_count, staged_paths) = self.db.bulk_cancel_transfers()?;
        for staged in staged_paths {
            remove_staged_file(Some(&staged));
        }
        Ok(cancelled_count)
    }

    pub async fn resume_all(self: &Arc<Self>) -> Result<(), String> {
        let existing_entries: Vec<Arc<TaskEntry>> = {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            map.values()
                .filter(|e| e.control() != UploadControl::Run)
                .map(Arc::clone)
                .collect()
        };
        for entry in existing_entries {
            entry.wait_done().await;
        }

        let tasks = self.db.bulk_requeue_by_state(TransferState::Paused)?;
        if tasks.is_empty() {
            return Ok(());
        }

        let mut spawned = Vec::with_capacity(tasks.len());
        {
            let mut map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            for task in tasks {
                let entry = self.new_entry();
                map.insert(task.id.clone(), Arc::clone(&entry));
                spawned.push((task.id, entry));
            }
        }

        for (task_id, entry) in spawned {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                mgr.run_task(task_id, entry, false).await;
            });
        }
        Ok(())
    }

    pub async fn retry_all_failed(self: &Arc<Self>) -> Result<usize, String> {
        let tasks = self.db.bulk_requeue_by_state(TransferState::Failed)?;
        let count = tasks.len();
        if count == 0 {
            return Ok(0);
        }

        let skip_dups = self
            .db
            .load_settings()
            .map(|s| s.skip_duplicates)
            .unwrap_or(false);

        let mut spawned = Vec::with_capacity(count);
        {
            let mut map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            for task in tasks {
                let entry = self.new_entry();
                map.insert(task.id.clone(), Arc::clone(&entry));
                spawned.push((task.id, entry));
            }
        }

        for (task_id, entry) in spawned {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                mgr.run_task(task_id, entry, skip_dups).await;
            });
        }
        Ok(count)
    }

    pub fn active_count(&self) -> usize {
        if let Ok(count) = self.db.count_active_transfers() {
            return count;
        }
        self.controls.lock().map(|m| m.len()).unwrap_or(0)
    }

    async fn wait_for_existing_worker(&self, task_id: &str) -> Result<(), String> {
        loop {
            let existing = {
                let map = self
                    .controls
                    .lock()
                    .map_err(|e| format!("controls lock poisoned: {e}"))?;
                map.get(task_id).cloned()
            };
            match existing {
                Some(entry) if !entry.finished.load(Ordering::SeqCst) => {
                    let notified = entry.done_notify.notified();
                    if !entry.finished.load(Ordering::SeqCst) {
                        notified.await;
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn spawn_requeued_task(
        self: &Arc<Self>,
        task: &TransferTask,
        skip_duplicates: bool,
    ) -> Result<(), String> {
        let entry = self.new_entry();
        {
            let mut map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            map.insert(task.id.clone(), Arc::clone(&entry));
        }

        self.db.update_transfer_progress(
            &task.id,
            TransferState::Queued,
            task.bytes_uploaded,
            task.session_uri.as_deref(),
            task.staged_path.as_deref(),
            None,
            None,
        )
        .inspect_err(|_| self.leave_queue(entry.ticket))?;
        self.emit_progress(TransferProgressEvent {
            task_id: task.id.clone(),
            state: TransferState::Queued,
            bytes_uploaded: task.bytes_uploaded,
            total_bytes: task.total_bytes,
            speed_bps: 0,
            eta_seconds: None,
            error_message: None,
            drive_file_id: None,
        });

        let mgr = Arc::clone(self);
        let task_id = task.id.clone();
        tokio::spawn(async move {
            mgr.run_task(task_id, entry, skip_duplicates).await;
        });

        Ok(())
    }

    fn new_entry(&self) -> Arc<TaskEntry> {
        let mut q = self.upload_queue.lock().expect("upload queue mutex poisoned");
        let ticket = q.next_ticket;
        q.next_ticket += 1;
        q.waiting.insert(ticket);
        Arc::new(TaskEntry::new(ticket))
    }

    fn leave_queue(&self, ticket: u64) {
        let removed = self
            .upload_queue
            .lock()
            .map(|mut q| q.waiting.remove(&ticket))
            .unwrap_or(false);
        if removed {
            self.upload_queue_notify.notify_waiters();
        }
    }

    fn try_take_slot(&self, ticket: u64) -> bool {
        let is_head = self
            .upload_queue
            .lock()
            .map(|q| q.waiting.first() == Some(&ticket))
            .unwrap_or(false);
        if !is_head {
            return false;
        }
        let max = self
            .db
            .load_settings()
            .map(|s| s.max_concurrency.clamp(1, 3))
            .unwrap_or(2) as usize;
        let mut q = self.upload_queue.lock().expect("upload queue mutex poisoned");
        if q.waiting.first() != Some(&ticket) || q.running >= max {
            return false;
        }
        q.waiting.remove(&ticket);
        q.running += 1;
        true
    }

    /// Waits until this task is first in line and a slot is free. `None` if paused/cancelled first.
    async fn take_upload_slot(self: &Arc<Self>, entry: &TaskEntry) -> Option<UploadSlot> {
        loop {
            let notified = self.upload_queue_notify.notified();
            if self.try_take_slot(entry.ticket) {
                // The next ticket may also fit in a free slot.
                self.upload_queue_notify.notify_waiters();
                return Some(UploadSlot {
                    manager: Arc::clone(self),
                });
            }
            tokio::select! {
                biased;
                _ = entry.wait_control_stop() => return None,
                _ = notified => {}
            }
        }
    }

    async fn run_task(self: Arc<Self>, task_id: String, entry: Arc<TaskEntry>, skip_duplicates: bool) {
        let _guard = TaskEntryGuard {
            manager: Arc::clone(&self),
            task_id: task_id.clone(),
            entry: Arc::clone(&entry),
        };

        if entry.control() != UploadControl::Run {
            if !entry.is_bulk_handled() {
                self.handle_early_control(&task_id, entry.control(), None, None, None);
            }
            return;
        }

        let Some(_slot) = self.take_upload_slot(&entry).await else {
            if !entry.is_bulk_handled() {
                self.handle_early_control(&task_id, entry.control(), None, None, None);
            }
            return;
        };

        if entry.control() != UploadControl::Run {
            if !entry.is_bulk_handled() {
                self.handle_early_control(&task_id, entry.control(), None, None, None);
            }
            return;
        }

        let task = match self.db.get_transfer(&task_id) {
            Ok(Some(t)) => t,
            Ok(None) => return,
            Err(e) => {
                if entry.control() != UploadControl::Run {
                    self.handle_early_control(&task_id, entry.control(), None, None, None);
                } else {
                    self.fail_task_simple(&task_id, "", 0, 0, None, None, e);
                }
                return;
            }
        };

        if matches!(
            task.state,
            TransferState::Completed | TransferState::Skipped | TransferState::Cancelled
        ) {
            return;
        }

        let mut active_bytes_uploaded = task.bytes_uploaded;
        let mut active_session_uri = task.session_uri.clone();
        let mut staged_path_str = task.staged_path.clone();

        let settings = self.db.load_settings().unwrap_or_default();
        let staging_dir = settings
            .staging_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_staging_dir.clone());

        if skip_duplicates && active_session_uri.is_none() {
            let mut dup_token = match self.resolve_access_token(false, None).await {
                Ok(tok) => tok,
                Err(err) => {
                    if entry.control() != UploadControl::Run {
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(active_bytes_uploaded),
                            active_session_uri.as_deref(),
                            staged_path_str.as_deref(),
                        );
                    } else {
                        self.fail_task_simple(
                            &task.id,
                            &task.filename,
                            active_bytes_uploaded,
                            task.total_bytes,
                            active_session_uri.as_deref(),
                            staged_path_str.as_deref(),
                            err,
                        );
                    }
                    return;
                }
            };

            if entry.control() != UploadControl::Run {
                self.handle_early_control(
                    &task.id,
                    entry.control(),
                    Some(active_bytes_uploaded),
                    active_session_uri.as_deref(),
                    staged_path_str.as_deref(),
                );
                return;
            }

            let mut dup_res = find_duplicate_in_folder(
                &self.http,
                &self.drive_base_url,
                &dup_token,
                &task.destination_folder_id,
                &task.filename,
                task.total_bytes,
            )
            .await;

            if let Err(ref err) = dup_res {
                if err.contains("authentication expired") && entry.control() == UploadControl::Run {
                    if let Ok(refreshed) = self.resolve_access_token(true, Some(&dup_token)).await {
                        if refreshed != dup_token {
                            dup_token = refreshed;
                            dup_res = find_duplicate_in_folder(
                                &self.http,
                                &self.drive_base_url,
                                &dup_token,
                                &task.destination_folder_id,
                                &task.filename,
                                task.total_bytes,
                            )
                            .await;
                        }
                    }
                }
            }

            if entry.control() != UploadControl::Run {
                self.handle_early_control(
                    &task.id,
                    entry.control(),
                    Some(active_bytes_uploaded),
                    active_session_uri.as_deref(),
                    staged_path_str.as_deref(),
                );
                return;
            }

            match dup_res {
                Ok(Some(existing_id)) => {
                    remove_staged_file(staged_path_str.as_deref());
                    if task.delete_after_upload {
                        let _ = self.db.update_transfer_progress(
                            &task.id,
                            TransferState::Verifying,
                            task.total_bytes,
                            None,
                            None,
                            Some(&existing_id),
                            None,
                        );
                        self.emit_progress(TransferProgressEvent {
                            task_id: task.id.clone(),
                            state: TransferState::Verifying,
                            bytes_uploaded: task.total_bytes,
                            total_bytes: task.total_bytes,
                            speed_bps: 0,
                            eta_seconds: Some(0),
                            error_message: None,
                            drive_file_id: Some(existing_id.clone()),
                        });
                    }
                    self.complete_with_optional_phone_delete(
                        &task,
                        TransferState::Skipped,
                        existing_id,
                        0,
                        Some(&dup_token),
                    )
                    .await;
                    return;
                }
                Ok(None) => {}
                Err(err) => {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        active_bytes_uploaded,
                        task.total_bytes,
                        active_session_uri.as_deref(),
                        staged_path_str.as_deref(),
                        err,
                    );
                    return;
                }
            }
        }

        if entry.control() != UploadControl::Run {
            self.handle_early_control(
                &task.id,
                entry.control(),
                Some(active_bytes_uploaded),
                active_session_uri.as_deref(),
                staged_path_str.as_deref(),
            );
            return;
        }

        enum UploadSource {
            File(PathBuf),
            Stream(Box<dyn AsyncRead + Unpin + Send>),
        }

        let existing_staged_ready = staged_path_str.as_deref().and_then(|p| {
            let path = Path::new(p);
            std::fs::metadata(path)
                .ok()
                .filter(|m| m.len() == task.total_bytes)
                .map(|_| path.to_path_buf())
        });

        let upload_source = if let Some(ready_path) = existing_staged_ready {
            UploadSource::File(ready_path)
        } else {
            let usb_guard = tokio::select! {
                biased;
                _ = entry.wait_control_stop() => {
                    self.handle_early_control(
                        &task.id,
                        entry.control(),
                        Some(active_bytes_uploaded),
                        active_session_uri.as_deref(),
                        staged_path_str.as_deref(),
                    );
                    return;
                }
                guard = self.usb_pull_lock.lock() => guard,
            };

            if entry.control() != UploadControl::Run {
                drop(usb_guard);
                self.handle_early_control(
                    &task.id,
                    entry.control(),
                    Some(active_bytes_uploaded),
                    active_session_uri.as_deref(),
                    staged_path_str.as_deref(),
                );
                return;
            }

            if let Err(e) = std::fs::create_dir_all(&staging_dir) {
                drop(usb_guard);
                if entry.control() != UploadControl::Run {
                    self.handle_early_control(
                        &task.id,
                        entry.control(),
                        Some(active_bytes_uploaded),
                        active_session_uri.as_deref(),
                        None,
                    );
                } else {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        active_bytes_uploaded,
                        task.total_bytes,
                        active_session_uri.as_deref(),
                        None,
                        format!(
                            "Failed to create staging directory {}: {e}",
                            staging_dir.display()
                        ),
                    );
                }
                return;
            }

            let free_bytes = match (self.disk_free_fn)(&staging_dir) {
                Ok(b) => b,
                Err(e) => {
                    drop(usb_guard);
                    if entry.control() != UploadControl::Run {
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(active_bytes_uploaded),
                            active_session_uri.as_deref(),
                            None,
                        );
                    } else {
                        self.fail_task_simple(
                            &task.id,
                            &task.filename,
                            active_bytes_uploaded,
                            task.total_bytes,
                            active_session_uri.as_deref(),
                            None,
                            e,
                        );
                    }
                    return;
                }
            };

            match decide_staging_strategy(task.transport, task.total_bytes, free_bytes) {
                StagingDecision::FailMtpLowSpace(msg) => {
                    drop(usb_guard);
                    if entry.control() != UploadControl::Run {
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(active_bytes_uploaded),
                            active_session_uri.as_deref(),
                            None,
                        );
                    } else {
                        self.fail_task_simple(
                            &task.id,
                            &task.filename,
                            active_bytes_uploaded,
                            task.total_bytes,
                            active_session_uri.as_deref(),
                            None,
                            msg,
                        );
                    }
                    return;
                }
                StagingDecision::StageToDisk => {
                    let dest_path = staging_dir.join(format!(
                        "{}_{}",
                        task.id,
                        sanitize_staging_filename(&task.filename)
                    ));
                    let dest_str = dest_path.to_string_lossy().into_owned();
                    staged_path_str = Some(dest_str.clone());

                    if entry.control() != UploadControl::Run {
                        drop(usb_guard);
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(active_bytes_uploaded),
                            active_session_uri.as_deref(),
                            None,
                        );
                        return;
                    }

                    let _ = self.db.update_transfer_progress(
                        &task.id,
                        TransferState::Staging,
                        active_bytes_uploaded,
                        active_session_uri.as_deref(),
                        Some(&dest_str),
                        None,
                        None,
                    );
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Staging,
                        bytes_uploaded: active_bytes_uploaded,
                        total_bytes: task.total_bytes,
                        speed_bps: 0,
                        eta_seconds: None,
                        error_message: None,
                        drive_file_id: None,
                    });

                    let pull_result = if task.transport == TransportMode::Adb {
                        tokio::select! {
                            biased;
                            _ = entry.wait_control_stop() => Err("ADB pull interrupted".to_string()),
                            res = self.media_source.pull_to_file(
                                &task.device_serial,
                                task.transport,
                                &task.device_path,
                                &dest_path,
                            ) => res,
                        }
                    } else {
                        self.media_source
                            .pull_to_file(
                                &task.device_serial,
                                task.transport,
                                &task.device_path,
                                &dest_path,
                            )
                            .await
                    };
                    drop(usb_guard);

                    match entry.control() {
                        UploadControl::Cancel => {
                            remove_staged_file(Some(&dest_str));
                            self.handle_early_control(
                                &task.id,
                                UploadControl::Cancel,
                                Some(active_bytes_uploaded),
                                None,
                                None,
                            );
                            return;
                        }
                        UploadControl::Pause => {
                            let kept_path = if pull_result.is_ok() {
                                Some(dest_str.as_str())
                            } else {
                                remove_staged_file(Some(&dest_str));
                                None
                            };
                            self.handle_early_control(
                                &task.id,
                                UploadControl::Pause,
                                Some(active_bytes_uploaded),
                                active_session_uri.as_deref(),
                                kept_path,
                            );
                            return;
                        }
                        UploadControl::Run => {
                            if let Err(err) = pull_result {
                                remove_staged_file(Some(&dest_str));
                                self.fail_task_simple(
                                    &task.id,
                                    &task.filename,
                                    active_bytes_uploaded,
                                    task.total_bytes,
                                    active_session_uri.as_deref(),
                                    None,
                                    err,
                                );
                                return;
                            }
                        }
                    }

                    UploadSource::File(dest_path)
                }
                StagingDecision::StreamAdbDirect => {
                    staged_path_str = None;
                    active_bytes_uploaded = 0;
                    active_session_uri = None;

                    if entry.control() != UploadControl::Run {
                        drop(usb_guard);
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(0),
                            None,
                            None,
                        );
                        return;
                    }

                    let _ = self.db.update_transfer_progress(
                        &task.id,
                        TransferState::Staging,
                        0,
                        None,
                        None,
                        None,
                        None,
                    );
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Staging,
                        bytes_uploaded: 0,
                        total_bytes: task.total_bytes,
                        speed_bps: 0,
                        eta_seconds: None,
                        error_message: None,
                        drive_file_id: None,
                    });

                    let stream_result = self
                        .media_source
                        .open_adb_stream(&task.device_serial, &task.device_path)
                        .await;
                    drop(usb_guard);

                    if entry.control() != UploadControl::Run {
                        self.handle_early_control(
                            &task.id,
                            entry.control(),
                            Some(0),
                            None,
                            None,
                        );
                        return;
                    }

                    match stream_result {
                        Ok(stream) => UploadSource::Stream(stream),
                        Err(err) => {
                            self.fail_task_simple(
                                &task.id,
                                &task.filename,
                                0,
                                task.total_bytes,
                                None,
                                None,
                                err,
                            );
                            return;
                        }
                    }
                }
            }
        };

        if entry.control() != UploadControl::Run {
            self.handle_early_control(
                &task.id,
                entry.control(),
                Some(active_bytes_uploaded),
                active_session_uri.as_deref(),
                staged_path_str.as_deref(),
            );
            return;
        }

        let initial_token = match self.resolve_access_token(false, None).await {
            Ok(tok) => tok,
            Err(err) => {
                if entry.control() != UploadControl::Run {
                    self.handle_early_control(
                        &task.id,
                        entry.control(),
                        Some(active_bytes_uploaded),
                        active_session_uri.as_deref(),
                        staged_path_str.as_deref(),
                    );
                } else {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        active_bytes_uploaded,
                        task.total_bytes,
                        active_session_uri.as_deref(),
                        staged_path_str.as_deref(),
                        err,
                    );
                }
                return;
            }
        };

        if entry.control() != UploadControl::Run {
            self.handle_early_control(
                &task.id,
                entry.control(),
                Some(active_bytes_uploaded),
                active_session_uri.as_deref(),
                staged_path_str.as_deref(),
            );
            return;
        }

        let _ = self.db.update_transfer_progress(
            &task.id,
            TransferState::Uploading,
            active_bytes_uploaded,
            active_session_uri.as_deref(),
            staged_path_str.as_deref(),
            None,
            None,
        );
        self.emit_progress(TransferProgressEvent {
            task_id: task.id.clone(),
            state: TransferState::Uploading,
            bytes_uploaded: active_bytes_uploaded,
            total_bytes: task.total_bytes,
            speed_bps: 0,
            eta_seconds: None,
            error_message: None,
            drive_file_id: None,
        });

        let uploader = ResumableUploader::with_base_url(
            self.http.clone(),
            self.drive_base_url.clone(),
            self.backoff_base_ms,
        )
        .with_modified_epoch(task.media_modified_epoch);

        let current_session = Mutex::new(active_session_uri);
        let current_bytes = Mutex::new(active_bytes_uploaded);
        let speed_tracker = Mutex::new(SpeedTracker::new(active_bytes_uploaded));
        let last_token = Arc::new(Mutex::new(initial_token));

        let mgr_tok = Arc::clone(&self);
        let last_tok_cb = Arc::clone(&last_token);
        let token_provider = move |force_refresh: bool| -> Pin<
            Box<dyn Future<Output = Result<String, String>> + Send>,
        > {
            let mgr = Arc::clone(&mgr_tok);
            let tok_ref = Arc::clone(&last_tok_cb);
            Box::pin(async move {
                let prev = if force_refresh {
                    tok_ref.lock().ok().map(|s| s.clone())
                } else {
                    None
                };
                let fresh = mgr.resolve_access_token(force_refresh, prev.as_deref()).await?;
                if let Ok(mut guard) = tok_ref.lock() {
                    *guard = fresh.clone();
                }
                Ok(fresh)
            })
        };

        let on_session = |uri: &str| {
            if let Ok(mut guard) = current_session.lock() {
                *guard = Some(uri.to_string());
            }
            if entry.control() != UploadControl::Run {
                return;
            }
            let bytes = current_bytes.lock().map(|b| *b).unwrap_or(0);
            let _ = self.db.update_transfer_progress(
                &task.id,
                TransferState::Uploading,
                bytes,
                Some(uri),
                staged_path_str.as_deref(),
                None,
                None,
            );
        };

        let on_progress = |bytes: u64| {
            if let Ok(mut guard) = current_bytes.lock() {
                *guard = bytes;
            }
            if entry.control() != UploadControl::Run {
                return;
            }
            let session_ref = current_session.lock().ok().and_then(|s| s.clone());
            let _ = self.db.update_transfer_progress(
                &task.id,
                TransferState::Uploading,
                bytes,
                session_ref.as_deref(),
                staged_path_str.as_deref(),
                None,
                None,
            );

            if let Ok(mut tracker) = speed_tracker.lock() {
                let (speed_bps, should_emit) = tracker.record(bytes);
                if should_emit {
                    let eta_seconds = if bytes >= task.total_bytes {
                        Some(0)
                    } else if speed_bps > 0 {
                        Some((task.total_bytes - bytes) / speed_bps)
                    } else {
                        None
                    };
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Uploading,
                        bytes_uploaded: bytes,
                        total_bytes: task.total_bytes,
                        speed_bps,
                        eta_seconds,
                        error_message: None,
                        drive_file_id: None,
                    });
                }
            }
        };

        let upload_res = match upload_source {
            UploadSource::File(ref staged_file) => {
                let initial_session = current_session.lock().ok().and_then(|s| s.clone());
                uploader
                    .upload_file_resumable_with_auth(
                        &task.destination_folder_id,
                        &task.filename,
                        &task.mime_type,
                        staged_file,
                        task.total_bytes,
                        initial_session,
                        token_provider,
                        || entry.control(),
                        on_session,
                        on_progress,
                    )
                    .await
            }
            UploadSource::Stream(reader) => {
                uploader
                    .upload_stream_resumable_with_auth(
                        &task.destination_folder_id,
                        &task.filename,
                        &task.mime_type,
                        reader,
                        task.total_bytes,
                        token_provider,
                        || entry.control(),
                        on_session,
                        on_progress,
                    )
                    .await
            }
        };

        let final_bytes = current_bytes.lock().map(|b| *b).unwrap_or(active_bytes_uploaded);
        let final_session = current_session.lock().ok().and_then(|s| s.clone());
        let final_speed = speed_tracker.lock().map(|t| t.speed_bps()).unwrap_or(0);

        match upload_res {
            Ok(drive_file_id) => {
                if entry.control() == UploadControl::Cancel {
                    remove_staged_file(staged_path_str.as_deref());
                    let _ = self.db.update_transfer_progress(
                        &task.id,
                        TransferState::Cancelled,
                        final_bytes,
                        None,
                        None,
                        None,
                        None,
                    );
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Cancelled,
                        bytes_uploaded: final_bytes,
                        total_bytes: task.total_bytes,
                        speed_bps: 0,
                        eta_seconds: None,
                        error_message: None,
                        drive_file_id: None,
                    });
                    return;
                }

                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Verifying,
                    task.total_bytes,
                    final_session.as_deref(),
                    staged_path_str.as_deref(),
                    Some(&drive_file_id),
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id.clone(),
                    state: TransferState::Verifying,
                    bytes_uploaded: task.total_bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: final_speed,
                    eta_seconds: Some(0),
                    error_message: None,
                    drive_file_id: Some(drive_file_id.clone()),
                });

                remove_staged_file(staged_path_str.as_deref());

                let latest_token = last_token.lock().ok().map(|t| t.clone());
                self.complete_with_optional_phone_delete(
                    &task,
                    TransferState::Completed,
                    drive_file_id,
                    final_speed,
                    latest_token.as_deref(),
                )
                .await;

                let remaining_active = self.remaining_controls_excluding(&task.id);
                if remaining_active == 0 {
                    (self.on_notify)(
                        "Uploads complete".to_string(),
                        format!("Finished uploading {} to Google Drive.", task.filename),
                    );
                }
            }
            Err(TransferError::Paused) => {
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Paused,
                    final_bytes,
                    final_session.as_deref(),
                    staged_path_str.as_deref(),
                    None,
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id.clone(),
                    state: TransferState::Paused,
                    bytes_uploaded: final_bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: None,
                    drive_file_id: None,
                });
            }
            Err(TransferError::Cancelled) => {
                remove_staged_file(staged_path_str.as_deref());
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Cancelled,
                    final_bytes,
                    None,
                    None,
                    None,
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id.clone(),
                    state: TransferState::Cancelled,
                    bytes_uploaded: final_bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: None,
                    drive_file_id: None,
                });
            }
            Err(TransferError::Failed(msg)) => {
                match entry.control() {
                    UploadControl::Cancel => {
                        remove_staged_file(staged_path_str.as_deref());
                        let _ = self.db.update_transfer_progress(
                            &task.id,
                            TransferState::Cancelled,
                            final_bytes,
                            None,
                            None,
                            None,
                            None,
                        );
                        self.emit_progress(TransferProgressEvent {
                            task_id: task.id.clone(),
                            state: TransferState::Cancelled,
                            bytes_uploaded: final_bytes,
                            total_bytes: task.total_bytes,
                            speed_bps: 0,
                            eta_seconds: None,
                            error_message: None,
                            drive_file_id: None,
                        });
                    }
                    UploadControl::Pause => {
                        let _ = self.db.update_transfer_progress(
                            &task.id,
                            TransferState::Paused,
                            final_bytes,
                            final_session.as_deref(),
                            staged_path_str.as_deref(),
                            None,
                            None,
                        );
                        self.emit_progress(TransferProgressEvent {
                            task_id: task.id.clone(),
                            state: TransferState::Paused,
                            bytes_uploaded: final_bytes,
                            total_bytes: task.total_bytes,
                            speed_bps: 0,
                            eta_seconds: None,
                            error_message: None,
                            drive_file_id: None,
                        });
                    }
                    UploadControl::Run => {
                        self.fail_task_simple(
                            &task.id,
                            &task.filename,
                            final_bytes,
                            task.total_bytes,
                            final_session.as_deref(),
                            staged_path_str.as_deref(),
                            msg,
                        );
                    }
                }
            }
        }
    }

    async fn verify_drive_file_with_refresh(
        &self,
        drive_file_id: &str,
        expected_size: u64,
        token_hint: Option<&str>,
    ) -> Result<bool, String> {
        let mut token = match token_hint {
            Some(tok) if !tok.is_empty() => tok.to_string(),
            _ => self.resolve_access_token(false, None).await?,
        };

        match verify_uploaded_file(
            &self.http,
            &self.drive_base_url,
            &token,
            drive_file_id,
            expected_size,
        )
        .await
        {
            Ok(ok) => Ok(ok),
            Err(err) if err.contains("authentication expired") => {
                let refreshed = self.resolve_access_token(true, Some(&token)).await?;
                if refreshed != token {
                    token = refreshed;
                    verify_uploaded_file(
                        &self.http,
                        &self.drive_base_url,
                        &token,
                        drive_file_id,
                        expected_size,
                    )
                    .await
                } else {
                    Err(err)
                }
            }
            Err(err) => Err(err),
        }
    }

    async fn complete_with_optional_phone_delete(
        &self,
        task: &TransferTask,
        final_state: TransferState,
        drive_file_id: String,
        final_speed: u64,
        token_hint: Option<&str>,
    ) {
        let mut info_error: Option<String> = None;

        if task.delete_after_upload {
            match self
                .verify_drive_file_with_refresh(&drive_file_id, task.total_bytes, token_hint)
                .await
            {
                Ok(true) => {
                    match self
                        .media_source
                        .delete_file(&task.device_serial, task.transport, &task.device_path)
                        .await
                    {
                        Ok(()) => {
                            let _ = self.db.update_transfer_progress(
                                &task.id,
                                final_state,
                                task.total_bytes,
                                None,
                                None,
                                Some(&drive_file_id),
                                None,
                            );
                            self.emit_progress(TransferProgressEvent {
                                task_id: task.id.clone(),
                                state: final_state,
                                bytes_uploaded: task.total_bytes,
                                total_bytes: task.total_bytes,
                                speed_bps: final_speed,
                                eta_seconds: Some(0),
                                error_message: None,
                                drive_file_id: Some(drive_file_id),
                            });
                            (self.on_media_deleted)(PhoneMediaDeletedEvent {
                                device_serial: task.device_serial.clone(),
                                device_path: task.device_path.clone(),
                                task_id: task.id.clone(),
                            });
                            return;
                        }
                        Err(del_err) => {
                            info_error = Some(format!(
                                "Uploaded to Drive, but could not remove from phone: {del_err}"
                            ));
                        }
                    }
                }
                Ok(false) => {
                    info_error = Some(
                        "Uploaded to Drive, but Drive verification failed (file missing, trashed, or size mismatch); phone copy was kept."
                            .to_string(),
                    );
                }
                Err(ver_err) => {
                    info_error = Some(format!(
                        "Uploaded to Drive, but could not verify Drive copy before deleting from phone: {ver_err}"
                    ));
                }
            }
        }

        let _ = self.db.update_transfer_progress(
            &task.id,
            final_state,
            task.total_bytes,
            None,
            None,
            Some(&drive_file_id),
            info_error.as_deref(),
        );
        self.emit_progress(TransferProgressEvent {
            task_id: task.id.clone(),
            state: final_state,
            bytes_uploaded: task.total_bytes,
            total_bytes: task.total_bytes,
            speed_bps: final_speed,
            eta_seconds: Some(0),
            error_message: info_error,
            drive_file_id: Some(drive_file_id),
        });
    }

    async fn resolve_access_token(
        &self,
        force_refresh: bool,
        failed_token: Option<&str>,
    ) -> Result<String, String> {
        let _guard = self.auth_refresh_lock.lock().await;
        let config = load_client_config(&self.db)?.ok_or_else(|| {
            "Google OAuth client is not configured. Complete Google Drive sign-in first."
                .to_string()
        })?;
        if force_refresh {
            if let Ok(Some(current)) = load_tokens(&self.tokens_path) {
                let now = chrono::Utc::now().timestamp();
                if current.expires_at > now + 60
                    && failed_token.map_or(false, |stale| current.access_token != stale)
                {
                    return Ok(current.access_token);
                }
            }
            return refresh_access_token(&self.http, &config, &self.tokens_path).await;
        }
        ensure_valid_access_token(&self.http, &config, &self.tokens_path).await
    }

    fn handle_early_control(
        &self,
        task_id: &str,
        control: UploadControl,
        override_bytes: Option<u64>,
        override_session: Option<&str>,
        override_staged: Option<&str>,
    ) {
        let Ok(Some(task)) = self.db.get_transfer(task_id) else {
            return;
        };
        let bytes = override_bytes.unwrap_or(task.bytes_uploaded);
        match control {
            UploadControl::Pause => {
                let session = override_session.or(task.session_uri.as_deref());
                let staged = override_staged.or(task.staged_path.as_deref());
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Paused,
                    bytes,
                    session,
                    staged,
                    task.drive_file_id.as_deref(),
                    task.error_message.as_deref(),
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id,
                    state: TransferState::Paused,
                    bytes_uploaded: bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: task.error_message,
                    drive_file_id: task.drive_file_id,
                });
            }
            UploadControl::Cancel => {
                remove_staged_file(override_staged);
                remove_staged_file(task.staged_path.as_deref());
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Cancelled,
                    bytes,
                    None,
                    None,
                    None,
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id,
                    state: TransferState::Cancelled,
                    bytes_uploaded: bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: None,
                    drive_file_id: None,
                });
            }
            UploadControl::Run => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fail_task_simple(
        &self,
        task_id: &str,
        filename: &str,
        bytes_uploaded: u64,
        total_bytes: u64,
        session_uri: Option<&str>,
        staged_path: Option<&str>,
        error_message: String,
    ) {
        let _ = self.db.update_transfer_progress(
            task_id,
            TransferState::Failed,
            bytes_uploaded,
            session_uri,
            staged_path,
            None,
            Some(&error_message),
        );
        self.emit_progress(TransferProgressEvent {
            task_id: task_id.to_string(),
            state: TransferState::Failed,
            bytes_uploaded,
            total_bytes,
            speed_bps: 0,
            eta_seconds: None,
            error_message: Some(error_message.clone()),
            drive_file_id: None,
        });
        let label = if filename.is_empty() {
            task_id
        } else {
            filename
        };
        (self.on_notify)(
            "Transfer failed".to_string(),
            format!("{label}: {error_message}"),
        );
    }

    fn remaining_controls_excluding(&self, task_id: &str) -> usize {
        self.controls
            .lock()
            .map(|m| m.keys().filter(|k| k.as_str() != task_id).count())
            .unwrap_or(0)
    }

    fn emit_progress(&self, event: TransferProgressEvent) {
        (self.on_progress)(event);
    }
}

fn is_active_state(state: TransferState) -> bool {
    matches!(
        state,
        TransferState::Queued
            | TransferState::Staging
            | TransferState::Uploading
            | TransferState::Verifying
    )
}

fn is_pausable_state(state: TransferState) -> bool {
    matches!(
        state,
        TransferState::Queued | TransferState::Staging | TransferState::Uploading
    )
}

fn remove_staged_file(staged_path: Option<&str>) {
    if let Some(path) = staged_path {
        if !path.is_empty() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn sanitize_staging_filename(filename: &str) -> String {
    let sanitized: String = filename
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = sanitized.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        "upload.bin".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::drive::oauth::{save_client_config, OAuthClientConfig};
    use crate::models::MediaType;
    use crate::storage::vault::{save_tokens, StoredTokens};

    struct MockMediaSource {
        pull_calls: AtomicUsize,
        stream_calls: AtomicUsize,
        delete_calls: AtomicUsize,
        deleted_paths: Mutex<Vec<String>>,
        payload: Vec<u8>,
    }

    impl MockMediaSource {
        fn new(payload: Vec<u8>) -> Self {
            Self {
                pull_calls: AtomicUsize::new(0),
                stream_calls: AtomicUsize::new(0),
                delete_calls: AtomicUsize::new(0),
                deleted_paths: Mutex::new(Vec::new()),
                payload,
            }
        }
    }

    impl MediaSource for MockMediaSource {
        fn pull_to_file<'a>(
            &'a self,
            _device_serial: &'a str,
            _transport: TransportMode,
            _device_path: &'a str,
            dest_path: &'a Path,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            self.pull_calls.fetch_add(1, Ordering::SeqCst);
            let data = self.payload.clone();
            Box::pin(async move {
                tokio::fs::write(dest_path, &data)
                    .await
                    .map_err(|e| format!("mock write failed: {e}"))
            })
        }

        fn open_adb_stream<'a>(
            &'a self,
            _device_serial: &'a str,
            _device_path: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>>
        {
            self.stream_calls.fetch_add(1, Ordering::SeqCst);
            let data = self.payload.clone();
            Box::pin(async move {
                let reader: Box<dyn AsyncRead + Unpin + Send> = Box::new(std::io::Cursor::new(data));
                Ok(reader)
            })
        }

        fn delete_file<'a>(
            &'a self,
            _device_serial: &'a str,
            _transport: TransportMode,
            device_path: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            self.deleted_paths
                .lock()
                .unwrap()
                .push(device_path.to_string());
            Box::pin(async { Ok(()) })
        }
    }

    async fn read_http_req(stream: &mut tokio::net::TcpStream) -> (String, String, String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = stream.read(&mut chunk).await.expect("read req");
            assert!(n > 0);
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let content_length = head
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        let mut body = buf[header_end + 4..].to_vec();
        while body.len() < content_length {
            let n = stream.read(&mut chunk).await.expect("read req body");
            assert!(n > 0);
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(content_length);
        let first_line = head.lines().next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();
        (method, target, head, body)
    }

    fn seed_auth(db: &Database, tokens_path: &Path) {
        save_client_config(
            db,
            &OAuthClientConfig {
                client_id: "123-test.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-test-secret".to_string(),
            },
        )
        .expect("save client config");
        save_tokens(
            tokens_path,
            &StoredTokens {
                access_token: "valid-test-access-token".to_string(),
                refresh_token: "1//test-refresh-token".to_string(),
                expires_at: chrono::Utc::now().timestamp() + 3600,
                account_email: Some("test@example.com".to_string()),
                account_name: Some("Test User".to_string()),
            },
        )
        .expect("save tokens");
    }

    fn make_media_item(filename: &str, transport: TransportMode, size_bytes: u64) -> MediaItem {
        MediaItem {
            id: uuid::Uuid::new_v4().to_string(),
            device_serial: "SER123".to_string(),
            transport,
            device_path: format!("/sdcard/DCIM/Camera/{filename}"),
            filename: filename.to_string(),
            album: "Camera".to_string(),
            media_type: MediaType::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes,
            modified_epoch: 1_760_000_000,
            duration_ms: Some(10_000),
            width: Some(1920),
            height: Some(1080),
        }
    }

    fn make_destination() -> Destination {
        Destination {
            id: "dest-1".to_string(),
            folder_id: "folder-abc".to_string(),
            drive_name: "Camera Roll".to_string(),
            custom_label: None,
            url: "https://drive.google.com/drive/folders/folder-abc".to_string(),
            is_shared_drive: false,
            pinned: false,
            last_used_at: None,
            created_at: 1_760_000_000,
        }
    }

    #[test]
    fn test_mtp_low_disk_fails_fast_without_pulling() {
        let mtp_low = decide_staging_strategy(TransportMode::Mtp, 2_000_000_000, 1_500_000_000);
        assert!(matches!(mtp_low, StagingDecision::FailMtpLowSpace(_)));

        let adb_low = decide_staging_strategy(TransportMode::Adb, 2_000_000_000, 1_500_000_000);
        assert_eq!(adb_low, StagingDecision::StreamAdbDirect);

        let mtp_ok = decide_staging_strategy(TransportMode::Mtp, 2_000_000_000, 3_500_000_000);
        assert_eq!(mtp_ok, StagingDecision::StageToDisk);
    }

    #[test]
    fn test_available_disk_bytes_returns_nonzero_for_temp_dir() {
        let free = available_disk_bytes(&std::env::temp_dir()).expect("query disk free space");
        assert!(free > 0);
    }

    #[tokio::test]
    async fn test_enqueue_batch_queues_newest_media_first() {
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let tmp = std::env::temp_dir();
        let mgr = TransferManager::with_drive_base_url(
            Arc::clone(&db),
            tmp.join("unused-tokens"),
            tmp.join("unused-staging"),
            Arc::new(MockMediaSource::new(vec![])),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            "http://127.0.0.1:9".to_string(),
            10,
        );
        let items: Vec<MediaItem> = [("old.jpg", 100), ("new.jpg", 300), ("mid.jpg", 200)]
            .into_iter()
            .map(|(name, epoch)| {
                let mut item = make_media_item(name, TransportMode::Mtp, 10);
                item.modified_epoch = epoch;
                item
            })
            .collect();
        let created = mgr
            .enqueue_batch(items, &make_destination(), false, false)
            .await
            .expect("enqueue");
        let names: Vec<_> = created.iter().map(|t| t.filename.as_str()).collect();
        assert_eq!(names, ["new.jpg", "mid.jpg", "old.jpg"]);
        assert_eq!(created[0].media_modified_epoch, Some(300));
    }

    #[tokio::test]
    async fn test_upload_slots_are_handed_out_in_queue_order() {
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let tmp = std::env::temp_dir();
        let mgr = TransferManager::with_drive_base_url(
            Arc::clone(&db),
            tmp.join("unused-tokens"),
            tmp.join("unused-staging"),
            Arc::new(MockMediaSource::new(vec![])),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            "http://127.0.0.1:9".to_string(),
            10,
        );
        let max = db.load_settings().unwrap().max_concurrency.clamp(1, 3) as usize;
        assert_eq!(max, 2, "test assumes the default of 2 upload slots");
        let e: Vec<_> = (0..5).map(|_| mgr.new_entry()).collect();

        assert!(!mgr.try_take_slot(e[3].ticket), "later ticket must not jump the line");
        assert!(mgr.try_take_slot(e[0].ticket));
        assert!(mgr.try_take_slot(e[1].ticket));
        assert!(!mgr.try_take_slot(e[2].ticket), "both slots busy");

        drop(UploadSlot { manager: Arc::clone(&mgr) });
        assert!(mgr.try_take_slot(e[2].ticket));

        drop(UploadSlot { manager: Arc::clone(&mgr) });
        mgr.leave_queue(e[3].ticket);
        assert!(mgr.try_take_slot(e[4].ticket), "cancelled ticket must not block the queue");
    }

    #[tokio::test]
    async fn test_transfer_manager_mtp_low_disk_enqueue_never_calls_pull() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-lowdisk-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let media_src = Arc::new(MockMediaSource::new(vec![1, 2, 3, 4]));
        let events = Arc::new(Mutex::new(Vec::<TransferProgressEvent>::new()));
        let events_cb = Arc::clone(&events);
        let notifs = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let notifs_cb = Arc::clone(&notifs);

        let mgr = TransferManager::with_drive_base_url(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            media_src.clone(),
            reqwest::Client::new(),
            Arc::new(move |ev| events_cb.lock().unwrap().push(ev)),
            Arc::new(move |title, body| notifs_cb.lock().unwrap().push((title, body))),
            "http://127.0.0.1:9".to_string(),
            10,
        );

        let huge_item = make_media_item("huge.mp4", TransportMode::Mtp, 500_000_000_000_000);
        let created = mgr
            .enqueue_batch(vec![huge_item], &make_destination(), false, false)
            .await
            .expect("enqueue huge item");
        assert_eq!(created.len(), 1);
        let task_id = created[0].id.clone();

        for _ in 0..50 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let stored = db.get_transfer(&task_id).unwrap().unwrap();
        assert_eq!(stored.state, TransferState::Failed);
        assert!(stored
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("staging folder"));
        assert_eq!(media_src.pull_calls.load(Ordering::SeqCst), 0);
        assert_eq!(media_src.stream_calls.load(Ordering::SeqCst), 0);
        assert_eq!(notifs.lock().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_transfer_manager_skips_duplicate_and_completes_with_cleanup() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-e2e-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let srv_handle = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.expect("accept conn");
                let (method, target, _, _) = read_http_req(&mut stream).await;

                if method == "GET" && target.starts_with("/drive/v3/files") {
                    let body = if target.contains("dup.mp4") {
                        r#"{"files":[{"id":"dup-drive-id","name":"dup.mp4","size":"1024"}]}"#
                    } else {
                        r#"{"files":[]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "POST" && target.starts_with("/upload/drive/v3/files") {
                    let loc = format!("{base_srv}/upload/sess-fresh");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "PUT" && target == "/upload/sess-fresh" {
                    let body = r#"{"id":"new-drive-id"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    panic!("unexpected request: {method} {target}");
                }
                let _ = stream.shutdown().await;
            }
        });

        let payload = vec![42u8; 1024];
        let media_src = Arc::new(MockMediaSource::new(payload));
        let notifs = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let notifs_cb = Arc::clone(&notifs);

        let mgr = TransferManager::with_drive_base_url(
            Arc::clone(&db),
            tokens_path,
            staging_dir.clone(),
            media_src.clone(),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(move |title, body| notifs_cb.lock().unwrap().push((title, body))),
            base_url,
            10,
        );

        let dup_item = make_media_item("dup.mp4", TransportMode::Adb, 1024);
        let fresh_item = make_media_item("fresh.mp4", TransportMode::Adb, 1024);
        let tasks = mgr
            .enqueue_batch(vec![dup_item, fresh_item], &make_destination(), true, false)
            .await
            .expect("enqueue batch");

        srv_handle.await.expect("mock server task");
        for _ in 0..50 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let dup_row = db.get_transfer(&tasks[0].id).unwrap().unwrap();
        assert_eq!(dup_row.state, TransferState::Skipped);
        assert_eq!(dup_row.drive_file_id.as_deref(), Some("dup-drive-id"));

        let fresh_row = db.get_transfer(&tasks[1].id).unwrap().unwrap();
        assert_eq!(fresh_row.state, TransferState::Completed);
        assert_eq!(fresh_row.drive_file_id.as_deref(), Some("new-drive-id"));
        assert_eq!(fresh_row.staged_path, None);

        assert_eq!(media_src.pull_calls.load(Ordering::SeqCst), 1);
        let remaining_files: Vec<_> = std::fs::read_dir(&staging_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(remaining_files.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_transfer_manager_cancel_removes_staged_file() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-cancel-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        std::fs::create_dir_all(&staging_dir).expect("create staging dir");
        let staged_file = staging_dir.join("staged-cancel.mp4");
        std::fs::write(&staged_file, b"partial-data").expect("write staged file");

        let db = Arc::new(Database::open_in_memory().expect("open db"));
        let task = TransferTask {
            id: "cancel-task-1".to_string(),
            device_serial: "SER123".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/Camera/clip.mp4".to_string(),
            filename: "clip.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            total_bytes: 12,
            staged_path: Some(staged_file.to_string_lossy().into_owned()),
            destination_folder_id: "folder-abc".to_string(),
            destination_name: "Camera Roll".to_string(),
            session_uri: Some("https://example.com/upload/123".to_string()),
            bytes_uploaded: 6,
            drive_file_id: None,
            state: TransferState::Paused,
            error_message: None,
            delete_after_upload: false,
            media_modified_epoch: None,
            created_at: 1_760_000_000,
            updated_at: 1_760_000_000,
        };
        db.insert_transfer(&task).expect("insert paused task");

        let mgr = TransferManager::new(
            Arc::clone(&db),
            tmp.join("tokens.dpapi"),
            staging_dir,
            Arc::new(MockMediaSource::new(Vec::new())),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
        );

        mgr.cancel_task("cancel-task-1")
            .await
            .expect("cancel task");

        let updated = db.get_transfer("cancel-task-1").unwrap().unwrap();
        assert_eq!(updated.state, TransferState::Cancelled);
        assert_eq!(updated.staged_path, None);
        assert_eq!(updated.session_uri, None);
        assert!(!staged_file.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_adb_stream_resume_resets_stale_bytes_and_session() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-stream-reset-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let payload = vec![7u8; 1024];
        let task = TransferTask {
            id: "adb-stream-resume-1".to_string(),
            device_serial: "SER123".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/Camera/stream.mp4".to_string(),
            filename: "stream.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            total_bytes: payload.len() as u64,
            staged_path: None,
            destination_folder_id: "folder-abc".to_string(),
            destination_name: "Camera Roll".to_string(),
            session_uri: Some("http://127.0.0.1:9/stale-session".to_string()),
            bytes_uploaded: 512,
            drive_file_id: None,
            state: TransferState::Paused,
            error_message: None,
            delete_after_upload: false,
            media_modified_epoch: None,
            created_at: 1_760_000_000,
            updated_at: 1_760_000_000,
        };
        db.insert_transfer(&task).expect("insert paused adb task");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let srv_handle = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.expect("accept POST");
            let (m1, t1, _, _) = read_http_req(&mut s1).await;
            assert_eq!(m1, "POST");
            assert!(t1.starts_with("/upload/drive/v3/files"));
            let loc = format!("{base_srv}/upload/fresh-stream-sess");
            let r1 = format!(
                "HTTP/1.1 200 OK\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            s1.write_all(r1.as_bytes()).await.unwrap();
            let _ = s1.shutdown().await;

            let (mut s2, _) = listener.accept().await.expect("accept PUT");
            let (m2, t2, h2, b2) = read_http_req(&mut s2).await;
            assert_eq!(m2, "PUT");
            assert_eq!(t2, "/upload/fresh-stream-sess");
            assert!(h2.to_ascii_lowercase().contains("content-range: bytes 0-1023/1024"));
            assert_eq!(b2.len(), 1024);
            let body = r#"{"id":"stream-fresh-ok"}"#;
            let r2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s2.write_all(r2.as_bytes()).await.unwrap();
            let _ = s2.shutdown().await;
        });

        let events = Arc::new(Mutex::new(Vec::<TransferProgressEvent>::new()));
        let events_cb = Arc::clone(&events);
        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            Arc::new(MockMediaSource::new(payload)),
            reqwest::Client::new(),
            Arc::new(move |ev| events_cb.lock().unwrap().push(ev)),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            base_url,
            10,
            // < 1 GiB free triggers StreamAdbDirect
            Arc::new(|_| Ok(500_000_000)),
        );

        mgr.resume_task("adb-stream-resume-1")
            .await
            .expect("resume task");

        srv_handle.await.expect("mock server");
        for _ in 0..50 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let uploading_events: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.state == TransferState::Uploading)
            .cloned()
            .collect();
        assert!(!uploading_events.is_empty());
        assert_eq!(uploading_events[0].bytes_uploaded, 0);

        let final_row = db.get_transfer("adb-stream-resume-1").unwrap().unwrap();
        assert_eq!(final_row.state, TransferState::Completed);
        assert_eq!(final_row.drive_file_id.as_deref(), Some("stream-fresh-ok"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_cancel_during_slow_pull_waits_for_worker_and_prevents_failed_overwrite() {
        struct SlowFailingPullSource {
            started: Arc<Notify>,
            release: Arc<Notify>,
        }

        impl MediaSource for SlowFailingPullSource {
            fn pull_to_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
                dest_path: &'a Path,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                let started = Arc::clone(&self.started);
                let release = Arc::clone(&self.release);
                Box::pin(async move {
                    tokio::fs::write(dest_path, b"partial-pull-bytes")
                        .await
                        .expect("write partial staged file");
                    started.notify_one();
                    release.notified().await;
                    Err("simulated pull error after cancel".to_string())
                })
            }

            fn open_adb_stream<'a>(
                &'a self,
                _device_serial: &'a str,
                _device_path: &'a str,
            ) -> Pin<
                Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>,
            > {
                Box::pin(async { Err("unused".to_string()) })
            }

            fn delete_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-cancel-race-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let src = Arc::new(SlowFailingPullSource {
            started: Arc::clone(&started),
            release: Arc::clone(&release),
        });
        let notifs = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let notifs_cb = Arc::clone(&notifs);

        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir.clone(),
            src,
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(move |title, body| notifs_cb.lock().unwrap().push((title, body))),
            Arc::new(|_| {}),
            "http://127.0.0.1:9".to_string(),
            10,
            Arc::new(|_| Ok(10_000_000_000)),
        );

        let item = make_media_item("slow.mp4", TransportMode::Mtp, 18);
        let tasks = mgr
            .enqueue_batch(vec![item], &make_destination(), false, false)
            .await
            .expect("enqueue slow pull");
        let task_id = tasks[0].id.clone();

        started.notified().await;

        let mgr_cancel = Arc::clone(&mgr);
        let tid_cancel = task_id.clone();
        let cancel_handle = tokio::spawn(async move { mgr_cancel.cancel_task(&tid_cancel).await });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!cancel_handle.is_finished(), "cancel_task must wait for active pull worker");

        release.notify_one();
        cancel_handle.await.unwrap().expect("cancel_task ok");

        let final_row = db.get_transfer(&task_id).unwrap().unwrap();
        assert_eq!(final_row.state, TransferState::Cancelled);
        assert_eq!(final_row.staged_path, None);
        assert_eq!(final_row.error_message, None);
        assert!(notifs.lock().unwrap().is_empty());

        let remaining: Vec<_> = std::fs::read_dir(&staging_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(remaining.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_concurrent_mtp_space_checks_serialize_under_usb_pull_lock() {
        struct SpaceConsumingPullSource {
            free_bytes: Arc<AtomicU64>,
            pull_calls: AtomicUsize,
        }

        impl MediaSource for SpaceConsumingPullSource {
            fn pull_to_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
                _dest_path: &'a Path,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                self.pull_calls.fetch_add(1, Ordering::SeqCst);
                let free = Arc::clone(&self.free_bytes);
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    free.fetch_sub(2_000_000_000, Ordering::SeqCst);
                    Err("pull aborted after consuming space".to_string())
                })
            }

            fn open_adb_stream<'a>(
                &'a self,
                _device_serial: &'a str,
                _device_path: &'a str,
            ) -> Pin<
                Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>,
            > {
                Box::pin(async { Err("unused".to_string()) })
            }

            fn delete_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-mtp-serial-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let free_bytes = Arc::new(AtomicU64::new(3_500_000_000));
        let free_bytes_cb = Arc::clone(&free_bytes);
        let src = Arc::new(SpaceConsumingPullSource {
            free_bytes: Arc::clone(&free_bytes),
            pull_calls: AtomicUsize::new(0),
        });

        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            src.clone(),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            "http://127.0.0.1:9".to_string(),
            10,
            Arc::new(move |_| Ok(free_bytes_cb.load(Ordering::SeqCst))),
        );

        let item1 = make_media_item("vid1.mp4", TransportMode::Mtp, 2_000_000_000);
        let item2 = make_media_item("vid2.mp4", TransportMode::Mtp, 2_000_000_000);
        let tasks = mgr
            .enqueue_batch(vec![item1, item2], &make_destination(), false, false)
            .await
            .expect("enqueue 2 mtp items");

        for _ in 0..50 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        assert_eq!(src.pull_calls.load(Ordering::SeqCst), 1);
        let rows: Vec<_> = tasks
            .iter()
            .map(|t| db.get_transfer(&t.id).unwrap().unwrap())
            .collect();
        assert!(rows.iter().all(|r| r.state == TransferState::Failed));
        assert!(rows
            .iter()
            .any(|r| r.error_message.as_deref().unwrap_or("").contains("staging folder")));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_transfer_manager_rereads_updated_token_after_slow_pull() {
        struct TokenRotatingPullSource {
            tokens_path: PathBuf,
            payload: Vec<u8>,
        }

        impl MediaSource for TokenRotatingPullSource {
            fn pull_to_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
                dest_path: &'a Path,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                let tokens_path = self.tokens_path.clone();
                let data = self.payload.clone();
                Box::pin(async move {
                    tokio::fs::write(dest_path, &data)
                        .await
                        .map_err(|e| format!("write failed: {e}"))?;
                    save_tokens(
                        &tokens_path,
                        &StoredTokens {
                            access_token: "fresh-token-after-pull".to_string(),
                            refresh_token: "1//test-refresh-token".to_string(),
                            expires_at: chrono::Utc::now().timestamp() + 3600,
                            account_email: Some("test@example.com".to_string()),
                            account_name: Some("Test User".to_string()),
                        },
                    )?;
                    Ok(())
                })
            }

            fn open_adb_stream<'a>(
                &'a self,
                _device_serial: &'a str,
                _device_path: &'a str,
            ) -> Pin<
                Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>,
            > {
                Box::pin(async { Err("unused".to_string()) })
            }

            fn delete_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-token-refresh-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let srv_handle = tokio::spawn(async move {
            for i in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let (method, target, head, _) = read_http_req(&mut stream).await;
                let has_fresh_auth = head
                    .to_ascii_lowercase()
                    .contains("authorization: bearer fresh-token-after-pull");
                assert!(
                    has_fresh_auth,
                    "request #{i} ({method} {target}) expected refreshed token, got:\n{head}"
                );
                if method == "POST" {
                    let loc = format!("{base_srv}/upload/sess-tok");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    let body = r#"{"id":"drive-tok-ok"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                }
                let _ = stream.shutdown().await;
            }
        });

        let payload = vec![9u8; 512];
        let src = Arc::new(TokenRotatingPullSource {
            tokens_path: tokens_path.clone(),
            payload: payload.clone(),
        });
        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            src,
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            base_url,
            10,
            Arc::new(|_| Ok(10_000_000_000)),
        );

        let item = make_media_item("after_pull.mp4", TransportMode::Mtp, payload.len() as u64);
        let tasks = mgr
            .enqueue_batch(vec![item], &make_destination(), false, false)
            .await
            .expect("enqueue");

        srv_handle.await.expect("mock server");
        for _ in 0..50 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let row = db.get_transfer(&tasks[0].id).unwrap().unwrap();
        assert_eq!(row.state, TransferState::Completed);
        assert_eq!(row.drive_file_id.as_deref(), Some("drive-tok-ok"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_pause_mid_final_chunk_allows_completion_without_reverting_state() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-pause-final-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let put_started = Arc::new(Notify::new());
        let put_started_srv = Arc::clone(&put_started);
        let release_put = Arc::new(Notify::new());
        let release_put_srv = Arc::clone(&release_put);

        let srv_handle = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.expect("accept POST");
            let (m1, _, _, _) = read_http_req(&mut s1).await;
            assert_eq!(m1, "POST");
            let loc = format!("{base_srv}/upload/sess-final");
            let r1 = format!(
                "HTTP/1.1 200 OK\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            s1.write_all(r1.as_bytes()).await.unwrap();
            let _ = s1.shutdown().await;

            let (mut s2, _) = listener.accept().await.expect("accept PUT");
            let (m2, _, _, _) = read_http_req(&mut s2).await;
            assert_eq!(m2, "PUT");
            put_started_srv.notify_one();
            release_put_srv.notified().await;
            let body = r#"{"id":"drive-final-ok"}"#;
            let r2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s2.write_all(r2.as_bytes()).await.unwrap();
            let _ = s2.shutdown().await;
        });

        let payload = vec![5u8; 512];
        let events = Arc::new(Mutex::new(Vec::<TransferProgressEvent>::new()));
        let events_cb = Arc::clone(&events);
        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            Arc::new(MockMediaSource::new(payload.clone())),
            reqwest::Client::new(),
            Arc::new(move |ev| events_cb.lock().unwrap().push(ev)),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            base_url,
            10,
            Arc::new(|_| Ok(10_000_000_000)),
        );

        let item = make_media_item("final_pause.mp4", TransportMode::Adb, payload.len() as u64);
        let tasks = mgr
            .enqueue_batch(vec![item], &make_destination(), false, false)
            .await
            .expect("enqueue");
        let task_id = tasks[0].id.clone();

        put_started.notified().await;
        let mgr_pause = Arc::clone(&mgr);
        let tid_pause = task_id.clone();
        let pause_handle = tokio::spawn(async move { mgr_pause.pause_task(&tid_pause).await });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!pause_handle.is_finished(), "pause_task must wait for active upload worker");

        release_put.notify_one();
        pause_handle.await.unwrap().expect("pause_task ok");
        srv_handle.await.expect("mock server");

        let final_row = db.get_transfer(&task_id).unwrap().unwrap();
        assert_eq!(final_row.state, TransferState::Completed);
        assert_eq!(final_row.drive_file_id.as_deref(), Some("drive-final-ok"));
        assert!(
            events.lock().unwrap().iter().all(|e| e.state != TransferState::Paused),
            "Completed final chunk must not transition through Paused"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_delete_after_upload_only_deletes_after_verified_upload() {
        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-delete-gate-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        // 4 sequential runs against one server:
        // 1) delete_after_upload = true, verify returns exact 512 bytes & trashed=false -> DELETES
        // 2) delete_after_upload = false -> NO verify call, NO delete
        // 3) delete_after_upload = true, verify returns mismatched size (256 != 512) -> NO delete, keeps Completed + error_message
        // 4) skip_duplicates = true + delete_after_upload = true -> duplicate found + verify ok -> DELETES, keeps Skipped
        let srv_handle = tokio::spawn(async move {
            let mut upload_idx = 0usize;
            for _ in 0..10 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (method, target, _, _) = read_http_req(&mut stream).await;
                if method == "POST" && target.starts_with("/upload/drive/v3/files") {
                    upload_idx += 1;
                    let loc = format!("{base_srv}/upload/sess-{upload_idx}");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "PUT" && target.starts_with("/upload/sess-") {
                    let id = if target.ends_with("1") {
                        "drive-verify-ok"
                    } else if target.ends_with("2") {
                        "drive-keep-copy"
                    } else {
                        "drive-verify-bad"
                    };
                    let body = format!(r#"{{"id":"{id}"}}"#);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "GET" && target.starts_with("/drive/v3/files/drive-verify-ok") {
                    let body = r#"{"id":"drive-verify-ok","size":"512","trashed":false}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "GET" && target.starts_with("/drive/v3/files/drive-verify-bad") {
                    let body = r#"{"id":"drive-verify-bad","size":"256","trashed":false}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "GET" && target.starts_with("/drive/v3/files/dup-verified-ok") {
                    let body = r#"{"id":"dup-verified-ok","size":"512","trashed":false}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else if method == "GET" && target.starts_with("/drive/v3/files?") {
                    let body = r#"{"files":[{"id":"dup-verified-ok","name":"dup_move.mp4","size":"512"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    panic!("unexpected request: {method} {target}");
                }
                let _ = stream.shutdown().await;
            }
        });

        let payload = vec![3u8; 512];
        let media_src = Arc::new(MockMediaSource::new(payload.clone()));
        let deleted_events = Arc::new(Mutex::new(Vec::<PhoneMediaDeletedEvent>::new()));
        let deleted_cb = Arc::clone(&deleted_events);

        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir,
            media_src.clone(),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(move |ev| deleted_cb.lock().unwrap().push(ev)),
            base_url,
            10,
            Arc::new(|_| Ok(10_000_000_000)),
        );

        let wait_idle = |mgr: &Arc<TransferManager>| {
            let mgr = Arc::clone(mgr);
            async move {
                for _ in 0..50 {
                    if mgr.active_count() == 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };

        // Case 1: verified upload with delete_after_upload = true -> deleted
        let item_ok = make_media_item("move_ok.mp4", TransportMode::Adb, 512);
        let t_ok = mgr
            .enqueue_batch(vec![item_ok.clone()], &make_destination(), false, true)
            .await
            .expect("enqueue move_ok");
        wait_idle(&mgr).await;

        let row_ok = db.get_transfer(&t_ok[0].id).unwrap().unwrap();
        assert_eq!(row_ok.state, TransferState::Completed);
        assert!(row_ok.delete_after_upload);
        assert_eq!(row_ok.error_message, None);
        assert_eq!(media_src.delete_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *media_src.deleted_paths.lock().unwrap(),
            vec![item_ok.device_path.clone()]
        );
        assert_eq!(deleted_events.lock().unwrap().len(), 1);
        assert_eq!(deleted_events.lock().unwrap()[0].task_id, t_ok[0].id);

        // Case 2: delete_after_upload = false -> NOT deleted
        let item_keep = make_media_item("keep_copy.mp4", TransportMode::Adb, 512);
        let t_keep = mgr
            .enqueue_batch(vec![item_keep], &make_destination(), false, false)
            .await
            .expect("enqueue keep_copy");
        wait_idle(&mgr).await;

        let row_keep = db.get_transfer(&t_keep[0].id).unwrap().unwrap();
        assert_eq!(row_keep.state, TransferState::Completed);
        assert!(!row_keep.delete_after_upload);
        assert_eq!(row_keep.error_message, None);
        assert_eq!(media_src.delete_calls.load(Ordering::SeqCst), 1);

        // Case 3: delete_after_upload = true, Drive size mismatch -> NOT deleted, Completed preserved + info error
        let item_bad = make_media_item("move_bad.mp4", TransportMode::Adb, 512);
        let t_bad = mgr
            .enqueue_batch(vec![item_bad], &make_destination(), false, true)
            .await
            .expect("enqueue move_bad");
        wait_idle(&mgr).await;

        let row_bad = db.get_transfer(&t_bad[0].id).unwrap().unwrap();
        assert_eq!(row_bad.state, TransferState::Completed);
        assert_eq!(
            row_bad.drive_file_id.as_deref(),
            Some("drive-verify-bad")
        );
        assert!(row_bad
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("Drive verification failed"));
        assert_eq!(media_src.delete_calls.load(Ordering::SeqCst), 1);
        assert_eq!(deleted_events.lock().unwrap().len(), 1);

        // Case 4: skip_duplicates = true + delete_after_upload = true -> verifies Drive copy, then deletes phone copy
        let item_dup = make_media_item("dup_move.mp4", TransportMode::Adb, 512);
        let t_dup = mgr
            .enqueue_batch(vec![item_dup.clone()], &make_destination(), true, true)
            .await
            .expect("enqueue dup_move");
        wait_idle(&mgr).await;

        let row_dup = db.get_transfer(&t_dup[0].id).unwrap().unwrap();
        assert_eq!(row_dup.state, TransferState::Skipped);
        assert_eq!(row_dup.drive_file_id.as_deref(), Some("dup-verified-ok"));
        assert_eq!(row_dup.error_message, None);
        assert_eq!(media_src.delete_calls.load(Ordering::SeqCst), 2);
        assert_eq!(deleted_events.lock().unwrap().len(), 2);
        assert_eq!(deleted_events.lock().unwrap()[1].task_id, t_dup[0].id);

        srv_handle.await.expect("mock server done");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_bulk_enqueue_dedup_pause_resume_cancel_and_retry_failed() {
        struct HoldingPullSource {
            started: Arc<Notify>,
            release: Arc<Notify>,
            fail_all: AtomicBool,
        }

        impl MediaSource for HoldingPullSource {
            fn pull_to_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
                dest_path: &'a Path,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                let started = Arc::clone(&self.started);
                let release = Arc::clone(&self.release);
                let should_fail = self.fail_all.load(Ordering::SeqCst);
                Box::pin(async move {
                    let _ = tokio::fs::write(dest_path, b"staging-bytes").await;
                    started.notify_waiters();
                    if should_fail {
                        return Err("simulated usb error".to_string());
                    }
                    release.notified().await;
                    Err("released".to_string())
                })
            }

            fn open_adb_stream<'a>(
                &'a self,
                _device_serial: &'a str,
                _device_path: &'a str,
            ) -> Pin<
                Box<dyn Future<Output = Result<Box<dyn AsyncRead + Unpin + Send>, String>> + Send + 'a>,
            > {
                Box::pin(async { Err("unused".to_string()) })
            }

            fn delete_file<'a>(
                &'a self,
                _device_serial: &'a str,
                _transport: TransportMode,
                _device_path: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let tmp = std::env::temp_dir().join(format!(
            "cabledrive-mgr-bulk-{}",
            uuid::Uuid::new_v4()
        ));
        let staging_dir = tmp.join("staging");
        let tokens_path = tmp.join("tokens.dpapi");
        let db = Arc::new(Database::open_in_memory().expect("open db"));
        seed_auth(&db, &tokens_path);

        let completed = TransferTask {
            id: "done-keep".to_string(),
            device_serial: "SER123".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/Camera/already_done.jpg".to_string(),
            filename: "already_done.jpg".to_string(),
            mime_type: "image/jpeg".to_string(),
            total_bytes: 1024,
            staged_path: None,
            destination_folder_id: "folder-abc".to_string(),
            destination_name: "Camera Roll".to_string(),
            session_uri: None,
            bytes_uploaded: 1024,
            drive_file_id: Some("drive-done-1".to_string()),
            state: TransferState::Completed,
            error_message: None,
            delete_after_upload: false,
            media_modified_epoch: None,
            created_at: 1_760_000_000,
            updated_at: 1_760_000_000,
        };
        db.insert_transfer(&completed).expect("insert completed");

        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let src = Arc::new(HoldingPullSource {
            started: Arc::clone(&started),
            release: Arc::clone(&release),
            fail_all: AtomicBool::new(false),
        });

        let mgr = TransferManager::with_options(
            Arc::clone(&db),
            tokens_path,
            staging_dir.clone(),
            src.clone(),
            reqwest::Client::new(),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            "http://127.0.0.1:9".to_string(),
            10,
            Arc::new(|_| Ok(50_000_000_000)),
        );

        // Enqueue 120 ADB items in one batch transaction
        let items: Vec<MediaItem> = (0..120)
            .map(|i| make_media_item(&format!("IMG_{i:04}.jpg"), TransportMode::Adb, 1024))
            .collect();
        let created = mgr
            .enqueue_batch(items.clone(), &make_destination(), false, false)
            .await
            .expect("enqueue 120 items");
        assert_eq!(created.len(), 120);

        // Re-enqueuing the same active items should deduplicate cleanly
        let dup_batch = mgr
            .enqueue_batch(items, &make_destination(), false, false)
            .await
            .expect("re-enqueue active items");
        assert!(dup_batch.is_empty());

        started.notified().await;

        // Mass pause aborts in-flight ADB pull immediately and pauses all 120 rows
        mgr.pause_all().await.expect("pause_all");
        assert_eq!(mgr.active_count(), 0);
        let after_pause = db.list_transfers().unwrap();
        assert_eq!(
            after_pause
                .iter()
                .filter(|t| t.state == TransferState::Paused)
                .count(),
            120
        );
        assert_eq!(
            db.get_transfer("done-keep").unwrap().unwrap().state,
            TransferState::Completed
        );

        // Mass cancel moves all 120 paused tasks to Cancelled and leaves Completed untouched
        let cancelled = mgr.cancel_all().await.expect("cancel_all");
        assert_eq!(cancelled, 120);
        let after_cancel = db.list_transfers().unwrap();
        assert_eq!(
            after_cancel
                .iter()
                .filter(|t| t.state == TransferState::Cancelled)
                .count(),
            120
        );
        assert_eq!(
            db.get_transfer("done-keep").unwrap().unwrap().state,
            TransferState::Completed
        );

        // Clear only cancelled rows without touching Completed
        let cleared = db.clear_cancelled_transfers().expect("clear cancelled");
        assert_eq!(cleared, 120);
        assert_eq!(db.list_transfers().unwrap().len(), 1);

        // Verify retry_all_failed requeues failed items
        src.fail_all.store(true, Ordering::SeqCst);
        let fail_items = vec![
            make_media_item("fail_1.jpg", TransportMode::Adb, 1024),
            make_media_item("fail_2.jpg", TransportMode::Adb, 1024),
        ];
        mgr.enqueue_batch(fail_items, &make_destination(), false, false)
            .await
            .expect("enqueue fail items");
        for _ in 0..100 {
            if mgr.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            db.list_transfers()
                .unwrap()
                .iter()
                .filter(|t| t.state == TransferState::Failed)
                .count(),
            2
        );

        src.fail_all.store(false, Ordering::SeqCst);
        let retried = mgr.retry_all_failed().await.expect("retry_all_failed");
        assert_eq!(retried, 2);
        mgr.cancel_all().await.expect("cleanup cancel_all");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
