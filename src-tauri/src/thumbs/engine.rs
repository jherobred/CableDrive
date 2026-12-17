use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::SystemTime;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::ExtendedColorType;
use sha2::{Digest, Sha256};

use crate::device::manager::DeviceManager;
use crate::models::{MediaItem, MediaType, TransportMode};

pub const THUMB_MAX_EDGE: u32 = 240;
pub const THUMB_JPEG_QUALITY: u8 = 75;
pub const PREVIEW_MAX_EDGE: u32 = 2400;
pub const PREVIEW_JPEG_QUALITY: u8 = 88;
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 500 * 1024 * 1024;
pub const DEFAULT_PREVIEW_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_DIRECT_PHOTO_PULL_BYTES: u64 = 150 * 1024 * 1024;
pub const MAX_DIRECT_VIDEO_THUMB_PULL_BYTES: u64 = 300 * 1024 * 1024;
pub const ADB_VIDEO_HEAD_PROBE_BYTES: u64 = 8 * 1024 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn ffmpeg_command(ffmpeg_path: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(ffmpeg_path);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn ffmpeg_exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

fn resolve_executable_candidate(candidate: &Path) -> Option<PathBuf> {
    if candidate.is_file() {
        return Some(candidate.to_path_buf());
    }
    if candidate.is_dir() {
        let nested = candidate.join(ffmpeg_exe_name());
        if nested.is_file() {
            return Some(nested);
        }
    }
    None
}

fn sorted_dir_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort_by(|a, b| b.cmp(a));
    paths
}

fn find_winget_ffmpeg(local_app_data: &Path) -> Option<PathBuf> {
    let winget_dir = local_app_data.join("Microsoft").join("WinGet");
    let link_candidate = winget_dir.join("Links").join(ffmpeg_exe_name());
    if link_candidate.is_file() {
        return Some(link_candidate);
    }

    let packages_dir = winget_dir.join("Packages");
    if !packages_dir.is_dir() {
        return None;
    }

    for pkg_dir in sorted_dir_paths(&packages_dir) {
        if !pkg_dir.is_dir() {
            continue;
        }
        let Some(pkg_name) = pkg_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !pkg_name.to_ascii_lowercase().contains("ffmpeg") {
            continue;
        }

        for sub_dir in sorted_dir_paths(&pkg_dir) {
            if !sub_dir.is_dir() {
                continue;
            }
            let bin_candidate = sub_dir.join("bin").join(ffmpeg_exe_name());
            if bin_candidate.is_file() {
                return Some(bin_candidate);
            }
            let flat_candidate = sub_dir.join(ffmpeg_exe_name());
            if flat_candidate.is_file() {
                return Some(flat_candidate);
            }
        }

        let pkg_bin = pkg_dir.join("bin").join(ffmpeg_exe_name());
        if pkg_bin.is_file() {
            return Some(pkg_bin);
        }
        let pkg_flat = pkg_dir.join(ffmpeg_exe_name());
        if pkg_flat.is_file() {
            return Some(pkg_flat);
        }
    }

    None
}

fn discover_ffmpeg_path_with_local_app_data(
    override_path: Option<&str>,
    local_app_data: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(raw) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = resolve_executable_candidate(Path::new(raw)) {
            return Some(found);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(ffmpeg_exe_name());
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(base) = local_app_data {
        if let Some(found) = find_winget_ffmpeg(base) {
            return Some(found);
        }
    }

    None
}

/// Discovers `ffmpeg.exe` / `ffmpeg`, checking explicit override, `PATH`, and WinGet install locations.
pub fn discover_ffmpeg_path(override_path: Option<&str>) -> Option<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    discover_ffmpeg_path_with_local_app_data(override_path, local_app_data.as_deref())
}

/// Computes the deterministic 64-char lowercase SHA-256 hex cache key for a media item version.
pub fn cache_key(
    serial: &str,
    device_path: &str,
    modified_epoch: i64,
    size_bytes: u64,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serial.as_bytes());
    hasher.update(b"\0");
    hasher.update(device_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(modified_epoch.to_le_bytes());
    hasher.update(b"\0");
    hasher.update(size_bytes.to_le_bytes());
    hex::encode(hasher.finalize())
}

/// Validates `<64 lowercase hex chars>.jpg` to prevent path traversal in `thumb://` requests.
pub fn is_valid_cache_filename(filename: &str) -> bool {
    let Some(stem) = filename.strip_suffix(".jpg") else {
        return false;
    };
    stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn encode_jpeg_with_bounds(
    image_bytes: &[u8],
    max_edge: u32,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let img =
        image::load_from_memory(image_bytes).map_err(|e| format!("failed to decode image: {e}"))?;
    let resized = if img.width() > max_edge || img.height() > max_edge {
        img.resize(max_edge, max_edge, FilterType::Triangle)
    } else {
        img
    };

    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("failed to encode JPEG: {e}"))?;
    Ok(out)
}

/// Decodes image bytes, scales down to `THUMB_MAX_EDGE` preserving aspect ratio, and encodes JPEG q75.
pub fn encode_jpeg_thumbnail(image_bytes: &[u8]) -> Result<Vec<u8>, String> {
    encode_jpeg_with_bounds(image_bytes, THUMB_MAX_EDGE, THUMB_JPEG_QUALITY)
}

fn encode_jpeg_preview(image_bytes: &[u8]) -> Result<Vec<u8>, String> {
    encode_jpeg_with_bounds(image_bytes, PREVIEW_MAX_EDGE, PREVIEW_JPEG_QUALITY)
}

