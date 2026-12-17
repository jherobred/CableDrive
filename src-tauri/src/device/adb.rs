use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::device::transport::{classify_media_extension, is_excluded_media_path, make_media_id};
use crate::models::{DeviceConnectionState, DeviceInfo, MediaItem, MediaType, TransportMode};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ADB_SCAN_BATCH_SIZE: usize = 40;

const MEDIASTORE_IMAGES_URI: &str = "content://media/external/images/media";
const MEDIASTORE_VIDEO_URI: &str = "content://media/external/video/media";
const MEDIASTORE_IMAGES_PROJECTION: &str =
    "_data:_display_name:bucket_display_name:mime_type:_size:date_modified:datetaken:width:height";
const MEDIASTORE_VIDEO_PROJECTION: &str =
    "_data:_display_name:bucket_display_name:mime_type:_size:date_modified:datetaken:width:height:duration";

const MEDIASTORE_KEYS: &[&str] = &[
    "_data",
    "_display_name",
    "bucket_display_name",
    "mime_type",
    "_size",
    "date_modified",
    "datetaken",
    "width",
    "height",
    "duration",
];

const FALLBACK_FIND_SCRIPT: &str = concat!(
    "for root in /sdcard /storage/*; do ",
    "case \"$root\" in /storage/emulated|/storage/self) continue;; esac; ",
    "[ -d \"$root\" ] || continue; ",
    "for sub in DCIM Pictures Movies Download; do ",
    "dir=\"$root/$sub\"; ",
    "[ -d \"$dir\" ] || continue; ",
    "printf '::DIR::%s\\n' \"$dir\"; ",
    "find \"$dir\" -type f -exec stat -c '%s|%Y|%n' {} + 2>/dev/null; ",
    "done; ",
    "done"
);

fn adb_command(adb_path: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(adb_path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn adb_exe_name() -> &'static str {
    if cfg!(windows) {
        "adb.exe"
    } else {
        "adb"
    }
}

fn resolve_executable_candidate(candidate: &Path) -> Option<PathBuf> {
    if candidate.is_file() {
        return Some(candidate.to_path_buf());
    }
    if candidate.is_dir() {
        let nested = candidate.join(adb_exe_name());
        if nested.is_file() {
            return Some(nested);
        }
    }
    None
}

/// Discovers `adb.exe` checking explicit override first, then `PATH`, then `%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe`.
pub fn discover_adb_path(override_path: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = resolve_executable_candidate(Path::new(raw)) {
            return Some(found);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(adb_exe_name());
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let sdk_adb = PathBuf::from(local_app_data)
            .join("Android")
            .join("Sdk")
            .join("platform-tools")
            .join(adb_exe_name());
        if sdk_adb.is_file() {
            return Some(sdk_adb);
        }
    }

    None
}

/// Escapes a remote Android path into a quoted `--where "_data='...'"` argument for MediaStore `content` queries.
fn mediastore_data_where_arg(device_path: &str) -> String {
    let sql_escaped_path = device_path.replace('\'', "''");
    shell_single_quote(&format!("_data='{sql_escaped_path}'"))
}
/// Single-quotes a remote Android path for POSIX `/system/bin/sh` (`'` escaped as `'\''`).
pub fn shell_single_quote(path: &str) -> String {
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Parses `adb devices -l` stdout into normalized `DeviceInfo` entries.
pub fn parse_adb_devices_output(stdout: &str) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("List of devices attached")
            || line.starts_with('*')
        {
            continue;
        }

        let mut tokens = line.split_whitespace();
        let Some(serial) = tokens.next() else {
            continue;
        };
        let Some(state_str) = tokens.next() else {
            continue;
        };

        let mut model: Option<String> = None;
        let mut product: Option<String> = None;

        for token in tokens {
            if let Some(val) = token.strip_prefix("model:") {
                if !val.is_empty() {
                    model = Some(val.replace('_', " "));
                }
            } else if let Some(val) = token.strip_prefix("product:") {
                if !val.is_empty() {
                    product = Some(val.replace('_', " "));
                }
            }
        }

        let (state, message) = match state_str {
            "device" => (DeviceConnectionState::Connected, None),
            "unauthorized" | "authorizing" => (
                DeviceConnectionState::Unauthorized,
                Some("Unlock your phone and tap Allow on the USB debugging prompt.".to_string()),
            ),
            "offline" => (
                DeviceConnectionState::Offline,
                Some("Device is offline. Unplug and reconnect the USB cable.".to_string()),
            ),
            other => (
                DeviceConnectionState::Disconnected,
                Some(format!("ADB device state: {other}")),
            ),
        };

        devices.push(DeviceInfo {
            id: format!("adb:{serial}"),
            serial: serial.to_string(),
            model: model.or(product).unwrap_or_else(|| serial.to_string()),
            transport: TransportMode::Adb,
            state,
            message,
        });
    }

    devices
}

