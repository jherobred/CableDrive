use std::fmt;
use std::future::Future;
use std::io::SeekFrom;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, LOCATION, RANGE};
use reqwest::StatusCode;
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use url::Url;

use crate::drive::client::GOOGLE_API_BASE;

pub const CHUNK_GRANULARITY: usize = 262_144;
pub const STANDARD_CHUNK_BYTES: usize = 8 * 1024 * 1024;
pub const LARGE_FILE_THRESHOLD: u64 = 500 * 1024 * 1024;
pub const LARGE_CHUNK_BYTES: usize = 16 * 1024 * 1024;
const MAX_RETRIES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeStatus {
    Offset(u64),
    Completed(String),
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadControl {
    Run,
    Pause,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    Paused,
    Cancelled,
    Failed(String),
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransferError::Paused => write!(f, "Transfer paused"),
            TransferError::Cancelled => write!(f, "Transfer cancelled"),
            TransferError::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

#[derive(Deserialize)]
struct DriveUploadCompleteResponse {
    id: String,
}

struct UploadTarget<'a> {
    folder_id: &'a str,
    filename: &'a str,
    mime_type: &'a str,
    total_bytes: u64,
}

enum InternalErr {
    Unauthorized(String),
    Retryable(String),
    Fatal(String),
}

enum PutOutcome {
    Completed(String),
    Incomplete(u64),
    SessionExpired,
    Unauthorized(String),
    Retryable(String),
    Fatal(String),
}

enum RecoveryAction {
    Completed(String),
    NewSession(String),
    Offset(u64),
}

pub fn chunk_size_for(total_bytes: u64) -> usize {
    if total_bytes >= LARGE_FILE_THRESHOLD {
        LARGE_CHUNK_BYTES
    } else {
        STANDARD_CHUNK_BYTES
    }
}

pub fn parse_range_next_offset(range_header: Option<&str>) -> Result<u64, String> {
    let Some(raw) = range_header else {
        return Ok(0);
    };
    let trimmed = raw.trim();
    let Some(range_spec) = trimmed.strip_prefix("bytes=") else {
        return Err(format!("Invalid Google Drive Range header: {raw}"));
    };
    let Some((start, end_str)) = range_spec.split_once('-') else {
        return Err(format!("Invalid Google Drive Range header: {raw}"));
    };
    if start != "0" || end_str.is_empty() || !end_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Invalid Google Drive Range header: {raw}"));
    }
    let end = end_str
        .parse::<u64>()
        .map_err(|e| format!("Invalid Google Drive Range header '{raw}': {e}"))?;
    end.checked_add(1)
        .ok_or_else(|| format!("Range header offset overflow: {raw}"))
}

pub struct ResumableUploader {
    http: reqwest::Client,
    base_url: String,
    backoff_base_ms: u64,
    /// RFC 3339 `modifiedTime` for new Drive files (the media's own date).
    modified_time: Option<String>,
}

impl ResumableUploader {
    pub fn new(http: reqwest::Client) -> Self {
        Self::with_base_url(http, GOOGLE_API_BASE.to_string(), 2000)
    }

