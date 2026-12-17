use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::models::{AppSettings, Destination, TransferState, TransferTask, TransportMode};

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create db directory {}: {e}", parent.display()))?;
            }
        }
        let conn = Connection::open(path)
            .map_err(|e| format!("failed to open sqlite db {}: {e}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("failed to open in-memory sqlite db: {e}"))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS destinations (
                 id TEXT PRIMARY KEY,
                 folder_id TEXT NOT NULL UNIQUE,
                 drive_name TEXT NOT NULL,
                 custom_label TEXT,
                 url TEXT NOT NULL,
                 is_shared_drive INTEGER NOT NULL DEFAULT 0,
                 pinned INTEGER NOT NULL DEFAULT 0,
                 last_used_at INTEGER,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS transfer_tasks (
                 id TEXT PRIMARY KEY,
                 device_serial TEXT NOT NULL,
                 transport TEXT NOT NULL,
                 device_path TEXT NOT NULL,
                 filename TEXT NOT NULL,
                 mime_type TEXT NOT NULL,
                 total_bytes INTEGER NOT NULL,
                 staged_path TEXT,
                 destination_folder_id TEXT NOT NULL,
                 destination_name TEXT NOT NULL,
                 session_uri TEXT,
                 bytes_uploaded INTEGER NOT NULL DEFAULT 0,
                 drive_file_id TEXT,
                 state TEXT NOT NULL,
                 error_message TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 delete_after_upload INTEGER NOT NULL DEFAULT 0,
                 media_modified_epoch INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_transfer_tasks_state ON transfer_tasks(state);
             CREATE INDEX IF NOT EXISTS idx_transfer_tasks_created_at ON transfer_tasks(created_at DESC);
             CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )
        .map_err(|e| format!("failed to initialize sqlite schema: {e}"))?;

        let mut stmt = conn
            .prepare("PRAGMA table_info(transfer_tasks)")
            .map_err(|e| format!("failed to inspect transfer_tasks schema: {e}"))?;
        let col_names: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| format!("failed to read transfer_tasks columns: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("failed to decode transfer_tasks column name: {e}"))?;
        drop(stmt);

        if !col_names.iter().any(|name| name == "delete_after_upload") {
            conn.execute(
                "ALTER TABLE transfer_tasks ADD COLUMN delete_after_upload INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| format!("failed to migrate transfer_tasks.delete_after_upload: {e}"))?;
        }
        if !col_names.iter().any(|name| name == "media_modified_epoch") {
            conn.execute(
                "ALTER TABLE transfer_tasks ADD COLUMN media_modified_epoch INTEGER",
                [],
            )
            .map_err(|e| format!("failed to migrate transfer_tasks.media_modified_epoch: {e}"))?;
        }

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.conn
            .lock()
            .map_err(|e| format!("database mutex poisoned: {e}"))
    }

    /// Transitions rows interrupted mid-flight (`queued`, `uploading`, or `staging`) back to `paused`
    /// while preserving `session_uri`, `bytes_uploaded`, and `staged_path`.
    pub fn recover_interrupted_transfers(&self) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        let now = now_epoch();
        conn.execute(
            "UPDATE transfer_tasks
             SET state = 'paused', updated_at = ?1
             WHERE state IN ('queued', 'uploading', 'staging')",
            params![now],
        )
        .map_err(|e| format!("failed to recover interrupted transfers: {e}"))
    }

    pub fn upsert_destination(&self, dest: &Destination) -> Result<Destination, String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO destinations (
                 id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(folder_id) DO UPDATE SET
                 drive_name = excluded.drive_name,
                 custom_label = excluded.custom_label,
                 url = excluded.url,
                 is_shared_drive = excluded.is_shared_drive,
                 last_used_at = COALESCE(excluded.last_used_at, destinations.last_used_at)",
            params![
                dest.id,
                dest.folder_id,
                dest.drive_name,
                dest.custom_label,
                dest.url,
                bool_to_i64(dest.is_shared_drive),
                bool_to_i64(dest.pinned),
                dest.last_used_at,
                dest.created_at,
            ],
        )
        .map_err(|e| format!("failed to upsert destination: {e}"))?;

        conn.query_row(
            "SELECT id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
             FROM destinations
             WHERE folder_id = ?1",
            params![dest.folder_id],
            row_to_destination,
        )
        .map_err(|e| format!("failed to fetch upserted destination: {e}"))
    }

    pub fn list_destinations(&self) -> Result<Vec<Destination>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
                 FROM destinations
                 ORDER BY pinned DESC, COALESCE(last_used_at, created_at) DESC",
            )
            .map_err(|e| format!("failed to prepare list_destinations query: {e}"))?;

        let rows = stmt
            .query_map([], row_to_destination)
            .map_err(|e| format!("failed to query destinations: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to decode destination row: {e}"))?);
        }
        Ok(out)
    }

    pub fn get_destination(&self, id: &str) -> Result<Option<Destination>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at
             FROM destinations
             WHERE id = ?1",
            params![id],
            row_to_destination,
        )
        .optional()
        .map_err(|e| format!("failed to get destination {id}: {e}"))
    }

    pub fn delete_destination(&self, id: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM destinations WHERE id = ?1", params![id])
            .map_err(|e| format!("failed to delete destination {id}: {e}"))?;
        Ok(())
    }

    pub fn toggle_pin_destination(&self, id: &str, pinned: bool) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE destinations SET pinned = ?2 WHERE id = ?1",
            params![id, bool_to_i64(pinned)],
        )
        .map_err(|e| format!("failed to toggle pin for destination {id}: {e}"))?;
        Ok(())
    }

    pub fn touch_destination(&self, id: &str, epoch: i64) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE destinations SET last_used_at = ?2 WHERE id = ?1",
            params![id, epoch],
        )
        .map_err(|e| format!("failed to touch destination {id}: {e}"))?;
        Ok(())
    }

    pub fn insert_transfer(&self, task: &TransferTask) -> Result<(), String> {
        let conn = self.lock_conn()?;
        let total_bytes = u64_to_i64(task.total_bytes, "total_bytes")?;
        let bytes_uploaded = u64_to_i64(task.bytes_uploaded, "bytes_uploaded")?;

        conn.execute(
            "INSERT INTO transfer_tasks (
                 id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                 staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                 drive_file_id, state, error_message, created_at, updated_at, delete_after_upload, media_modified_epoch
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                task.id,
                task.device_serial,
                transport_to_str(task.transport),
                task.device_path,
                task.filename,
                task.mime_type,
                total_bytes,
                task.staged_path,
                task.destination_folder_id,
                task.destination_name,
                task.session_uri,
                bytes_uploaded,
                task.drive_file_id,
                state_to_str(task.state),
                task.error_message,
                task.created_at,
                task.updated_at,
                bool_to_i64(task.delete_after_upload),
                task.media_modified_epoch,
            ],
        )
        .map_err(|e| format!("failed to insert transfer {}: {e}", task.id))?;
        Ok(())
    }

    pub fn insert_transfers_batch(&self, tasks: &[TransferTask]) -> Result<(), String> {
        if tasks.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start batch transfer transaction: {e}"))?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO transfer_tasks (
                         id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                         staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                         drive_file_id, state, error_message, created_at, updated_at, delete_after_upload, media_modified_epoch
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                )
                .map_err(|e| format!("failed to prepare batch insert transfer query: {e}"))?;

            for task in tasks {
                let total_bytes = u64_to_i64(task.total_bytes, "total_bytes")?;
                let bytes_uploaded = u64_to_i64(task.bytes_uploaded, "bytes_uploaded")?;
                stmt.execute(params![
                    task.id,
                    task.device_serial,
                    transport_to_str(task.transport),
                    task.device_path,
                    task.filename,
                    task.mime_type,
                    total_bytes,
                    task.staged_path,
                    task.destination_folder_id,
                    task.destination_name,
                    task.session_uri,
                    bytes_uploaded,
                    task.drive_file_id,
                    state_to_str(task.state),
                    task.error_message,
                    task.created_at,
                    task.updated_at,
                    bool_to_i64(task.delete_after_upload),
                    task.media_modified_epoch,
                ])
                .map_err(|e| format!("failed to insert transfer {}: {e}", task.id))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("failed to commit batch transfer transaction: {e}"))
    }

    pub fn count_active_transfers(&self) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM transfer_tasks
                 WHERE state IN ('queued', 'staging', 'uploading', 'verifying')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("failed to count active transfers: {e}"))?;
        Ok(count.max(0) as usize)
    }

    pub fn list_active_dedup_keys(
        &self,
        destination_folder_id: &str,
    ) -> Result<HashSet<(String, String)>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT device_serial, device_path FROM transfer_tasks
                 WHERE destination_folder_id = ?1
                   AND state IN ('queued', 'staging', 'uploading', 'verifying', 'paused')",
            )
            .map_err(|e| format!("failed to prepare active dedup query: {e}"))?;
        let rows = stmt
            .query_map(params![destination_folder_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| format!("failed to query active dedup keys: {e}"))?;
        let mut keys = HashSet::new();
        for row in rows {
            keys.insert(row.map_err(|e| format!("failed to decode dedup key: {e}"))?);
        }
        Ok(keys)
    }

    pub fn bulk_pause_transfers(&self) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        let now = now_epoch();
        conn.execute(
            "UPDATE transfer_tasks
             SET state = 'paused', updated_at = ?1
             WHERE state IN ('queued', 'staging', 'uploading')",
            params![now],
        )
        .map_err(|e| format!("failed to pause all transfers: {e}"))
    }

    pub fn bulk_cancel_transfers(&self) -> Result<(usize, Vec<String>), String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start cancel-all transaction: {e}"))?;
        let staged_paths: Vec<String> = {
            let mut stmt = tx
                .prepare(
                    "SELECT staged_path FROM transfer_tasks
                     WHERE staged_path IS NOT NULL
                       AND state IN ('queued', 'staging', 'uploading', 'paused', 'failed')",
                )
                .map_err(|e| format!("failed to query staged paths for cancel all: {e}"))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| format!("failed to read staged paths: {e}"))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| format!("failed to decode staged path: {e}"))?);
            }
            out
        };
        let now = now_epoch();
        let updated = tx
            .execute(
                "UPDATE transfer_tasks
                 SET state = 'cancelled',
                     session_uri = NULL,
                     staged_path = NULL,
                     drive_file_id = NULL,
                     error_message = NULL,
                     updated_at = ?1
                 WHERE state IN ('queued', 'staging', 'uploading', 'paused', 'failed')",
                params![now],
            )
            .map_err(|e| format!("failed to cancel all transfers: {e}"))?;
        tx.commit()
            .map_err(|e| format!("failed to commit cancel-all transaction: {e}"))?;
        Ok((updated, staged_paths))
    }

    pub fn bulk_requeue_by_state(&self, from_state: TransferState) -> Result<Vec<TransferTask>, String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start requeue transaction: {e}"))?;
        let from_str = state_to_str(from_state);
        let tasks: Vec<TransferTask> = {
            let mut stmt = tx
                .prepare(
                    "SELECT id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                            staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                            drive_file_id, state, error_message, created_at, updated_at, delete_after_upload, media_modified_epoch
                     FROM transfer_tasks
                     WHERE state = ?1
                     ORDER BY created_at ASC, rowid ASC",
                )
                .map_err(|e| format!("failed to prepare bulk requeue query: {e}"))?;
            let rows = stmt
                .query_map(params![from_str], row_to_transfer)
                .map_err(|e| format!("failed to query tasks for bulk requeue: {e}"))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|e| format!("failed to decode transfer row: {e}"))?);
            }
            out
        };

        if !tasks.is_empty() {
            let now = now_epoch();
            tx.execute(
                "UPDATE transfer_tasks
                 SET state = 'queued',
                     drive_file_id = NULL,
                     error_message = NULL,
                     updated_at = ?1
                 WHERE state = ?2",
                params![now, from_str],
            )
            .map_err(|e| format!("failed to update tasks during bulk requeue: {e}"))?;
        }

        tx.commit()
            .map_err(|e| format!("failed to commit bulk requeue transaction: {e}"))?;
        Ok(tasks)
    }

    pub fn list_transfers(&self) -> Result<Vec<TransferTask>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                        staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                        drive_file_id, state, error_message, created_at, updated_at, delete_after_upload, media_modified_epoch
                 FROM transfer_tasks
                 ORDER BY created_at DESC",
            )
            .map_err(|e| format!("failed to prepare list_transfers query: {e}"))?;

        let rows = stmt
            .query_map([], row_to_transfer)
            .map_err(|e| format!("failed to query transfers: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to decode transfer row: {e}"))?);
        }
        Ok(out)
    }

    pub fn get_transfer(&self, id: &str) -> Result<Option<TransferTask>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                    staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                    drive_file_id, state, error_message, created_at, updated_at, delete_after_upload, media_modified_epoch
             FROM transfer_tasks
             WHERE id = ?1",
            params![id],
            row_to_transfer,
        )
        .optional()
        .map_err(|e| format!("failed to get transfer {id}: {e}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_transfer_progress(
        &self,
        id: &str,
        state: TransferState,
        bytes_uploaded: u64,
        session_uri: Option<&str>,
        staged_path: Option<&str>,
        drive_file_id: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.lock_conn()?;
        let bytes_uploaded_i64 = u64_to_i64(bytes_uploaded, "bytes_uploaded")?;
        let now = now_epoch();

        conn.execute(
            "UPDATE transfer_tasks
             SET state = ?2,
                 bytes_uploaded = ?3,
                 session_uri = ?4,
                 staged_path = ?5,
                 drive_file_id = ?6,
                 error_message = ?7,
                 updated_at = ?8
             WHERE id = ?1",
            params![
                id,
                state_to_str(state),
                bytes_uploaded_i64,
                session_uri,
                staged_path,
                drive_file_id,
                error_message,
                now,
            ],
        )
        .map_err(|e| format!("failed to update transfer {id}: {e}"))?;
        Ok(())
    }

    pub fn delete_transfer(&self, id: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM transfer_tasks WHERE id = ?1", params![id])
            .map_err(|e| format!("failed to delete transfer {id}: {e}"))?;
        Ok(())
    }

    pub fn clear_completed_transfers(&self) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM transfer_tasks WHERE state IN ('completed', 'skipped', 'cancelled')",
            [],
        )
        .map_err(|e| format!("failed to clear completed transfers: {e}"))
    }

    pub fn clear_cancelled_transfers(&self) -> Result<usize, String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM transfer_tasks WHERE state = 'cancelled'", [])
            .map_err(|e| format!("failed to clear cancelled transfers: {e}"))
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| format!("failed to read setting {key}: {e}"))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        upsert_setting_conn(&conn, key, value)
    }

    pub fn delete_setting(&self, key: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        delete_setting_conn(&conn, key)
    }

    pub fn load_settings(&self) -> Result<AppSettings, String> {
        let conn = self.lock_conn()?;
        let mut settings = AppSettings::default();

        let mut stmt = conn
            .prepare("SELECT key, value FROM settings")
            .map_err(|e| format!("failed to prepare load_settings query: {e}"))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| format!("failed to query settings: {e}"))?;

        for row in rows {
            let (key, val) = row.map_err(|e| format!("failed to decode setting row: {e}"))?;
            match key.as_str() {
                "adb_path" => settings.adb_path = Some(val),
                "ffmpeg_path" => settings.ffmpeg_path = Some(val),
                "staging_dir" => settings.staging_dir = Some(val),
                "max_concurrency" => {
                    if let Ok(parsed) = val.parse::<u8>() {
                        settings.max_concurrency = parsed.clamp(1, 3);
                    }
                }
                "skip_duplicates" => {
                    if let Ok(parsed) = val.parse::<bool>() {
                        settings.skip_duplicates = parsed;
                    }
                }
                _ => {}
            }
        }

        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start settings transaction: {e}"))?;

        set_optional_setting_conn(&tx, "adb_path", settings.adb_path.as_deref())?;
        set_optional_setting_conn(&tx, "ffmpeg_path", settings.ffmpeg_path.as_deref())?;
        set_optional_setting_conn(&tx, "staging_dir", settings.staging_dir.as_deref())?;

        let clamped_concurrency = settings.max_concurrency.clamp(1, 3);
        upsert_setting_conn(&tx, "max_concurrency", &clamped_concurrency.to_string())?;
        upsert_setting_conn(
            &tx,
            "skip_duplicates",
            if settings.skip_duplicates { "true" } else { "false" },
        )?;

        tx.commit()
            .map_err(|e| format!("failed to commit settings transaction: {e}"))
    }
}