fn match_known_key_prefix(slice: &str) -> Option<&'static str> {
    MEDIASTORE_KEYS
        .iter()
        .copied()
        .find(|key| slice.starts_with(key) && slice[key.len()..].starts_with('='))
}

fn parse_mediastore_row_fields(line: &str) -> Option<HashMap<&'static str, &str>> {
    let trimmed = line.trim();
    let after_row = trimmed.strip_prefix("Row:")?.trim_start();
    let body = after_row
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start();

    let first_key = match_known_key_prefix(body)?;
    let mut boundaries: Vec<(usize, &'static str, usize)> = Vec::new();
    boundaries.push((0, first_key, first_key.len() + 1));

    for (comma_idx, _) in body.match_indices(", ") {
        let after_comma = &body[comma_idx + 2..];
        if let Some(key) = match_known_key_prefix(after_comma) {
            let val_start = comma_idx + 2 + key.len() + 1;
            boundaries.push((comma_idx, key, val_start));
        }
    }

    let mut fields = HashMap::new();
    for i in 0..boundaries.len() {
        let (_, key, val_start) = boundaries[i];
        let val_end = if i + 1 < boundaries.len() {
            boundaries[i + 1].0
        } else {
            body.len()
        };
        if val_start <= val_end {
            fields.insert(key, body[val_start..val_end].trim());
        }
    }

    Some(fields)
}

fn parent_dir_name(device_path: &str) -> String {
    let trimmed = device_path.trim_end_matches('/');
    let Some((parent, _)) = trimmed.rsplit_once('/') else {
        return "Unknown".to_string();
    };
    let name = parent.rsplit('/').next().unwrap_or("").trim();
    if name.is_empty() {
        "Unknown".to_string()
    } else {
        name.to_string()
    }
}

fn valid_row_field<'a>(fields: &HashMap<&'static str, &'a str>, key: &str) -> Option<&'a str> {
    fields
        .get(key)
        .copied()
        .map(str::trim)
        .filter(|val| !val.is_empty() && !val.eq_ignore_ascii_case("NULL"))
}

fn parse_mediastore_line(line: &str, serial: &str, media_type: MediaType) -> Option<MediaItem> {
    let fields = parse_mediastore_row_fields(line)?;
    let device_path = valid_row_field(&fields, "_data")?;
    if is_excluded_media_path(device_path) {
        return None;
    }

    let filename = valid_row_field(&fields, "_display_name")
        .unwrap_or_else(|| device_path.rsplit('/').next().unwrap_or(device_path));
    let row_mime = valid_row_field(&fields, "mime_type");

    let mime_type = match classify_media_extension(filename) {
        Some((_, canonical_mime)) => row_mime
            .filter(|m| m.contains('/'))
            .unwrap_or(canonical_mime)
            .to_string(),
        None => {
            // Keep extensionless MediaStore rows only if MediaStore provides a matching image/video MIME.
            let has_extension = filename
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(filename)
                .contains('.');
            match row_mime {
                Some(m)
                    if !has_extension && (m.starts_with("image/") || m.starts_with("video/")) =>
                {
                    m.to_string()
                }
                _ => return None,
            }
        }
    };

    let album = valid_row_field(&fields, "bucket_display_name")
        .map(ToString::to_string)
        .unwrap_or_else(|| parent_dir_name(device_path));

    let size_bytes = valid_row_field(&fields, "_size")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let date_taken_sec = valid_row_field(&fields, "datetaken")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&ms| ms > 0)
        .map(|ms| ms / 1000);

    let modified_epoch = date_taken_sec.unwrap_or_else(|| {
        valid_row_field(&fields, "date_modified")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
    });

    let width = valid_row_field(&fields, "width")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&w| w > 0);
    let height = valid_row_field(&fields, "height")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&h| h > 0);

    let duration_ms = if media_type == MediaType::Video {
        valid_row_field(&fields, "duration")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&d| d > 0)
    } else {
        None
    };

    Some(MediaItem {
        id: make_media_id(serial, device_path),
        device_serial: serial.to_string(),
        transport: TransportMode::Adb,
        device_path: device_path.to_string(),
        filename: filename.to_string(),
        album,
        media_type,
        mime_type,
        size_bytes,
        modified_epoch,
        duration_ms,
        width,
        height,
    })
}

/// Parses `adb shell content query` rows into `MediaItem` records without breaking on commas, spaces, apostrophes, or Unicode.
pub fn parse_mediastore_rows(stdout: &str, serial: &str, media_type: MediaType) -> Vec<MediaItem> {
    stdout
        .lines()
        .filter_map(|line| parse_mediastore_line(line, serial, media_type))
        .collect()
}

