use sha2::{Digest, Sha256};

use crate::models::MediaType;

/// Maps supported image and video filename extensions to `(MediaType, mime_type)`.
pub fn classify_media_extension(filename: &str) -> Option<(MediaType, &'static str)> {
    let basename = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let (_, ext) = basename.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some((MediaType::Photo, "image/jpeg")),
        "png" => Some((MediaType::Photo, "image/png")),
        "webp" => Some((MediaType::Photo, "image/webp")),
        "gif" => Some((MediaType::Photo, "image/gif")),
        "bmp" => Some((MediaType::Photo, "image/bmp")),
        "tif" | "tiff" => Some((MediaType::Photo, "image/tiff")),
        "avif" => Some((MediaType::Photo, "image/avif")),
        "heic" | "heif" => Some((MediaType::Photo, "image/heic")),
        "dng" => Some((MediaType::Photo, "image/x-adobe-dng")),
        "arw" | "cr2" | "cr3" | "nef" | "orf" | "raf" | "rw2" | "raw" => {
            Some((MediaType::Photo, "image/x-raw"))
        }
        "mp4" | "m4v" => Some((MediaType::Video, "video/mp4")),
        "mov" => Some((MediaType::Video, "video/quicktime")),
        "mkv" => Some((MediaType::Video, "video/x-matroska")),
        "webm" => Some((MediaType::Video, "video/webm")),
        "3gp" | "3g2" => Some((MediaType::Video, "video/3gpp")),
        "avi" => Some((MediaType::Video, "video/x-msvideo")),
        "ts" | "mts" => Some((MediaType::Video, "video/mp2t")),
        _ => None,
    }
}

/// Returns `true` for Android thumbnail caches, trashed items, and app-private data directories.
pub fn is_excluded_media_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    if normalized.contains("/.thumbnails")
        || normalized.contains("/.trashed")
        || normalized.contains("/.cache")
        || normalized.contains("/android/data/")
        || normalized.contains("/android/obb/")
        || normalized.starts_with("android/data/")
        || normalized.starts_with("android/obb/")
        || normalized.ends_with("/android/data")
        || normalized.ends_with("/android/obb")
    {
        return true;
    }

    normalized.split('/').any(|segment| {
        segment == ".thumbnails" || segment == ".cache" || segment.starts_with(".trashed")
    })
}

/// Computes a deterministic SHA-256 hex identifier for a media item on a device.
pub fn make_media_id(serial: &str, device_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serial.as_bytes());
    hasher.update(b"\0");
    hasher.update(device_path.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_media_extension_case_insensitive() {
        assert_eq!(
            classify_media_extension("IMG_001.JPG"),
            Some((MediaType::Photo, "image/jpeg"))
        );
        assert_eq!(
            classify_media_extension("portrait.heic"),
            Some((MediaType::Photo, "image/heic"))
        );
        assert_eq!(
            classify_media_extension("clip.MP4"),
            Some((MediaType::Video, "video/mp4"))
        );
        assert_eq!(
            classify_media_extension("take.mov"),
            Some((MediaType::Video, "video/quicktime"))
        );
        assert_eq!(classify_media_extension("notes.txt"), None);
        assert_eq!(classify_media_extension("download.tmp"), None);
    }

    #[test]
    fn test_classify_all_supported_extensions_and_excluded_paths() {
        assert_eq!(
            classify_media_extension("raw.DNG"),
            Some((MediaType::Photo, "image/x-adobe-dng"))
        );
        assert_eq!(
            classify_media_extension("anim.WeBp"),
            Some((MediaType::Photo, "image/webp"))
        );
        assert_eq!(
            classify_media_extension("loop.gif"),
            Some((MediaType::Photo, "image/gif"))
        );
        assert_eq!(
            classify_media_extension("bitmap.BMP"),
            Some((MediaType::Photo, "image/bmp"))
        );
        assert_eq!(
            classify_media_extension("scan.tif"),
            Some((MediaType::Photo, "image/tiff"))
        );
        assert_eq!(
            classify_media_extension("scan.TIFF"),
            Some((MediaType::Photo, "image/tiff"))
        );
        assert_eq!(
            classify_media_extension("hdr.avif"),
            Some((MediaType::Photo, "image/avif"))
        );
        assert_eq!(
            classify_media_extension("burst.heif"),
            Some((MediaType::Photo, "image/heic"))
        );
        for raw_name in [
            "shot.arw",
            "shot.CR2",
            "shot.cr3",
            "shot.nef",
            "shot.orf",
            "shot.raf",
            "shot.rw2",
            "shot.raw",
        ] {
            assert_eq!(
                classify_media_extension(raw_name),
                Some((MediaType::Photo, "image/x-raw"))
            );
        }
        assert_eq!(
            classify_media_extension("apple.m4v"),
            Some((MediaType::Video, "video/mp4"))
        );
        assert_eq!(
            classify_media_extension("movie.MKV"),
            Some((MediaType::Video, "video/x-matroska"))
        );
        assert_eq!(
            classify_media_extension("web.WEBM"),
            Some((MediaType::Video, "video/webm"))
        );
        assert_eq!(
            classify_media_extension("clip.3GP"),
            Some((MediaType::Video, "video/3gpp"))
        );
        assert_eq!(
            classify_media_extension("clip.3g2"),
            Some((MediaType::Video, "video/3gpp"))
        );
        assert_eq!(
            classify_media_extension("legacy.avi"),
            Some((MediaType::Video, "video/x-msvideo"))
        );
        assert_eq!(
            classify_media_extension("cam.mts"),
            Some((MediaType::Video, "video/mp2t"))
        );
        assert_eq!(
            classify_media_extension("stream.ts"),
            Some((MediaType::Video, "video/mp2t"))
        );
        assert_eq!(classify_media_extension("dir.jpg/noext"), None);

        assert!(is_excluded_media_path("/sdcard/DCIM/.thumbnails/123.jpg"));
        assert!(is_excluded_media_path(
            "/sdcard/DCIM/Camera/.trashed-1765972800-IMG.jpg"
        ));
        assert!(is_excluded_media_path(
            "/sdcard/Android/data/com.app/files/pic.jpg"
        ));
        assert!(is_excluded_media_path(
            "/sdcard/Android/obb/com.game/asset.mp4"
        ));
        assert!(is_excluded_media_path("/sdcard/Pictures/.cache/thumb.webp"));
        assert!(!is_excluded_media_path(
            "/storage/9C33-6BBD/DCIM/Camera/Mom's 4K Clip (2026).mp4"
        ));

        let id1 = make_media_id("SER1", "/sdcard/DCIM/a.jpg");
        let id2 = make_media_id("SER1", "/sdcard/DCIM/a.jpg");
        let id3 = make_media_id("SER2", "/sdcard/DCIM/a.jpg");
        assert_eq!(id1.len(), 64);
        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
    }
}