fn upsert_setting_conn(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map_err(|e| format!("failed to write setting {key}: {e}"))?;
    Ok(())
}

fn delete_setting_conn(conn: &Connection, key: &str) -> Result<(), String> {
    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
        .map_err(|e| format!("failed to delete setting {key}: {e}"))?;
    Ok(())
}

fn set_optional_setting_conn(
    conn: &Connection,
    key: &str,
    value: Option<&str>,
) -> Result<(), String> {
    match value {
        Some(v) => upsert_setting_conn(conn, key, v),
        None => delete_setting_conn(conn, key),
    }
}

fn now_epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

fn bool_to_i64(b: bool) -> i64 {
    if b {
        1
    } else {
        0
    }
}

fn u64_to_i64(val: u64, field: &str) -> Result<i64, String> {
    i64::try_from(val).map_err(|_| format!("{field} exceeds SQLite signed 64-bit integer max"))
}

fn transport_to_str(mode: TransportMode) -> &'static str {
    match mode {
        TransportMode::Adb => "adb",
        TransportMode::Mtp => "mtp",
    }
}

fn transport_from_str(raw: &str, col_idx: usize) -> rusqlite::Result<TransportMode> {
    match raw {
        "adb" => Ok(TransportMode::Adb),
        "mtp" => Ok(TransportMode::Mtp),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            col_idx,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown transport mode: {other}"),
            )),
        )),
    }
}

