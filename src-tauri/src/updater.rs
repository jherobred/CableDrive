use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, USER_AGENT};
use reqwest::StatusCode;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::models::{UpdateDownloadProgress, UpdateInfo};

pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/jherobred/CableDrive/releases/latest";
const GITHUB_RELEASES_PAGE_URL: &str = "https://github.com/jherobred/CableDrive/releases";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<Vec<PrereleaseIdent>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PrereleaseIdent {
    Numeric(u64),
    Alpha(String),
}

impl Ord for PrereleaseIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PrereleaseIdent::Numeric(a), PrereleaseIdent::Numeric(b)) => a.cmp(b),
            (PrereleaseIdent::Numeric(_), PrereleaseIdent::Alpha(_)) => Ordering::Less,
            (PrereleaseIdent::Alpha(_), PrereleaseIdent::Numeric(_)) => Ordering::Greater,
            (PrereleaseIdent::Alpha(a), PrereleaseIdent::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PrereleaseIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ParsedSemver {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => {
                    for (left, right) in a.iter().zip(b.iter()) {
                        let ord = left.cmp(right);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    a.len().cmp(&b.len())
                }
            })
    }
}

impl PartialOrd for ParsedSemver {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .to_string()
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let cleaned = normalize_version(raw);
    let without_build = cleaned.split('+').next()?.trim();
    if without_build.is_empty() {
        return None;
    }

    let (core, pre_raw) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };

    let mut core_parts = core.split('.');
    let major = core_parts.next()?.parse::<u64>().ok()?;
    let minor = core_parts.next()?.parse::<u64>().ok()?;
    let patch = match core_parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    if core_parts.next().is_some() {
        return None;
    }

    let prerelease = match pre_raw {
        Some(pre) => {
            if pre.is_empty() {
                return None;
            }
            let mut idents = Vec::new();
            for part in pre.split('.') {
                if part.is_empty() {
                    return None;
                }
                if part.bytes().all(|b| b.is_ascii_digit()) {
                    let num = part.parse::<u64>().ok()?;
                    idents.push(PrereleaseIdent::Numeric(num));
                } else {
                    idents.push(PrereleaseIdent::Alpha(part.to_string()));
                }
            }
            Some(idents)
        }
        None => None,
    };

    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(curr), Some(lat)) => lat > curr,
        _ => false,
    }
}

pub fn parse_release_update(current_version: &str, release: &Value) -> Result<UpdateInfo, String> {
    let clean_current = normalize_version(current_version);
    let release_url = release
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(GITHUB_RELEASES_PAGE_URL)
        .to_string();

    let is_draft = release
        .get("draft")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_prerelease = release
        .get("prerelease")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if is_draft || is_prerelease {
        return Ok(UpdateInfo {
            current_version: clean_current.clone(),
            latest_version: clean_current,
            update_available: false,
            release_url,
            installer_url: None,
            installer_name: None,
            checksum_url: None,
            release_notes: None,
        });
    }

    let raw_tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub release JSON is missing tag_name.".to_string())?;
    let latest_version = normalize_version(raw_tag);

    let release_notes = release
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut setup_installer: Option<(String, String)> = None;
    let mut fallback_installer: Option<(String, String)> = None;
    let mut checksum_url: Option<String> = None;

    if let Some(assets) = release.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let Some(name) = asset
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(download_url) = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            if name.eq_ignore_ascii_case("SHA256SUMS.txt") && checksum_url.is_none() {
                checksum_url = Some(download_url.to_string());
                continue;
            }

            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".exe") {
                if lower.contains("setup") {
                    if setup_installer.is_none() {
                        setup_installer = Some((download_url.to_string(), name.to_string()));
                    }
                } else if fallback_installer.is_none() {
                    fallback_installer = Some((download_url.to_string(), name.to_string()));
                }
            }
        }
    }

    let (installer_url, installer_name) = match setup_installer.or(fallback_installer) {
        Some((url, name)) => (Some(url), Some(name)),
        None => (None, None),
    };

    let update_available = is_newer_version(&clean_current, &latest_version);

    Ok(UpdateInfo {
        current_version: clean_current,
        latest_version,
        update_available,
        release_url,
        installer_url,
        installer_name,
        checksum_url,
        release_notes,
    })
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim();
    if target.is_empty() {
        return None;
    }

    for line in sums_text.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }

        let filename = rest.strip_prefix('*').unwrap_or(rest).trim();
        let normalized_filename = filename
            .strip_prefix("./")
            .or_else(|| filename.strip_prefix(".\\"))
            .unwrap_or(filename);

        if normalized_filename == target {
            return Some(hash.to_ascii_lowercase());
        }
    }

    None
}

