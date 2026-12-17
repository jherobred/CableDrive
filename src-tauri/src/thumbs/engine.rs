use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::SystemTime;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::ExtendedColorType;
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::device::manager::DeviceManager;
use crate::drive::client::{upgrade_drive_thumbnail_link, GOOGLE_API_BASE};
use crate::models::{DriveMediaItem, MediaItem, MediaType, TransportMode};

pub const THUMB_MAX_EDGE: u32 = 384;
pub const THUMB_JPEG_QUALITY: u8 = 84;
pub const PREVIEW_MAX_EDGE: u32 = 2400;
pub const PREVIEW_JPEG_QUALITY: u8 = 88;
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 500 * 1024 * 1024;
pub const DEFAULT_PREVIEW_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_DIRECT_PHOTO_PULL_BYTES: u64 = 150 * 1024 * 1024;
pub const MAX_DIRECT_VIDEO_THUMB_PULL_BYTES: u64 = 300 * 1024 * 1024;
pub const ADB_VIDEO_HEAD_PROBE_BYTES: u64 = 8 * 1024 * 1024;
pub const ADB_PHOTO_HEAD_PROBE_BYTES: u64 = 256 * 1024;
pub const ADB_RAW_HEAD_PROBE_BYTES: u64 = 512 * 1024;
pub const MIN_EMBEDDED_THUMB_EDGE: u32 = 160;
const MAX_DRIVE_THUMB_FALLBACK_BYTES: u64 = 25 * 1024 * 1024;
const DRIVE_THUMB_FETCH_EDGE: u32 = 480;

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

/// Computes the deterministic 64-char lowercase SHA-256 hex cache key for a Google Drive item version.
pub fn drive_cache_key(file_id: &str, modified_epoch: i64, size_bytes: u64) -> String {
    cache_key("gdrive", file_id, modified_epoch, size_bytes)
}

/// Validates `<64 lowercase hex chars>.jpg` to prevent path traversal in `thumb://` requests.
pub fn is_valid_cache_filename(filename: &str) -> bool {
    let Some(stem) = filename.strip_suffix(".jpg") else {
        return false;
    };
    stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn read_tiff_orientation(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 8 {
        return None;
    }
    let little_endian = if tiff.starts_with(b"II\x2A\x00") {
        true
    } else if tiff.starts_with(b"MM\x00\x2A") {
        false
    } else {
        return None;
    };

    let read_u16 = |slice: &[u8]| -> u16 {
        if little_endian {
            u16::from_le_bytes([slice[0], slice[1]])
        } else {
            u16::from_be_bytes([slice[0], slice[1]])
        }
    };
    let read_u32 = |slice: &[u8]| -> u32 {
        if little_endian {
            u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
        } else {
            u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
        }
    };

    let ifd0_offset = read_u32(&tiff[4..8]) as usize;
    if ifd0_offset.checked_add(2).is_none_or(|end| end > tiff.len()) {
        return None;
    }
    let entry_count = read_u16(&tiff[ifd0_offset..ifd0_offset + 2]) as usize;

    for idx in 0..entry_count {
        let Some(entry) = ifd0_offset
            .checked_add(2)
            .and_then(|base| base.checked_add(idx.checked_mul(12)?))
        else {
            break;
        };
        if entry + 12 > tiff.len() {
            break;
        }
        let tag = read_u16(&tiff[entry..entry + 2]);
        if tag == 0x0112 {
            let field_type = read_u16(&tiff[entry + 2..entry + 4]);
            let count = read_u32(&tiff[entry + 4..entry + 8]);
            if count == 1 {
                let value = match field_type {
                    3 => read_u16(&tiff[entry + 8..entry + 10]),
                    4 => u16::try_from(read_u32(&tiff[entry + 8..entry + 12])).unwrap_or(0),
                    _ => 0,
                };
                if (1..=8).contains(&value) {
                    return Some(value);
                }
            }
        }
    }

    None
}

/// Reads the TIFF/EXIF Orientation tag (`0x0112`) from JPEG `APP1` `Exif\0\0` or TIFF/DNG bytes (`1..=8`, defaulting to `1`).
pub fn read_exif_orientation(bytes: &[u8]) -> u16 {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut pos = 2usize;
        while pos + 1 < bytes.len() {
            if bytes[pos] != 0xFF {
                break;
            }
            while pos < bytes.len() && bytes[pos] == 0xFF {
                pos += 1;
            }
            if pos >= bytes.len() {
                break;
            }
            let marker = bytes[pos];
            pos += 1;
            match marker {
                0x00 | 0xD8 | 0xD9 | 0xDA => break,
                0xD0..=0xD7 | 0x01 => continue,
                _ => {
                    if pos + 2 > bytes.len() {
                        break;
                    }
                    let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
                    if seg_len < 2 || pos + seg_len > bytes.len() {
                        break;
                    }
                    if marker == 0xE1 {
                        let payload = &bytes[pos + 2..pos + seg_len];
                        if let Some(tiff) = payload.strip_prefix(b"Exif\0\0") {
                            if let Some(orientation) = read_tiff_orientation(tiff) {
                                return orientation;
                            }
                        }
                    }
                    pos += seg_len;
                }
            }
        }
        return 1;
    }

    read_tiff_orientation(bytes).unwrap_or(1)
}