fn state_to_str(state: TransferState) -> &'static str {
    match state {
        TransferState::Queued => "queued",
        TransferState::Staging => "staging",
        TransferState::Uploading => "uploading",
        TransferState::Paused => "paused",
        TransferState::Verifying => "verifying",
        TransferState::Completed => "completed",
        TransferState::Skipped => "skipped",
        TransferState::Failed => "failed",
        TransferState::Cancelled => "cancelled",
    }
}

fn state_from_str(raw: &str, col_idx: usize) -> rusqlite::Result<TransferState> {
    match raw {
        "queued" => Ok(TransferState::Queued),
        "staging" => Ok(TransferState::Staging),
        "uploading" => Ok(TransferState::Uploading),
        "paused" => Ok(TransferState::Paused),
        "verifying" => Ok(TransferState::Verifying),
        "completed" => Ok(TransferState::Completed),
        "skipped" => Ok(TransferState::Skipped),
        "failed" => Ok(TransferState::Failed),
        "cancelled" => Ok(TransferState::Cancelled),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            col_idx,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown transfer state: {other}"),
            )),
        )),
    }
}

fn row_to_destination(row: &Row<'_>) -> rusqlite::Result<Destination> {
    Ok(Destination {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        drive_name: row.get(2)?,
        custom_label: row.get(3)?,
        url: row.get(4)?,
        is_shared_drive: row.get::<_, i64>(5)? != 0,
        pinned: row.get::<_, i64>(6)? != 0,
        last_used_at: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn row_to_transfer(row: &Row<'_>) -> rusqlite::Result<TransferTask> {
    let transport_raw: String = row.get(2)?;
    let state_raw: String = row.get(13)?;
    let total_bytes_raw: i64 = row.get(6)?;
    let bytes_uploaded_raw: i64 = row.get(11)?;

    Ok(TransferTask {
        id: row.get(0)?,
        device_serial: row.get(1)?,
        transport: transport_from_str(&transport_raw, 2)?,
        device_path: row.get(3)?,
        filename: row.get(4)?,
        mime_type: row.get(5)?,
        total_bytes: total_bytes_raw.max(0) as u64,
        staged_path: row.get(7)?,
        destination_folder_id: row.get(8)?,
        destination_name: row.get(9)?,
        session_uri: row.get(10)?,
        bytes_uploaded: bytes_uploaded_raw.max(0) as u64,
        drive_file_id: row.get(12)?,
        state: state_from_str(&state_raw, 13)?,
        error_message: row.get(14)?,
        delete_after_upload: row.get::<_, i64>(17)? != 0,
        media_modified_epoch: row.get(18)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_destination(id: &str, folder_id: &str, name: &str, created_at: i64) -> Destination {
        Destination {
            id: id.to_string(),
            folder_id: folder_id.to_string(),
            drive_name: name.to_string(),
            custom_label: None,
            url: format!("https://drive.google.com/drive/folders/{folder_id}"),
            is_shared_drive: false,
            pinned: false,
            last_used_at: None,
            created_at,
        }
    }

    fn make_transfer(
        id: &str,
        state: TransferState,
        bytes_uploaded: u64,
        session_uri: Option<&str>,
        created_at: i64,
    ) -> TransferTask {
        TransferTask {
            id: id.to_string(),
            device_serial: "R5CR123ABC".to_string(),
            transport: TransportMode::Adb,
            device_path: format!("/sdcard/DCIM/Camera/{id}.mp4"),
            filename: format!("{id}.mp4"),
            mime_type: "video/mp4".to_string(),
            total_bytes: 33_554_432,
            staged_path: Some(format!("C:\\staging\\{id}.mp4")),
            destination_folder_id: "folder-1".to_string(),
            destination_name: "Camera Roll".to_string(),
            session_uri: session_uri.map(str::to_string),
            bytes_uploaded,
            drive_file_id: None,
            state,
            error_message: None,
            delete_after_upload: false,
            media_modified_epoch: None,
            created_at,
            updated_at: created_at,
        }
    }

    #[test]
    fn test_destination_crud_and_pin_ordering() {
        let db = Database::open_in_memory().expect("open in-memory db");

        let d1 = make_destination("dest-1", "folder-aaa", "First Folder", 1_700_000_001);
        let d2 = make_destination("dest-2", "folder-bbb", "Second Folder", 1_700_000_002);

        let inserted_1 = db.upsert_destination(&d1).expect("insert d1");
        assert_eq!(inserted_1.folder_id, "folder-aaa");
        let inserted_2 = db.upsert_destination(&d2).expect("insert d2");
        assert_eq!(inserted_2.folder_id, "folder-bbb");

        db.touch_destination("dest-1", 1_700_000_100)
            .expect("touch d1");
        db.toggle_pin_destination("dest-2", true).expect("pin d2");

        let list = db.list_destinations().expect("list destinations");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "dest-2");
        assert!(list[0].pinned);
        assert_eq!(list[1].id, "dest-1");

        let mut d2_updated =
            make_destination("dest-2-new-id", "folder-bbb", "Renamed Folder", 1_700_000_200);
        d2_updated.custom_label = Some("Work Clips".to_string());
        d2_updated.is_shared_drive = true;
        let upserted = db
            .upsert_destination(&d2_updated)
            .expect("upsert same folder_id");
        assert_eq!(upserted.id, "dest-2");
        assert_eq!(upserted.drive_name, "Renamed Folder");
        assert_eq!(upserted.custom_label.as_deref(), Some("Work Clips"));
        assert!(upserted.is_shared_drive);
        assert!(upserted.pinned);

        let list_after_upsert = db.list_destinations().expect("list after upsert");
        assert_eq!(list_after_upsert.len(), 2);

        let fetched = db
            .get_destination("dest-2")
            .expect("get destination")
            .expect("destination exists");
        assert_eq!(fetched.drive_name, "Renamed Folder");

        db.delete_destination("dest-2").expect("delete d2");
        assert!(db
            .get_destination("dest-2")
            .expect("get deleted")
            .is_none());
        assert_eq!(db.list_destinations().expect("list remaining").len(), 1);
    }

    #[test]
    fn test_recover_interrupted_transfers_preserves_session_uri() {
        let db = Database::open_in_memory().expect("open in-memory db");

        let uploading = make_transfer(
            "t-uploading",
            TransferState::Uploading,
            16_777_216,
            Some("https://www.googleapis.com/upload/drive/v3/files?upload_id=resume-xyz"),
            1_700_000_001,
        );
        let staging = make_transfer("t-staging", TransferState::Staging, 0, None, 1_700_000_002);
        let queued = make_transfer("t-queued", TransferState::Queued, 0, None, 1_700_000_003);
        let completed = make_transfer(
            "t-completed",
            TransferState::Completed,
            33_554_432,
            None,
            1_700_000_004,
        );

        db.insert_transfer(&uploading).expect("insert uploading");
        db.insert_transfer(&staging).expect("insert staging");
        db.insert_transfer(&queued).expect("insert queued");
        db.insert_transfer(&completed).expect("insert completed");

        let recovered = db
            .recover_interrupted_transfers()
            .expect("recover interrupted transfers");
        assert_eq!(recovered, 3);

        let got_uploading = db.get_transfer("t-uploading").unwrap().unwrap();
        assert_eq!(got_uploading.state, TransferState::Paused);
        assert_eq!(got_uploading.bytes_uploaded, 16_777_216);
        assert_eq!(
            got_uploading.session_uri.as_deref(),
            Some("https://www.googleapis.com/upload/drive/v3/files?upload_id=resume-xyz")
        );
        assert_eq!(
            got_uploading.staged_path.as_deref(),
            Some("C:\\staging\\t-uploading.mp4")
        );

        let got_staging = db.get_transfer("t-staging").unwrap().unwrap();
        assert_eq!(got_staging.state, TransferState::Paused);
        assert_eq!(
            got_staging.staged_path.as_deref(),
            Some("C:\\staging\\t-staging.mp4")
        );

        let got_queued = db.get_transfer("t-queued").unwrap().unwrap();
        assert_eq!(got_queued.state, TransferState::Paused);

        let got_completed = db.get_transfer("t-completed").unwrap().unwrap();
        assert_eq!(got_completed.state, TransferState::Completed);
    }

    #[test]
    fn test_settings_roundtrip_and_concurrency_clamp() {
        let db = Database::open_in_memory().expect("open in-memory db");

        let defaults = db.load_settings().expect("load default settings");
        assert_eq!(defaults, AppSettings::default());
        assert_eq!(defaults.max_concurrency, 2);
        assert!(defaults.skip_duplicates);
        assert!(defaults.adb_path.is_none());
        assert!(defaults.ffmpeg_path.is_none());
        assert!(defaults.staging_dir.is_none());

        let high = AppSettings {
            adb_path: Some("C:\\tools\\adb.exe".to_string()),
            ffmpeg_path: Some("C:\\tools\\ffmpeg.exe".to_string()),
            staging_dir: Some("D:\\CableDriveStaging".to_string()),
            max_concurrency: 9,
            skip_duplicates: false,
        };
        db.save_settings(&high).expect("save high concurrency");

        let loaded_high = db.load_settings().expect("load high concurrency");
        assert_eq!(loaded_high.max_concurrency, 3);
        assert_eq!(loaded_high.adb_path.as_deref(), Some("C:\\tools\\adb.exe"));
        assert_eq!(
            loaded_high.ffmpeg_path.as_deref(),
            Some("C:\\tools\\ffmpeg.exe")
        );
        assert_eq!(
            loaded_high.staging_dir.as_deref(),
            Some("D:\\CableDriveStaging")
        );
        assert!(!loaded_high.skip_duplicates);

        let low = AppSettings {
            max_concurrency: 0,
            ..AppSettings::default()
        };
        db.save_settings(&low).expect("save low concurrency");

        let loaded_low = db.load_settings().expect("load low concurrency");
        assert_eq!(loaded_low.max_concurrency, 1);
        assert!(loaded_low.adb_path.is_none());
        assert!(loaded_low.skip_duplicates);
    }

    #[test]
    fn test_transfer_progress_and_clear_completed() {
        let temp_dir = std::env::temp_dir().join(format!(
            "cabledrive-db-test-{}",
            uuid::Uuid::new_v4()
        ));
        let db_file = temp_dir.join("state.db");
        let db = Database::open(&db_file).expect("open file-backed db");

        let t1 = make_transfer("t-1", TransferState::Queued, 0, None, 1_700_000_001);
        let t2 = make_transfer("t-2", TransferState::Skipped, 0, None, 1_700_000_002);
        let t3 = make_transfer("t-3", TransferState::Cancelled, 0, None, 1_700_000_003);
        let t4 = make_transfer("t-4", TransferState::Failed, 1024, None, 1_700_000_004);

        db.insert_transfer(&t1).unwrap();
        db.insert_transfer(&t2).unwrap();
        db.insert_transfer(&t3).unwrap();
        db.insert_transfer(&t4).unwrap();

        db.update_transfer_progress(
            "t-1",
            TransferState::Completed,
            33_554_432,
            None,
            None,
            Some("drive-id-1"),
            None,
        )
        .unwrap();

        let listed = db.list_transfers().unwrap();
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[0].id, "t-4");

        let cleared = db.clear_completed_transfers().unwrap();
        assert_eq!(cleared, 3);

        let remaining = db.list_transfers().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "t-4");

        db.delete_transfer("t-4").unwrap();
        assert!(db.list_transfers().unwrap().is_empty());

        db.set_setting("custom_key", "custom_val").unwrap();
        assert_eq!(db.get_setting("custom_key").unwrap().as_deref(), Some("custom_val"));
        db.delete_setting("custom_key").unwrap();
        assert_eq!(db.get_setting("custom_key").unwrap(), None);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_delete_after_upload_migration_and_persistence() {
        let temp_dir = std::env::temp_dir().join(format!(
            "cabledrive-db-migrate-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_file = temp_dir.join("state.db");

        // Create legacy DB without `delete_after_upload` column
        {
            let legacy_conn = Connection::open(&db_file).expect("open legacy db");
            legacy_conn
                .execute_batch(
                    "CREATE TABLE transfer_tasks (
                         id TEXT PRIMARY KEY,
                         device_serial TEXT NOT NULL,
                         transport TEXT NOT NULL,
                         device_path TEXT NOT NULL,
                         filename TEXT NOT NULL,
                         mime_type TEXT NOT NULL,
                         total_bytes INTEGER NOT NULL,
                         staged_path TEXT,
                         destination_folder_id TEXT NOT NULL,
                         destination_name TEXT NOT NULL,
                         session_uri TEXT,
                         bytes_uploaded INTEGER NOT NULL DEFAULT 0,
                         drive_file_id TEXT,
                         state TEXT NOT NULL,
                         error_message TEXT,
                         created_at INTEGER NOT NULL,
                         updated_at INTEGER NOT NULL
                     );
                     INSERT INTO transfer_tasks (
                         id, device_serial, transport, device_path, filename, mime_type, total_bytes,
                         staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded,
                         drive_file_id, state, error_message, created_at, updated_at
                     ) VALUES (
                         'legacy-1', 'SER1', 'adb', '/sdcard/DCIM/old.jpg', 'old.jpg', 'image/jpeg', 1234,
                         NULL, 'folder-1', 'Camera', NULL, 1234, 'drive-old', 'completed', NULL, 1700000000, 1700000001
                     );",
                )
                .expect("seed legacy schema");
        }

        // Open with Database::open -> runs idempotent migration
        let db = Database::open(&db_file).expect("migrate legacy db");
        let legacy_row = db
            .get_transfer("legacy-1")
            .expect("read legacy row")
            .expect("legacy row exists");
        assert!(!legacy_row.delete_after_upload);

        // Re-opening again is idempotent
        drop(db);
        let db = Database::open(&db_file).expect("re-open migrated db");

        let mut move_task = make_transfer("move-1", TransferState::Queued, 0, None, 1_700_000_010);
        move_task.delete_after_upload = true;
        db.insert_transfer(&move_task).expect("insert move task");

        let mut copy_task = make_transfer("copy-1", TransferState::Queued, 0, None, 1_700_000_011);
        copy_task.delete_after_upload = false;
        db.insert_transfer(&copy_task).expect("insert copy task");

        let got_move = db.get_transfer("move-1").unwrap().unwrap();
        assert!(got_move.delete_after_upload);
        let got_copy = db.get_transfer("copy-1").unwrap().unwrap();
        assert!(!got_copy.delete_after_upload);

        let listed = db.list_transfers().unwrap();
        assert_eq!(listed.len(), 3);
        assert!(!listed[0].delete_after_upload); // copy-1 (newest)
        assert!(listed[1].delete_after_upload); // move-1
        assert!(!listed[2].delete_after_upload); // legacy-1

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