pub async fn check_latest_release(
    http: &reqwest::Client,
    api_url: &str,
    current_version: &str,
) -> Result<UpdateInfo, String> {
    let clean_current = normalize_version(current_version);
    let user_agent = format!("CableDrive/{clean_current}");

    let resp = http
        .get(api_url)
        .header(USER_AGENT, &user_agent)
        .header(ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Failed to check for updates: {e}"))?;

    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(UpdateInfo {
            current_version: clean_current.clone(),
            latest_version: clean_current,
            update_available: false,
            release_url: GITHUB_RELEASES_PAGE_URL.to_string(),
            installer_url: None,
            installer_name: None,
            checksum_url: None,
            release_notes: None,
        });
    }

    if !resp.status().is_success() {
        return Err(format!(
            "GitHub release check returned HTTP {}.",
            resp.status().as_u16()
        ));
    }

    let payload: Value = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse GitHub release response: {e}"))?;

    parse_release_update(&clean_current, &payload)
}

fn validate_download_url(raw_url: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw_url).map_err(|e| format!("Invalid update download URL: {e}"))?;
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "::1" | "[::1]")) => {
            Ok(parsed)
        }
        other => Err(format!("Unsupported update download URL scheme: {other}")),
    }
}

fn sanitize_installer_filename(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err(format!("Unsafe installer filename: {raw}"));
    }
    if !trimmed.to_ascii_lowercase().ends_with(".exe") {
        return Err(format!("Update asset must be a .exe installer: {raw}"));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b' '))
    {
        return Err(format!("Unsupported characters in installer filename: {raw}"));
    }
    Ok(trimmed.to_string())
}

