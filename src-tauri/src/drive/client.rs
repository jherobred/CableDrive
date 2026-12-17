use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;

use crate::drive::url_parser::extract_folder_id;
use crate::models::ResolvedFolder;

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

pub fn escape_drive_query_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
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
}
