use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;

use crate::device::transport::classify_media_extension;
use crate::drive::url_parser::extract_folder_id;
use crate::models::{DriveMediaItem, DriveMediaPage, MediaType, ResolvedFolder};

pub const GOOGLE_API_BASE: &str = "https://www.googleapis.com";

const FOLDER_MIME_TYPE: &str = "application/vnd.google-apps.folder";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFileMetadata {
    id: String,
    name: Option<String>,
    mime_type: Option<String>,
    capabilities: Option<DriveCapabilities>,
    web_view_link: Option<String>,
    drive_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveCapabilities {
    can_add_children: Option<bool>,
}

#[derive(Deserialize)]
struct DriveFileListResponse {
    files: Option<Vec<DriveFileSummary>>,
}

#[derive(Deserialize)]
struct DriveFileSummary {
    id: String,
    name: Option<String>,
    size: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct DriveVerifyFileResponse {
    id: Option<String>,
    size: Option<serde_json::Value>,
    trashed: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveMediaListResponse {
    next_page_token: Option<String>,
    files: Option<Vec<DriveMediaFileRecord>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveMediaFileRecord {
    id: String,
    name: Option<String>,
    mime_type: Option<String>,
    size: Option<serde_json::Value>,
    modified_time: Option<String>,
    created_time: Option<String>,
    thumbnail_link: Option<String>,
    web_view_link: Option<String>,
    image_media_metadata: Option<DriveImageMediaMetadata>,
    video_media_metadata: Option<DriveVideoMediaMetadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveImageMediaMetadata {
    width: Option<serde_json::Value>,
    height: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveVideoMediaMetadata {
    width: Option<serde_json::Value>,
    height: Option<serde_json::Value>,
    duration_millis: Option<serde_json::Value>,
}

pub fn escape_drive_query_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Rewrites Google thumbnail URL size suffixes (e.g. `=s220` or `=w220-h165`) to `=s{max_edge}`.
pub fn upgrade_drive_thumbnail_link(url: &str, max_edge: u32) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (path_part, query_part) = match trimmed.find(['?', '#']) {
        Some(idx) => (&trimmed[..idx], &trimmed[idx..]),
        None => (trimmed, ""),
    };
    let segment_start = path_part.rfind('/').map(|i| i + 1).unwrap_or(0);
    let last_segment = &path_part[segment_start..];
    if let Some(eq_rel) = last_segment.rfind('=') {
        let modifier = &last_segment[eq_rel + 1..];
        let mut chars = modifier.chars();
        let is_size_modifier = matches!(chars.next(), Some('s' | 'w' | 'h'))
            && chars.next().is_some_and(|c| c.is_ascii_digit());
        if is_size_modifier {
            let eq_abs = segment_start + eq_rel;
            return format!("{}=s{max_edge}{query_part}", &path_part[..eq_abs]);
        }
    }
    trimmed.to_string()
}

fn parse_rfc3339_epoch(value: Option<&str>) -> Option<i64> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
}

fn classify_drive_media(filename: &str, mime_type: Option<&str>) -> Option<(MediaType, String)> {
    let clean_mime = mime_type.map(str::trim).filter(|s| !s.is_empty());
    if let Some(mime) = clean_mime {
        let lower = mime.to_ascii_lowercase();
        if lower.starts_with("video/") {
            return Some((MediaType::Video, lower));
        }
        if lower.starts_with("image/") {
            return Some((MediaType::Photo, lower));
        }
    }

    let (media_type, canonical_mime) = classify_media_extension(filename)?;
    let resolved_mime = match clean_mime {
        Some(mime) if !mime.eq_ignore_ascii_case("application/octet-stream") => {
            mime.to_string()
        }
        _ => canonical_mime.to_string(),
    };
    Some((media_type, resolved_mime))
}

pub async fn list_folder_media(
    http: &reqwest::Client,
    base_url: &str,
    access_token: &str,
    folder_id: &str,
    page_token: Option<&str>,
) -> Result<DriveMediaPage, String> {
    let clean_folder_id = folder_id.trim();
    if clean_folder_id.is_empty() {
        return Err("Google Drive folder ID must not be empty.".to_string());
    }

    let base = base_url.trim_end_matches('/');
    let escaped_folder_id = escape_drive_query_literal(clean_folder_id);
    let query = format!(
        "'{escaped_folder_id}' in parents and trashed=false and (mimeType contains 'image/' or mimeType contains 'video/' or name contains '.dng' or name contains '.DNG' or name contains '.heic' or name contains '.HEIC' or name contains '.mov' or name contains '.MOV')"
    );

    let mut url = Url::parse(&format!("{base}/drive/v3/files"))
        .map_err(|e| format!("failed to build Google Drive media list URL: {e}"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs
            .append_pair("q", &query)
            .append_pair(
                "fields",
                "nextPageToken,files(id,name,mimeType,size,modifiedTime,createdTime,thumbnailLink,webViewLink,imageMediaMetadata(width,height),videoMediaMetadata(width,height,durationMillis))",
            )
            .append_pair("pageSize", "100")
            .append_pair("orderBy", "modifiedTime desc")
            .append_pair("supportsAllDrives", "true")
            .append_pair("includeItemsFromAllDrives", "true");
        if let Some(token) = page_token.map(str::trim).filter(|s| !s.is_empty()) {
            pairs.append_pair("pageToken", token);
        }
    }

    let resp = http
        .get(url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| format!("failed to list Google Drive folder media: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(match status {
            StatusCode::UNAUTHORIZED => {
                "Google Drive authentication expired. Please sign in again.".to_string()
            }
            StatusCode::FORBIDDEN => {
                "Access denied to this Google Drive folder.".to_string()
            }
            StatusCode::NOT_FOUND => {
                "Google Drive folder not found. Check the link or make sure your account has access."
                    .to_string()
            }
            _ => format!("Google Drive folder media list error ({status}): {body}"),
        });
    }

    let list: DriveMediaListResponse = resp
        .json()
        .await
        .map_err(|e| format!("failed to parse Google Drive folder media list: {e}"))?;

    let mut items = Vec::new();
    for file in list.files.unwrap_or_default() {
        let id = file.id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        let filename = file
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();
        let Some((media_type, mime_type)) =
            classify_drive_media(&filename, file.mime_type.as_deref())
        else {
            continue;
        };

        let size_bytes = file.size.as_ref().and_then(parse_json_u64).unwrap_or(0);
        let modified_epoch = parse_rfc3339_epoch(file.modified_time.as_deref())
            .or_else(|| parse_rfc3339_epoch(file.created_time.as_deref()))
            .unwrap_or(0);

        let img_w = file
            .image_media_metadata
            .as_ref()
            .and_then(|m| m.width.as_ref())
            .and_then(parse_json_u32)
            .filter(|&w| w > 0);
        let img_h = file
            .image_media_metadata
            .as_ref()
            .and_then(|m| m.height.as_ref())
            .and_then(parse_json_u32)
            .filter(|&h| h > 0);
        let vid_w = file
            .video_media_metadata
            .as_ref()
            .and_then(|m| m.width.as_ref())
            .and_then(parse_json_u32)
            .filter(|&w| w > 0);
        let vid_h = file
            .video_media_metadata
            .as_ref()
            .and_then(|m| m.height.as_ref())
            .and_then(parse_json_u32)
            .filter(|&h| h > 0);

        let (width, height) = match media_type {
            MediaType::Video => (vid_w.or(img_w), vid_h.or(img_h)),
            MediaType::Photo => (img_w.or(vid_w), img_h.or(vid_h)),
        };

        let duration_ms = if media_type == MediaType::Video {
            file.video_media_metadata
                .as_ref()
                .and_then(|m| m.duration_millis.as_ref())
                .and_then(parse_json_u64)
                .filter(|&d| d > 0)
        } else {
            None
        };

        items.push(DriveMediaItem {
            id,
            folder_id: clean_folder_id.to_string(),
            filename,
            media_type,
            mime_type,
            size_bytes,
            modified_epoch,
            duration_ms,
            width,
            height,
            thumbnail_link: file
                .thumbnail_link
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            web_view_link: file
                .web_view_link
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        });
    }

    Ok(DriveMediaPage {
        items,
        next_page_token: list
            .next_page_token
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    })
}

pub async fn resolve_folder(
    http: &reqwest::Client,
    base_url: &str,
    access_token: &str,
    input_url: &str,
) -> Result<ResolvedFolder, String> {
    let folder_id = extract_folder_id(input_url)?;
    let base = base_url.trim_end_matches('/');

    let mut url = Url::parse(&format!("{base}/drive/v3/files/{folder_id}"))
        .map_err(|e| format!("failed to build Google Drive folder lookup URL: {e}"))?;
    url.query_pairs_mut()
        .append_pair(
            "fields",
            "id,name,mimeType,capabilities(canAddChildren),webViewLink,driveId",
        )
        .append_pair("supportsAllDrives", "true");

    let resp = http
        .get(url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| format!("failed to reach Google Drive API: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(match status {
            StatusCode::NOT_FOUND => {
                "Google Drive folder not found. Check the link or make sure your account has access."
                    .to_string()
            }
            StatusCode::FORBIDDEN => {
                "Access denied to this Google Drive folder. Ask the owner for Editor permission."
                    .to_string()
            }
            StatusCode::UNAUTHORIZED => {
                "Google Drive authentication expired. Please sign in again.".to_string()
            }
            _ => format!("Google Drive API error ({status}): {body}"),
        });
    }

    let meta: DriveFileMetadata = resp
        .json()
        .await
        .map_err(|e| format!("failed to parse Google Drive folder metadata: {e}"))?;

    if meta.mime_type.as_deref() != Some(FOLDER_MIME_TYPE) {
        return Err("This link points to a file, not a Google Drive folder.".to_string());
    }

    let can_add_children = meta
        .capabilities
        .as_ref()
        .and_then(|c| c.can_add_children)
        .unwrap_or(false);
    if !can_add_children {
        return Err(
            "You only have view access to this folder. Ask the owner for Editor permission."
                .to_string(),
        );
    }

    let is_shared_drive = meta
        .drive_id
        .as_deref()
        .map(|s| !s.is_empty())
        .unwrap_or(false);

    Ok(ResolvedFolder {
        folder_id: meta.id,
        name: meta.name.unwrap_or_else(|| "Untitled Folder".to_string()),
        web_view_link: meta.web_view_link,
        is_shared_drive,
        can_add_children,
    })
}

pub async fn find_duplicate_in_folder(
    http: &reqwest::Client,
    base_url: &str,
    access_token: &str,
    folder_id: &str,
    filename: &str,
    size_bytes: u64,
) -> Result<Option<String>, String> {
    let base = base_url.trim_end_matches('/');
    let escaped_folder = escape_drive_query_literal(folder_id);
    let escaped_name = escape_drive_query_literal(filename);
    let query = format!("'{escaped_folder}' in parents and name='{escaped_name}' and trashed=false");

    let mut url = Url::parse(&format!("{base}/drive/v3/files"))
        .map_err(|e| format!("failed to build Google Drive search URL: {e}"))?;
    url.query_pairs_mut()
        .append_pair("q", &query)
        .append_pair("fields", "files(id,name,size)")
        .append_pair("supportsAllDrives", "true")
        .append_pair("includeItemsFromAllDrives", "true");

    let resp = http
        .get(url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| format!("failed to query Google Drive for duplicates: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(match status {
            StatusCode::UNAUTHORIZED => {
                "Google Drive authentication expired. Please sign in again.".to_string()
            }
            StatusCode::FORBIDDEN => {
                "Access denied while checking folder for duplicates.".to_string()
            }
            _ => format!("Google Drive duplicate check error ({status}): {body}"),
        });
    }

    let list: DriveFileListResponse = resp
        .json()
        .await
        .map_err(|e| format!("failed to parse Google Drive file list: {e}"))?;

    for file in list.files.unwrap_or_default() {
        let name_matches = file.name.as_deref().map_or(true, |n| n == filename);
        let parsed_size = file.size.as_ref().and_then(parse_json_u64);
        if name_matches && parsed_size == Some(size_bytes) {
            return Ok(Some(file.id));
        }
    }

    Ok(None)
}

pub async fn verify_uploaded_file(
    http: &reqwest::Client,
    base_url: &str,
    access_token: &str,
    drive_file_id: &str,
    expected_size: u64,
) -> Result<bool, String> {
    let clean_id = drive_file_id.trim();
    if clean_id.is_empty() {
        return Err("Google Drive file ID is empty.".to_string());
    }
    let base = base_url.trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/drive/v3/files/"))
        .map_err(|e| format!("failed to build Google Drive verify URL: {e}"))?;
    url.path_segments_mut()
        .map_err(|_| "invalid Google Drive base URL".to_string())?
        .pop_if_empty()
        .push(clean_id);
    url.query_pairs_mut()
        .append_pair("fields", "id,size,trashed")
        .append_pair("supportsAllDrives", "true");

    let resp = http
        .get(url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| format!("failed to verify file on Google Drive: {e}"))?;

    let status = resp.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(false);
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(match status {
            StatusCode::UNAUTHORIZED => {
                "Google Drive authentication expired. Please sign in again.".to_string()
            }
            StatusCode::FORBIDDEN => {
                "Access denied while verifying uploaded file on Google Drive.".to_string()
            }
            _ => format!("Google Drive file verification error ({status}): {body}"),
        });
    }

    let meta: DriveVerifyFileResponse = resp
        .json()
        .await
        .map_err(|e| format!("failed to parse Google Drive verify metadata: {e}"))?;

    let id_matches = meta.id.as_deref() == Some(clean_id);
    let not_trashed = meta.trashed == Some(false);
    let size_matches = meta.size.as_ref().and_then(parse_json_u64) == Some(expected_size);
    Ok(id_matches && not_trashed && size_matches)
}

fn parse_json_u64(val: &serde_json::Value) -> Option<u64> {
    match val {
        serde_json::Value::String(s) => s.parse::<u64>().ok(),
        serde_json::Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

fn parse_json_u32(val: &serde_json::Value) -> Option<u32> {
    parse_json_u64(val).and_then(|v| u32::try_from(v).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_single_response_server(
        status_line: &str,
        body: &str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock local_addr");
        let status_owned = status_line.to_string();
        let body_owned = body.to_string();

        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept mock conn");
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).await.expect("read mock request");
            let req = String::from_utf8_lossy(&buf[..n]).to_string();

            let resp = format!(
                "HTTP/1.1 {status_owned}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_owned}",
                body_owned.len()
            );
            stream
                .write_all(resp.as_bytes())
                .await
                .expect("write mock response");
            let _ = stream.shutdown().await;
            req
        });

        (format!("http://{addr}"), handle)
    }

    #[test]
    fn test_escape_drive_query_literal_quotes_and_backslashes() {
        assert_eq!(
            escape_drive_query_literal(r"Mom's 4K\Clip.mp4"),
            r"Mom\'s 4K\\Clip.mp4"
        );
    }

    #[tokio::test]
    async fn test_resolve_folder_rejects_readonly_and_non_folder_and_accepts_shared_drive() {
        let http = reqwest::Client::new();

        // 1. Read-only folder (`canAddChildren: false`)
        let (base_ro, handle_ro) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"1FolderReadOnly12345","name":"Read Only","mimeType":"application/vnd.google-apps.folder","capabilities":{"canAddChildren":false}}"#,
        )
        .await;
        let err_ro = resolve_folder(
            &http,
            &base_ro,
            "tok",
            "https://drive.google.com/drive/folders/1FolderReadOnly12345",
        )
        .await
        .unwrap_err();
        let req_ro = handle_ro.await.unwrap();
        assert!(req_ro.contains("supportsAllDrives=true"));
        assert!(
            err_ro.contains("Editor"),
            "expected Editor access message, got: {err_ro}"
        );

        // 2. Non-folder file (`mimeType: "image/jpeg"`)
        let (base_file, handle_file) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"1SomeImageFile12345","name":"photo.jpg","mimeType":"image/jpeg","capabilities":{"canAddChildren":false}}"#,
        )
        .await;
        let err_file = resolve_folder(
            &http,
            &base_file,
            "tok",
            "https://drive.google.com/drive/folders/1SomeImageFile12345",
        )
        .await
        .unwrap_err();
        let _ = handle_file.await.unwrap();
        assert!(
            err_file.contains("not a Google Drive folder"),
            "expected non-folder message, got: {err_file}"
        );

        // 3. Valid Shared Drive folder (`driveId: "0AF..."`, `canAddChildren: true`)
        let (base_sd, handle_sd) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"1SharedFolder12345","name":"Camera Backup","mimeType":"application/vnd.google-apps.folder","capabilities":{"canAddChildren":true},"webViewLink":"https://drive.google.com/drive/folders/1SharedFolder12345","driveId":"0AFSharedDrive123"}"#,
        )
        .await;
        let resolved = resolve_folder(
            &http,
            &base_sd,
            "tok",
            "https://drive.google.com/drive/folders/1SharedFolder12345",
        )
        .await
        .expect("valid shared drive folder");
        let req_sd = handle_sd.await.unwrap();
        assert!(req_sd.contains("supportsAllDrives=true"));
        assert_eq!(resolved.folder_id, "1SharedFolder12345");
        assert_eq!(resolved.name, "Camera Backup");
        assert!(resolved.is_shared_drive);
        assert!(resolved.can_add_children);
        assert_eq!(
            resolved.web_view_link.as_deref(),
            Some("https://drive.google.com/drive/folders/1SharedFolder12345")
        );
    }

    #[tokio::test]
    async fn test_find_duplicate_matches_exact_size_with_apostrophe_filename() {
        let http = reqwest::Client::new();

        // Matching size returns Some(id)
        let (base_match, handle_match) = spawn_single_response_server(
            "200 OK",
            r#"{"files":[{"id":"file-other","name":"Mom's 4K Clip.mp4","size":"999"},{"id":"file-exact","name":"Mom's 4K Clip.mp4","size":"1048576"}]}"#,
        )
        .await;
        let found = find_duplicate_in_folder(
            &http,
            &base_match,
            "tok",
            "1ParentFolder12345",
            "Mom's 4K Clip.mp4",
            1_048_576,
        )
        .await
        .expect("duplicate check ok");
        let req = handle_match.await.unwrap();
        assert!(req.contains("supportsAllDrives=true"));
        assert!(req.contains("includeItemsFromAllDrives=true"));
        let req_line = req.lines().next().unwrap_or("");
        let path_part = req_line.split_whitespace().nth(1).unwrap_or("");
        let parsed_req_url =
            url::Url::parse(&format!("http://127.0.0.1{path_part}")).expect("parse req url");
        let q_param = parsed_req_url
            .query_pairs()
            .find(|(k, _)| k == "q")
            .map(|(_, v)| v.into_owned())
            .expect("q query param present");
        assert!(
            q_param.contains(r"name='Mom\'s 4K Clip.mp4'"),
            "escaped apostrophe missing in q: {q_param}"
        );
        assert_eq!(found.as_deref(), Some("file-exact"));

        // Non-matching size returns None
        let (base_miss, handle_miss) = spawn_single_response_server(
            "200 OK",
            r#"{"files":[{"id":"file-diff-size","name":"Mom's 4K Clip.mp4","size":"2048"}]}"#,
        )
        .await;
        let not_found = find_duplicate_in_folder(
            &http,
            &base_miss,
            "tok",
            "1ParentFolder12345",
            "Mom's 4K Clip.mp4",
            1_048_576,
        )
        .await
        .expect("duplicate check miss ok");
        let _ = handle_miss.await.unwrap();
        assert_eq!(not_found, None);
    }

    #[tokio::test]
    async fn test_verify_uploaded_file_checks_size_and_trashed() {
        let http = reqwest::Client::new();

        // Exact match with string size & trashed=false -> Ok(true)
        let (base_ok, handle_ok) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"drive-file-1","size":"1048576","trashed":false}"#,
        )
        .await;
        let verified = verify_uploaded_file(&http, &base_ok, "tok", "drive-file-1", 1_048_576)
            .await
            .expect("verify ok");
        let req = handle_ok.await.unwrap();
        let req_line = req.lines().next().unwrap_or("");
        assert!(req_line.contains("/drive/v3/files/drive-file-1?"));
        assert!(req.contains("fields=id%2Csize%2Ctrashed"));
        assert!(req.contains("supportsAllDrives=true"));
        assert!(verified);

        // Size mismatch -> Ok(false)
        let (base_size, handle_size) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"drive-file-1","size":"999","trashed":false}"#,
        )
        .await;
        assert!(
            !verify_uploaded_file(&http, &base_size, "tok", "drive-file-1", 1_048_576)
                .await
                .expect("verify size mismatch")
        );
        let _ = handle_size.await.unwrap();

        // Trashed=true -> Ok(false)
        let (base_trashed, handle_trashed) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"drive-file-1","size":"1048576","trashed":true}"#,
        )
        .await;
        assert!(
            !verify_uploaded_file(&http, &base_trashed, "tok", "drive-file-1", 1_048_576)
                .await
                .expect("verify trashed")
        );
        let _ = handle_trashed.await.unwrap();

        // ID mismatch -> Ok(false)
        let (base_id, handle_id) = spawn_single_response_server(
            "200 OK",
            r#"{"id":"other-file-id","size":"1048576","trashed":false}"#,
        )
        .await;
        assert!(
            !verify_uploaded_file(&http, &base_id, "tok", "drive-file-1", 1_048_576)
                .await
                .expect("verify id mismatch")
        );
        let _ = handle_id.await.unwrap();

        // 404 Not Found -> Ok(false)
        let (base_404, handle_404) =
            spawn_single_response_server("404 Not Found", r#"{"error":{"code":404}}"#).await;
        assert!(
            !verify_uploaded_file(&http, &base_404, "tok", "drive-file-1", 1_048_576)
                .await
                .expect("verify 404")
        );
        let _ = handle_404.await.unwrap();
    }

    #[test]
    fn test_upgrade_drive_thumbnail_link_rewrites_size_suffix() {
        assert_eq!(
            upgrade_drive_thumbnail_link(
                "https://lh3.googleusercontent.com/drive-storage/AKHj6Eabc123=s220",
                480
            ),
            "https://lh3.googleusercontent.com/drive-storage/AKHj6Eabc123=s480"
        );
        assert_eq!(
            upgrade_drive_thumbnail_link(
                "https://lh3.googleusercontent.com/drive-storage/AKHj6Eabc123=s220?authuser=0&sz=1",
                480
            ),
            "https://lh3.googleusercontent.com/drive-storage/AKHj6Eabc123=s480?authuser=0&sz=1"
        );
        assert_eq!(
            upgrade_drive_thumbnail_link(
                "https://lh3.googleusercontent.com/d/xyz789=w220-h165-no?authuser=0",
                480
            ),
            "https://lh3.googleusercontent.com/d/xyz789=s480?authuser=0"
        );
        assert_eq!(
            upgrade_drive_thumbnail_link(
                "https://example.com/thumb/no-suffix?token=s123",
                480
            ),
            "https://example.com/thumb/no-suffix?token=s123"
        );
    }

    #[tokio::test]
    async fn test_list_folder_media_parses_photos_videos_and_pagination() {
        let http = reqwest::Client::new();
        let body = r#"{
            "nextPageToken": "next-page-token-42",
            "files": [
                {
                    "id": "photo-id-1",
                    "name": "IMG_20261217.JPG",
                    "mimeType": "image/jpeg",
                    "size": "4194304",
                    "modifiedTime": "2026-12-17T10:30:00Z",
                    "thumbnailLink": "https://lh3.googleusercontent.com/abc=s220",
                    "webViewLink": "https://drive.google.com/file/d/photo-id-1/view",
                    "imageMediaMetadata": { "width": 4032, "height": 3024 }
                },
                {
                    "id": "video-id-2",
                    "name": "CLIP_4K.mov",
                    "mimeType": "application/octet-stream",
                    "size": "104857600",
                    "createdTime": "2026-12-17T08:00:00+08:00",
                    "thumbnailLink": "https://lh3.googleusercontent.com/vid=s220",
                    "webViewLink": "https://drive.google.com/file/d/video-id-2/view",
                    "videoMediaMetadata": { "width": 3840, "height": 2160, "durationMillis": "124500" }
                },
                {
                    "id": "doc-id-3",
                    "name": "README.txt",
                    "mimeType": "text/plain",
                    "size": "512",
                    "modifiedTime": "2026-12-17T07:00:00Z"
                }
            ]
        }"#;

        let (base_url, handle) = spawn_single_response_server("200 OK", body).await;
        let page = list_folder_media(
            &http,
            &base_url,
            "tok-123",
            "1FolderId_ABC",
            Some("prev-tok-1"),
        )
        .await
        .expect("list_folder_media");

        let req = handle.await.unwrap();
        let req_line = req.lines().next().unwrap_or("");
        let path_part = req_line.split_whitespace().nth(1).unwrap_or("");
        let parsed_url =
            url::Url::parse(&format!("http://127.0.0.1{path_part}")).expect("parse request URL");
        let params: std::collections::HashMap<String, String> = parsed_url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(params.get("pageSize").map(String::as_str), Some("100"));
        assert_eq!(
            params.get("orderBy").map(String::as_str),
            Some("modifiedTime desc")
        );
        assert_eq!(
            params.get("supportsAllDrives").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            params.get("includeItemsFromAllDrives").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            params.get("pageToken").map(String::as_str),
            Some("prev-tok-1")
        );
        let q = params.get("q").expect("q param");
        assert!(q.contains("'1FolderId_ABC' in parents"));
        assert!(q.contains("name contains '.dng'"));
        assert!(q.contains("name contains '.MOV'"));

        assert_eq!(
            page.next_page_token.as_deref(),
            Some("next-page-token-42")
        );
        assert_eq!(page.items.len(), 2);

        let photo = &page.items[0];
        assert_eq!(photo.id, "photo-id-1");
        assert_eq!(photo.folder_id, "1FolderId_ABC");
        assert_eq!(photo.media_type, MediaType::Photo);
        assert_eq!(photo.mime_type, "image/jpeg");
        assert_eq!(photo.size_bytes, 4_194_304);
        assert_eq!(photo.modified_epoch, 1_797_503_400);
        assert_eq!(photo.width, Some(4032));
        assert_eq!(photo.height, Some(3024));
        assert_eq!(photo.duration_ms, None);

        let video = &page.items[1];
        assert_eq!(video.id, "video-id-2");
        assert_eq!(video.media_type, MediaType::Video);
        assert_eq!(video.mime_type, "video/quicktime");
        assert_eq!(video.size_bytes, 104_857_600);
        assert_eq!(video.modified_epoch, 1_797_465_600);
        assert_eq!(video.width, Some(3840));
        assert_eq!(video.height, Some(2160));
        assert_eq!(video.duration_ms, Some(124_500));
    }
}