pub async fn download_and_verify_installer<F>(
    http: &reqwest::Client,
    info: &UpdateInfo,
    updates_dir: &Path,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let raw_installer_url = info
        .installer_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "This release does not include a Windows installer.".to_string())?;
    let parsed_installer_url = validate_download_url(raw_installer_url)?;

    let raw_name: String = info
        .installer_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            parsed_installer_url
                .path_segments()
                .and_then(|mut s| s.next_back())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "CableDrive-Setup.exe".to_string());
    let safe_filename = sanitize_installer_filename(&raw_name)?;

    tokio::fs::create_dir_all(updates_dir)
        .await
        .map_err(|e| format!("Failed to create updates directory {}: {e}", updates_dir.display()))?;

    let part_path = updates_dir.join(format!("{safe_filename}.part"));
    let final_path = updates_dir.join(&safe_filename);

    let clean_current = normalize_version(&info.current_version);
    let user_agent = format!("CableDrive/{clean_current}");

    let mut resp = http
        .get(parsed_installer_url)
        .header(USER_AGENT, &user_agent)
        .send()
        .await
        .map_err(|e| format!("Failed to download installer: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Installer download returned HTTP {}.",
            resp.status().as_u16()
        ));
    }

    let total_bytes = resp.content_length();
    on_progress(UpdateDownloadProgress {
        downloaded_bytes: 0,
        total_bytes,
        status: "downloading".to_string(),
    });

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("Failed to create temp installer {}: {e}", part_path.display()))?;

    let mut hasher = Sha256::new();
    let mut downloaded_bytes: u64 = 0;
    let mut header_bytes = Vec::with_capacity(2);
    let mut last_emit = Instant::now();

    let stream_res: Result<(), String> = async {
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Failed while downloading installer: {e}"))?
        {
            if chunk.is_empty() {
                continue;
            }
            if header_bytes.len() < 2 {
                let need = 2 - header_bytes.len();
                header_bytes.extend_from_slice(&chunk[..chunk.len().min(need)]);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Failed to write installer data: {e}"))?;
            downloaded_bytes += chunk.len() as u64;

            let is_complete = total_bytes.is_some_and(|total| downloaded_bytes >= total);
            if is_complete || last_emit.elapsed() >= Duration::from_millis(80) {
                on_progress(UpdateDownloadProgress {
                    downloaded_bytes,
                    total_bytes,
                    status: "downloading".to_string(),
                });
                last_emit = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("Failed to flush downloaded installer: {e}"))?;
        Ok(())
    }
    .await;

    drop(file);
    if let Err(err) = stream_res {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(err);
    }

    if header_bytes.len() < 2 || &header_bytes[..2] != b"MZ" {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err("Downloaded installer is not a valid Windows executable (missing MZ header).".to_string());
    }

    on_progress(UpdateDownloadProgress {
        downloaded_bytes,
        total_bytes: total_bytes.or(Some(downloaded_bytes)),
        status: "verifying".to_string(),
    });

    if let Some(raw_checksum_url) = info
        .checksum_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let checksum_res: Result<(), String> = async {
            let parsed_checksum_url = validate_download_url(raw_checksum_url)?;
            let checksum_resp = http
                .get(parsed_checksum_url)
                .header(USER_AGENT, &user_agent)
                .send()
                .await
                .map_err(|e| format!("Failed to download SHA256SUMS.txt: {e}"))?;

            if !checksum_resp.status().is_success() {
                return Err(format!(
                    "Checksum download returned HTTP {}.",
                    checksum_resp.status().as_u16()
                ));
            }

            let sums_text = checksum_resp
                .text()
                .await
                .map_err(|e| format!("Failed to read SHA256SUMS.txt: {e}"))?;

            let expected = parse_sha256_for_asset(&sums_text, &raw_name).ok_or_else(|| {
                format!("SHA256SUMS.txt did not contain a checksum entry for {raw_name}.")
            })?;
            let actual = hex::encode(hasher.finalize());
            if !actual.eq_ignore_ascii_case(&expected) {
                return Err(format!(
                    "Installer SHA-256 verification failed (expected {expected}, got {actual})."
                ));
            }
            Ok(())
        }
        .await;

        if let Err(err) = checksum_res {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(err);
        }
    }

    if final_path.exists() {
        let _ = tokio::fs::remove_file(&final_path).await;
    }

    tokio::fs::rename(&part_path, &final_path).await.map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("Failed to finalize installer file: {e}")
    })?;

    on_progress(UpdateDownloadProgress {
        downloaded_bytes,
        total_bytes: total_bytes.or(Some(downloaded_bytes)),
        status: "ready".to_string(),
    });

    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_is_newer_version_semver_cases() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(is_newer_version("v1.2.2", "v1.2.10"));
        assert!(!is_newer_version("v1.2.10", "v1.2.2"));
        assert!(is_newer_version("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer_version("1.0.0-rc.2", "1.0.0-rc.10"));
    }

    #[test]
    fn test_parse_release_update_prefers_setup_exe_and_checksums() {
        let release = serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/jherobred/CableDrive/releases/tag/v0.2.0",
            "body": "- Faster USB scan\n- In-app updater",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "CableDrive-portable.exe",
                    "browser_download_url": "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/CableDrive-portable.exe"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/SHA256SUMS.txt"
                },
                {
                    "name": "CableDrive_0.2.0_x64-setup.exe",
                    "browser_download_url": "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/CableDrive_0.2.0_x64-setup.exe"
                }
            ]
        });

        let parsed = parse_release_update("0.1.0", &release).expect("parse release");
        assert_eq!(parsed.current_version, "0.1.0");
        assert_eq!(parsed.latest_version, "0.2.0");
        assert!(parsed.update_available);
        assert_eq!(
            parsed.installer_name.as_deref(),
            Some("CableDrive_0.2.0_x64-setup.exe")
        );
        assert_eq!(
            parsed.installer_url.as_deref(),
            Some("https://github.com/jherobred/CableDrive/releases/download/v0.2.0/CableDrive_0.2.0_x64-setup.exe")
        );
        assert_eq!(
            parsed.checksum_url.as_deref(),
            Some("https://github.com/jherobred/CableDrive/releases/download/v0.2.0/SHA256SUMS.txt")
        );
        assert_eq!(
            parsed.release_notes.as_deref(),
            Some("- Faster USB scan\n- In-app updater")
        );
    }

    #[test]
    fn test_parse_sha256_for_asset() {
        let hash_setup = "a".repeat(64);
        let hash_zip = "B".repeat(64);
        let sums = format!(
            "# comment\n{hash_zip} *CableDrive_0.2.0_x64.zip\n{hash_setup}  CableDrive_0.2.0_x64-setup.exe\n"
        );

        assert_eq!(
            parse_sha256_for_asset(&sums, "CableDrive_0.2.0_x64-setup.exe"),
            Some(hash_setup)
        );
        assert_eq!(
            parse_sha256_for_asset(&sums, "CableDrive_0.2.0_x64.zip"),
            Some("b".repeat(64))
        );
        assert_eq!(parse_sha256_for_asset(&sums, "missing.exe"), None);
    }

    async fn spawn_mock_release_server(
        installer_bytes: Vec<u8>,
        sums_body: String,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock update server");
        let addr = listener.local_addr().expect("local_addr");
        let base_url = format!("http://{addr}");

        let release_json = serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": format!("{base_url}/releases/tag/v0.2.0"),
            "body": "Release notes test",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "CableDrive_0.2.0_x64-setup.exe",
                    "browser_download_url": format!("{base_url}/download/CableDrive_0.2.0_x64-setup.exe")
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": format!("{base_url}/download/SHA256SUMS.txt")
                }
            ]
        })
        .to_string();

        let installer_bytes = Arc::new(installer_bytes);
        let sums_body = Arc::new(sums_body);
        let release_json = Arc::new(release_json);

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let installer = Arc::clone(&installer_bytes);
                let sums = Arc::clone(&sums_body);
                let rel = Arc::clone(&release_json);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("/");

                    let (status, content_type, body): (&str, &str, Vec<u8>) = match path {
                        "/releases/latest" => (
                            "200 OK",
                            "application/json",
                            rel.as_bytes().to_vec(),
                        ),
                        "/download/CableDrive_0.2.0_x64-setup.exe" => (
                            "200 OK",
                            "application/octet-stream",
                            (*installer).clone(),
                        ),
                        "/download/SHA256SUMS.txt" => (
                            "200 OK",
                            "text/plain",
                            sums.as_bytes().to_vec(),
                        ),
                        _ => ("404 Not Found", "text/plain", b"Not found".to_vec()),
                    };

                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        (base_url, handle)
    }

    #[tokio::test]
    async fn test_check_latest_release_and_download_verify_against_mock_server() {
        let http = reqwest::Client::new();
        let payload = b"MZ\x90\x00CableDriveDummyInstallerPayload1234567890".to_vec();
        let valid_sha = hex::encode(Sha256::digest(&payload));
        let valid_sums = format!("{valid_sha}  CableDrive_0.2.0_x64-setup.exe\n");

        let (base_ok, handle_ok) = spawn_mock_release_server(payload.clone(), valid_sums).await;

        let info = check_latest_release(&http, &format!("{base_ok}/releases/latest"), "0.1.0")
            .await
            .expect("check_latest_release ok");
        assert!(info.update_available);
        assert_eq!(info.latest_version, "0.2.0");
        assert_eq!(
            info.installer_name.as_deref(),
            Some("CableDrive_0.2.0_x64-setup.exe")
        );

        // 404 maps cleanly to update_available: false
        let not_found_info = check_latest_release(&http, &format!("{base_ok}/missing"), "0.1.0")
            .await
            .expect("404 should map cleanly");
        assert!(!not_found_info.update_available);

        let temp_ok = std::env::temp_dir().join(format!(
            "cabledrive-updater-ok-{}",
            uuid::Uuid::new_v4()
        ));
        let events: Arc<Mutex<Vec<UpdateDownloadProgress>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = Arc::clone(&events);

        let downloaded_path = download_and_verify_installer(&http, &info, &temp_ok, move |p| {
            events_clone.lock().unwrap().push(p);
        })
        .await
        .expect("valid installer download and verify");

        assert!(downloaded_path.exists());
        assert_eq!(
            std::fs::read(&downloaded_path).expect("read downloaded installer"),
            payload
        );
        assert!(!temp_ok.join("CableDrive_0.2.0_x64-setup.exe.part").exists());
        let recorded = events.lock().unwrap();
        assert!(recorded.iter().any(|p| p.status == "downloading"));
        assert!(recorded.iter().any(|p| p.status == "verifying"));
        assert_eq!(recorded.last().map(|p| p.status.as_str()), Some("ready"));

        handle_ok.abort();
        let _ = std::fs::remove_dir_all(&temp_ok);

        // Tampered checksum should fail and clean up `.part`
        let bad_sums = format!("{}  CableDrive_0.2.0_x64-setup.exe\n", "0".repeat(64));
        let (base_bad, handle_bad) = spawn_mock_release_server(payload, bad_sums).await;
        let bad_info =
            check_latest_release(&http, &format!("{base_bad}/releases/latest"), "0.1.0")
                .await
                .expect("check_latest_release bad sums");

        let temp_bad = std::env::temp_dir().join(format!(
            "cabledrive-updater-bad-{}",
            uuid::Uuid::new_v4()
        ));
        let err = download_and_verify_installer(&http, &bad_info, &temp_bad, |_| {})
            .await
            .expect_err("tampered checksum must fail");
        assert!(err.contains("verification failed"), "unexpected error: {err}");
        assert!(!temp_bad.join("CableDrive_0.2.0_x64-setup.exe.part").exists());
        assert!(!temp_bad.join("CableDrive_0.2.0_x64-setup.exe").exists());

        handle_bad.abort();
        let _ = std::fs::remove_dir_all(&temp_bad);
    }
}