fn apply_exif_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate90().flipv(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn encode_jpeg_with_bounds(
    image_bytes: &[u8],
    max_edge: u32,
    quality: u8,
    fallback_orientation: u16,
) -> Result<Vec<u8>, String> {
    let parsed_orientation = read_exif_orientation(image_bytes);
    let orientation = if parsed_orientation != 1 {
        parsed_orientation
    } else {
        fallback_orientation
    };

    let img =
        image::load_from_memory(image_bytes).map_err(|e| format!("failed to decode image: {e}"))?;
    let resized = if img.width() > max_edge || img.height() > max_edge {
        img.resize(max_edge, max_edge, FilterType::CatmullRom)
    } else {
        img
    };
    let oriented = apply_exif_orientation(resized, orientation);

    let rgb = oriented.to_rgb8();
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

/// Decodes image bytes, scales down to `THUMB_MAX_EDGE` preserving aspect ratio, applies EXIF orientation, and encodes JPEG q84.
pub fn encode_jpeg_thumbnail(image_bytes: &[u8]) -> Result<Vec<u8>, String> {
    encode_jpeg_with_bounds(image_bytes, THUMB_MAX_EDGE, THUMB_JPEG_QUALITY, 1)
}

fn encode_jpeg_thumbnail_with_orientation(
    image_bytes: &[u8],
    fallback_orientation: u16,
) -> Result<Vec<u8>, String> {
    encode_jpeg_with_bounds(
        image_bytes,
        THUMB_MAX_EDGE,
        THUMB_JPEG_QUALITY,
        fallback_orientation,
    )
}

fn encode_jpeg_preview(image_bytes: &[u8]) -> Result<Vec<u8>, String> {
    encode_jpeg_with_bounds(image_bytes, PREVIEW_MAX_EDGE, PREVIEW_JPEG_QUALITY, 1)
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

fn extract_embedded_jpeg_with_options(
    raw_bytes: &[u8],
    skip_outer_soi: bool,
    min_edge: u32,
) -> Option<Vec<u8>> {
    let mut best: Option<(u64, usize, &[u8])> = None;
    let mut idx = if skip_outer_soi && raw_bytes.starts_with(&[0xFF, 0xD8]) {
        2usize
    } else {
        0usize
    };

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
                let width = img.width();
                let height = img.height();
                if width > 0 && height > 0 && width.max(height) >= min_edge {
                    let score = (u64::from(width).saturating_mul(u64::from(height)), candidate.len());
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

/// Scans RAW/DNG bytes for embedded JPEGs and returns the largest valid decoded JPEG payload.
pub fn extract_largest_embedded_jpeg(raw_bytes: &[u8]) -> Option<Vec<u8>> {
    extract_embedded_jpeg_with_options(raw_bytes, false, 1)
}

/// Scans JPEG APP1 or RAW/DNG bytes for embedded JPEGs whose longer edge is at least `min_edge`.
/// Skips offset `0` when the outer container starts with JPEG SOI (`FF D8`).
pub fn extract_crisp_embedded_jpeg(bytes: &[u8], min_edge: u32) -> Option<Vec<u8>> {
    extract_embedded_jpeg_with_options(bytes, true, min_edge)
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

fn sanitized_extension_parts(filename: &str, fallback_path: Option<&str>) -> String {
    let candidate = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .or_else(|| {
            fallback_path.and_then(|path| {
                path.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(path)
                    .rsplit_once('.')
                    .map(|(_, ext)| ext)
            })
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

fn sanitized_extension(item: &MediaItem) -> String {
    sanitized_extension_parts(&item.filename, Some(&item.device_path))
}

fn sanitized_drive_extension(item: &DriveMediaItem) -> String {
    sanitized_extension_parts(&item.filename, None)
}

fn photo_head_probe_bytes(ext: &str) -> Option<u64> {
    match ext {
        "jpg" | "jpeg" => Some(ADB_PHOTO_HEAD_PROBE_BYTES),
        "dng" | "arw" | "cr2" | "cr3" | "nef" | "orf" | "raf" | "rw2" => {
            Some(ADB_RAW_HEAD_PROBE_BYTES)
        }
        _ => None,
    }
}

fn drive_media_download_url(base_url: &str, file_id: &str) -> Result<Url, String> {
    let clean_id = file_id.trim();
    if clean_id.is_empty() {
        return Err("Google Drive file ID is empty.".to_string());
    }
    let base = base_url.trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/drive/v3/files/"))
        .map_err(|e| format!("failed to build Google Drive download URL: {e}"))?;
    url.path_segments_mut()
        .map_err(|_| "invalid Google Drive base URL".to_string())?
        .pop_if_empty()
        .push(clean_id);
    url.query_pairs_mut()
        .append_pair("alt", "media")
        .append_pair("supportsAllDrives", "true");
    Ok(url)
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

    async fn commit_encoded_thumbnail_with_orientation(
        &self,
        cache_path: PathBuf,
        raw_bytes: Vec<u8>,
        fallback_orientation: u16,
    ) -> Result<(), String> {
        let cache_dir = self.cache_dir.clone();
        let max_bytes = self.max_bytes;
        tokio::task::spawn_blocking(move || {
            let jpeg_bytes =
                encode_jpeg_thumbnail_with_orientation(&raw_bytes, fallback_orientation)?;
            Self::write_bytes_atomically_in(&cache_dir, &cache_path, &jpeg_bytes)?;
            let _ = Self::evict_cache_dir_if_needed(&cache_dir, max_bytes);
            Ok(())
        })
        .await
        .map_err(|e| format!("thumbnail commit task failed: {e}"))?
    }

    async fn commit_encoded_thumbnail(
        &self,
        cache_path: PathBuf,
        raw_bytes: Vec<u8>,
    ) -> Result<(), String> {
        self.commit_encoded_thumbnail_with_orientation(cache_path, raw_bytes, 1)
            .await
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

    fn collect_cached_filenames<'a, T: 'a, I, F>(&self, items: I, key_fn: F) -> HashMap<String, String>
    where
        I: IntoIterator<Item = &'a T>,
        F: Fn(&T) -> (&str, String),
    {
        let mut cached = HashMap::new();
        for item in items {
            let (id, key) = key_fn(item);
            let filename = format!("{key}.jpg");
            let path = self.cache_dir.join(&filename);
            if is_nonempty_file(&path) {
                cached.insert(id.to_string(), filename);
            }
        }
        cached
    }

    /// Checks `{cache_dir}/{key}.jpg` for each local media item in one pass, returning `item.id -> filename`.
    pub fn get_cached_thumbnail_paths(&self, items: &[MediaItem]) -> HashMap<String, String> {
        self.collect_cached_filenames(items.iter(), |item| {
            (
                item.id.as_str(),
                cache_key(
                    &item.device_serial,
                    &item.device_path,
                    item.modified_epoch,
                    item.size_bytes,
                ),
            )
        })
    }

    /// Checks `{cache_dir}/{key}.jpg` for each Google Drive item in one pass, returning `item.id -> filename`.
    pub fn get_cached_drive_thumbnail_paths(
        &self,
        items: &[DriveMediaItem],
    ) -> HashMap<String, String> {
        self.collect_cached_filenames(items.iter(), |item| {
            (
                item.id.as_str(),
                drive_cache_key(&item.id, item.modified_epoch, item.size_bytes),
            )
        })
    }

    async fn decode_and_commit_photo_thumbnail(
        &self,
        key: &str,
        ext: &str,
        raw_bytes: Vec<u8>,
        existing_file: Option<&Path>,
        cache_path: &Path,
    ) -> Result<bool, String> {
        let is_raw = is_raw_extension(ext);
        let raw_arc = Arc::new(raw_bytes);

        if is_raw {
            let raw_for_extract = Arc::clone(&raw_arc);
            let embedded = tokio::task::spawn_blocking(move || {
                let outer_orientation = read_exif_orientation(&raw_for_extract);
                extract_largest_embedded_jpeg(&raw_for_extract)
                    .map(|jpeg| (jpeg, outer_orientation))
            })
            .await
            .map_err(|e| format!("RAW embedded JPEG extraction task failed: {e}"))?;

            if let Some((jpeg_bytes, outer_orientation)) = embedded {
                if self
                    .commit_encoded_thumbnail_with_orientation(
                        cache_path.to_path_buf(),
                        jpeg_bytes,
                        outer_orientation,
                    )
                    .await
                    .is_ok()
                {
                    return Ok(true);
                }
            }
        }

        let raw_owned = Arc::try_unwrap(raw_arc).unwrap_or_else(|a| (*a).clone());
        if self
            .commit_encoded_thumbnail(cache_path.to_path_buf(), raw_owned.clone())
            .await
            .is_ok()
        {
            return Ok(true);
        }

        // Fallback to ffmpeg for formats unsupported by `image` (e.g. HEIC/HEIF/AVIF/TIFF/RAW).
        if let Some(ffmpeg) = self.ffmpeg_path() {
            let temp_input_guard = if existing_file.is_some() {
                None
            } else {
                let tmp = TempFileGuard::new(self.make_temp_path(&format!("ff-{key}"), ext)?);
                tokio::fs::write(tmp.path(), &raw_owned)
                    .await
                    .map_err(|e| format!("failed to write temp photo {}: {e}", tmp.path().display()))?;
                Some(tmp)
            };
            let input_path = existing_file
                .or_else(|| temp_input_guard.as_ref().map(|g| g.path()))
                .unwrap_or_else(|| Path::new(""));
            let tmp_out = TempFileGuard::new(self.make_temp_path(key, "out.jpg")?);
            if run_ffmpeg_single_frame(&ffmpeg, None, input_path, tmp_out.path()).await? {
                self.commit_thumbnail_from_file(cache_path, tmp_out.path())
                    .await?;
                return Ok(true);
            }
        }

        Ok(false)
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

        let ext = sanitized_extension(item);
        match item.media_type {
            MediaType::Photo => {
                // 2. Fast head-pull path for ADB JPEG/RAW photos larger than 512 KiB.
                if item.transport == TransportMode::Adb && item.size_bytes > ADB_RAW_HEAD_PROBE_BYTES
                {
                    if let Some(probe_bytes) = photo_head_probe_bytes(&ext) {
                        let tmp_head =
                            TempFileGuard::new(self.make_temp_path(&format!("head-{key}"), &ext)?);
                        if let Ok(Some(bytes_pulled)) = device_mgr
                            .pull_file_head(
                                &item.device_serial,
                                item.transport,
                                &item.device_path,
                                probe_bytes,
                                tmp_head.path(),
                            )
                            .await
                        {
                            if bytes_pulled > 0 {
                                if let Ok(head_bytes) = tokio::fs::read(tmp_head.path()).await {
                                    let extracted = tokio::task::spawn_blocking(move || {
                                        let outer_orientation = read_exif_orientation(&head_bytes);
                                        extract_crisp_embedded_jpeg(
                                            &head_bytes,
                                            MIN_EMBEDDED_THUMB_EDGE,
                                        )
                                        .map(|jpeg| (jpeg, outer_orientation))
                                    })
                                    .await
                                    .ok()
                                    .flatten();

                                    if let Some((jpeg_bytes, outer_orientation)) = extracted {
                                        if self
                                            .commit_encoded_thumbnail_with_orientation(
                                                cache_path.clone(),
                                                jpeg_bytes,
                                                outer_orientation,
                                            )
                                            .await
                                            .is_ok()
                                        {
                                            return Ok(Some(cache_path));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 3. Bounded full-file pull fallback.
                if item.size_bytes > MAX_DIRECT_PHOTO_PULL_BYTES {
                    return Ok(None);
                }

                let tmp_input = TempFileGuard::new(self.make_temp_path(&key, &ext)?);
                device_mgr
                    .pull_file_background(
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
                    .decode_and_commit_photo_thumbnail(
                        &key,
                        &ext,
                        raw_bytes,
                        Some(tmp_input.path()),
                        &cache_path,
                    )
                    .await?
                {
                    return Ok(Some(cache_path));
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
                    .pull_file_background(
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

    async fn convert_non_native_photo_to_preview(
        &self,
        key: &str,
        ext: &str,
        src_path: &Path,
        preview_path: &Path,
        filename: &str,
    ) -> Result<PathBuf, String> {
        // RAW / non-browser photo (.dng, .heic, .heif, .tif, .tiff, .arw, .cr2, ...):
        // Extract full-res embedded JPEG or transcode to high-quality JPEG (max 2400px, q88).
        let raw_bytes = tokio::fs::read(src_path).await.map_err(|e| {
            format!("failed to read pulled photo {}: {e}", src_path.display())
        })?;

        let cache_dir = self.cache_dir.clone();
        let preview_clone = preview_path.to_path_buf();
        let is_raw = is_raw_extension(ext);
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
            touch_mtime(preview_path);
            self.populate_missing_thumb_from_bytes(key, jpeg_bytes).await;
            let _ = self.evict_preview_dir_if_needed(Some(preview_path));
            return Ok(preview_path.to_path_buf());
        }

        if let Some(ffmpeg) = self.ffmpeg_path() {
            let tmp_out =
                TempFileGuard::new(self.make_temp_path(&format!("preview-jpg-{key}"), "jpg")?);
            if run_ffmpeg_preview_frame(&ffmpeg, src_path, tmp_out.path()).await? {
                ensure_parent_dir(preview_path)?;
                std::fs::rename(tmp_out.path(), preview_path).map_err(|e| {
                    format!(
                        "failed to move {} to {}: {e}",
                        tmp_out.path().display(),
                        preview_path.display()
                    )
                })?;
                tmp_out.disarm();
                touch_mtime(preview_path);
                self.populate_missing_thumb_from_image_file(key, preview_path)
                    .await;
                let _ = self.evict_preview_dir_if_needed(Some(preview_path));
                return Ok(preview_path.to_path_buf());
            }
        }

        Err(format!(
            "Failed to generate browser preview for {filename}. Install FFmpeg or check the file format."
        ))
    }

    async fn run_ffmpeg_compat_transcode(
        &self,
        ffmpeg: &Path,
        key: &str,
        src_path: &Path,
        compat_path: &Path,
    ) -> Result<PathBuf, String> {
        let tmp_out = TempFileGuard::new(self.make_temp_path(&format!("compat-{key}"), "mp4")?);
        let output = ffmpeg_command(ffmpeg)
            .arg("-y")
            .arg("-i")
            .arg(src_path)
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

        ensure_parent_dir(compat_path)?;
        std::fs::rename(tmp_out.path(), compat_path).map_err(|e| {
            format!(
                "failed to move {} to {}: {e}",
                tmp_out.path().display(),
                compat_path.display()
            )
        })?;
        tmp_out.disarm();
        touch_mtime(compat_path);

        let _ = self.evict_preview_dir_if_needed(Some(compat_path));
        Ok(compat_path.to_path_buf())
    }

    async fn download_drive_media_to_file(
        http: &reqwest::Client,
        base_url: &str,
        access_token: &str,
        file_id: &str,
        dest_path: &Path,
    ) -> Result<(), String> {
        let url = drive_media_download_url(base_url, file_id)?;
        let mut resp = http
            .get(url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| format!("failed to download Google Drive media: {e}"))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(match status {
                StatusCode::UNAUTHORIZED => {
                    "Google Drive authentication expired. Please sign in again.".to_string()
                }
                StatusCode::FORBIDDEN => {
                    "Access denied while downloading media from Google Drive.".to_string()
                }
                StatusCode::NOT_FOUND => {
                    "File not found on Google Drive.".to_string()
                }
                _ => format!("Google Drive download failed ({status}): {body}"),
            });
        }

        ensure_parent_dir(dest_path)?;
        let mut file = tokio::fs::File::create(dest_path)
            .await
            .map_err(|e| format!("failed to create {}: {e}", dest_path.display()))?;

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("failed reading Google Drive download stream: {e}"))?
        {
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("failed writing {}: {e}", dest_path.display()))?;
        }
        file.flush()
            .await
            .map_err(|e| format!("failed flushing {}: {e}", dest_path.display()))?;
        Ok(())
    }

    async fn get_or_fetch_drive_thumbnail_with_base(
        &self,
        http: &reqwest::Client,
        base_url: &str,
        access_token: &str,
        item: &DriveMediaItem,
    ) -> Result<Option<PathBuf>, String> {
        let key = drive_cache_key(&item.id, item.modified_epoch, item.size_bytes);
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

        if let Some(link) = item
            .thumbnail_link
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let upgraded = upgrade_drive_thumbnail_link(link, DRIVE_THUMB_FETCH_EDGE);
            if let Ok(resp) = http.get(&upgraded).bearer_auth(access_token).send().await {
                let status = resp.status();
                if status == StatusCode::UNAUTHORIZED {
                    return Err(
                        "Google Drive authentication expired. Please sign in again.".to_string()
                    );
                }
                if status.is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        if !bytes.is_empty()
                            && self
                                .commit_encoded_thumbnail(cache_path.clone(), bytes.to_vec())
                                .await
                                .is_ok()
                        {
                            return Ok(Some(cache_path));
                        }
                    }
                }
            }
        }

        if item.media_type != MediaType::Photo || item.size_bytes > MAX_DRIVE_THUMB_FALLBACK_BYTES {
            return Ok(None);
        }

        let url = drive_media_download_url(base_url, &item.id)?;
        let mut resp = http
            .get(url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| format!("failed to fetch Drive photo for thumbnail: {e}"))?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err("Google Drive authentication expired. Please sign in again.".to_string());
        }
        if !status.is_success() {
            return Ok(None);
        }
        if resp
            .content_length()
            .is_some_and(|len| len > MAX_DRIVE_THUMB_FALLBACK_BYTES)
        {
            return Ok(None);
        }

        let mut raw_bytes = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("failed reading Drive thumbnail fallback stream: {e}"))?
        {
            if raw_bytes.len().saturating_add(chunk.len())
                > MAX_DRIVE_THUMB_FALLBACK_BYTES as usize
            {
                return Ok(None);
            }
            raw_bytes.extend_from_slice(&chunk);
        }

        if raw_bytes.is_empty() {
            return Ok(None);
        }

        let ext = sanitized_drive_extension(item);
        if self
            .decode_and_commit_photo_thumbnail(&key, &ext, raw_bytes, None, &cache_path)
            .await?
        {
            return Ok(Some(cache_path));
        }

        Ok(None)
    }

    pub async fn get_or_fetch_drive_thumbnail(
        &self,
        http: &reqwest::Client,
        access_token: &str,
        item: &DriveMediaItem,
    ) -> Result<Option<PathBuf>, String> {
        self.get_or_fetch_drive_thumbnail_with_base(http, GOOGLE_API_BASE, access_token, item)
            .await
    }

    async fn fetch_drive_preview_photo_with_base(
        &self,
        http: &reqwest::Client,
        base_url: &str,
        access_token: &str,
        item: &DriveMediaItem,
    ) -> Result<PathBuf, String> {
        if item.media_type != MediaType::Photo {
            return Err("Drive photo preview download is only supported for photos.".to_string());
        }

        let key = drive_cache_key(&item.id, item.modified_epoch, item.size_bytes);
        let ext = sanitized_drive_extension(item);
        let is_native_photo = is_browser_native_photo_extension(&ext);
        let preview_ext = if is_native_photo { ext.as_str() } else { "jpg" };
        let preview_path = self
            .cache_dir
            .join("preview")
            .join(format!("{key}.{preview_ext}"));

        if is_nonempty_file(&preview_path) {
            touch_mtime(&preview_path);
            if !is_native_photo {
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
            if !is_native_photo {
                self.populate_missing_thumb_from_image_file(&key, &preview_path)
                    .await;
            }
            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        let tmp_guard = TempFileGuard::new(self.make_temp_path(&format!("preview-{key}"), &ext)?);
        Self::download_drive_media_to_file(
            http,
            base_url,
            access_token,
            &item.id,
            tmp_guard.path(),
        )
        .await?;

        if is_native_photo {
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
            self.populate_missing_thumb_from_image_file(&key, &preview_path)
                .await;
            let _ = self.evict_preview_dir_if_needed(Some(&preview_path));
            return Ok(preview_path);
        }

        self.convert_non_native_photo_to_preview(
            &key,
            &ext,
            tmp_guard.path(),
            &preview_path,
            &item.filename,
        )
        .await
    }

    pub async fn fetch_drive_preview_photo(
        &self,
        http: &reqwest::Client,
        access_token: &str,
        item: &DriveMediaItem,
    ) -> Result<PathBuf, String> {
        self.fetch_drive_preview_photo_with_base(http, GOOGLE_API_BASE, access_token, item)
            .await
    }

    pub async fn transcode_drive_video_preview(
        &self,
        http: &reqwest::Client,
        access_token: &str,
        item: &DriveMediaItem,
    ) -> Result<PathBuf, String> {
        if item.media_type != MediaType::Video {
            return Err("Video transcoding is only supported for videos.".to_string());
        }

        let key = drive_cache_key(&item.id, item.modified_epoch, item.size_bytes);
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

        let ffmpeg = self.ffmpeg_path().ok_or_else(|| {
            "FFmpeg is required to transcode this video for playback. Configure ffmpeg.exe in Settings or install FFmpeg via WinGet."
                .to_string()
        })?;

        let ext = sanitized_drive_extension(item);
        let tmp_src =
            TempFileGuard::new(self.make_temp_path(&format!("drive-video-{key}"), &ext)?);
        Self::download_drive_media_to_file(
            http,
            GOOGLE_API_BASE,
            access_token,
            &item.id,
            tmp_src.path(),
        )
        .await?;

        self.run_ffmpeg_compat_transcode(&ffmpeg, &key, tmp_src.path(), &compat_path)
            .await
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

        self.convert_non_native_photo_to_preview(
            &key,
            &ext,
            tmp_guard.path(),
            &preview_path,
            &item.filename,
        )
        .await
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

        self.run_ffmpeg_compat_transcode(&ffmpeg, &key, &src_path, &compat_path)
            .await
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
        assert_eq!(decoded.width(), 384);
        assert_eq!(decoded.height(), 192);
    }

    fn make_synthetic_jpeg_with_exif(
        width: u32,
        height: u32,
        orientation: u16,
        embedded_thumb: Option<&[u8]>,
    ) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
        }));
        let mut base_jpeg = Vec::new();
        img.write_to(&mut Cursor::new(&mut base_jpeg), image::ImageFormat::Jpeg)
            .expect("encode synthetic outer jpeg");
        assert!(base_jpeg.starts_with(&[0xFF, 0xD8]));

        let mut app1_payload = Vec::new();
        app1_payload.extend_from_slice(b"Exif\0\0");
        app1_payload.extend_from_slice(b"II\x2A\x00");
        app1_payload.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset = 8
        app1_payload.extend_from_slice(&1u16.to_le_bytes()); // 1 IFD0 entry
        app1_payload.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
        app1_payload.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        app1_payload.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        app1_payload.extend_from_slice(&orientation.to_le_bytes());
        app1_payload.extend_from_slice(&[0, 0]);
        app1_payload.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
        if let Some(thumb) = embedded_thumb {
            app1_payload.extend_from_slice(thumb);
        }

        let seg_len = u16::try_from(app1_payload.len() + 2).expect("APP1 fits in u16");
        let mut out = Vec::with_capacity(base_jpeg.len() + app1_payload.len() + 4);
        out.extend_from_slice(&base_jpeg[..2]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&app1_payload);
        out.extend_from_slice(&base_jpeg[2..]);
        out
    }

    #[test]
    fn test_extract_crisp_embedded_jpeg_skips_outer_soi_and_rejects_tiny_thumb() {
        let tiny_img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 3) as u8, 80])
        }));
        let mut tiny_jpeg = Vec::new();
        tiny_img
            .write_to(&mut Cursor::new(&mut tiny_jpeg), image::ImageFormat::Jpeg)
            .expect("encode 64x48 jpeg");

        let crisp_img =
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(320, 240, |x, y| {
                image::Rgb([(x % 255) as u8, (y % 255) as u8, 210])
            }));
        let mut crisp_jpeg = Vec::new();
        crisp_img
            .write_to(&mut Cursor::new(&mut crisp_jpeg), image::ImageFormat::Jpeg)
            .expect("encode 320x240 jpeg");

        let outer_with_tiny = make_synthetic_jpeg_with_exif(800, 600, 1, Some(&tiny_jpeg));
        assert_eq!(
            extract_crisp_embedded_jpeg(&outer_with_tiny, MIN_EMBEDDED_THUMB_EDGE),
            None
        );

        let outer_with_crisp = make_synthetic_jpeg_with_exif(800, 600, 1, Some(&crisp_jpeg));
        let extracted = extract_crisp_embedded_jpeg(&outer_with_crisp, MIN_EMBEDDED_THUMB_EDGE)
            .expect("should extract crisp 320x240 embedded JPEG");
        assert_eq!(extracted, crisp_jpeg);
        let decoded = image::load_from_memory(&extracted).expect("decode extracted crisp thumb");
        assert_eq!(decoded.width(), 320);
        assert_eq!(decoded.height(), 240);
    }

    #[test]
    fn test_read_exif_orientation_parses_portrait_rotation() {
        let portrait_jpeg = make_synthetic_jpeg_with_exif(800, 400, 6, None);
        assert_eq!(read_exif_orientation(&portrait_jpeg), 6);

        let rotated_thumb =
            encode_jpeg_thumbnail(&portrait_jpeg).expect("encode portrait thumbnail");
        let decoded = image::load_from_memory(&rotated_thumb).expect("decode rotated thumbnail");
        assert_eq!(decoded.width(), 192);
        assert_eq!(decoded.height(), 384);

        assert_eq!(read_exif_orientation(b"not-an-exif-image"), 1);
    }

    #[tokio::test]
    async fn test_cached_thumbnail_lookups_and_drive_thumbnail_fetch() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let dir = make_temp_cache_dir("drive-thumb");
        let engine = ThumbnailEngine::new(dir.clone(), DEFAULT_CACHE_MAX_BYTES, None);

        let local_item = MediaItem {
            id: "local-1".to_string(),
            device_serial: "SER1".to_string(),
            transport: TransportMode::Adb,
            device_path: "/sdcard/DCIM/a.jpg".to_string(),
            filename: "a.jpg".to_string(),
            album: "Camera".to_string(),
            media_type: MediaType::Photo,
            mime_type: "image/jpeg".to_string(),
            size_bytes: 1234,
            modified_epoch: 1_760_000_000,
            duration_ms: None,
            width: Some(800),
            height: Some(400),
        };
        let local_key = cache_key(
            &local_item.device_serial,
            &local_item.device_path,
            local_item.modified_epoch,
            local_item.size_bytes,
        );
        let local_filename = format!("{local_key}.jpg");
        std::fs::write(dir.join(&local_filename), b"cached-jpg").expect("write cached thumb");

        let cached_local = engine.get_cached_thumbnail_paths(&[local_item]);
        assert_eq!(cached_local.get("local-1"), Some(&local_filename));

        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(480, 320, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 100])
        }));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode png");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock addr");
        let png_for_thumb_link = png_bytes.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).await.expect("read");
            let req = String::from_utf8_lossy(&req_buf[..n]).to_string();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png_for_thumb_link.len()
            );
            stream.write_all(header.as_bytes()).await.expect("header");
            stream.write_all(&png_for_thumb_link).await.expect("body");
            let _ = stream.shutdown().await;
            req
        });

        let drive_item = DriveMediaItem {
            id: "1DrivePhotoFile123".to_string(),
            folder_id: "1Folder123".to_string(),
            filename: "drive.png".to_string(),
            media_type: MediaType::Photo,
            mime_type: "image/png".to_string(),
            size_bytes: 5000,
            modified_epoch: 1_760_000_100,
            duration_ms: None,
            width: Some(480),
            height: Some(320),
            thumbnail_link: Some(format!("http://{addr}/thumb=s220")),
            web_view_link: None,
        };

        let http = reqwest::Client::new();
        let fetched = engine
            .get_or_fetch_drive_thumbnail(&http, "tok-drive", &drive_item)
            .await
            .expect("fetch drive thumb")
            .expect("path present");
        let req = server.await.unwrap();
        assert!(req.contains("/thumb=s480"));
        assert!(req.to_ascii_lowercase().contains("authorization: bearer tok-drive"));
        assert!(fetched.is_file());

        let expected_drive_file = format!(
            "{}.jpg",
            drive_cache_key(&drive_item.id, drive_item.modified_epoch, drive_item.size_bytes)
        );
        let cached_drive = engine.get_cached_drive_thumbnail_paths(&[drive_item]);
        assert_eq!(
            cached_drive.get("1DrivePhotoFile123"),
            Some(&expected_drive_file)
        );

        // Fallback when thumbnail_link is None: downloads original photo via /drive/v3/files/{id}?alt=media
        let fallback_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fallback server");
        let fallback_addr = fallback_listener.local_addr().expect("fallback addr");
        let png_clone = png_bytes.clone();
        let fallback_server = tokio::spawn(async move {
            let (mut stream, _) = fallback_listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).await.expect("read");
            let req = String::from_utf8_lossy(&req_buf[..n]).to_string();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png_clone.len()
            );
            stream.write_all(header.as_bytes()).await.expect("header");
            stream.write_all(&png_clone).await.expect("body");
            let _ = stream.shutdown().await;
            req
        });
        let fallback_item = DriveMediaItem {
            id: "1DriveFallbackPhoto1".to_string(),
            folder_id: "1Folder123".to_string(),
            filename: "fallback.png".to_string(),
            media_type: MediaType::Photo,
            mime_type: "image/png".to_string(),
            size_bytes: png_bytes.len() as u64,
            modified_epoch: 1_760_000_200,
            duration_ms: None,
            width: Some(480),
            height: Some(320),
            thumbnail_link: None,
            web_view_link: None,
        };
        let fallback_fetched = engine
            .get_or_fetch_drive_thumbnail_with_base(
                &http,
                &format!("http://{fallback_addr}"),
                "tok-fallback",
                &fallback_item,
            )
            .await
            .expect("fetch fallback drive thumb")
            .expect("fallback thumb path");
        let fallback_req = fallback_server.await.unwrap();
        assert!(fallback_req.contains("/drive/v3/files/1DriveFallbackPhoto1?alt=media&supportsAllDrives=true"));
        assert!(fallback_fetched.is_file());

        let _ = std::fs::remove_dir_all(&dir);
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