struct FallbackScanState {
    current_dir: String,
    batch: Vec<MediaItem>,
}

impl FallbackScanState {
    fn new() -> Self {
        Self {
            current_dir: "Phone".to_string(),
            batch: Vec::with_capacity(ADB_SCAN_BATCH_SIZE),
        }
    }

    fn process_line<F>(
        &mut self,
        raw_line: &str,
        serial: &str,
        items: &mut Vec<MediaItem>,
        seen_paths: &mut HashSet<String>,
        on_batch: &F,
    ) where
        F: Fn(Vec<MediaItem>, usize, &str),
    {
        let line = raw_line.trim_end_matches('\r');
        if let Some(dir) = line.strip_prefix("::DIR::") {
            if !self.batch.is_empty() {
                on_batch(
                    std::mem::take(&mut self.batch),
                    items.len(),
                    &self.current_dir,
                );
            }
            let folder_label = dir.rsplit('/').next().unwrap_or(dir);
            self.current_dir = if folder_label.is_empty() {
                dir.to_string()
            } else {
                folder_label.to_string()
            };
            on_batch(Vec::new(), items.len(), &self.current_dir);
            return;
        }

        let mut parts = line.splitn(3, '|');
        let (Some(size_str), Some(mtime_str), Some(device_path)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return;
        };
        let device_path = device_path.trim();
        if device_path.is_empty() || is_excluded_media_path(device_path) {
            return;
        }

        let filename = device_path.rsplit('/').next().unwrap_or(device_path);
        let Some((media_type, mime_type)) = classify_media_extension(filename) else {
            return;
        };
        if !seen_paths.insert(device_path.to_string()) {
            return;
        }

        let size_bytes = size_str.trim().parse::<u64>().unwrap_or(0);
        let modified_epoch = mtime_str.trim().parse::<i64>().unwrap_or(0);
        let album = parent_dir_name(device_path);

        let item = MediaItem {
            id: make_media_id(serial, device_path),
            device_serial: serial.to_string(),
            transport: TransportMode::Adb,
            device_path: device_path.to_string(),
            filename: filename.to_string(),
            album,
            media_type,
            mime_type: mime_type.to_string(),
            size_bytes,
            modified_epoch,
            duration_ms: None,
            width: None,
            height: None,
        };
        items.push(item.clone());
        self.batch.push(item);

        if self.batch.len() >= ADB_SCAN_BATCH_SIZE {
            on_batch(
                std::mem::take(&mut self.batch),
                items.len(),
                &self.current_dir,
            );
        }
    }

    fn finish<F>(mut self, total_count: usize, on_batch: &F)
    where
        F: Fn(Vec<MediaItem>, usize, &str),
    {
        on_batch(
            std::mem::take(&mut self.batch),
            total_count,
            &self.current_dir,
        );
    }
}

#[cfg(test)]
fn parse_find_stat_output<F>(stdout: &str, serial: &str, on_progress: &F) -> Vec<MediaItem>
where
    F: Fn(usize, &str),
{
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut state = FallbackScanState::new();
    let adapter = |_batch: Vec<MediaItem>, count: usize, dir: &str| {
        on_progress(count, dir);
    };

    for raw_line in stdout.lines() {
        state.process_line(raw_line, serial, &mut items, &mut seen_paths, &adapter);
    }
    state.finish(items.len(), &adapter);
    items
}

fn output_has_mediastore_error(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    combined.contains("error while accessing")
        || combined.contains("securityexception")
        || combined.contains("permission denial")
        || combined.contains("failure calling service")
        || combined.contains("exception occurred")
        || combined.contains("can't find service")
}

async fn stream_mediastore_lines<R, F>(
    reader: R,
    serial: &str,
    media_type: MediaType,
    folder_label: &str,
    items: &mut Vec<MediaItem>,
    seen_paths: &mut HashSet<String>,
    on_batch: &F,
) -> Result<(bool, Option<String>), String>
where
    R: AsyncRead + Unpin,
    F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
{
    let mut lines = BufReader::new(reader).lines();
    let mut explicit_empty = false;
    let mut error_banner: Option<String> = None;
    let mut batch = Vec::with_capacity(ADB_SCAN_BATCH_SIZE);

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("failed reading adb content query output: {e}"))?
    {
        if line.to_ascii_lowercase().contains("no result found") {
            explicit_empty = true;
        }
        if error_banner.is_none() && output_has_mediastore_error(&line, "") {
            error_banner = Some(line.trim().to_string());
        }
        if let Some(item) = parse_mediastore_line(&line, serial, media_type) {
            if seen_paths.insert(item.device_path.clone()) {
                items.push(item.clone());
                batch.push(item);
                if batch.len() >= ADB_SCAN_BATCH_SIZE {
                    on_batch(std::mem::take(&mut batch), items.len(), folder_label);
                }
            }
        }
    }

    on_batch(std::mem::take(&mut batch), items.len(), folder_label);
    Ok((explicit_empty, error_banner))
}