    pub fn with_base_url(http: reqwest::Client, base_url: String, backoff_base_ms: u64) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            backoff_base_ms,
            modified_time: None,
        }
    }

    pub fn with_modified_epoch(mut self, epoch: Option<i64>) -> Self {
        self.modified_time = epoch
            .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        self
    }

    pub async fn start_session(
        &self,
        access_token: &str,
        folder_id: &str,
        filename: &str,
        mime_type: &str,
        total_bytes: u64,
    ) -> Result<String, String> {
        let target = UploadTarget {
            folder_id,
            filename,
            mime_type,
            total_bytes,
        };
        self.start_session_internal(access_token, &target)
            .await
            .map_err(|err| match err {
                InternalErr::Unauthorized(msg)
                | InternalErr::Retryable(msg)
                | InternalErr::Fatal(msg) => msg,
            })
    }

    async fn start_session_internal(
        &self,
        access_token: &str,
        target: &UploadTarget<'_>,
    ) -> Result<String, InternalErr> {
        let url = format!(
            "{}/upload/drive/v3/files?uploadType=resumable&supportsAllDrives=true",
            self.base_url
        );
        let mut body = serde_json::json!({
            "name": target.filename,
            "parents": [target.folder_id],
        });
        if let Some(media_time) = &self.modified_time {
            body["createdTime"] = serde_json::Value::String(media_time.clone());
            body["modifiedTime"] = serde_json::Value::String(media_time.clone());
        }

        let resp = self
            .http
            .post(&url)
            .bearer_auth(access_token)
            .header(CONTENT_TYPE, "application/json; charset=UTF-8")
            .header("X-Upload-Content-Type", target.mime_type)
            .header("X-Upload-Content-Length", target.total_bytes.to_string())
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                InternalErr::Retryable(format!("Failed to reach Google Drive to start upload: {e}"))
            })?;

        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            let msg = format_drive_http_error("start upload session", status, &err_body);
            return Err(classify_http_err(status, msg));
        }

        let raw_location = resp
            .headers()
            .get(LOCATION)
            .ok_or_else(|| {
                InternalErr::Fatal(
                    "Google Drive did not return a resumable upload Location header.".to_string(),
                )
            })?
            .to_str()
            .map_err(|e| InternalErr::Fatal(format!("Invalid Location header encoding: {e}")))?
            .trim();

        if raw_location.is_empty() {
            return Err(InternalErr::Fatal(
                "Google Drive returned an empty resumable upload Location header.".to_string(),
            ));
        }

        self.resolve_session_url(raw_location)
            .map_err(InternalErr::Fatal)
    }

    fn resolve_session_url(&self, location: &str) -> Result<String, String> {
        let base = Url::parse(&format!("{}/", self.base_url))
            .map_err(|e| format!("Invalid Drive base URL '{}': {e}", self.base_url))?;
        let joined = base
            .join(location)
            .map_err(|e| format!("Invalid resumable session Location '{location}': {e}"))?;
        Ok(joined.to_string())
    }

    pub async fn query_offset(
        &self,
        access_token: &str,
        session_uri: &str,
        total_bytes: u64,
    ) -> Result<ResumeStatus, String> {
        self.query_offset_internal(access_token, session_uri, total_bytes)
            .await
            .map_err(|err| match err {
                InternalErr::Unauthorized(msg)
                | InternalErr::Retryable(msg)
                | InternalErr::Fatal(msg) => msg,
            })
    }

    async fn query_offset_internal(
        &self,
        access_token: &str,
        session_uri: &str,
        total_bytes: u64,
    ) -> Result<ResumeStatus, InternalErr> {
        let resp = self
            .http
            .put(session_uri)
            .bearer_auth(access_token)
            .header(CONTENT_LENGTH, 0)
            .header(CONTENT_RANGE, format!("bytes */{total_bytes}"))
            .body(Vec::<u8>::new())
            .send()
            .await
            .map_err(|e| {
                InternalErr::Retryable(format!("Failed to query Google Drive upload offset: {e}"))
            })?;

        let status = resp.status();
        if status.as_u16() == 308 {
            let range_header = match resp.headers().get(RANGE) {
                Some(val) => Some(val.to_str().map_err(|e| {
                    InternalErr::Fatal(format!("Invalid Range header encoding: {e}"))
                })?),
                None => None,
            };
            let next = parse_range_next_offset(range_header).map_err(InternalErr::Fatal)?;
            return Ok(ResumeStatus::Offset(next));
        }

        if status == StatusCode::OK || status == StatusCode::CREATED {
            let file_id = parse_completed_file_id(resp)
                .await
                .map_err(InternalErr::Fatal)?;
            return Ok(ResumeStatus::Completed(file_id));
        }

        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            return Ok(ResumeStatus::Expired);
        }

        let err_body = resp.text().await.unwrap_or_default();
        let msg = format_drive_http_error("query upload offset", status, &err_body);
        Err(classify_http_err(status, msg))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file_resumable<FCheck, FSession, FProgress>(
        &self,
        access_token: &str,
        folder_id: &str,
        filename: &str,
        mime_type: &str,
        file_path: &Path,
        total_bytes: u64,
        existing_session_uri: Option<String>,
        check_control: FCheck,
        on_session: FSession,
        on_progress: FProgress,
    ) -> Result<String, TransferError>
    where
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        let static_token = access_token.to_string();
        self.upload_file_resumable_with_auth(
            folder_id,
            filename,
            mime_type,
            file_path,
            total_bytes,
            existing_session_uri,
            move |_| {
                let tok = static_token.clone();
                Box::pin(async move { Ok(tok) })
            },
            check_control,
            on_session,
            on_progress,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file_resumable_with_auth<FToken, FCheck, FSession, FProgress>(
        &self,
        folder_id: &str,
        filename: &str,
        mime_type: &str,
        file_path: &Path,
        total_bytes: u64,
        existing_session_uri: Option<String>,
        mut get_token: FToken,
        mut check_control: FCheck,
        mut on_session: FSession,
        mut on_progress: FProgress,
    ) -> Result<String, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        check_control_or_err(&mut check_control)?;

        let target = UploadTarget {
            folder_id,
            filename,
            mime_type,
            total_bytes,
        };

        let (mut session_uri, mut offset) = match existing_session_uri {
            Some(uri) => {
                match self
                    .query_offset_with_retry(&uri, total_bytes, &mut get_token, &mut check_control)
                    .await?
                {
                    ResumeStatus::Completed(id) => {
                        on_progress(total_bytes);
                        return Ok(id);
                    }
                    ResumeStatus::Offset(server_offset) => {
                        if server_offset > total_bytes {
                            return Err(TransferError::Failed(format!(
                                "Google Drive reported offset {server_offset} exceeding file size {total_bytes}"
                            )));
                        }
                        on_progress(server_offset);
                        (uri, server_offset)
                    }
                    ResumeStatus::Expired => {
                        let new_uri = self
                            .start_session_with_retry(&target, &mut get_token, &mut check_control)
                            .await?;
                        on_session(&new_uri);
                        on_progress(0);
                        (new_uri, 0)
                    }
                }
            }
            None => {
                let new_uri = self
                    .start_session_with_retry(&target, &mut get_token, &mut check_control)
                    .await?;
                on_session(&new_uri);
                (new_uri, 0)
            }
        };

        if total_bytes == 0 {
            return self
                .upload_zero_byte_file(
                    &target,
                    &mut session_uri,
                    &mut get_token,
                    &mut check_control,
                    &mut on_session,
                    &mut on_progress,
                )
                .await;
        }

        let mut file = tokio::fs::File::open(file_path).await.map_err(|e| {
            TransferError::Failed(format!(
                "Failed to open staged file {}: {e}",
                file_path.display()
            ))
        })?;

        let chunk_size = chunk_size_for(total_bytes);
        let mut retry_attempt: u32 = 0;
        let mut recreate_count: u32 = 0;
        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;

        while offset < total_bytes {
            check_control_or_err(&mut check_control)?;

            let current_token = match override_token.take() {
                Some(tok) => tok,
                None => resolve_token(&mut get_token, false).await?,
            };

            let remaining = total_bytes - offset;
            let len = (chunk_size as u64).min(remaining) as usize;
            let mut buf = vec![0u8; len];

            file.seek(SeekFrom::Start(offset)).await.map_err(|e| {
                TransferError::Failed(format!(
                    "Failed to seek staged file {}: {e}",
                    file_path.display()
                ))
            })?;
            file.read_exact(&mut buf).await.map_err(|e| {
                TransferError::Failed(format!(
                    "Failed to read chunk from staged file {}: {e}",
                    file_path.display()
                ))
            })?;

            let end_byte = offset + len as u64 - 1;
            let content_range = format!("bytes {offset}-{end_byte}/{total_bytes}");

            match self
                .send_chunk_put(&current_token, &session_uri, Some(&content_range), buf)
                .await
            {
                PutOutcome::Completed(file_id) => {
                    on_progress(total_bytes);
                    return Ok(file_id);
                }
                PutOutcome::Incomplete(next_offset) if next_offset > total_bytes => {
                    return Err(TransferError::Failed(format!(
                        "Google Drive reported offset {next_offset} exceeding file size {total_bytes}"
                    )));
                }
                PutOutcome::Incomplete(next_offset) if next_offset >= total_bytes => {
                    return Err(TransferError::Failed(
                        "Google Drive returned 308 at end of file without returning file ID."
                            .to_string(),
                    ));
                }
                PutOutcome::Incomplete(next_offset) if next_offset > offset => {
                    offset = next_offset;
                    retry_attempt = 0;
                    did_401_refresh = false;
                    on_progress(offset);
                }
                PutOutcome::Unauthorized(err_msg) => {
                    if did_401_refresh {
                        return Err(TransferError::Failed(err_msg));
                    }
                    did_401_refresh = true;
                    let refreshed = resolve_token(&mut get_token, true).await?;
                    if refreshed == current_token {
                        return Err(TransferError::Failed(err_msg));
                    }
                    override_token = Some(refreshed);
                }
                PutOutcome::SessionExpired => {
                    retry_attempt += 1;
                    did_401_refresh = false;
                    if retry_attempt > MAX_RETRIES {
                        return Err(TransferError::Failed(
                            "Google Drive upload session expired repeatedly.".to_string(),
                        ));
                    }
                    session_uri = self
                        .recreate_session(
                            &target,
                            &mut recreate_count,
                            &mut get_token,
                            &mut check_control,
                            &mut on_session,
                            &mut on_progress,
                        )
                        .await?;
                    offset = 0;
                }
                outcome @ (PutOutcome::Incomplete(_) | PutOutcome::Retryable(_)) => {
                    let err_msg = match outcome {
                        PutOutcome::Retryable(msg) => msg,
                        _ => "Upload stalled with no byte progress after maximum retries."
                            .to_string(),
                    };
                    did_401_refresh = false;
                    match self
                        .recover_after_transient(
                            &target,
                            &session_uri,
                            true,
                            &mut retry_attempt,
                            &mut recreate_count,
                            err_msg,
                            &mut get_token,
                            &mut check_control,
                            &mut on_session,
                            &mut on_progress,
                        )
                        .await?
                    {
                        RecoveryAction::Completed(id) => return Ok(id),
                        RecoveryAction::NewSession(new_uri) => {
                            session_uri = new_uri;
                            offset = 0;
                        }
                        RecoveryAction::Offset(server_offset) => {
                            if server_offset > total_bytes {
                                return Err(TransferError::Failed(format!(
                                    "Google Drive reported offset {server_offset} exceeding file size {total_bytes}"
                                )));
                            }
                            if server_offset > offset {
                                on_progress(server_offset);
                            }
                            offset = server_offset;
                        }
                    }
                }
                PutOutcome::Fatal(err_msg) => return Err(TransferError::Failed(err_msg)),
            }
        }

        Err(TransferError::Failed(
            "Upload loop exited without Drive file confirmation.".to_string(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_stream_resumable<R, FCheck, FSession, FProgress>(
        &self,
        access_token: &str,
        folder_id: &str,
        filename: &str,
        mime_type: &str,
        reader: R,
        total_bytes: u64,
        check_control: FCheck,
        on_session: FSession,
        on_progress: FProgress,
    ) -> Result<String, TransferError>
    where
        R: AsyncRead + Unpin,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        let static_token = access_token.to_string();
        self.upload_stream_resumable_with_auth(
            folder_id,
            filename,
            mime_type,
            reader,
            total_bytes,
            move |_| {
                let tok = static_token.clone();
                Box::pin(async move { Ok(tok) })
            },
            check_control,
            on_session,
            on_progress,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_stream_resumable_with_auth<R, FToken, FCheck, FSession, FProgress>(
        &self,
        folder_id: &str,
        filename: &str,
        mime_type: &str,
        mut reader: R,
        total_bytes: u64,
        mut get_token: FToken,
        mut check_control: FCheck,
        mut on_session: FSession,
        mut on_progress: FProgress,
    ) -> Result<String, TransferError>
    where
        R: AsyncRead + Unpin,
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        check_control_or_err(&mut check_control)?;

        let target = UploadTarget {
            folder_id,
            filename,
            mime_type,
            total_bytes,
        };

        let mut session_uri = self
            .start_session_with_retry(&target, &mut get_token, &mut check_control)
            .await?;
        on_session(&session_uri);

        if total_bytes == 0 {
            return self
                .upload_zero_byte_file(
                    &target,
                    &mut session_uri,
                    &mut get_token,
                    &mut check_control,
                    &mut on_session,
                    &mut on_progress,
                )
                .await;
        }

        let mut offset: u64 = 0;
        let mut retry_attempt: u32 = 0;
        let mut recreate_count: u32 = 0;
        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;

        while offset < total_bytes {
            check_control_or_err(&mut check_control)?;

            let remaining = total_bytes - offset;
            let target_len = (STANDARD_CHUNK_BYTES as u64).min(remaining) as usize;
            let chunk_buf = read_exact_stream(&mut reader, target_len).await?;
            let chunk_start = offset;
            let chunk_end = chunk_start + chunk_buf.len() as u64;
            let mut buf_pos: usize = 0;

            while buf_pos < chunk_buf.len() {
                check_control_or_err(&mut check_control)?;

                let current_token = match override_token.take() {
                    Some(tok) => tok,
                    None => resolve_token(&mut get_token, false).await?,
                };

                let send_offset = chunk_start + buf_pos as u64;
                let slice = chunk_buf[buf_pos..].to_vec();
                let end_byte = send_offset + slice.len() as u64 - 1;
                let content_range = format!("bytes {send_offset}-{end_byte}/{total_bytes}");

                match self
                    .send_chunk_put(&current_token, &session_uri, Some(&content_range), slice)
                    .await
                {
                    PutOutcome::Completed(file_id) => {
                        on_progress(total_bytes);
                        return Ok(file_id);
                    }
                    PutOutcome::Incomplete(next_offset)
                        if next_offset > chunk_end || next_offset > total_bytes =>
                    {
                        return Err(TransferError::Failed(format!(
                            "Google Drive reported out-of-window offset {next_offset} for stream chunk [{chunk_start}..{chunk_end}]"
                        )));
                    }
                    PutOutcome::Incomplete(next_offset) if next_offset >= total_bytes => {
                        return Err(TransferError::Failed(
                            "Google Drive returned 308 at end of stream without file ID."
                                .to_string(),
                        ));
                    }
                    PutOutcome::Incomplete(next_offset) if next_offset > send_offset => {
                        buf_pos = (next_offset - chunk_start) as usize;
                        offset = next_offset;
                        retry_attempt = 0;
                        did_401_refresh = false;
                        on_progress(offset);
                    }
                    PutOutcome::Unauthorized(err_msg) => {
                        if did_401_refresh {
                            return Err(TransferError::Failed(err_msg));
                        }
                        did_401_refresh = true;
                        let refreshed = resolve_token(&mut get_token, true).await?;
                        if refreshed == current_token {
                            return Err(TransferError::Failed(err_msg));
                        }
                        override_token = Some(refreshed);
                    }
                    PutOutcome::SessionExpired => {
                        if chunk_start > 0 {
                            return Err(TransferError::Failed(
                                "Google Drive upload session expired while streaming from ADB."
                                    .to_string(),
                            ));
                        }
                        retry_attempt += 1;
                        did_401_refresh = false;
                        if retry_attempt > MAX_RETRIES {
                            return Err(TransferError::Failed(
                                "Google Drive upload session expired repeatedly.".to_string(),
                            ));
                        }
                        session_uri = self
                            .recreate_session(
                                &target,
                                &mut recreate_count,
                                &mut get_token,
                                &mut check_control,
                                &mut on_session,
                                &mut on_progress,
                            )
                            .await?;
                        buf_pos = 0;
                        offset = 0;
                    }
                    outcome @ (PutOutcome::Incomplete(_) | PutOutcome::Retryable(_)) => {
                        let err_msg = match outcome {
                            PutOutcome::Retryable(msg) => msg,
                            _ => "Stream upload stalled with no byte progress after maximum retries."
                                .to_string(),
                        };
                        did_401_refresh = false;
                        match self
                            .recover_after_transient(
                                &target,
                                &session_uri,
                                chunk_start == 0,
                                &mut retry_attempt,
                                &mut recreate_count,
                                err_msg,
                                &mut get_token,
                                &mut check_control,
                                &mut on_session,
                                &mut on_progress,
                            )
                            .await?
                        {
                            RecoveryAction::Completed(id) => return Ok(id),
                            RecoveryAction::NewSession(new_uri) => {
                                session_uri = new_uri;
                                buf_pos = 0;
                                offset = 0;
                            }
                            RecoveryAction::Offset(server_offset) => {
                                if server_offset < chunk_start || server_offset > chunk_end {
                                    return Err(TransferError::Failed(format!(
                                        "Google Drive offset {server_offset} is outside active stream buffer [{chunk_start}..{chunk_end}]"
                                    )));
                                }
                                buf_pos = (server_offset - chunk_start) as usize;
                                offset = server_offset;
                                on_progress(offset);
                            }
                        }
                    }
                    PutOutcome::Fatal(err_msg) => return Err(TransferError::Failed(err_msg)),
                }
            }
        }

        Err(TransferError::Failed(
            "Stream upload exited without Drive file confirmation.".to_string(),
        ))
    }

    async fn upload_zero_byte_file<FToken, FCheck, FSession, FProgress>(
        &self,
        target: &UploadTarget<'_>,
        session_uri: &mut String,
        get_token: &mut FToken,
        check_control: &mut FCheck,
        on_session: &mut FSession,
        on_progress: &mut FProgress,
    ) -> Result<String, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        let mut retry_attempt: u32 = 0;
        let mut recreate_count: u32 = 0;
        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;

        loop {
            check_control_or_err(check_control)?;
            let current_token = match override_token.take() {
                Some(tok) => tok,
                None => resolve_token(get_token, false).await?,
            };
            match self
                .send_chunk_put(&current_token, session_uri, None, Vec::new())
                .await
            {
                PutOutcome::Completed(id) => {
                    on_progress(0);
                    return Ok(id);
                }
                PutOutcome::Unauthorized(err_msg) => {
                    if did_401_refresh {
                        return Err(TransferError::Failed(err_msg));
                    }
                    did_401_refresh = true;
                    let refreshed = resolve_token(get_token, true).await?;
                    if refreshed == current_token {
                        return Err(TransferError::Failed(err_msg));
                    }
                    override_token = Some(refreshed);
                }
                PutOutcome::SessionExpired => {
                    retry_attempt += 1;
                    did_401_refresh = false;
                    if retry_attempt > MAX_RETRIES {
                        return Err(TransferError::Failed(
                            "Google Drive upload session expired repeatedly.".to_string(),
                        ));
                    }
                    *session_uri = self
                        .recreate_session(
                            target,
                            &mut recreate_count,
                            get_token,
                            check_control,
                            on_session,
                            on_progress,
                        )
                        .await?;
                }
                outcome @ (PutOutcome::Incomplete(_) | PutOutcome::Retryable(_)) => {
                    let err_msg = match outcome {
                        PutOutcome::Retryable(msg) => msg,
                        _ => "Failed to upload 0-byte file after maximum retries.".to_string(),
                    };
                    did_401_refresh = false;
                    match self
                        .recover_after_transient(
                            target,
                            session_uri,
                            true,
                            &mut retry_attempt,
                            &mut recreate_count,
                            err_msg,
                            get_token,
                            check_control,
                            on_session,
                            on_progress,
                        )
                        .await?
                    {
                        RecoveryAction::Completed(id) => return Ok(id),
                        RecoveryAction::NewSession(new_uri) => *session_uri = new_uri,
                        RecoveryAction::Offset(_) => {}
                    }
                }
                PutOutcome::Fatal(err_msg) => return Err(TransferError::Failed(err_msg)),
            }
        }
    }

    async fn recreate_session<FToken, FCheck, FSession, FProgress>(
        &self,
        target: &UploadTarget<'_>,
        recreate_count: &mut u32,
        get_token: &mut FToken,
        check_control: &mut FCheck,
        on_session: &mut FSession,
        on_progress: &mut FProgress,
    ) -> Result<String, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        *recreate_count += 1;
        if *recreate_count > MAX_RETRIES {
            return Err(TransferError::Failed(
                "Google Drive upload session expired repeatedly.".to_string(),
            ));
        }
        let new_uri = self
            .start_session_with_retry(target, get_token, check_control)
            .await?;
        on_session(&new_uri);
        on_progress(0);
        Ok(new_uri)
    }

    #[allow(clippy::too_many_arguments)]
    async fn recover_after_transient<FToken, FCheck, FSession, FProgress>(
        &self,
        target: &UploadTarget<'_>,
        session_uri: &str,
        allow_recreate: bool,
        retry_attempt: &mut u32,
        recreate_count: &mut u32,
        err_msg: String,
        get_token: &mut FToken,
        check_control: &mut FCheck,
        on_session: &mut FSession,
        on_progress: &mut FProgress,
    ) -> Result<RecoveryAction, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
        FSession: FnMut(&str),
        FProgress: FnMut(u64),
    {
        if *retry_attempt >= MAX_RETRIES {
            return Err(TransferError::Failed(err_msg));
        }
        let delay_ms = self.backoff_delay_ms(*retry_attempt);
        *retry_attempt += 1;
        sleep_cooperative(delay_ms, check_control).await?;

        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;
        let status = loop {
            check_control_or_err(check_control)?;
            let current_token = match override_token.take() {
                Some(tok) => tok,
                None => resolve_token(get_token, false).await?,
            };
            match self
                .query_offset_internal(&current_token, session_uri, target.total_bytes)
                .await
            {
                Ok(status) => break status,
                Err(InternalErr::Unauthorized(msg)) if !did_401_refresh => {
                    did_401_refresh = true;
                    let refreshed = resolve_token(get_token, true).await?;
                    if refreshed == current_token {
                        return Err(TransferError::Failed(msg));
                    }
                    override_token = Some(refreshed);
                }
                Err(InternalErr::Retryable(_)) if *retry_attempt < MAX_RETRIES => {
                    let delay_ms = self.backoff_delay_ms(*retry_attempt);
                    *retry_attempt += 1;
                    did_401_refresh = false;
                    sleep_cooperative(delay_ms, check_control).await?;
                }
                Err(
                    InternalErr::Unauthorized(query_err)
                    | InternalErr::Retryable(query_err)
                    | InternalErr::Fatal(query_err),
                ) => return Err(TransferError::Failed(query_err)),
            }
        };

        match status {
            ResumeStatus::Completed(file_id) => {
                on_progress(target.total_bytes);
                Ok(RecoveryAction::Completed(file_id))
            }
            ResumeStatus::Expired => {
                if !allow_recreate {
                    return Err(TransferError::Failed(
                        "Google Drive upload session expired while streaming from ADB.".to_string(),
                    ));
                }
                let new_uri = self
                    .recreate_session(
                        target,
                        recreate_count,
                        get_token,
                        check_control,
                        on_session,
                        on_progress,
                    )
                    .await?;
                Ok(RecoveryAction::NewSession(new_uri))
            }
            ResumeStatus::Offset(server_offset) => Ok(RecoveryAction::Offset(server_offset)),
        }
    }

    async fn start_session_with_retry<FToken, FCheck>(
        &self,
        target: &UploadTarget<'_>,
        get_token: &mut FToken,
        check_control: &mut FCheck,
    ) -> Result<String, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
    {
        let mut attempt: u32 = 0;
        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;
        loop {
            check_control_or_err(check_control)?;
            let current_token = match override_token.take() {
                Some(tok) => tok,
                None => resolve_token(get_token, false).await?,
            };
            match self.start_session_internal(&current_token, target).await {
                Ok(uri) => return Ok(uri),
                Err(InternalErr::Unauthorized(msg)) if !did_401_refresh => {
                    did_401_refresh = true;
                    let refreshed = resolve_token(get_token, true).await?;
                    if refreshed == current_token {
                        return Err(TransferError::Failed(msg));
                    }
                    override_token = Some(refreshed);
                }
                Err(InternalErr::Retryable(_)) if attempt < MAX_RETRIES => {
                    let delay_ms = self.backoff_delay_ms(attempt);
                    attempt += 1;
                    did_401_refresh = false;
                    sleep_cooperative(delay_ms, check_control).await?;
                }
                Err(
                    InternalErr::Unauthorized(msg)
                    | InternalErr::Retryable(msg)
                    | InternalErr::Fatal(msg),
                ) => return Err(TransferError::Failed(msg)),
            }
        }
    }

    async fn query_offset_with_retry<FToken, FCheck>(
        &self,
        session_uri: &str,
        total_bytes: u64,
        get_token: &mut FToken,
        check_control: &mut FCheck,
    ) -> Result<ResumeStatus, TransferError>
    where
        FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
        FCheck: FnMut() -> UploadControl,
    {
        let mut attempt: u32 = 0;
        let mut did_401_refresh = false;
        let mut override_token: Option<String> = None;
        loop {
            check_control_or_err(check_control)?;
            let current_token = match override_token.take() {
                Some(tok) => tok,
                None => resolve_token(get_token, false).await?,
            };
            match self
                .query_offset_internal(&current_token, session_uri, total_bytes)
                .await
            {
                Ok(status) => return Ok(status),
                Err(InternalErr::Unauthorized(msg)) if !did_401_refresh => {
                    did_401_refresh = true;
                    let refreshed = resolve_token(get_token, true).await?;
                    if refreshed == current_token {
                        return Err(TransferError::Failed(msg));
                    }
                    override_token = Some(refreshed);
                }
                Err(InternalErr::Retryable(_)) if attempt < MAX_RETRIES => {
                    let delay_ms = self.backoff_delay_ms(attempt);
                    attempt += 1;
                    did_401_refresh = false;
                    sleep_cooperative(delay_ms, check_control).await?;
                }
                Err(
                    InternalErr::Unauthorized(msg)
                    | InternalErr::Retryable(msg)
                    | InternalErr::Fatal(msg),
                ) => return Err(TransferError::Failed(msg)),
            }
        }
    }

    async fn send_chunk_put(
        &self,
        access_token: &str,
        session_uri: &str,
        content_range: Option<&str>,
        body: Vec<u8>,
    ) -> PutOutcome {
        let mut req = self
            .http
            .put(session_uri)
            .bearer_auth(access_token)
            .header(CONTENT_LENGTH, body.len());

        if let Some(cr) = content_range {
            req = req.header(CONTENT_RANGE, cr);
        }

        let resp = match req.body(body).send().await {
            Ok(r) => r,
            Err(e) => return PutOutcome::Retryable(format!("Upload network error: {e}")),
        };

        let status = resp.status();
        if status.as_u16() == 308 {
            let range_header = match resp.headers().get(RANGE) {
                Some(val) => match val.to_str() {
                    Ok(s) => Some(s),
                    Err(e) => {
                        return PutOutcome::Fatal(format!("Invalid Range header encoding: {e}"));
                    }
                },
                None => None,
            };
            return match parse_range_next_offset(range_header) {
                Ok(next) => PutOutcome::Incomplete(next),
                Err(e) => PutOutcome::Fatal(e),
            };
        }

        if status == StatusCode::OK || status == StatusCode::CREATED {
            return match parse_completed_file_id(resp).await {
                Ok(id) => PutOutcome::Completed(id),
                Err(e) => PutOutcome::Fatal(e),
            };
        }

        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            return PutOutcome::SessionExpired;
        }

        let err_body = resp.text().await.unwrap_or_default();
        let msg = format_drive_http_error("upload chunk", status, &err_body);
        if status == StatusCode::UNAUTHORIZED {
            PutOutcome::Unauthorized(msg)
        } else if is_retryable_status(status) {
            PutOutcome::Retryable(msg)
        } else {
            PutOutcome::Fatal(msg)
        }
    }

    fn backoff_delay_ms(&self, attempt: u32) -> u64 {
        let factor = 1u64.checked_shl(attempt).unwrap_or(u64::MAX);
        self.backoff_base_ms.saturating_mul(factor)
    }
}

