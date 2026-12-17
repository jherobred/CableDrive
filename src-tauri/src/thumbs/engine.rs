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
use crate::models::{MediaItem, MediaType};

pub const THUMB_MAX_EDGE: u32 = 240;
pub const THUMB_JPEG_QUALITY: u8 = 75;
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 500 * 1024 * 1024;
pub const MAX_DIRECT_PHOTO_PULL_BYTES: u64 = 15 * 1024 * 1024;
pub const MAX_DIRECT_VIDEO_THUMB_PULL_BYTES: u64 = 40 * 1024 * 1024;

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

/// Discovers `ffmpeg.exe` / `ffmpeg`, checking explicit override first and then `PATH`.
pub fn discover_ffmpeg_path(override_path: Option<&str>) -> Option<PathBuf> {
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

    None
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

/// Decodes image bytes, scales down to `THUMB_MAX_EDGE` preserving aspect ratio, and encodes JPEG q75.
pub fn encode_jpeg_thumbnail(image_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img =
        image::load_from_memory(image_bytes).map_err(|e| format!("failed to decode image: {e}"))?;
    let resized = if img.width() > THUMB_MAX_EDGE || img.height() > THUMB_MAX_EDGE {
        img.resize(THUMB_MAX_EDGE, THUMB_MAX_EDGE, FilterType::Triangle)
    } else {
        img
    };

    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("failed to encode JPEG thumbnail: {e}"))?;
    Ok(out)
}

async fn run_ffmpeg_single_frame(
    ffmpeg: &Path,
    seek_arg: Option<&str>,
    input_path: &Path,
    output_path: &Path,
) -> Result<bool, String> {
    let scale_filter = format!("scale='min({THUMB_MAX_EDGE},iw)':-2");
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
        .arg("5")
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

                if self
                    .commit_encoded_thumbnail(cache_path.clone(), raw_bytes)
                    .await
                    .is_ok()
                {
                    return Ok(Some(cache_path));
                }

                // Fallback to ffmpeg for formats unsupported by `image` (e.g. HEIC/HEIF).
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
                if item.size_bytes > MAX_DIRECT_VIDEO_THUMB_PULL_BYTES {
                    return Ok(None);
                }
                let Some(ffmpeg) = self.ffmpeg_path() else {
                    return Ok(None);
                };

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

    fn evict_cache_dir_if_needed(cache_dir: &Path, max_bytes: u64) -> Result<usize, String> {
        if !cache_dir.exists() {
            return Ok(0);
        }

        let entries = std::fs::read_dir(cache_dir).map_err(|e| {
            format!(
                "failed to read thumbnail cache directory {}: {e}",
                cache_dir.display()
            )
        })?;

        let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
        let mut total_bytes: u64 = 0;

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
            if std::fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
                removed += 1;
            }
        }

        Ok(removed)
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

    pub async fn pull_preview_photo(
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
        let preview_path = self
            .cache_dir
            .join("preview")
            .join(format!("{key}.{ext}"));

        if is_nonempty_file(&preview_path) {
            return Ok(preview_path);
        }

        let lock_key = format!("preview:{key}");
        let in_flight_lock = self.acquire_in_flight_lock(&lock_key);
        let _guard = in_flight_lock.lock().await;

        if is_nonempty_file(&preview_path) {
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

        ensure_parent_dir(&preview_path)?;
        std::fs::rename(tmp_guard.path(), &preview_path).map_err(|e| {
            format!(
                "failed to move {} to {}: {e}",
                tmp_guard.path().display(),
                preview_path.display()
            )
        })?;
        tmp_guard.disarm();
        Ok(preview_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TransportMode;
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
}