#[allow(clippy::too_many_arguments)]
async fn query_mediastore_streaming<F>(
    adb_path: &Path,
    serial: &str,
    uri: &str,
    projection: &str,
    media_type: MediaType,
    folder_label: &str,
    items: &mut Vec<MediaItem>,
    seen_paths: &mut HashSet<String>,
    on_batch: &F,
) -> Result<bool, String>
where
    F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
{
    let mut child = adb_command(adb_path)
        .kill_on_drop(true)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("content")
        .arg("query")
        .arg("--uri")
        .arg(uri)
        .arg("--projection")
        .arg(projection)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn adb content query: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "adb content query missing piped stdout".to_string())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "adb content query missing piped stderr".to_string())?;

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).into_owned()
    });

    let stream_res = stream_mediastore_lines(
        stdout,
        serial,
        media_type,
        folder_label,
        items,
        seen_paths,
        on_batch,
    )
    .await;

    let status = child
        .wait()
        .await
        .map_err(|e| format!("failed waiting for adb content query: {e}"))?;
    let stderr_str = stderr_task.await.unwrap_or_default();

    let (explicit_empty, error_banner) = stream_res?;
    if !status.success() || error_banner.is_some() || output_has_mediastore_error("", &stderr_str) {
        let msg = if !stderr_str.trim().is_empty() {
            stderr_str.trim().to_string()
        } else {
            error_banner.unwrap_or_else(|| format!("exit {status}"))
        };
        return Err(format!("MediaStore query failed ({uri}): {msg}"));
    }

    Ok(explicit_empty)
}

async fn stream_find_stat_lines<R, F>(
    reader: R,
    serial: &str,
    items: &mut Vec<MediaItem>,
    seen_paths: &mut HashSet<String>,
    on_batch: &F,
) -> Result<(), String>
where
    R: AsyncRead + Unpin,
    F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
{
    let mut lines = BufReader::new(reader).lines();
    let mut state = FallbackScanState::new();

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("failed reading adb fallback output: {e}"))?
    {
        state.process_line(&line, serial, items, seen_paths, on_batch);
    }

    state.finish(items.len(), on_batch);
    Ok(())
}

/// Lists connected, unauthorized, and offline devices reported by `adb devices -l`.
pub async fn list_adb_devices(adb_path: &Path) -> Result<Vec<DeviceInfo>, String> {
    let output = adb_command(adb_path)
        .arg("devices")
        .arg("-l")
        .output()
        .await
        .map_err(|e| format!("failed to execute adb devices -l: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "adb devices -l exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_adb_devices_output(&stdout))
}

/// Scans media over ADB using MediaStore first (internal + microSD) and falling back to `find + stat`,
/// streaming incremental batches as rows arrive.
pub async fn scan_adb_media<F>(
    adb_path: &Path,
    serial: &str,
    on_batch: F,
) -> Result<Vec<MediaItem>, String>
where
    F: Fn(Vec<MediaItem>, usize, &str) + Send + Sync,
{
    on_batch(Vec::new(), 0, "MediaStore");

    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut need_fallback = false;
    let mut img_explicit_empty = false;

    match query_mediastore_streaming(
        adb_path,
        serial,
        MEDIASTORE_IMAGES_URI,
        MEDIASTORE_IMAGES_PROJECTION,
        MediaType::Photo,
        "Photos",
        &mut items,
        &mut seen_paths,
        &on_batch,
    )
    .await
    {
        Ok(explicit_empty) => {
            img_explicit_empty = explicit_empty;
        }
        Err(_) => {
            need_fallback = true;
        }
    }

    let mut vid_explicit_empty = false;
    match query_mediastore_streaming(
        adb_path,
        serial,
        MEDIASTORE_VIDEO_URI,
        MEDIASTORE_VIDEO_PROJECTION,
        MediaType::Video,
        "Videos",
        &mut items,
        &mut seen_paths,
        &on_batch,
    )
    .await
    {
        Ok(explicit_empty) => {
            vid_explicit_empty = explicit_empty;
        }
        Err(_) => {
            need_fallback = true;
        }
    }

    // Some devices return empty output without an error banner if `content query` is restricted.
    if items.is_empty() && !(img_explicit_empty && vid_explicit_empty) {
        need_fallback = true;
    }

    if need_fallback {
        let mut child = adb_command(adb_path)
            .kill_on_drop(true)
            .arg("-s")
            .arg(serial)
            .arg("shell")
            .arg(FALLBACK_FIND_SCRIPT)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to run adb fallback scan: {e}"))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "adb fallback scan missing piped stdout".to_string())?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| "adb fallback scan missing piped stderr".to_string())?;

        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });

        let stream_res =
            stream_find_stat_lines(stdout, serial, &mut items, &mut seen_paths, &on_batch).await;
        let status = child
            .wait()
            .await
            .map_err(|e| format!("failed waiting for adb fallback scan: {e}"))?;
        let stderr_str = stderr_task.await.unwrap_or_default();

        if let Err(err) = stream_res {
            if items.is_empty() {
                return Err(err);
            }
        }
        if !status.success() && items.is_empty() {
            return Err(format!(
                "ADB media scan failed (MediaStore unavailable and fallback exited with {}): {}",
                status,
                stderr_str.trim()
            ));
        }
    }

    items.sort_by(|a, b| {
        b.modified_epoch
            .cmp(&a.modified_epoch)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    on_batch(Vec::new(), items.len(), "Complete");
    Ok(items)
}

/// Pulls a file read-only from the Android device to `dest_path` using `adb pull`.
pub async fn pull_adb_file(
    adb_path: &Path,
    serial: &str,
    device_path: &str,
    dest_path: &Path,
) -> Result<(), String> {
    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
        }
    }

    let output = adb_command(adb_path)
        .kill_on_drop(true)
        .arg("-s")
        .arg(serial)
        .arg("pull")
        .arg(device_path)
        .arg(dest_path)
        .output()
        .await
        .map_err(|e| format!("failed to spawn adb pull: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(format!(
            "adb pull failed for {device_path} (exit {}): {detail}",
            output.status
        ));
    }

    Ok(())
}