async fn resolve_token<FToken>(
    get_token: &mut FToken,
    force_refresh: bool,
) -> Result<String, TransferError>
where
    FToken: FnMut(bool) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>,
{
    get_token(force_refresh)
        .await
        .map_err(TransferError::Failed)
}

fn classify_http_err(status: StatusCode, msg: String) -> InternalErr {
    if status == StatusCode::UNAUTHORIZED {
        InternalErr::Unauthorized(msg)
    } else if is_retryable_status(status) {
        InternalErr::Retryable(msg)
    } else {
        InternalErr::Fatal(msg)
    }
}

async fn parse_completed_file_id(resp: reqwest::Response) -> Result<String, String> {
    let text = resp
        .text()
        .await
        .map_err(|e| format!("Failed to read Google Drive completion response: {e}"))?;
    let parsed: DriveUploadCompleteResponse = serde_json::from_str(&text)
        .map_err(|e| format!("Failed to parse Google Drive completion JSON: {e}"))?;
    if parsed.id.trim().is_empty() {
        return Err("Google Drive completion response contained an empty file id.".to_string());
    }
    Ok(parsed.id)
}

async fn read_exact_stream<R: AsyncRead + Unpin>(
    reader: &mut R,
    target_len: usize,
) -> Result<Vec<u8>, TransferError> {
    let mut buf = vec![0u8; target_len];
    let mut read_so_far = 0usize;
    while read_so_far < target_len {
        let n = reader.read(&mut buf[read_so_far..]).await.map_err(|e| {
            TransferError::Failed(format!("Failed reading from ADB media stream: {e}"))
        })?;
        if n == 0 {
            return Err(TransferError::Failed(format!(
                "ADB media stream ended unexpectedly after {read_so_far} of {target_len} bytes."
            )));
        }
        read_so_far += n;
    }
    Ok(buf)
}