fn find_jpeg_end(slice: &[u8]) -> Option<usize> {
    if !slice.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }

    let mut pos = 2usize;
    while pos + 1 < slice.len() {
        if slice[pos] != 0xFF {
            return None;
        }
        while pos < slice.len() && slice[pos] == 0xFF {
            pos += 1;
        }
        if pos >= slice.len() {
            return None;
        }

        let marker = slice[pos];
        pos += 1;

        match marker {
            0x00 | 0xD8 => return None,
            0xD9 => return Some(pos),
            // Reject lossless JPEG (SOF3/7/11/15) used for RAW Bayer sensor data in DNG/CR2.
            0xC3 | 0xC7 | 0xCB | 0xCF => return None,
            0xD0..=0xD7 | 0x01 => continue,
            0xDA => {
                if pos + 2 > slice.len() {
                    return None;
                }
                let seg_len = u16::from_be_bytes([slice[pos], slice[pos + 1]]) as usize;
                if seg_len < 2 || pos + seg_len > slice.len() {
                    return None;
                }
                pos += seg_len;

                while pos + 1 < slice.len() {
                    if slice[pos] == 0xFF {
                        let next = slice[pos + 1];
                        if next == 0x00 || (0xD0..=0xD7).contains(&next) {
                            pos += 2;
                            continue;
                        }
                        if next == 0xFF {
                            pos += 1;
                            continue;
                        }
                        break;
                    }
                    pos += 1;
                }
            }
            _ => {
                if pos + 2 > slice.len() {
                    return None;
                }
                let seg_len = u16::from_be_bytes([slice[pos], slice[pos + 1]]) as usize;
                if seg_len < 2 || pos + seg_len > slice.len() {
                    return None;
                }
                pos += seg_len;
            }
        }
    }

    None
}

/// Scans RAW/DNG bytes for embedded JPEGs and returns the largest valid decoded JPEG payload.
pub fn extract_largest_embedded_jpeg(raw_bytes: &[u8]) -> Option<Vec<u8>> {
    let mut best: Option<(u64, usize, &[u8])> = None;
    let mut idx = 0usize;

    while idx + 3 < raw_bytes.len() {
        let Some(rel) = raw_bytes[idx..].iter().position(|&b| b == 0xFF) else {
            break;
        };
        idx += rel;
        if idx + 3 >= raw_bytes.len() {
            break;
        }
        if raw_bytes[idx + 1] != 0xD8 || raw_bytes[idx + 2] != 0xFF {
            idx += 1;
            continue;
        }

        if let Some(len) = find_jpeg_end(&raw_bytes[idx..]) {
            let candidate = &raw_bytes[idx..idx + len];
            if let Ok(img) = image::load_from_memory(candidate) {
                let width = u64::from(img.width());
                let height = u64::from(img.height());
                if width > 0 && height > 0 {
                    let score = (width.saturating_mul(height), candidate.len());
                    let replace = match best {
                        Some((best_area, best_len, _)) => score > (best_area, best_len),
                        None => true,
                    };
                    if replace {
                        best = Some((score.0, score.1, candidate));
                    }
                    idx += len;
                    continue;
                }
            }
        }

        idx += 3;
    }

    best.map(|(_, _, slice)| slice.to_vec())
}

async fn run_ffmpeg_single_frame_with_bounds(
    ffmpeg: &Path,
    seek_arg: Option<&str>,
    input_path: &Path,
    output_path: &Path,
    max_edge: u32,
    quality_scale: &str,
) -> Result<bool, String> {
    let scale_filter = format!(
        "scale='if(gt(iw,ih),min({max_edge},iw),-2)':'if(gt(iw,ih),-2,min({max_edge},ih))'"
    );
    let mut cmd = ffmpeg_command(ffmpeg);
    cmd.arg("-y");
    if let Some(seek) = seek_arg {
        cmd.arg("-ss").arg(seek);
    }
    let status = cmd
        .arg("-i")
        .arg(input_path)
        .arg("-frames:v")
        .arg("1")
        .arg("-vf")
        .arg(&scale_filter)
        .arg("-q:v")
        .arg(quality_scale)
        .arg(output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map_err(|e| format!("failed to spawn ffmpeg ({}): {e}", ffmpeg.display()))?;

    if status.success() && is_nonempty_file(output_path) {
        return Ok(true);
    }

    let _ = std::fs::remove_file(output_path);
    Ok(false)
}

async fn run_ffmpeg_single_frame(
    ffmpeg: &Path,
    seek_arg: Option<&str>,
    input_path: &Path,
    output_path: &Path,
) -> Result<bool, String> {
    run_ffmpeg_single_frame_with_bounds(
        ffmpeg,
        seek_arg,
        input_path,
        output_path,
        THUMB_MAX_EDGE,
        "5",
    )
    .await
}

async fn run_ffmpeg_preview_frame(
    ffmpeg: &Path,
    input_path: &Path,
    output_path: &Path,
) -> Result<bool, String> {
    run_ffmpeg_single_frame_with_bounds(
        ffmpeg,
        None,
        input_path,
        output_path,
        PREVIEW_MAX_EDGE,
        "2",
    )
    .await
}

/// Extracts a JPEG video thumbnail via `ffmpeg` (`-ss 00:00:01` with `-ss 0` fallback). Returns `Ok(None)` if `ffmpeg` is missing.
pub async fn extract_video_frame_with_ffmpeg(
    ffmpeg_path: Option<&Path>,
    input_path: &Path,
    output_path: &Path,
) -> Result<Option<PathBuf>, String> {
    let Some(ffmpeg) = ffmpeg_path.filter(|p| p.is_file()) else {
        return Ok(None);
    };

    ensure_parent_dir(output_path)?;

    if run_ffmpeg_single_frame(ffmpeg, Some("00:00:01"), input_path, output_path).await? {
        return Ok(Some(output_path.to_path_buf()));
    }

    if run_ffmpeg_single_frame(ffmpeg, Some("0"), input_path, output_path).await? {
        return Ok(Some(output_path.to_path_buf()));
    }

    Ok(None)
}

struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or_else(|| Path::new(""))
    }

    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
        }
    }
    Ok(())
}