/// Deletes a verified file from the Android device over ADB, confirms absence,
/// and best-effort purges its MediaStore row so Android Gallery updates immediately.
pub async fn delete_adb_file(
    adb_path: &Path,
    serial: &str,
    device_path: &str,
) -> Result<(), String> {
    if device_path.trim().is_empty() {
        return Err("ADB device path must not be empty.".to_string());
    }

    let quoted_path = shell_single_quote(device_path);
    let rm_output = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("rm")
        .arg("-f")
        .arg(&quoted_path)
        .output()
        .await
        .map_err(|e| format!("failed to spawn adb shell rm for {device_path}: {e}"))?;

    if !rm_output.status.success() {
        let stderr = String::from_utf8_lossy(&rm_output.stderr);
        let stdout = String::from_utf8_lossy(&rm_output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(format!(
            "adb shell rm failed for {device_path} (exit {}): {detail}",
            rm_output.status
        ));
    }

    let check_output = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("test")
        .arg("!")
        .arg("-e")
        .arg(&quoted_path)
        .output()
        .await
        .map_err(|e| format!("failed to verify deletion of {device_path}: {e}"))?;

    if !check_output.status.success() {
        let stderr = String::from_utf8_lossy(&check_output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("File still exists on device after delete: {device_path}")
        } else {
            format!("Could not verify deletion of {device_path}: {detail}")
        });
    }

    let where_file = mediastore_data_where_arg(device_path);
    let _ = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("content")
        .arg("delete")
        .arg("--uri")
        .arg("content://media/external/file")
        .arg("--where")
        .arg(where_file)
        .output()
        .await;

    Ok(())
}
pub async fn open_adb_file_stream(
    adb_path: &Path,
    serial: &str,
    device_path: &str,
) -> Result<tokio::process::Child, String> {
    let quoted_path = shell_single_quote(device_path);
    adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("exec-out")
        .arg("cat")
        .arg(quoted_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn adb exec-out stream for {device_path}: {e}"))
}

/// Pulls up to `max_bytes` from the head of a remote Android file into `dest_path` using `dd`.
pub async fn pull_adb_file_head(
    adb_path: &Path,
    serial: &str,
    device_path: &str,
    max_bytes: u64,
    dest_path: &Path,
) -> Result<u64, String> {
    const MIB: u64 = 1_048_576;

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
        }
    }

    if max_bytes == 0 {
        tokio::fs::File::create(dest_path)
            .await
            .map_err(|e| format!("failed to create {}: {e}", dest_path.display()))?;
        return Ok(0);
    }

    let max_mb = max_bytes.div_ceil(MIB).max(1);
    let quoted_path = shell_single_quote(device_path);

    let mut child = adb_command(adb_path)
        .kill_on_drop(true)
        .arg("-s")
        .arg(serial)
        .arg("exec-out")
        .arg("dd")
        .arg(format!("if={quoted_path}"))
        .arg("bs=1048576")
        .arg(format!("count={max_mb}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn adb dd head pull for {device_path}: {e}"))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "adb dd child missing piped stdout".to_string())?;

    let mut file = tokio::fs::File::create(dest_path)
        .await
        .map_err(|e| format!("failed to create {}: {e}", dest_path.display()))?;

    let mut buf = vec![0u8; 64 * 1024];
    let mut total_written: u64 = 0;
    let mut reached_eof = false;

    while total_written < max_bytes {
        let remaining = (max_bytes - total_written) as usize;
        let to_read = buf.len().min(remaining);
        match stdout.read(&mut buf[..to_read]).await {
            Ok(0) => {
                reached_eof = true;
                break;
            }
            Ok(n) => {
                if let Err(e) = file.write_all(&buf[..n]).await {
                    drop(file);
                    let _ = tokio::fs::remove_file(dest_path).await;
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Err(format!("failed to write {}: {e}", dest_path.display()));
                }
                total_written += n as u64;
            }
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(dest_path).await;
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(format!("failed reading adb dd stream for {device_path}: {e}"));
            }
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(dest_path).await;
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Err(format!("failed flushing {}: {e}", dest_path.display()));
    }
    drop(file);

    if reached_eof {
        let status = child
            .wait()
            .await
            .map_err(|e| format!("failed waiting for adb dd process: {e}"))?;
        if !status.success() {
            let _ = tokio::fs::remove_file(dest_path).await;
            return Err(format!(
                "adb dd head pull failed for {device_path} (exit {status})"
            ));
        }
    } else if max_bytes % MIB == 0 {
        let mut probe = [0u8; 1];
        match stdout.read(&mut probe).await {
            Ok(0) => {
                let status = child
                    .wait()
                    .await
                    .map_err(|e| format!("failed waiting for adb dd process: {e}"))?;
                if !status.success() {
                    let _ = tokio::fs::remove_file(dest_path).await;
                    return Err(format!(
                        "adb dd head pull failed for {device_path} (exit {status})"
                    ));
                }
            }
            _ => {
                drop(stdout);
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
        }
    } else {
        drop(stdout);
        let _ = child.start_kill();
        let _ = child.wait().await;
    }

    Ok(total_written)
}

