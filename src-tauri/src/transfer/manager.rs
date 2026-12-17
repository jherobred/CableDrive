use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncRead;
use tokio::sync::{Mutex as AsyncMutex, Notify, Semaphore};

use crate::drive::client::{find_duplicate_in_folder, GOOGLE_API_BASE};
use crate::drive::oauth::{ensure_valid_access_token, load_client_config};
use crate::drive::resumable::{ResumableUploader, TransferError, UploadControl};
use crate::models::{
    Destination, MediaItem, TransferProgressEvent, TransferState, TransferTask, TransportMode,
};
use crate::storage::db::Database;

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

struct TaskEntry {
    ctrl: AtomicU8,
    finished: AtomicBool,
    notify: Notify,
}

impl TaskEntry {
    fn new() -> Self {
        Self {
            ctrl: AtomicU8::new(CTRL_RUN),
            finished: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn control(&self) -> UploadControl {
        match self.ctrl.load(Ordering::SeqCst) {
            CTRL_PAUSE => UploadControl::Pause,
            CTRL_CANCEL => UploadControl::Cancel,
            _ => UploadControl::Run,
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
        self.entry.finished.store(true, Ordering::SeqCst);
        if let Ok(mut map) = self.manager.controls.lock() {
            if let Some(current) = map.get(&self.task_id) {
                if Arc::ptr_eq(current, &self.entry) {
                    map.remove(&self.task_id);
                }
            }
        }
        self.entry.notify.notify_waiters();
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
    usb_pull_lock: Arc<AsyncMutex<()>>,
    controls: Mutex<HashMap<String, Arc<TaskEntry>>>,
    semaphore: Mutex<(u8, Arc<Semaphore>)>,
    on_progress: ProgressCallback,
    on_notify: NotifyCallback,
}

impl TransferManager {
    pub fn new(
        db: Arc<Database>,
        tokens_path: PathBuf,
        default_staging_dir: PathBuf,
        media_source: Arc<dyn MediaSource>,
        http: reqwest::Client,
        on_progress: ProgressCallback,
        on_notify: NotifyCallback,
    ) -> Arc<Self> {
        Self::with_drive_base_url(
            db,
            tokens_path,
            default_staging_dir,
            media_source,
            http,
            on_progress,
            on_notify,
            GOOGLE_API_BASE.to_string(),
            2000,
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
        let max_conc = db
            .load_settings()
            .map(|s| s.max_concurrency.clamp(1, 3))
            .unwrap_or(2);
        Arc::new(Self {
            db,
            tokens_path,
            default_staging_dir,
            media_source,
            http,
            drive_base_url: drive_base_url.trim_end_matches('/').to_string(),
            backoff_base_ms,
            usb_pull_lock: Arc::new(AsyncMutex::new(())),
            controls: Mutex::new(HashMap::new()),
            semaphore: Mutex::new((max_conc, Arc::new(Semaphore::new(max_conc as usize)))),
            on_progress,
            on_notify,
        })
    }

    pub async fn enqueue_batch(
        self: &Arc<Self>,
        items: Vec<MediaItem>,
        destination: &Destination,
        skip_duplicates: bool,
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

        let mut created = Vec::with_capacity(items.len());
        let mut entries = Vec::with_capacity(items.len());

        for item in items {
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
                created_at: now,
                updated_at: now,
            };
            self.db.insert_transfer(&task)?;
            let entry = Arc::new(TaskEntry::new());
            entries.push((task.id.clone(), entry));
            created.push(task);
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

        for task in &created {
            self.emit_progress(TransferProgressEvent {
                task_id: task.id.clone(),
                state: TransferState::Queued,
                bytes_uploaded: 0,
                total_bytes: task.total_bytes,
                speed_bps: 0,
                eta_seconds: None,
                error_message: None,
                drive_file_id: None,
            });
        }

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

        {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            if let Some(entry) = map.get(task_id) {
                entry.ctrl.store(CTRL_PAUSE, Ordering::SeqCst);
            }
        }

        if is_active_state(task.state) {
            self.db.update_transfer_progress(
                &task.id,
                TransferState::Paused,
                task.bytes_uploaded,
                task.session_uri.as_deref(),
                task.staged_path.as_deref(),
                task.drive_file_id.as_deref(),
                task.error_message.as_deref(),
            )?;
            self.emit_progress(TransferProgressEvent {
                task_id: task.id,
                state: TransferState::Paused,
                bytes_uploaded: task.bytes_uploaded,
                total_bytes: task.total_bytes,
                speed_bps: 0,
                eta_seconds: None,
                error_message: task.error_message,
                drive_file_id: task.drive_file_id,
            });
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

        {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            if let Some(entry) = map.get(task_id) {
                entry.ctrl.store(CTRL_CANCEL, Ordering::SeqCst);
            }
        }

        remove_staged_file(task.staged_path.as_deref());

        self.db.update_transfer_progress(
            &task.id,
            TransferState::Cancelled,
            task.bytes_uploaded,
            None,
            None,
            None,
            None,
        )?;
        self.emit_progress(TransferProgressEvent {
            task_id: task.id,
            state: TransferState::Cancelled,
            bytes_uploaded: task.bytes_uploaded,
            total_bytes: task.total_bytes,
            speed_bps: 0,
            eta_seconds: None,
            error_message: None,
            drive_file_id: None,
        });

        Ok(())
    }

    pub async fn pause_all(&self) -> Result<(), String> {
        {
            let map = self
                .controls
                .lock()
                .map_err(|e| format!("controls lock poisoned: {e}"))?;
            for entry in map.values() {
                entry.ctrl.store(CTRL_PAUSE, Ordering::SeqCst);
            }
        }

        let tasks = self.db.list_transfers()?;
        for task in tasks {
            if is_active_state(task.state) {
                self.pause_task(&task.id).await?;
            }
        }
        Ok(())
    }

    pub async fn resume_all(self: &Arc<Self>) -> Result<(), String> {
        let tasks = self.db.list_transfers()?;
        for task in tasks.into_iter().rev() {
            if task.state == TransferState::Paused {
                self.resume_task(&task.id).await?;
            }
        }
        Ok(())
    }

    pub fn active_count(&self) -> usize {
        if let Ok(tasks) = self.db.list_transfers() {
            return tasks.iter().filter(|t| is_active_state(t.state)).count();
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
                    let notified = entry.notify.notified();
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
        let entry = Arc::new(TaskEntry::new());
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
        )?;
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

    fn acquire_semaphore(&self) -> Arc<Semaphore> {
        let desired = self
            .db
            .load_settings()
            .map(|s| s.max_concurrency.clamp(1, 3))
            .unwrap_or(2);
        let mut guard = self
            .semaphore
            .lock()
            .expect("transfer semaphore mutex poisoned");
        if guard.0 != desired && guard.1.available_permits() == guard.0 as usize {
            *guard = (desired, Arc::new(Semaphore::new(desired as usize)));
        }
        Arc::clone(&guard.1)
    }

    async fn run_task(self: Arc<Self>, task_id: String, entry: Arc<TaskEntry>, skip_duplicates: bool) {
        let _guard = TaskEntryGuard {
            manager: Arc::clone(&self),
            task_id: task_id.clone(),
            entry: Arc::clone(&entry),
        };

        if entry.control() != UploadControl::Run {
            self.handle_early_control(&task_id, entry.control());
            return;
        }

        let sem = self.acquire_semaphore();
        let Ok(_permit) = sem.acquire_owned().await else {
            return;
        };

        if entry.control() != UploadControl::Run {
            self.handle_early_control(&task_id, entry.control());
            return;
        }

        let task = match self.db.get_transfer(&task_id) {
            Ok(Some(t)) => t,
            Ok(None) => return,
            Err(e) => {
                self.fail_task_simple(&task_id, "", 0, 0, None, None, e);
                return;
            }
        };

        if matches!(
            task.state,
            TransferState::Completed | TransferState::Skipped | TransferState::Cancelled
        ) {
            return;
        }

        let settings = self.db.load_settings().unwrap_or_default();
        let staging_dir = settings
            .staging_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_staging_dir.clone());

        let access_token = match self.resolve_access_token().await {
            Ok(tok) => tok,
            Err(err) => {
                self.fail_task_simple(
                    &task.id,
                    &task.filename,
                    task.bytes_uploaded,
                    task.total_bytes,
                    task.session_uri.as_deref(),
                    task.staged_path.as_deref(),
                    err,
                );
                return;
            }
        };

        if entry.control() != UploadControl::Run {
            self.handle_early_control(&task.id, entry.control());
            return;
        }

        if skip_duplicates && task.session_uri.is_none() {
            match find_duplicate_in_folder(
                &self.http,
                &self.drive_base_url,
                &access_token,
                &task.destination_folder_id,
                &task.filename,
                task.total_bytes,
            )
            .await
            {
                Ok(Some(existing_id)) => {
                    remove_staged_file(task.staged_path.as_deref());
                    let _ = self.db.update_transfer_progress(
                        &task.id,
                        TransferState::Skipped,
                        task.total_bytes,
                        None,
                        None,
                        Some(&existing_id),
                        None,
                    );
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Skipped,
                        bytes_uploaded: task.total_bytes,
                        total_bytes: task.total_bytes,
                        speed_bps: 0,
                        eta_seconds: Some(0),
                        error_message: None,
                        drive_file_id: Some(existing_id),
                    });
                    return;
                }
                Ok(None) => {}
                Err(err) => {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        task.bytes_uploaded,
                        task.total_bytes,
                        task.session_uri.as_deref(),
                        task.staged_path.as_deref(),
                        err,
                    );
                    return;
                }
            }
        }

        if entry.control() != UploadControl::Run {
            self.handle_early_control(&task.id, entry.control());
            return;
        }

        enum UploadSource {
            File(PathBuf),
            Stream(Box<dyn AsyncRead + Unpin + Send>),
        }

        let mut staged_path_str: Option<String> = task.staged_path.clone();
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
            if let Err(e) = std::fs::create_dir_all(&staging_dir) {
                self.fail_task_simple(
                    &task.id,
                    &task.filename,
                    task.bytes_uploaded,
                    task.total_bytes,
                    task.session_uri.as_deref(),
                    None,
                    format!(
                        "Failed to create staging directory {}: {e}",
                        staging_dir.display()
                    ),
                );
                return;
            }

            let free_bytes = match available_disk_bytes(&staging_dir) {
                Ok(b) => b,
                Err(e) => {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        task.bytes_uploaded,
                        task.total_bytes,
                        task.session_uri.as_deref(),
                        None,
                        e,
                    );
                    return;
                }
            };

            match decide_staging_strategy(task.transport, task.total_bytes, free_bytes) {
                StagingDecision::FailMtpLowSpace(msg) => {
                    self.fail_task_simple(
                        &task.id,
                        &task.filename,
                        task.bytes_uploaded,
                        task.total_bytes,
                        task.session_uri.as_deref(),
                        None,
                        msg,
                    );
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

                    let _ = self.db.update_transfer_progress(
                        &task.id,
                        TransferState::Staging,
                        task.bytes_uploaded,
                        task.session_uri.as_deref(),
                        Some(&dest_str),
                        None,
                        None,
                    );
                    self.emit_progress(TransferProgressEvent {
                        task_id: task.id.clone(),
                        state: TransferState::Staging,
                        bytes_uploaded: task.bytes_uploaded,
                        total_bytes: task.total_bytes,
                        speed_bps: 0,
                        eta_seconds: None,
                        error_message: None,
                        drive_file_id: None,
                    });

                    let pull_result = {
                        let _usb_guard = self.usb_pull_lock.lock().await;
                        if entry.control() != UploadControl::Run {
                            remove_staged_file(Some(&dest_str));
                            self.handle_early_control(&task.id, entry.control());
                            return;
                        }
                        self.media_source
                            .pull_to_file(
                                &task.device_serial,
                                task.transport,
                                &task.device_path,
                                &dest_path,
                            )
                            .await
                    };

                    if let Err(err) = pull_result {
                        remove_staged_file(Some(&dest_str));
                        self.fail_task_simple(
                            &task.id,
                            &task.filename,
                            task.bytes_uploaded,
                            task.total_bytes,
                            task.session_uri.as_deref(),
                            None,
                            err,
                        );
                        return;
                    }

                    match entry.control() {
                        UploadControl::Cancel => {
                            remove_staged_file(Some(&dest_str));
                            self.handle_early_control(&task.id, UploadControl::Cancel);
                            return;
                        }
                        UploadControl::Pause => {
                            let _ = self.db.update_transfer_progress(
                                &task.id,
                                TransferState::Paused,
                                task.bytes_uploaded,
                                task.session_uri.as_deref(),
                                Some(&dest_str),
                                None,
                                None,
                            );
                            self.emit_progress(TransferProgressEvent {
                                task_id: task.id.clone(),
                                state: TransferState::Paused,
                                bytes_uploaded: task.bytes_uploaded,
                                total_bytes: task.total_bytes,
                                speed_bps: 0,
                                eta_seconds: None,
                                error_message: None,
                                drive_file_id: None,
                            });
                            return;
                        }
                        UploadControl::Run => {}
                    }

                    UploadSource::File(dest_path)
                }
                StagingDecision::StreamAdbDirect => {
                    staged_path_str = None;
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

                    let stream_result = {
                        let _usb_guard = self.usb_pull_lock.lock().await;
                        if entry.control() != UploadControl::Run {
                            self.handle_early_control(&task.id, entry.control());
                            return;
                        }
                        self.media_source
                            .open_adb_stream(&task.device_serial, &task.device_path)
                            .await
                    };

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

        let _ = self.db.update_transfer_progress(
            &task.id,
            TransferState::Uploading,
            task.bytes_uploaded,
            task.session_uri.as_deref(),
            staged_path_str.as_deref(),
            None,
            None,
        );
        self.emit_progress(TransferProgressEvent {
            task_id: task.id.clone(),
            state: TransferState::Uploading,
            bytes_uploaded: task.bytes_uploaded,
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
        );

        let current_session = Mutex::new(task.session_uri.clone());
        let current_bytes = Mutex::new(task.bytes_uploaded);
        let speed_tracker = Mutex::new(SpeedTracker::new(task.bytes_uploaded));

        let on_session = |uri: &str| {
            if let Ok(mut guard) = current_session.lock() {
                *guard = Some(uri.to_string());
            }
            if entry.control() == UploadControl::Cancel {
                return;
            }
            let state = if entry.control() == UploadControl::Pause {
                TransferState::Paused
            } else {
                TransferState::Uploading
            };
            let bytes = current_bytes.lock().map(|b| *b).unwrap_or(0);
            let _ = self.db.update_transfer_progress(
                &task.id,
                state,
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
            if entry.control() == UploadControl::Cancel {
                return;
            }
            let state = if entry.control() == UploadControl::Pause {
                TransferState::Paused
            } else {
                TransferState::Uploading
            };
            let session_ref = current_session.lock().ok().and_then(|s| s.clone());
            let _ = self.db.update_transfer_progress(
                &task.id,
                state,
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
                        state,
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
                uploader
                    .upload_file_resumable(
                        &access_token,
                        &task.destination_folder_id,
                        &task.filename,
                        &task.mime_type,
                        staged_file,
                        task.total_bytes,
                        task.session_uri.clone(),
                        || entry.control(),
                        on_session,
                        on_progress,
                    )
                    .await
            }
            UploadSource::Stream(reader) => {
                uploader
                    .upload_stream_resumable(
                        &access_token,
                        &task.destination_folder_id,
                        &task.filename,
                        &task.mime_type,
                        reader,
                        task.total_bytes,
                        || entry.control(),
                        on_session,
                        on_progress,
                    )
                    .await
            }
        };

        let final_bytes = current_bytes.lock().map(|b| *b).unwrap_or(task.bytes_uploaded);
        let final_session = current_session.lock().ok().and_then(|s| s.clone());
        let final_speed = speed_tracker.lock().map(|t| t.speed_bps()).unwrap_or(0);

        match upload_res {
            Ok(drive_file_id) => {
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

                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Completed,
                    task.total_bytes,
                    None,
                    None,
                    Some(&drive_file_id),
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id.clone(),
                    state: TransferState::Completed,
                    bytes_uploaded: task.total_bytes,
                    total_bytes: task.total_bytes,
                    speed_bps: final_speed,
                    eta_seconds: Some(0),
                    error_message: None,
                    drive_file_id: Some(drive_file_id),
                });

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

    async fn resolve_access_token(&self) -> Result<String, String> {
        let config = load_client_config(&self.db)?.ok_or_else(|| {
            "Google OAuth client is not configured. Complete Google Drive sign-in first."
                .to_string()
        })?;
        ensure_valid_access_token(&self.http, &config, &self.tokens_path).await
    }

    fn handle_early_control(&self, task_id: &str, control: UploadControl) {
        let Ok(Some(task)) = self.db.get_transfer(task_id) else {
            return;
        };
        match control {
            UploadControl::Pause => {
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Paused,
                    task.bytes_uploaded,
                    task.session_uri.as_deref(),
                    task.staged_path.as_deref(),
                    task.drive_file_id.as_deref(),
                    task.error_message.as_deref(),
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id,
                    state: TransferState::Paused,
                    bytes_uploaded: task.bytes_uploaded,
                    total_bytes: task.total_bytes,
                    speed_bps: 0,
                    eta_seconds: None,
                    error_message: task.error_message,
                    drive_file_id: task.drive_file_id,
                });
            }
            UploadControl::Cancel => {
                remove_staged_file(task.staged_path.as_deref());
                let _ = self.db.update_transfer_progress(
                    &task.id,
                    TransferState::Cancelled,
                    task.bytes_uploaded,
                    None,
                    None,
                    None,
                    None,
                );
                self.emit_progress(TransferProgressEvent {
                    task_id: task.id,
                    state: TransferState::Cancelled,
                    bytes_uploaded: task.bytes_uploaded,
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
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::drive::oauth::{save_client_config, OAuthClientConfig};
    use crate::models::MediaType;
    use crate::storage::vault::{save_tokens, StoredTokens};

    struct MockMediaSource {
        pull_calls: AtomicUsize,
        stream_calls: AtomicUsize,
        payload: Vec<u8>,
    }

    impl MockMediaSource {
        fn new(payload: Vec<u8>) -> Self {
            Self {
                pull_calls: AtomicUsize::new(0),
                stream_calls: AtomicUsize::new(0),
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

        // 500 TB file exceeds any local staging disk free bytes while staying within SQLite i64.
        let huge_item = make_media_item("huge.mp4", TransportMode::Mtp, 500_000_000_000_000);
        let created = mgr
            .enqueue_batch(vec![huge_item], &make_destination(), false)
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
                let mut body_len = buf.len() - (header_end + 4);
                while body_len < content_length {
                    let n = stream.read(&mut chunk).await.expect("read req body");
                    assert!(n > 0);
                    body_len += n;
                }
                let first_line = head.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");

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
            .enqueue_batch(vec![dup_item, fresh_item], &make_destination(), true)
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

        // Only fresh.mp4 was pulled; dup.mp4 skipped without touching USB
        assert_eq!(media_src.pull_calls.load(Ordering::SeqCst), 1);
        // Staged temp file was deleted immediately on Completed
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
}