fn check_control_or_err<FCheck>(check_control: &mut FCheck) -> Result<(), TransferError>
where
    FCheck: FnMut() -> UploadControl,
{
    match check_control() {
        UploadControl::Run => Ok(()),
        UploadControl::Pause => Err(TransferError::Paused),
        UploadControl::Cancel => Err(TransferError::Cancelled),
    }
}

async fn sleep_cooperative<FCheck>(
    duration_ms: u64,
    check_control: &mut FCheck,
) -> Result<(), TransferError>
where
    FCheck: FnMut() -> UploadControl,
{
    check_control_or_err(check_control)?;
    if duration_ms == 0 {
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(duration_ms);
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let slice = (deadline - now).min(Duration::from_millis(100));
        tokio::time::sleep(slice).await;
        check_control_or_err(check_control)?;
    }
    Ok(())
}

fn is_retryable_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
}

fn format_drive_http_error(action: &str, status: StatusCode, body: &str) -> String {
    match status {
        StatusCode::UNAUTHORIZED => {
            "Google Drive authentication expired. Please sign in again.".to_string()
        }
        StatusCode::FORBIDDEN => {
            "Access denied to destination Google Drive folder. Check Editor permission."
                .to_string()
        }
        _ => format!("Google Drive {action} failed ({status}): {body}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct ParsedHttpRequest {
        method: String,
        target: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> ParsedHttpRequest {
        let mut raw = Vec::with_capacity(4096);
        let mut tmp = [0u8; 65536];
        let header_end = loop {
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = stream.read(&mut tmp).await.expect("read http headers");
            assert!(n > 0, "unexpected EOF while reading headers");
            raw.extend_from_slice(&tmp[..n]);
        };

        let header_text = String::from_utf8_lossy(&raw[..header_end]).to_string();
        let mut lines = header_text.split("\r\n");
        let request_line = lines.next().expect("request line");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();

        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }

        let content_length = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);

        let mut body = raw[header_end + 4..].to_vec();
        while body.len() < content_length {
            let n = stream.read(&mut tmp).await.expect("read http body");
            assert!(n > 0, "unexpected EOF while reading body");
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_length);

        ParsedHttpRequest {
            method,
            target,
            headers,
            body,
        }
    }

    async fn write_http_response(
        stream: &mut tokio::net::TcpStream,
        status: &str,
        extra_headers: &[(&str, &str)],
        body: &str,
    ) {
        let mut resp = format!("HTTP/1.1 {status}\r\n");
        for (k, v) in extra_headers {
            resp.push_str(&format!("{k}: {v}\r\n"));
        }
        resp.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        stream
            .write_all(resp.as_bytes())
            .await
            .expect("write http response");
        let _ = stream.flush().await;
        let _ = stream.shutdown().await;
    }

    fn make_pattern_bytes(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 31 + 7) & 0xff) as u8).collect()
    }

    #[test]
    fn test_modified_epoch_becomes_rfc3339_drive_modified_time() {
        let up = ResumableUploader::new(reqwest::Client::new()).with_modified_epoch(Some(1_797_500_000));
        assert_eq!(up.modified_time.as_deref(), Some("2026-12-17T09:33:20Z"));
        let none = ResumableUploader::new(reqwest::Client::new()).with_modified_epoch(None);
        assert!(none.modified_time.is_none());
    }

    #[test]
    fn test_chunk_size_alignment() {
        assert_eq!(chunk_size_for(10_000_000), 8_388_608);
        assert_eq!(chunk_size_for(600_000_000), 16_777_216);
        assert_eq!(chunk_size_for(10_000_000) % CHUNK_GRANULARITY, 0);
        assert_eq!(chunk_size_for(600_000_000) % CHUNK_GRANULARITY, 0);
    }

    #[test]
    fn test_parse_range_next_offset_missing_header_returns_zero() {
        assert_eq!(parse_range_next_offset(None), Ok(0));
        assert_eq!(parse_range_next_offset(Some("bytes=0-8388607")), Ok(8_388_608));
        assert_eq!(parse_range_next_offset(Some("bytes=0-0")), Ok(1));
        assert!(parse_range_next_offset(Some("")).is_err());
        assert!(parse_range_next_offset(Some("bytes=10-20")).is_err());
        assert!(parse_range_next_offset(Some("items=0-8388607")).is_err());
        assert!(parse_range_next_offset(Some("bytes=0-abc")).is_err());
        assert!(parse_range_next_offset(Some("bytes=0-")).is_err());
    }

    #[tokio::test]
    async fn test_resumable_upload_recovers_after_midstream_503_and_resumes_offset() {
        let total_size: usize = 9 * 1024 * 1024;
        let payload = make_pattern_bytes(total_size);
        let temp_file = std::env::temp_dir().join(format!(
            "cabledrive-resumable-503-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&temp_file, &payload).expect("write temp 9 MiB payload");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock local addr");
        let base_url = format!("http://{addr}");

        let received = Arc::new(Mutex::new(vec![0u8; total_size]));
        let received_srv = Arc::clone(&received);
        let base_srv = base_url.clone();
        let chunk2_attempts = Arc::new(AtomicUsize::new(0));
        let chunk2_srv = Arc::clone(&chunk2_attempts);

        let server_handle = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.expect("accept conn");
                let req = read_http_request(&mut stream).await;

                if req.method == "POST" && req.target.starts_with("/upload/drive/v3/files") {
                    assert!(req.target.contains("uploadType=resumable"));
                    assert!(req.target.contains("supportsAllDrives=true"));
                    let loc = format!("{base_srv}/upload/session-503");
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        &[("Location", &loc), ("Content-Type", "application/json")],
                        "",
                    )
                    .await;
                    continue;
                }

                if req.method == "PUT" && req.target == "/upload/session-503" {
                    let cr = req
                        .headers
                        .get("content-range")
                        .cloned()
                        .unwrap_or_default();
                    if cr == format!("bytes */{total_size}") {
                        write_http_response(
                            &mut stream,
                            "308 Permanent Redirect",
                            &[("Range", "bytes=0-8388607")],
                            "",
                        )
                        .await;
                        continue;
                    }

                    if cr == format!("bytes 0-8388607/{total_size}") {
                        assert_eq!(req.body.len(), 8_388_608);
                        received_srv.lock().unwrap()[0..8_388_608].copy_from_slice(&req.body);
                        write_http_response(
                            &mut stream,
                            "308 Permanent Redirect",
                            &[("Range", "bytes=0-8388607")],
                            "",
                        )
                        .await;
                        continue;
                    }

                    if cr == format!("bytes 8388608-{}/{total_size}", total_size - 1) {
                        let attempt = chunk2_srv.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            write_http_response(
                                &mut stream,
                                "503 Service Unavailable",
                                &[("Content-Type", "text/plain")],
                                "temporary backend error",
                            )
                            .await;
                            continue;
                        }
                        assert_eq!(req.body.len(), total_size - 8_388_608);
                        received_srv.lock().unwrap()[8_388_608..total_size]
                            .copy_from_slice(&req.body);
                        write_http_response(
                            &mut stream,
                            "200 OK",
                            &[("Content-Type", "application/json")],
                            r#"{"id":"drive-123"}"#,
                        )
                        .await;
                        break;
                    }

                    panic!("unexpected PUT Content-Range: {cr}");
                }

                panic!("unexpected request: {} {}", req.method, req.target);
            }
        });

        let uploader = ResumableUploader::with_base_url(reqwest::Client::new(), base_url, 10);
        let mut captured_sessions = Vec::new();
        let mut progress_updates = Vec::new();

        let res = uploader
            .upload_file_resumable(
                "tok",
                "folder-1",
                "clip.mp4",
                "video/mp4",
                &temp_file,
                total_size as u64,
                None,
                || UploadControl::Run,
                |uri| captured_sessions.push(uri.to_string()),
                |bytes| progress_updates.push(bytes),
            )
            .await;

        server_handle.await.expect("mock server task");
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(res, Ok("drive-123".to_string()));
        assert_eq!(chunk2_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(captured_sessions.len(), 1);
        assert!(*received.lock().unwrap() == payload);
        assert_eq!(progress_updates.last().copied(), Some(total_size as u64));
    }

    #[tokio::test]
    async fn test_resumable_upload_recreates_session_on_410() {
        let payload = make_pattern_bytes(1_048_576);
        let temp_file = std::env::temp_dir().join(format!(
            "cabledrive-resumable-410-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&temp_file, &payload).expect("write temp 1 MiB payload");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock local addr");
        let base_url = format!("http://{addr}");

        let received = Arc::new(Mutex::new(Vec::new()));
        let received_srv = Arc::clone(&received);

        let server_handle = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.expect("accept conn");
                let req = read_http_request(&mut stream).await;

                if req.method == "PUT" && req.target == "/upload/stale-session" {
                    write_http_response(
                        &mut stream,
                        "410 Gone",
                        &[("Content-Type", "text/plain")],
                        "session expired",
                    )
                    .await;
                    continue;
                }

                if req.method == "POST" && req.target.starts_with("/upload/drive/v3/files") {
                    assert!(req.target.contains("supportsAllDrives=true"));
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        &[
                            ("Location", "/upload/fresh-session"),
                            ("Content-Type", "application/json"),
                        ],
                        "",
                    )
                    .await;
                    continue;
                }

                if req.method == "PUT" && req.target == "/upload/fresh-session" {
                    assert_eq!(
                        req.headers.get("content-range").map(String::as_str),
                        Some("bytes 0-1048575/1048576")
                    );
                    *received_srv.lock().unwrap() = req.body;
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        r#"{"id":"drive-456"}"#,
                    )
                    .await;
                    break;
                }

                panic!("unexpected request: {} {}", req.method, req.target);
            }
        });

        let uploader =
            ResumableUploader::with_base_url(reqwest::Client::new(), base_url.clone(), 10);
        let stale_uri = format!("{base_url}/upload/stale-session");
        let mut sessions = Vec::new();

        let res = uploader
            .upload_file_resumable(
                "tok",
                "folder-1",
                "photo.jpg",
                "image/jpeg",
                &temp_file,
                payload.len() as u64,
                Some(stale_uri),
                || UploadControl::Run,
                |uri| sessions.push(uri.to_string()),
                |_| {},
            )
            .await;

        server_handle.await.expect("mock server task");
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(res, Ok("drive-456".to_string()));
        assert_eq!(sessions, vec![format!("{base_url}/upload/fresh-session")]);
        assert_eq!(*received.lock().unwrap(), payload);
    }

    #[tokio::test]
    async fn test_resumable_upload_pauses_cooperatively() {
        let total_size: usize = 9 * 1024 * 1024;
        let payload = make_pattern_bytes(total_size);
        let temp_file = std::env::temp_dir().join(format!(
            "cabledrive-resumable-pause-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&temp_file, &payload).expect("write temp 9 MiB payload");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock drive server");
        let addr = listener.local_addr().expect("mock local addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let server_handle = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.expect("accept POST");
            let req1 = read_http_request(&mut s1).await;
            assert_eq!(req1.method, "POST");
            let loc = format!("{base_srv}/upload/pause-session");
            write_http_response(
                &mut s1,
                "200 OK",
                &[("Location", &loc), ("Content-Type", "application/json")],
                "",
            )
            .await;

            let (mut s2, _) = listener.accept().await.expect("accept chunk 1");
            let req2 = read_http_request(&mut s2).await;
            assert_eq!(req2.method, "PUT");
            assert_eq!(req2.body.len(), 8_388_608);
            write_http_response(
                &mut s2,
                "308 Permanent Redirect",
                &[("Range", "bytes=0-8388607")],
                "",
            )
            .await;
        });

        let uploader =
            ResumableUploader::with_base_url(reqwest::Client::new(), base_url.clone(), 10);
        let ctrl = Arc::new(AtomicU8::new(0));
        let ctrl_check = Arc::clone(&ctrl);
        let ctrl_progress = Arc::clone(&ctrl);
        let mut sessions = Vec::new();

        let res = uploader
            .upload_file_resumable(
                "tok",
                "folder-1",
                "clip.mp4",
                "video/mp4",
                &temp_file,
                total_size as u64,
                None,
                move || match ctrl_check.load(Ordering::SeqCst) {
                    1 => UploadControl::Pause,
                    2 => UploadControl::Cancel,
                    _ => UploadControl::Run,
                },
                |uri| sessions.push(uri.to_string()),
                move |bytes| {
                    if bytes >= 8_388_608 {
                        ctrl_progress.store(1, Ordering::SeqCst);
                    }
                },
            )
            .await;

        server_handle.await.expect("mock server task");
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(res, Err(TransferError::Paused));
        assert_eq!(sessions, vec![format!("{base_url}/upload/pause-session")]);
    }

    #[tokio::test]
    async fn test_resumable_upload_stream_and_zero_byte_file() {
        // 1. Streaming 8.5 MiB across 2 chunks
        let total_size: usize = 8 * 1024 * 1024 + 512 * 1024;
        let payload = make_pattern_bytes(total_size);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind stream mock");
        let addr = listener.local_addr().expect("stream local addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let received = Arc::new(Mutex::new(Vec::new()));
        let received_srv = Arc::clone(&received);

        let server_handle = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.expect("accept conn");
                let req = read_http_request(&mut stream).await;

                if req.method == "POST" {
                    let loc = format!("{base_srv}/upload/stream-1");
                    write_http_response(&mut stream, "200 OK", &[("Location", &loc)], "").await;
                    continue;
                }

                if req.method == "PUT" && req.target == "/upload/stream-1" {
                    let cr = req.headers.get("content-range").cloned().unwrap_or_default();
                    received_srv.lock().unwrap().extend_from_slice(&req.body);
                    if cr.starts_with("bytes 0-8388607/") {
                        write_http_response(
                            &mut stream,
                            "308 Permanent Redirect",
                            &[("Range", "bytes=0-8388607")],
                            "",
                        )
                        .await;
                        continue;
                    }
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        r#"{"id":"stream-ok"}"#,
                    )
                    .await;
                    break;
                }
            }
        });

        let uploader = ResumableUploader::with_base_url(reqwest::Client::new(), base_url, 10);
        let cursor = Cursor::new(payload.clone());
        let res = uploader
            .upload_stream_resumable(
                "tok",
                "folder-1",
                "stream.mp4",
                "video/mp4",
                cursor,
                total_size as u64,
                || UploadControl::Run,
                |_| {},
                |_| {},
            )
            .await;

        server_handle.await.expect("stream mock server");
        assert_eq!(res, Ok("stream-ok".to_string()));
        assert!(*received.lock().unwrap() == payload);

        // 2. Zero-byte file upload
        let empty_file = std::env::temp_dir().join(format!(
            "cabledrive-resumable-empty-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&empty_file, b"").expect("write 0-byte temp file");

        let zero_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind zero mock");
        let zero_addr = zero_listener.local_addr().expect("zero addr");
        let zero_base = format!("http://{zero_addr}");
        let zero_base_srv = zero_base.clone();

        let zero_srv = tokio::spawn(async move {
            let (mut s1, _) = zero_listener.accept().await.expect("accept zero POST");
            let req1 = read_http_request(&mut s1).await;
            assert_eq!(
                req1.headers.get("x-upload-content-length").map(String::as_str),
                Some("0")
            );
            let loc = format!("{zero_base_srv}/upload/zero-1");
            write_http_response(&mut s1, "200 OK", &[("Location", &loc)], "").await;

            let (mut s2, _) = zero_listener.accept().await.expect("accept zero PUT");
            let req2 = read_http_request(&mut s2).await;
            assert_eq!(req2.method, "PUT");
            assert_eq!(req2.body.len(), 0);
            assert_eq!(
                req2.headers.get("content-length").map(String::as_str),
                Some("0")
            );
            assert!(!req2.headers.contains_key("content-range"));
            write_http_response(
                &mut s2,
                "200 OK",
                &[("Content-Type", "application/json")],
                r#"{"id":"zero-ok"}"#,
            )
            .await;
        });

        let zero_uploader = ResumableUploader::with_base_url(reqwest::Client::new(), zero_base, 10);
        let zero_res = zero_uploader
            .upload_file_resumable(
                "tok",
                "folder-1",
                "empty.jpg",
                "image/jpeg",
                &empty_file,
                0,
                None,
                || UploadControl::Run,
                |_| {},
                |_| {},
            )
            .await;

        zero_srv.await.expect("zero server");
        let _ = std::fs::remove_file(&empty_file);
        assert_eq!(zero_res, Ok("zero-ok".to_string()));
    }

    #[tokio::test]
    async fn test_resumable_upload_refreshes_token_on_401() {
        let total_size: usize = 9 * 1024 * 1024;
        let payload = make_pattern_bytes(total_size);
        let temp_file = std::env::temp_dir().join(format!(
            "cabledrive-resumable-401-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&temp_file, &payload).expect("write temp 9 MiB payload");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock 401 drive server");
        let addr = listener.local_addr().expect("mock addr");
        let base_url = format!("http://{addr}");
        let base_srv = base_url.clone();

        let server_handle = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.expect("accept conn");
                let req = read_http_request(&mut stream).await;
                let auth = req.headers.get("authorization").cloned().unwrap_or_default();

                if req.method == "POST" && req.target.starts_with("/upload/drive/v3/files") {
                    assert_eq!(auth, "Bearer tok-initial");
                    let loc = format!("{base_srv}/upload/sess-401");
                    write_http_response(&mut stream, "200 OK", &[("Location", &loc)], "").await;
                    continue;
                }

                if req.method == "PUT" && req.target == "/upload/sess-401" {
                    let cr = req.headers.get("content-range").cloned().unwrap_or_default();
                    if cr.starts_with("bytes 0-8388607/") {
                        assert_eq!(auth, "Bearer tok-initial");
                        write_http_response(
                            &mut stream,
                            "308 Permanent Redirect",
                            &[("Range", "bytes=0-8388607")],
                            "",
                        )
                        .await;
                        continue;
                    }
                    if auth == "Bearer tok-initial" {
                        write_http_response(
                            &mut stream,
                            "401 Unauthorized",
                            &[("Content-Type", "text/plain")],
                            "expired mid-upload",
                        )
                        .await;
                        continue;
                    }
                    assert_eq!(auth, "Bearer tok-refreshed");
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        &[("Content-Type", "application/json")],
                        r#"{"id":"drive-401-ok"}"#,
                    )
                    .await;
                    break;
                }

                panic!("unexpected request: {} {}", req.method, req.target);
            }
        });

        let force_calls = Arc::new(AtomicUsize::new(0));
        let force_calls_cb = Arc::clone(&force_calls);
        let token_state = Arc::new(Mutex::new("tok-initial".to_string()));
        let token_state_cb = Arc::clone(&token_state);

        let uploader = ResumableUploader::with_base_url(reqwest::Client::new(), base_url, 10);
        let res = uploader
            .upload_file_resumable_with_auth(
                "folder-1",
                "clip.mp4",
                "video/mp4",
                &temp_file,
                total_size as u64,
                None,
                move |force_refresh| {
                    let calls = Arc::clone(&force_calls_cb);
                    let tok = Arc::clone(&token_state_cb);
                    Box::pin(async move {
                        let mut guard = tok.lock().unwrap();
                        if force_refresh {
                            calls.fetch_add(1, Ordering::SeqCst);
                            *guard = "tok-refreshed".to_string();
                        }
                        Ok(guard.clone())
                    })
                },
                || UploadControl::Run,
                |_| {},
                |_| {},
            )
            .await;

        server_handle.await.expect("mock 401 server task");
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(res, Ok("drive-401-ok".to_string()));
        assert_eq!(force_calls.load(Ordering::SeqCst), 1);
    }
}