fn parse_first_mediastore_value(stdout: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(after_row) = trimmed.strip_prefix("Row:") else {
            continue;
        };
        let body = after_row
            .trim_start()
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start();
        if let Some(val) = body.strip_prefix(&needle) {
            let clean = val.trim();
            if !clean.is_empty() && !clean.eq_ignore_ascii_case("NULL") {
                return Some(clean.to_string());
            }
        }
    }
    None
}

/// Best-effort lookup of Android's cached MediaStore thumbnail bytes; returns `Ok(None)` cleanly when unavailable.
pub async fn pull_adb_mediastore_thumbnail(
    adb_path: &Path,
    serial: &str,
    device_path: &str,
    media_type: MediaType,
) -> Result<Option<Vec<u8>>, String> {
    let (media_uri, thumb_uri, fk_col) = match media_type {
        MediaType::Photo => (
            MEDIASTORE_IMAGES_URI,
            "content://media/external/images/thumbnails",
            "image_id",
        ),
        MediaType::Video => (
            MEDIASTORE_VIDEO_URI,
            "content://media/external/video/thumbnails",
            "video_id",
        ),
    };

    let where_media = mediastore_data_where_arg(device_path);
    let id_output = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("content")
        .arg("query")
        .arg("--uri")
        .arg(media_uri)
        .arg("--projection")
        .arg("_id")
        .arg("--where")
        .arg(where_media)
        .output()
        .await;

    let Ok(id_output) = id_output else {
        return Ok(None);
    };
    if !id_output.status.success() {
        return Ok(None);
    }
    let id_stdout = String::from_utf8_lossy(&id_output.stdout);
    let Some(media_id) = parse_first_mediastore_value(&id_stdout, "_id") else {
        return Ok(None);
    };
    if media_id.parse::<u64>().is_err() {
        return Ok(None);
    }

    let where_thumb = shell_single_quote(&format!("{fk_col}={media_id}"));
    let thumb_output = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("shell")
        .arg("content")
        .arg("query")
        .arg("--uri")
        .arg(thumb_uri)
        .arg("--projection")
        .arg("_data")
        .arg("--where")
        .arg(where_thumb)
        .output()
        .await;

    let Ok(thumb_output) = thumb_output else {
        return Ok(None);
    };
    if !thumb_output.status.success() {
        return Ok(None);
    }
    let thumb_stdout = String::from_utf8_lossy(&thumb_output.stdout);
    let Some(thumb_path) = parse_first_mediastore_value(&thumb_stdout, "_data") else {
        return Ok(None);
    };

    let bytes_output = adb_command(adb_path)
        .arg("-s")
        .arg(serial)
        .arg("exec-out")
        .arg("cat")
        .arg(shell_single_quote(&thumb_path))
        .output()
        .await;

    let Ok(bytes_output) = bytes_output else {
        return Ok(None);
    };
    if !bytes_output.status.success() || bytes_output.stdout.is_empty() {
        return Ok(None);
    }

    // Guard against shell/cat plain-text errors leaked onto stdout on some Android builds.
    if bytes_output.stdout.starts_with(b"cat:") || bytes_output.stdout.starts_with(b"/system/bin/sh:")
    {
        return Ok(None);
    }

    Ok(Some(bytes_output.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DeviceConnectionState, TransportMode};

    #[test]
    fn test_parse_adb_devices_connected_and_unauthorized() {
        let sample = "\
List of devices attached
* daemon not running; starting now at tcp:5037
* daemon started successfully
3A141FDH200123         device product:shiba model:Pixel_8 device:shiba transport_id:1
R5CW999XYZ             unauthorized usb:1-2 transport_id:2
OFFLINE001             offline usb:1-3 transport_id:3
";

        let devices = parse_adb_devices_output(sample);
        assert_eq!(devices.len(), 3);

        assert_eq!(devices[0].id, "adb:3A141FDH200123");
        assert_eq!(devices[0].serial, "3A141FDH200123");
        assert_eq!(devices[0].model, "Pixel 8");
        assert_eq!(devices[0].transport, TransportMode::Adb);
        assert_eq!(devices[0].state, DeviceConnectionState::Connected);
        assert_eq!(devices[0].message, None);

        assert_eq!(devices[1].id, "adb:R5CW999XYZ");
        assert_eq!(devices[1].serial, "R5CW999XYZ");
        assert_eq!(devices[1].state, DeviceConnectionState::Unauthorized);
        assert_eq!(
            devices[1].message.as_deref(),
            Some("Unlock your phone and tap Allow on the USB debugging prompt.")
        );

        assert_eq!(devices[2].id, "adb:OFFLINE001");
        assert_eq!(devices[2].serial, "OFFLINE001");
        assert_eq!(devices[2].state, DeviceConnectionState::Offline);
        assert_eq!(
            devices[2].message.as_deref(),
            Some("Device is offline. Unplug and reconnect the USB cable.")
        );
    }

    #[test]
    fn test_parse_mediastore_rows_handles_spaces_unicode_sd_card_and_excludes_thumbnails() {
        let video_rows = "\
Row: 0 _data=/storage/9C33-6BBD/DCIM/Camera/Mom's 4K Clip (2026) \u{1F3A5}.mp4, _display_name=Mom's 4K Clip (2026) \u{1F3A5}.mp4, bucket_display_name=Camera, mime_type=video/mp4, _size=104857600, date_modified=1765972800, datetaken=1765972800123, width=3840, height=2160, duration=124500
";
        let videos = parse_mediastore_rows(video_rows, "SER123", MediaType::Video);
        assert_eq!(videos.len(), 1);
        let vid = &videos[0];
        assert_eq!(
            vid.device_path,
            "/storage/9C33-6BBD/DCIM/Camera/Mom's 4K Clip (2026) \u{1F3A5}.mp4"
        );
        assert_eq!(vid.filename, "Mom's 4K Clip (2026) \u{1F3A5}.mp4");
        assert_eq!(vid.album, "Camera");
        assert_eq!(vid.media_type, MediaType::Video);
        assert_eq!(vid.mime_type, "video/mp4");
        assert_eq!(vid.size_bytes, 104_857_600);
        assert_eq!(vid.modified_epoch, 1_765_972_800);
        assert_eq!(vid.duration_ms, Some(124_500));
        assert_eq!(vid.width, Some(3840));
        assert_eq!(vid.height, Some(2160));

        let image_rows = "\
Row: 0 _data=/sdcard/DCIM/Vacations/Beach, Sunset.jpg, _display_name=Beach, Sunset.jpg, bucket_display_name=Vacations, mime_type=image/jpeg, _size=4123456, date_modified=1765900000, datetaken=NULL, width=4032, height=3024
Row: 1 _data=/sdcard/DCIM/.thumbnails/123.jpg, _display_name=123.jpg, bucket_display_name=.thumbnails, mime_type=image/jpeg, _size=12000, date_modified=1765900000, datetaken=NULL, width=256, height=256
";
        let photos = parse_mediastore_rows(image_rows, "SER123", MediaType::Photo);
        assert_eq!(photos.len(), 1);
        assert_eq!(photos[0].filename, "Beach, Sunset.jpg");
        assert_eq!(photos[0].album, "Vacations");
        assert_eq!(photos[0].modified_epoch, 1_765_900_000);
        assert_eq!(photos[0].duration_ms, None);
    }

    #[test]
    fn test_shell_single_quote_escapes_apostrophes() {
        assert_eq!(
            shell_single_quote("/sdcard/DCIM/Mom's video.mp4"),
            "'/sdcard/DCIM/Mom'\\''s video.mp4'"
        );
    }

    #[test]
    fn test_parse_find_stat_fallback_and_discover_override() {
        let stat_out = "\
::DIR::/sdcard/DCIM
4123456|1765900000|/sdcard/DCIM/Camera/Sun & Sea (1).JPG
1200|1765900001|/sdcard/DCIM/.thumbnails/999.jpg
999|1765900002|/sdcard/DCIM/Camera/notes.txt
::DIR::/storage/9C33-6BBD/Movies
88888888|1765972800|/storage/9C33-6BBD/Movies/Clip|Part1.mp4
";
        let progress_calls = std::sync::Mutex::new(Vec::new());
        let items = parse_find_stat_output(stat_out, "SER99", &|count, folder| {
            progress_calls
                .lock()
                .expect("lock progress")
                .push((count, folder.to_string()));
        });
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].filename, "Sun & Sea (1).JPG");
        assert_eq!(items[0].album, "Camera");
        assert_eq!(items[0].media_type, MediaType::Photo);
        assert_eq!(items[0].size_bytes, 4_123_456);
        assert_eq!(items[1].device_path, "/storage/9C33-6BBD/Movies/Clip|Part1.mp4");
        assert_eq!(items[1].album, "Movies");
        assert_eq!(items[1].media_type, MediaType::Video);
        assert!(!progress_calls.lock().expect("lock progress").is_empty());

        let temp_dir = std::env::temp_dir().join(format!("cabledrive-adb-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let fake_adb = temp_dir.join(adb_exe_name());
        std::fs::write(&fake_adb, b"stub").expect("write stub adb");
        let found = discover_adb_path(Some(&fake_adb.to_string_lossy()));
        assert_eq!(found.as_deref(), Some(fake_adb.as_path()));
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn test_stream_mediastore_and_find_stat_flush_batches_of_40() {
        let mut mediastore_rows = String::new();
        for i in 0..45 {
            mediastore_rows.push_str(&format!(
                "Row: {i} _data=/sdcard/DCIM/Camera/IMG_{i:04}.jpg, _display_name=IMG_{i:04}.jpg, bucket_display_name=Camera, mime_type=image/jpeg, _size=1024, date_modified=1765900000, datetaken=NULL, width=1920, height=1080\n"
            ));
        }

        let batches = std::sync::Mutex::new(Vec::<(usize, usize, String)>::new());
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let (empty, err_banner) = stream_mediastore_lines(
            std::io::Cursor::new(mediastore_rows.into_bytes()),
            "SER1",
            MediaType::Photo,
            "Photos",
            &mut items,
            &mut seen,
            &|batch, scanned, folder| {
                batches
                    .lock()
                    .unwrap()
                    .push((batch.len(), scanned, folder.to_string()));
            },
        )
        .await
        .expect("stream mediastore lines");

        assert!(!empty);
        assert_eq!(err_banner, None);
        assert_eq!(items.len(), 45);
        assert_eq!(
            *batches.lock().unwrap(),
            vec![
                (40, 40, "Photos".to_string()),
                (5, 45, "Photos".to_string()),
            ]
        );

        let mut stat_rows = String::from("::DIR::/sdcard/DCIM\n");
        for i in 0..42 {
            stat_rows.push_str(&format!("2048|1765900000|/sdcard/DCIM/Camera/CLIP_{i:04}.mp4\n"));
        }
        let stat_batches = std::sync::Mutex::new(Vec::<(usize, usize, String)>::new());
        let mut stat_items = Vec::new();
        let mut stat_seen = HashSet::new();
        stream_find_stat_lines(
            std::io::Cursor::new(stat_rows.into_bytes()),
            "SER1",
            &mut stat_items,
            &mut stat_seen,
            &|batch, scanned, folder| {
                stat_batches
                    .lock()
                    .unwrap()
                    .push((batch.len(), scanned, folder.to_string()));
            },
        )
        .await
        .expect("stream find stat lines");

        assert_eq!(stat_items.len(), 42);
        assert_eq!(
            *stat_batches.lock().unwrap(),
            vec![
                (0, 0, "DCIM".to_string()),
                (40, 40, "DCIM".to_string()),
                (2, 42, "DCIM".to_string()),
            ]
        );

        assert_eq!(
            mediastore_data_where_arg("/sdcard/DCIM/Mom's Photo.jpg"),
            "'_data='\\''/sdcard/DCIM/Mom'\\'''\\''s Photo.jpg'\\'''"
        );
    }
}