fn is_nonempty_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

fn touch_mtime(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn is_jpg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("jpg"))
        .unwrap_or(false)
}

fn is_raw_extension(ext: &str) -> bool {
    matches!(
        ext,
        "dng" | "arw" | "cr2" | "cr3" | "nef" | "orf" | "raf" | "rw2" | "raw"
    )
}

fn is_browser_native_photo_extension(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "avif"
    )
}

fn is_video_extension(ext: &str) -> bool {
    matches!(
        ext,
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "3gp" | "3g2" | "avi" | "ts" | "mts"
    )
}

fn sanitized_extension(item: &MediaItem) -> String {
    let candidate = item
        .filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&item.filename)
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .or_else(|| {
            item.device_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&item.device_path)
                .rsplit_once('.')
                .map(|(_, ext)| ext)
        })
        .unwrap_or("jpg");

    let clean: String = candidate
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .take(10)
        .collect();

    if clean.is_empty() {
        "jpg".to_string()
    } else {
        clean
    }
}

pub struct ThumbnailEngine {
    cache_dir: PathBuf,
    max_bytes: u64,
    ffmpeg_override: RwLock<Option<String>>,
    in_flight: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
}

impl ThumbnailEngine {
    pub fn new(cache_dir: PathBuf, max_bytes: u64, ffmpeg_override: Option<String>) -> Self {
        Self {
            cache_dir,
            max_bytes,
            ffmpeg_override: RwLock::new(ffmpeg_override),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_ffmpeg_override(&self, override_path: Option<String>) {
        let mut guard = self
            .ffmpeg_override
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = override_path;
    }

    pub fn ffmpeg_path(&self) -> Option<PathBuf> {
        let guard = self
            .ffmpeg_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        discover_ffmpeg_path(guard.as_deref())
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    fn acquire_in_flight_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = map.get(key).and_then(Weak::upgrade) {
            return existing;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        map.insert(key.to_string(), Arc::downgrade(&lock));
        if map.len() > 256 {
            map.retain(|_, weak| weak.strong_count() > 0);
        }
        lock
    }

    fn make_temp_path_in(cache_dir: &Path, key: &str, ext: &str) -> Result<PathBuf, String> {
        let tmp_dir = cache_dir.join("tmp");
        std::fs::create_dir_all(&tmp_dir).map_err(|e| {
            format!(
                "failed to create thumbnail temp directory {}: {e}",
                tmp_dir.display()
            )
        })?;
        Ok(tmp_dir.join(format!("{key}-{}.{ext}", uuid::Uuid::new_v4())))
    }

    fn make_temp_path(&self, key: &str, ext: &str) -> Result<PathBuf, String> {
        Self::make_temp_path_in(&self.cache_dir, key, ext)
    }

    fn write_bytes_atomically_in(
        cache_dir: &Path,
        dest_path: &Path,
        bytes: &[u8],
    ) -> Result<(), String> {
        ensure_parent_dir(dest_path)?;
        let stem = dest_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("thumb");
        let guard = TempFileGuard::new(Self::make_temp_path_in(cache_dir, stem, "part")?);

        std::fs::write(guard.path(), bytes)
            .map_err(|e| format!("failed to write temp file {}: {e}", guard.path().display()))?;
        std::fs::rename(guard.path(), dest_path)
            .map_err(|e| format!("failed to commit {}: {e}", dest_path.display()))?;
        guard.disarm();
        Ok(())
    }

    async fn commit_encoded_thumbnail(
        &self,
        cache_path: PathBuf,
        raw_bytes: Vec<u8>,
    ) -> Result<(), String> {
        let cache_dir = self.cache_dir.clone();
        let max_bytes = self.max_bytes;
        tokio::task::spawn_blocking(move || {
            let jpeg_bytes = encode_jpeg_thumbnail(&raw_bytes)?;
            Self::write_bytes_atomically_in(&cache_dir, &cache_path, &jpeg_bytes)?;
            let _ = Self::evict_cache_dir_if_needed(&cache_dir, max_bytes);
            Ok(())
        })
        .await
        .map_err(|e| format!("thumbnail commit task failed: {e}"))?
    }

    async fn commit_thumbnail_from_file(
        &self,
        cache_path: &Path,
        src_path: &Path,
    ) -> Result<(), String> {
        let bytes = tokio::fs::read(src_path)
            .await
            .map_err(|e| format!("failed to read extracted thumbnail {}: {e}", src_path.display()))?;
        self.commit_encoded_thumbnail(cache_path.to_path_buf(), bytes)
            .await
    }

    pub async fn get_or_generate(
        &self,
        device_mgr: &DeviceManager,
        item: &MediaItem,
    ) -> Result<Option<PathBuf>, String> {
        let key = cache_key(
            &item.device_serial,
            &item.device_path,
            item.modified_epoch,
            item.size_bytes,
        );
        let cache_path = self.cache_dir.join(format!("{key}.jpg"));

        if is_nonempty_file(&cache_path) {
            touch_mtime(&cache_path);
            return Ok(Some(cache_path));
        }

        let in_flight_lock = self.acquire_in_flight_lock(&key);
        let _guard = in_flight_lock.lock().await;

        if is_nonempty_file(&cache_path) {
            touch_mtime(&cache_path);
            return Ok(Some(cache_path));
        }

        // 1. Prefer device-native thumbnail (WPD resource or ADB MediaStore thumbnail).
        if let Some(raw_bytes) = device_mgr.extract_thumbnail_bytes(item).await? {
            if self
                .commit_encoded_thumbnail(cache_path.clone(), raw_bytes)
                .await
                .is_ok()
            {
                return Ok(Some(cache_path));
            }
        }

        // 2 & 3. Bounded direct pull fallback.
        let ext = sanitized_extension(item);
        match item.media_type {
            MediaType::Photo => {
                if item.size_bytes > MAX_DIRECT_PHOTO_PULL_BYTES {
                    return Ok(None);
                }

                let tmp_input = TempFileGuard::new(self.make_temp_path(&key, &ext)?);
                device_mgr
                    .pull_file(
                        &item.device_serial,
                        item.transport,
                        &item.device_path,
                        tmp_input.path(),
                    )
                    .await?;

                let raw_bytes = tokio::fs::read(tmp_input.path()).await.map_err(|e| {
                    format!("failed to read pulled photo {}: {e}", tmp_input.path().display())
                })?;

                if is_raw_extension(&ext) {
                    let raw_arc = Arc::new(raw_bytes);
                    let raw_for_extract = Arc::clone(&raw_arc);
                    let embedded = tokio::task::spawn_blocking(move || {
                        extract_largest_embedded_jpeg(&raw_for_extract)
                    })
                    .await
                    .map_err(|e| format!("RAW embedded JPEG extraction task failed: {e}"))?;

                    if let Some(jpeg_bytes) = embedded {
                        if self
                            .commit_encoded_thumbnail(cache_path.clone(), jpeg_bytes)
                            .await
                            .is_ok()
                        {
                            return Ok(Some(cache_path));
                        }
                    }

                    let raw_owned = Arc::try_unwrap(raw_arc).unwrap_or_else(|a| (*a).clone());
                    if self
                        .commit_encoded_thumbnail(cache_path.clone(), raw_owned)
                        .await
                        .is_ok()
                    {
                        return Ok(Some(cache_path));
                    }
                } else if self
                    .commit_encoded_thumbnail(cache_path.clone(), raw_bytes)
                    .await
                    .is_ok()
                {
                    return Ok(Some(cache_path));
                }

                // Fallback to ffmpeg for formats unsupported by `image` (e.g. HEIC/HEIF/AVIF/TIFF/RAW).
                if let Some(ffmpeg) = self.ffmpeg_path() {
                    let tmp_out = TempFileGuard::new(self.make_temp_path(&key, "out.jpg")?);
                    if run_ffmpeg_single_frame(&ffmpeg, None, tmp_input.path(), tmp_out.path())
                        .await?
                    {
                        self.commit_thumbnail_from_file(&cache_path, tmp_out.path())
                            .await?;
                        return Ok(Some(cache_path));
                    }
                }

                Ok(None)
            }
            MediaType::Video => {
                let Some(ffmpeg) = self.ffmpeg_path() else {
                    return Ok(None);
                };

                if item.transport == TransportMode::Adb {
                    let tmp_head =
                        TempFileGuard::new(self.make_temp_path(&format!("head-{key}"), &ext)?);
                    if let Ok(Some(bytes_pulled)) = device_mgr
                        .pull_file_head(
                            &item.device_serial,
                            item.transport,
                            &item.device_path,
                            ADB_VIDEO_HEAD_PROBE_BYTES,
                            tmp_head.path(),
                        )
                        .await
                    {
                        if bytes_pulled > 0 {
                            let tmp_out =
                                TempFileGuard::new(self.make_temp_path(&key, "head-out.jpg")?);
                            if extract_video_frame_with_ffmpeg(
                                Some(&ffmpeg),
                                tmp_head.path(),
                                tmp_out.path(),
                            )
                            .await?
                            .is_some()
                            {
                                self.commit_thumbnail_from_file(&cache_path, tmp_out.path())
                                    .await?;
                                return Ok(Some(cache_path));
                            }
                        }
                    }
                }

                if item.size_bytes > MAX_DIRECT_VIDEO_THUMB_PULL_BYTES {
                    return Ok(None);
                }

                let tmp_input = TempFileGuard::new(self.make_temp_path(&key, &ext)?);
                device_mgr
                    .pull_file(
                        &item.device_serial,
                        item.transport,
                        &item.device_path,
                        tmp_input.path(),
                    )
                    .await?;

                let tmp_out = TempFileGuard::new(self.make_temp_path(&key, "out.jpg")?);
                if extract_video_frame_with_ffmpeg(Some(&ffmpeg), tmp_input.path(), tmp_out.path())
                    .await?
                    .is_some()
                {
                    self.commit_thumbnail_from_file(&cache_path, tmp_out.path())
                        .await?;
                    return Ok(Some(cache_path));
                }

                Ok(None)
            }
        }
    }

    fn evict_dir_if_needed(
        dir: &Path,
        max_bytes: u64,
        jpg_only: bool,
        protected: Option<&Path>,
    ) -> Result<usize, String> {
        if !dir.exists() {
            return Ok(0);
        }

        let entries = std::fs::read_dir(dir)
            .map_err(|e| format!("failed to read cache directory {}: {e}", dir.display()))?;

        let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
        let mut total_bytes: u64 = 0;

        for entry_res in entries {
            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            if jpg_only && !is_jpg_path(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let len = meta.len();
            let timestamp = meta
                .modified()
                .or_else(|_| meta.accessed())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            total_bytes = total_bytes.saturating_add(len);
            files.push((timestamp, path, len));
        }

        if total_bytes <= max_bytes {
            return Ok(0);
        }

        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let mut removed = 0usize;
        for (_, path, len) in files {
            if total_bytes <= max_bytes {
                break;
            }
            if protected.is_some_and(|p| p == path.as_path()) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
                removed += 1;
            }
        }

        Ok(removed)
    }

    fn evict_cache_dir_if_needed(cache_dir: &Path, max_bytes: u64) -> Result<usize, String> {
        Self::evict_dir_if_needed(cache_dir, max_bytes, true, None)
    }

    fn evict_preview_dir_if_needed(&self, protected: Option<&Path>) -> Result<usize, String> {
        let preview_dir = self.cache_dir.join("preview");
        Self::evict_dir_if_needed(&preview_dir, DEFAULT_PREVIEW_MAX_BYTES, false, protected)
    }

    pub fn evict_if_needed(&self) -> Result<usize, String> {
        Self::evict_cache_dir_if_needed(&self.cache_dir, self.max_bytes)
    }

    pub fn clear_cache(&self) -> Result<u64, String> {
        if !self.cache_dir.exists() {
            return Ok(0);
        }

        let mut freed: u64 = 0;

        let entries = std::fs::read_dir(&self.cache_dir).map_err(|e| {
            format!(
                "failed to read thumbnail cache directory {}: {e}",
                self.cache_dir.display()
            )
        })?;

        for entry_res in entries {
            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            if !is_jpg_path(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let len = meta.len();
            if std::fs::remove_file(&path).is_ok() {
                freed = freed.saturating_add(len);
            }
        }

        for sub in ["tmp", "preview"] {
            let sub_dir = self.cache_dir.join(sub);
            if !sub_dir.is_dir() {
                continue;
            }
            if let Ok(sub_entries) = std::fs::read_dir(&sub_dir) {
                for entry_res in sub_entries {
                    let Ok(entry) = entry_res else {
                        continue;
                    };
                    let path = entry.path();
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_file() {
                            let len = meta.len();
                            if std::fs::remove_file(&path).is_ok() {
                                freed = freed.saturating_add(len);
                            }
                        }
                    }
                }
            }
        }

        Ok(freed)
    }

    async fn populate_missing_thumb_from_bytes(&self, key: &str, image_bytes: Vec<u8>) {
        let thumb_path = self.cache_dir.join(format!("{key}.jpg"));
        if is_nonempty_file(&thumb_path) {
            return;
        }
        let lock = self.acquire_in_flight_lock(key);
        let _guard = lock.lock().await;
        if is_nonempty_file(&thumb_path) {
            return;
        }
        let _ = self.commit_encoded_thumbnail(thumb_path, image_bytes).await;
    }

    async fn populate_missing_thumb_from_image_file(&self, key: &str, image_path: &Path) {
        let thumb_path = self.cache_dir.join(format!("{key}.jpg"));
        if is_nonempty_file(&thumb_path) {
            return;
        }
        if let Ok(bytes) = tokio::fs::read(image_path).await {
            self.populate_missing_thumb_from_bytes(key, bytes).await;
        }
    }

    async fn populate_missing_video_thumb(&self, key: &str, video_path: &Path) {
        let thumb_path = self.cache_dir.join(format!("{key}.jpg"));
        if is_nonempty_file(&thumb_path) {
            return;
        }
        let Some(ffmpeg) = self.ffmpeg_path() else {
            return;
        };
        let lock = self.acquire_in_flight_lock(key);
        let _guard = lock.lock().await;
        if is_nonempty_file(&thumb_path) {
            return;
        }
        let Ok(tmp_out_path) = self.make_temp_path(key, "preview-thumb.jpg") else {
            return;
        };
        let tmp_out = TempFileGuard::new(tmp_out_path);
        if extract_video_frame_with_ffmpeg(Some(&ffmpeg), video_path, tmp_out.path())
            .await
            .ok()
            .flatten()
            .is_some()
        {
            let _ = self
                .commit_thumbnail_from_file(&thumb_path, tmp_out.path())
                .await;
        }
    }

    /// Pulls and prepares a browser-viewable photo or video preview under `thumbs/preview/`.
    pub async fn pull_preview_media(
        &self,
        device_mgr: &DeviceManager,
        item: &MediaItem,
    ) -> Result<PathBuf, String> {
        let key = cache_key(
            &item.device_serial,
            &item.device_path,
            item.modified_epoch,
            item.size_bytes,
        );
        let ext = sanitized_extension(item);
        let is_video = item.media_type == MediaType::Video || is_video_extension(&ext);
        let is_native_photo = !is_video && is_browser_native_photo_extension(&ext);

        let preview_ext = if is_video || is_native_photo {
            ext.as_str()
        } else {
            "jpg"
        };
        let preview_path = self
            .cache_dir
            .join("preview")
            .join(format!("{key}.{preview_ext}"));

        if is_nonempty_file(&preview_path) {
            touch_mtime(&preview_path);
            if is_video {
                self.populate_missing_video_thumb(&key, &preview_path).await;
            } else if !is_native_photo {
                self.populate_missing_thumb_from_image_file(&key, &preview_path)
                    .await;
            }
            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        let lock_key = format!("preview:{key}");
        let in_flight_lock = self.acquire_in_flight_lock(&lock_key);
        let _guard = in_flight_lock.lock().await;

        if is_nonempty_file(&preview_path) {
            touch_mtime(&preview_path);
            if is_video {
                self.populate_missing_video_thumb(&key, &preview_path).await;
            } else if !is_native_photo {
                self.populate_missing_thumb_from_image_file(&key, &preview_path)
                    .await;
            }
            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        let tmp_guard = TempFileGuard::new(self.make_temp_path(&format!("preview-{key}"), &ext)?);
        device_mgr
            .pull_file(
                &item.device_serial,
                item.transport,
                &item.device_path,
                tmp_guard.path(),
            )
            .await?;

        if is_video || is_native_photo {
            ensure_parent_dir(&preview_path)?;
            std::fs::rename(tmp_guard.path(), &preview_path).map_err(|e| {
                format!(
                    "failed to move {} to {}: {e}",
                    tmp_guard.path().display(),
                    preview_path.display()
                )
            })?;
            tmp_guard.disarm();
            touch_mtime(&preview_path);

            if is_video {
                self.populate_missing_video_thumb(&key, &preview_path).await;
            }

            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        // RAW / non-browser photo (.dng, .heic, .heif, .tif, .tiff, .arw, .cr2, ...):
        // Extract full-res embedded JPEG or transcode to high-quality JPEG (max 2400px, q88).
        let raw_bytes = tokio::fs::read(tmp_guard.path()).await.map_err(|e| {
            format!(
                "failed to read pulled photo {}: {e}",
                tmp_guard.path().display()
            )
        })?;

        let cache_dir = self.cache_dir.clone();
        let preview_clone = preview_path.clone();
        let is_raw = is_raw_extension(&ext);
        let converted = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, String> {
            if is_raw {
                if let Some(embedded_jpeg) = extract_largest_embedded_jpeg(&raw_bytes) {
                    Self::write_bytes_atomically_in(&cache_dir, &preview_clone, &embedded_jpeg)?;
                    return Ok(Some(embedded_jpeg));
                }
            }

            if let Ok(jpeg_bytes) = encode_jpeg_preview(&raw_bytes) {
                Self::write_bytes_atomically_in(&cache_dir, &preview_clone, &jpeg_bytes)?;
                return Ok(Some(jpeg_bytes));
            }

            Ok(None)
        })
        .await
        .map_err(|e| format!("preview conversion task failed: {e}"))??;

        if let Some(jpeg_bytes) = converted {
            touch_mtime(&preview_path);
            self.populate_missing_thumb_from_bytes(&key, jpeg_bytes).await;
            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        if let Some(ffmpeg) = self.ffmpeg_path() {
            let tmp_out = TempFileGuard::new(self.make_temp_path(&format!("preview-jpg-{key}"), "jpg")?);
            if run_ffmpeg_preview_frame(&ffmpeg, tmp_guard.path(), tmp_out.path()).await? {
                ensure_parent_dir(&preview_path)?;
                std::fs::rename(tmp_out.path(), &preview_path).map_err(|e| {
                    format!(
                        "failed to move {} to {}: {e}",
                        tmp_out.path().display(),
                        preview_path.display()
                    )
                })?;
                tmp_out.disarm();
                touch_mtime(&preview_path);
                self.populate_missing_thumb_from_image_file(&key, &preview_path)
                    .await;
                let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
                return Ok(preview_path);
            }
        }

        Err(format!(
            "Failed to generate browser preview for {}. Install FFmpeg or check the file format.",
            item.filename
        ))
    }

    /// Transcodes a video preview into H.264/AAC MP4 (`preview/{key}-compat.mp4`) for WebView2 playback.
    pub async fn transcode_video_preview(
        &self,
        device_mgr: &DeviceManager,
        item: &MediaItem,
    ) -> Result<PathBuf, String> {
        if item.media_type != MediaType::Video {
            return Err("Video transcoding is only supported for videos.".to_string());
        }

        let key = cache_key(
            &item.device_serial,
            &item.device_path,
            item.modified_epoch,
            item.size_bytes,
        );
        let compat_path = self
            .cache_dir
            .join("preview")
            .join(format!("{key}-compat.mp4"));

        if is_nonempty_file(&compat_path) {
            touch_mtime(&compat_path);
            let _ = self.evict_preview_dir_if_needed(Some(&compat_path));
            return Ok(compat_path);
        }

        let lock_key = format!("preview-compat:{key}");
        let in_flight_lock = self.acquire_in_flight_lock(&lock_key);
        let _guard = in_flight_lock.lock().await;

        if is_nonempty_file(&compat_path) {
            touch_mtime(&compat_path);
            let _ = self.evict_preview_dir_if_needed(Some(&compat_path));
            return Ok(compat_path);
        }

        let src_path = self.pull_preview_media(device_mgr, item).await?;
        let ffmpeg = self.ffmpeg_path().ok_or_else(|| {
            "FFmpeg is required to transcode this video for playback. Configure ffmpeg.exe in Settings or install FFmpeg via WinGet."
                .to_string()
        })?;

        let tmp_out = TempFileGuard::new(self.make_temp_path(&format!("compat-{key}"), "mp4")?);
        let output = ffmpeg_command(&ffmpeg)
            .arg("-y")
            .arg("-i")
            .arg(&src_path)
            .arg("-c:v")
            .arg("libx264")
            .arg("-preset")
            .arg("veryfast")
            .arg("-crf")
            .arg("23")
            .arg("-pix_fmt")
            .arg("yuv420p")
            .arg("-vf")
            .arg("scale='min(1920,iw)':-2")
            .arg("-c:a")
            .arg("aac")
            .arg("-b:a")
            .arg("160k")
            .arg("-movflags")
            .arg("+faststart")
            .arg(tmp_out.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| format!("failed to spawn ffmpeg ({}): {e}", ffmpeg.display()))?;

        if !output.status.success() || !is_nonempty_file(tmp_out.path()) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let tail: String = stderr
                .lines()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(format!(
                "ffmpeg preview transcode failed (exit {}): {}",
                output.status,
                tail.trim()
            ));
        }

        ensure_parent_dir(&compat_path)?;
        std::fs::rename(tmp_out.path(), &compat_path).map_err(|e| {
            format!(
                "failed to move {} to {}: {e}",
                tmp_out.path().display(),
                compat_path.display()
            )
        })?;
        tmp_out.disarm();
        touch_mtime(&compat_path);

        let _ = self.evict_preview_dir_if_needed(Some(&compat_path));
        Ok(compat_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use std::time::Duration;

    fn make_temp_cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cabledrive-thumbs-test-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("create temp cache dir");
        dir
    }

    #[test]
    fn test_cache_key_changes_when_mtime_or_size_changes() {
        let k1 = cache_key("SER123", "/sdcard/DCIM/Camera/IMG_001.jpg", 1_700_000_000, 4096);
        let k2 = cache_key("SER123", "/sdcard/DCIM/Camera/IMG_001.jpg", 1_700_000_000, 4096);
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 64);
        assert!(k1.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

        let k_mtime = cache_key("SER123", "/sdcard/DCIM/Camera/IMG_001.jpg", 1_700_000_001, 4096);
        assert_ne!(k1, k_mtime);

        let k_size = cache_key("SER123", "/sdcard/DCIM/Camera/IMG_001.jpg", 1_700_000_000, 4097);
        assert_ne!(k1, k_size);
    }

    #[test]
    fn test_is_valid_cache_filename_blocks_traversal() {
        let valid_hex = "0123456789abcdef".repeat(4);
        assert!(is_valid_cache_filename(&format!("{valid_hex}.jpg")));

        assert!(!is_valid_cache_filename("../secret.jpg"));
        assert!(!is_valid_cache_filename("..\\secret.jpg"));
        assert!(!is_valid_cache_filename("abc.jpg"));
        assert!(!is_valid_cache_filename(&format!("{valid_hex}.png")));
        assert!(!is_valid_cache_filename(&format!(
            "{}.jpg",
            valid_hex.to_ascii_uppercase()
        )));
        assert!(!is_valid_cache_filename(&format!("{valid_hex}a.jpg")));
        assert!(!is_valid_cache_filename(""));
    }

    #[test]
    fn test_evict_if_needed_removes_oldest_files() {
        let dir = make_temp_cache_dir("evict");
        let now = SystemTime::now();

        let oldest = dir.join("0000000000000000000000000000000000000000000000000000000000000001.jpg");
        let middle = dir.join("0000000000000000000000000000000000000000000000000000000000000002.jpg");
        let newest = dir.join("0000000000000000000000000000000000000000000000000000000000000003.jpg");

        for (path, age_secs) in [(&oldest, 300u64), (&middle, 200), (&newest, 100)] {
            let mut file = std::fs::File::create(path).expect("create test jpg");
            file.write_all(&[0u8; 1000]).expect("write 1000 bytes");
            file.set_modified(now - Duration::from_secs(age_secs))
                .expect("set mtime");
        }

        let engine = ThumbnailEngine::new(dir.clone(), 2000, None);
        let removed = engine.evict_if_needed().expect("evict_if_needed");
        assert_eq!(removed, 1);
        assert!(!oldest.exists(), "oldest file should be evicted");
        assert!(middle.exists(), "middle file should remain");
        assert!(newest.exists(), "newest file should remain");

        let remaining_total: u64 = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum();
        assert!(remaining_total <= 2000);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_clear_cache_frees_bytes() {
        let dir = make_temp_cache_dir("clear");
        let f1 = dir.join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.jpg");
        let f2 = dir.join("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.jpg");
        std::fs::write(&f1, vec![1u8; 512]).expect("write f1");
        std::fs::write(&f2, vec![2u8; 768]).expect("write f2");

        let engine = ThumbnailEngine::new(dir.clone(), DEFAULT_CACHE_MAX_BYTES, None);
        let freed = engine.clear_cache().expect("clear_cache");
        assert_eq!(freed, 512 + 768);

        let jpg_count = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("jpg"))
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(jpg_count, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_missing_ffmpeg_returns_none_gracefully_for_video() {
        let dir = make_temp_cache_dir("missing-ffmpeg");
        let missing_ffmpeg = dir.join("does-not-exist-ffmpeg.exe");
        let fake_input = dir.join("clip.mp4");
        let fake_output = dir.join("out.jpg");
        std::fs::write(&fake_input, b"not-a-real-video").expect("write dummy input");

        let res = extract_video_frame_with_ffmpeg(
            Some(missing_ffmpeg.as_path()),
            &fake_input,
            &fake_output,
        )
        .await;
        assert_eq!(res, Ok(None));

        let res_none = extract_video_frame_with_ffmpeg(None, &fake_input, &fake_output).await;
        assert_eq!(res_none, Ok(None));

        // Also verify oversized uncached video returns Ok(None) cleanly via ThumbnailEngine.
        let engine = ThumbnailEngine::new(
            dir.clone(),
            DEFAULT_CACHE_MAX_BYTES,
            Some(missing_ffmpeg.to_string_lossy().into_owned()),
        );
        let device_mgr = DeviceManager::new(Some(
            dir.join("missing-adb.exe").to_string_lossy().into_owned(),
        ));
        let big_video = MediaItem {
            id: "vid-big".to_string(),
            device_serial: "SER_TEST".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/Camera/4k.mp4".to_string(),
            filename: "4k.mp4".to_string(),
            album: "Camera".to_string(),
            media_type: MediaType::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: MAX_DIRECT_VIDEO_THUMB_PULL_BYTES + 1,
            modified_epoch: 1_760_000_000,
            duration_ms: Some(60_000),
            width: Some(3840),
            height: Some(2160),
        };
        let thumb_res = engine.get_or_generate(&device_mgr, &big_video).await;
        assert_eq!(thumb_res, Ok(None));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_encode_jpeg_thumbnail_resizes_to_max_edge() {
        let img = image::RgbImage::from_fn(800, 400, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
        });
        let dyn_img = image::DynamicImage::ImageRgb8(img);
        let mut png_bytes = Vec::new();
        dyn_img
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode synthetic png");

        let jpeg_bytes = encode_jpeg_thumbnail(&png_bytes).expect("encode_jpeg_thumbnail");
        assert!(jpeg_bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        let decoded = image::load_from_memory(&jpeg_bytes).expect("decode jpeg thumbnail");
        assert_eq!(decoded.width(), 240);
        assert_eq!(decoded.height(), 120);
    }

    #[test]
    fn test_extract_largest_embedded_jpeg_picks_larger_valid_jpeg() {
        let small_img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 3) as u8, 60])
        }));
        let mut small_jpeg = Vec::new();
        small_img
            .write_to(&mut Cursor::new(&mut small_jpeg), image::ImageFormat::Jpeg)
            .expect("encode small 64x64 jpeg");

        let large_img =
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(320, 240, |x, y| {
                image::Rgb([(x % 255) as u8, (y % 255) as u8, 200])
            }));
        let mut large_jpeg = Vec::new();
        large_img
            .write_to(&mut Cursor::new(&mut large_jpeg), image::ImageFormat::Jpeg)
            .expect("encode large 320x240 jpeg");

        // Build synthetic DNG/TIFF-like buffer containing noise, truncated SOI marker,
        // the smaller 64x64 JPEG, more non-JPEG data, and the larger 320x240 JPEG.
        let mut raw_buf = Vec::new();
        raw_buf.extend_from_slice(b"II*\0\x08\0\0\0");
        raw_buf.extend_from_slice(&[0xAA, 0xBB, 0xFF, 0xD8, 0xFF, 0x00, 0x12, 0x34]);
        raw_buf.extend_from_slice(&small_jpeg);
        raw_buf.extend_from_slice(&vec![0x55u8; 2048]);
        raw_buf.extend_from_slice(&large_jpeg);
        raw_buf.extend_from_slice(b"TAIL_RAW_DATA");

        let extracted = extract_largest_embedded_jpeg(&raw_buf)
            .expect("should extract largest embedded JPEG");
        assert_eq!(extracted, large_jpeg);

        let decoded = image::load_from_memory(&extracted).expect("extracted JPEG must decode");
        assert_eq!(decoded.width(), 320);
        assert_eq!(decoded.height(), 240);

        assert_eq!(extract_largest_embedded_jpeg(b"no-jpeg-bytes-here"), None);
    }

    #[test]
    fn test_discover_ffmpeg_path_finds_winget_links_and_packages() {
        let root = make_temp_cache_dir("winget-ffmpeg");
        let packages_bin = root
            .join("Microsoft")
            .join("WinGet")
            .join("Packages")
            .join("Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe")
            .join("ffmpeg-7.1-full_build")
            .join("bin");
        std::fs::create_dir_all(&packages_bin).expect("create winget packages bin dir");
        let pkg_exe = packages_bin.join(ffmpeg_exe_name());
        std::fs::write(&pkg_exe, b"stub-ffmpeg").expect("write pkg ffmpeg");

        let found_pkg = find_winget_ffmpeg(&root);
        assert_eq!(found_pkg.as_deref(), Some(pkg_exe.as_path()));

        let links_dir = root.join("Microsoft").join("WinGet").join("Links");
        std::fs::create_dir_all(&links_dir).expect("create winget links dir");
        let link_exe = links_dir.join(ffmpeg_exe_name());
        std::fs::write(&link_exe, b"stub-link-ffmpeg").expect("write link ffmpeg");

        let found_link = find_winget_ffmpeg(&root);
        assert_eq!(found_link.as_deref(), Some(link_exe.as_path()));

        let override_found =
            discover_ffmpeg_path_with_local_app_data(Some(&pkg_exe.to_string_lossy()), Some(&root));
        assert_eq!(override_found.as_deref(), Some(pkg_exe.as_path()));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_evict_preview_dir_removes_oldest_non_jpg_files() {
        let dir = make_temp_cache_dir("preview-evict");
        let now = SystemTime::now();
        let oldest = dir.join("0000000000000000000000000000000000000000000000000000000000000001.mp4");
        let newer = dir.join("0000000000000000000000000000000000000000000000000000000000000002-compat.mp4");

        for (path, age_secs) in [(&oldest, 200u64), (&newer, 50)] {
            let mut f = std::fs::File::create(path).expect("create preview file");
            f.write_all(&[7u8; 1024]).expect("write 1 KiB");
            f.set_modified(now - Duration::from_secs(age_secs))
                .expect("set mtime");
        }

        let removed = ThumbnailEngine::evict_dir_if_needed(&dir, 1024, false, Some(&newer))
            .expect("evict preview dir");
        assert_eq!(removed, 1);
        assert!(!oldest.exists(), "oldest preview mp4 should be evicted");
        assert!(newer.exists(), "protected newer compat mp4 must remain");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
