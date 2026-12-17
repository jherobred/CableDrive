use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD};
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::models::AuthStatus;
use crate::storage::db::Database;
use crate::storage::vault::{load_tokens, protect_bytes, save_tokens, unprotect_bytes, StoredTokens};

pub const DRIVE_OAUTH_SCOPES: &str = "https://www.googleapis.com/auth/drive email profile";

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
const SETTING_CLIENT_ID: &str = "oauth_client_id";
const SETTING_CLIENT_SECRET_ENC: &str = "oauth_client_secret_enc";
const OAUTH_CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const OAUTH_SOCKET_READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClientConfig {
    pub client_id: String,
    pub client_secret: String,
}

impl std::fmt::Debug for OAuthClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthClientConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .finish()
    }
}

#[derive(Deserialize)]
struct TokenSuccessResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

#[derive(Deserialize)]
struct TokenErrorResponse {
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct UserInfoResponse {
    email: Option<String>,
    name: Option<String>,
}

pub fn parse_client_secret_json(json_str: &str) -> Result<OAuthClientConfig, String> {
    let root: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|e| format!("Invalid JSON in Google OAuth client file: {e}"))?;

    if let Some(installed) = root.get("installed") {
        let obj = installed.as_object().ok_or_else(|| {
            "Invalid Google OAuth client JSON: \"installed\" must be an object.".to_string()
        })?;
        let client_id = obj
            .get("client_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing or empty client_id in \"installed\" OAuth JSON.".to_string())?
            .to_string();
        let client_secret = obj
            .get("client_secret")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                "Missing or empty client_secret in \"installed\" OAuth JSON.".to_string()
            })?
            .to_string();

        return Ok(OAuthClientConfig {
            client_id,
            client_secret,
        });
    }

    if root.get("web").is_some() {
        return Err(
            "This JSON is for a Web application OAuth client. CableDrive requires a Desktop app OAuth client ID (\"installed\"). In Google Cloud Console, create an OAuth 2.0 Client ID with Application type set to Desktop app."
                .to_string(),
        );
    }

    Err(
        "Unrecognized Google OAuth client JSON. Expected an \"installed\" Desktop app configuration."
            .to_string(),
    )
}

pub fn save_client_config(db: &Database, config: &OAuthClientConfig) -> Result<(), String> {
    let client_id = config.client_id.trim();
    let client_secret = config.client_secret.trim();
    if client_id.is_empty() || client_secret.is_empty() {
        return Err("OAuth client_id and client_secret must both be non-empty.".to_string());
    }

    let encrypted = protect_bytes(client_secret.as_bytes())?;
    let encoded = BASE64_STD.encode(encrypted);

    db.set_setting(SETTING_CLIENT_ID, client_id)?;
    db.set_setting(SETTING_CLIENT_SECRET_ENC, &encoded)?;
    Ok(())
}

pub fn load_client_config(db: &Database) -> Result<Option<OAuthClientConfig>, String> {
    let client_id = db.get_setting(SETTING_CLIENT_ID)?;
    let secret_enc = db.get_setting(SETTING_CLIENT_SECRET_ENC)?;

    match (client_id, secret_enc) {
        (Some(id), Some(enc)) => {
            let cipher = BASE64_STD
                .decode(enc.trim())
                .map_err(|e| format!("failed to decode stored OAuth client secret: {e}"))?;
            let plain = unprotect_bytes(&cipher)?;
            let secret = String::from_utf8(plain)
                .map_err(|e| format!("decrypted OAuth client secret is not valid UTF-8: {e}"))?;
            Ok(Some(OAuthClientConfig {
                client_id: id,
                client_secret: secret,
            }))
        }
        _ => Ok(None),
    }
}

pub fn clear_client_config(db: &Database) -> Result<(), String> {
    db.delete_setting(SETTING_CLIENT_ID)?;
    db.delete_setting(SETTING_CLIENT_SECRET_ENC)?;
    Ok(())
}

pub fn get_auth_status(db: &Database, tokens_path: &Path) -> Result<AuthStatus, String> {
    let config = load_client_config(db)?;
    let tokens = load_tokens(tokens_path)?;

    Ok(AuthStatus {
        configured: config.is_some(),
        signed_in: tokens.is_some(),
        email: tokens.as_ref().and_then(|t| t.account_email.clone()),
        name: tokens.as_ref().and_then(|t| t.account_name.clone()),
        client_id_hint: config.as_ref().map(|c| format_client_id_hint(&c.client_id)),
    })
}

fn format_client_id_hint(client_id: &str) -> String {
    let chars: Vec<char> = client_id.chars().collect();
    if chars.len() > 18 {
        let prefix: String = chars[..12].iter().collect();
        let suffix: String = chars[chars.len() - 6..].iter().collect();
        format!("{prefix}...{suffix}")
    } else {
        client_id.to_string()
    }
}

pub fn generate_pkce_pair() -> (String, String) {
    let mut verifier_bytes = [0u8; 64];
    OsRng.fill_bytes(&mut verifier_bytes);
    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);

    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

pub fn build_authorize_url(
    client_id: &str,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> String {
    let mut url = Url::parse(GOOGLE_AUTH_URL).expect("valid static Google auth URL");
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", DRIVE_OAUTH_SCOPES)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url.to_string()
}

pub async fn run_loopback_sign_in<F>(
    http: &reqwest::Client,
    config: &OAuthClientConfig,
    tokens_path: &Path,
    open_browser: F,
) -> Result<StoredTokens, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("failed to bind OAuth loopback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("failed to inspect OAuth loopback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (verifier, challenge) = generate_pkce_pair();
    let mut state_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut state_bytes);
    let expected_state = URL_SAFE_NO_PAD.encode(state_bytes);

    let auth_url = build_authorize_url(&config.client_id, &redirect_uri, &challenge, &expected_state);
    open_browser(&auth_url)?;

    let code = tokio::time::timeout(
        OAUTH_CALLBACK_TIMEOUT,
        await_oauth_callback(&listener, &expected_state),
    )
    .await
    .map_err(|_| "Timed out waiting for Google sign-in in browser (5 minutes).".to_string())??;

    let token_resp = http
        .post(GOOGLE_TOKEN_URL)
        .form(&[
            ("code", code.as_str()),
            ("client_id", config.client_id.as_str()),
            ("client_secret", config.client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .map_err(|e| format!("failed to exchange OAuth authorization code: {e}"))?;

    let status = token_resp.status();
    let body_text = token_resp
        .text()
        .await
        .map_err(|e| format!("failed to read OAuth token response: {e}"))?;

    if !status.is_success() {
        return Err(format_token_error(status, &body_text));
    }

    let parsed: TokenSuccessResponse = serde_json::from_str(&body_text)
        .map_err(|e| format!("failed to parse OAuth token response: {e}"))?;
    let refresh_token = parsed
        .refresh_token
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Google did not return a refresh token. Revoke CableDrive access in your Google Account permissions and sign in again."
                .to_string()
        })?;
    let expires_in = parsed.expires_in.unwrap_or(3600);
    let expires_at = chrono::Utc::now().timestamp() + expires_in;

    let (account_email, account_name) = fetch_user_info(http, &parsed.access_token).await;

    let tokens = StoredTokens {
        access_token: parsed.access_token,
        refresh_token,
        expires_at,
        account_email,
        account_name,
    };

    save_tokens(tokens_path, &tokens)?;
    Ok(tokens)
}

pub async fn ensure_valid_access_token(
    http: &reqwest::Client,
    config: &OAuthClientConfig,
    tokens_path: &Path,
) -> Result<String, String> {
    let tokens = load_tokens(tokens_path)?
        .ok_or_else(|| "Not signed in to Google Drive. Please sign in first.".to_string())?;

    let now = chrono::Utc::now().timestamp();
    if tokens.expires_at > now + 60 {
        return Ok(tokens.access_token);
    }

    refresh_access_token(http, config, tokens_path).await
}

pub async fn refresh_access_token(
    http: &reqwest::Client,
    config: &OAuthClientConfig,
    tokens_path: &Path,
) -> Result<String, String> {
    let mut tokens = load_tokens(tokens_path)?
        .ok_or_else(|| "Not signed in to Google Drive. Please sign in first.".to_string())?;

    let resp = http
        .post(GOOGLE_TOKEN_URL)
        .form(&[
            ("client_id", config.client_id.as_str()),
            ("client_secret", config.client_secret.as_str()),
            ("refresh_token", tokens.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await
        .map_err(|e| format!("failed to refresh Google access token: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("failed to read token refresh response: {e}"))?;

    if !status.is_success() {
        return Err(format_token_error(status, &body_text));
    }

    let parsed: TokenSuccessResponse = serde_json::from_str(&body_text)
        .map_err(|e| format!("failed to parse token refresh response: {e}"))?;

    let expires_in = parsed.expires_in.unwrap_or(3600);
    tokens.access_token = parsed.access_token;
    tokens.expires_at = chrono::Utc::now().timestamp() + expires_in;
    if let Some(new_refresh) = parsed.refresh_token.filter(|s| !s.is_empty()) {
        tokens.refresh_token = new_refresh;
    }

    save_tokens(tokens_path, &tokens)?;
    Ok(tokens.access_token)
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Result<Vec<u8>, std::io::Error> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= 16_384 {
            break;
        }
    }
    Ok(buf)
}

async fn send_bad_request_and_close(stream: &mut tokio::net::TcpStream) {
    let _ = tokio::time::timeout(Duration::from_millis(500), async {
        let _ = stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        let _ = stream.shutdown().await;
    })
    .await;
}

async fn await_oauth_callback(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|e| format!("failed to accept OAuth callback connection: {e}"))?;

        let buf = match tokio::time::timeout(OAUTH_SOCKET_READ_TIMEOUT, read_http_request(&mut stream))
            .await
        {
            Ok(Ok(bytes)) if !bytes.is_empty() => bytes,
            _ => {
                send_bad_request_and_close(&mut stream).await;
                continue;
            }
        };

        let req_text = String::from_utf8_lossy(&buf);
        let first_line = req_text.lines().next().unwrap_or("");
        let Some(target) = first_line.split_whitespace().nth(1) else {
            send_bad_request_and_close(&mut stream).await;
            continue;
        };
        if !target.starts_with('/') {
            send_bad_request_and_close(&mut stream).await;
            continue;
        }
        let Ok(parsed_url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            send_bad_request_and_close(&mut stream).await;
            continue;
        };

        if parsed_url.path() != "/callback" {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            let _ = stream.shutdown().await;
            continue;
        }

        let mut error_param: Option<String> = None;
        let mut state_param: Option<String> = None;
        let mut code_param: Option<String> = None;

        for (k, v) in parsed_url.query_pairs() {
            match k.as_ref() {
                "error" => error_param = Some(v.into_owned()),
                "state" => state_param = Some(v.into_owned()),
                "code" => code_param = Some(v.into_owned()),
                _ => {}
            }
        }

        if let Some(err) = error_param {
            let msg = if err == "access_denied" {
                "Google sign-in was cancelled or access was denied."
            } else {
                "Google sign-in failed. Return to CableDrive for details."
            };
            write_html_response(&mut stream, "200 OK", "Sign-in cancelled", msg).await;
            return Err(if err == "access_denied" {
                "Google sign-in was cancelled or access was denied.".to_string()
            } else {
                format!("Google sign-in failed: {err}")
            });
        }

        if state_param.as_deref() != Some(expected_state) {
            write_html_response(
                &mut stream,
                "400 Bad Request",
                "Invalid OAuth state",
                "Security check failed (state mismatch). Please return to CableDrive and try signing in again.",
            )
            .await;
            return Err("OAuth state mismatch; please try signing in again.".to_string());
        }

        let code = match code_param.filter(|c| !c.is_empty()) {
            Some(c) => c,
            None => {
                write_html_response(
                    &mut stream,
                    "400 Bad Request",
                    "Missing code",
                    "Missing authorization code. Please return to CableDrive and try again.",
                )
                .await;
                return Err("Missing authorization code in Google OAuth callback.".to_string());
            }
        };

        write_html_response(
            &mut stream,
            "200 OK",
            "CableDrive",
            "Signed in to CableDrive. You can close this tab.",
        )
        .await;
        return Ok(code);
    }
}

async fn write_html_response(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    title: &str,
    message: &str,
) {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
        <style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0b0c;\
        color:#f5f5f7;font-family:system-ui,-apple-system,sans-serif;}}\
        .card{{background:#141417;border:1px solid #26262b;border-radius:10px;padding:28px 32px;\
        max-width:420px;text-align:center;line-height:1.5;}}\
        h1{{margin:0 0 8px;font-size:18px;font-weight:600;}}\
        p{{margin:0;color:#a1a1aa;font-size:14px;}}</style></head>\
        <body><div class=\"card\"><h1>{title}</h1><p>{message}</p></div></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn fetch_user_info(
    http: &reqwest::Client,
    access_token: &str,
) -> (Option<String>, Option<String>) {
    let Ok(resp) = http
        .get(GOOGLE_USERINFO_URL)
        .bearer_auth(access_token)
        .send()
        .await
    else {
        return (None, None);
    };
    if !resp.status().is_success() {
        return (None, None);
    }
    match resp.json::<UserInfoResponse>().await {
        Ok(info) => (info.email, info.name),
        Err(_) => (None, None),
    }
}

fn format_token_error(status: reqwest::StatusCode, body_text: &str) -> String {
    if let Ok(err) = serde_json::from_str::<TokenErrorResponse>(body_text) {
        if err.error.as_deref() == Some("invalid_grant") {
            return "Google Drive session expired or was revoked. Please sign in again."
                .to_string();
        }
        if let Some(code) = err.error {
            if let Some(desc) = err.error_description {
                return format!("Google OAuth error ({code}): {desc}");
            }
            return format!("Google OAuth error ({code}).");
        }
    }
    format!("Google OAuth request failed with HTTP {status}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_client_secret_json_installed_and_invalid() {
        let valid_installed = r#"{
            "installed": {
                "client_id": "123456789012-abc.apps.googleusercontent.com",
                "project_id": "cabledrive",
                "auth_uri": "https://accounts.google.com/o/oauth2/auth",
                "token_uri": "https://oauth2.googleapis.com/token",
                "client_secret": "GOCSPX-super-secret-value"
            }
        }"#;
        let parsed = parse_client_secret_json(valid_installed).expect("valid installed JSON");
        assert_eq!(parsed.client_id, "123456789012-abc.apps.googleusercontent.com");
        assert_eq!(parsed.client_secret, "GOCSPX-super-secret-value");

        let web_json = r#"{
            "web": {
                "client_id": "123456789012-web.apps.googleusercontent.com",
                "client_secret": "GOCSPX-web-secret"
            }
        }"#;
        let web_err = parse_client_secret_json(web_json).unwrap_err();
        assert!(
            web_err.contains("Desktop app"),
            "expected Desktop app guidance in error: {web_err}"
        );

        let missing_secret = r#"{
            "installed": {
                "client_id": "123456789012-abc.apps.googleusercontent.com"
            }
        }"#;
        assert!(parse_client_secret_json(missing_secret).is_err());
    }

    #[test]
    fn test_authorize_url_includes_full_drive_scope_and_pkce() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(!verifier.is_empty());
        assert!(!challenge.is_empty());
        assert_ne!(verifier, challenge);

        let url_str = build_authorize_url(
            "123456789012-abc.apps.googleusercontent.com",
            "http://127.0.0.1:54321/callback",
            &challenge,
            "state-xyz",
        );
        let parsed = url::Url::parse(&url_str).expect("valid authorize URL");
        assert_eq!(parsed.host_str(), Some("accounts.google.com"));
        assert_eq!(parsed.path(), "/o/oauth2/v2/auth");

        let params: std::collections::HashMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        let scope = params.get("scope").expect("scope query param");
        assert!(
            scope
                .split_whitespace()
                .any(|s| s == "https://www.googleapis.com/auth/drive"),
            "scope missing full drive scope: {scope}"
        );
        assert_eq!(
            params.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            params.get("code_challenge").map(String::as_str),
            Some(challenge.as_str())
        );
        assert_eq!(
            params.get("access_type").map(String::as_str),
            Some("offline")
        );
        assert_eq!(params.get("prompt").map(String::as_str), Some("consent"));
        assert_eq!(
            params.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(params.get("state").map(String::as_str), Some("state-xyz"));
    }

    #[test]
    fn test_client_config_dpapi_storage_roundtrip() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let cfg = OAuthClientConfig {
            client_id: "123456789012-abcdef.apps.googleusercontent.com".to_string(),
            client_secret: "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ue".to_string(),
        };

        save_client_config(&db, &cfg).expect("save client config");

        let raw_enc = db
            .get_setting("oauth_client_secret_enc")
            .expect("read raw encrypted setting")
            .expect("encrypted secret present");
        assert!(
            !raw_enc.contains(&cfg.client_secret),
            "stored secret must not contain plaintext client_secret"
        );

        let loaded = load_client_config(&db)
            .expect("load client config")
            .expect("config exists");
        assert_eq!(loaded, cfg);

        let missing_tokens = std::env::temp_dir().join(format!(
            "cabledrive-nonexistent-tokens-{}.dpapi",
            uuid::Uuid::new_v4()
        ));
        let status = get_auth_status(&db, &missing_tokens).expect("get auth status");
        assert!(status.configured);
        assert!(!status.signed_in);
        let hint = status.client_id_hint.expect("client_id_hint present");
        assert_eq!(hint, "123456789012...nt.com");

        clear_client_config(&db).expect("clear client config");
        assert_eq!(load_client_config(&db).expect("load cleared"), None);
    }

    #[tokio::test]
    async fn test_await_oauth_callback_survives_idle_and_malformed_connections() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback listener");
        let port = listener.local_addr().expect("listener addr").port();
        let addr = format!("127.0.0.1:{port}");

        let server_task = tokio::spawn(async move {
            await_oauth_callback(&listener, "expected-state-123").await
        });

        // 1. Idle socket that sends nothing and exceeds the 5s per-socket read timeout.
        let mut idle_stream = tokio::net::TcpStream::connect(&addr)
            .await
            .expect("connect idle socket");
        let mut idle_resp = String::new();
        idle_stream
            .read_to_string(&mut idle_resp)
            .await
            .expect("read timeout response");
        assert!(
            idle_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "expected 400 Bad Request for idle socket, got: {idle_resp:?}"
        );

        // 2. Empty socket that closes write side immediately without sending bytes.
        let mut empty_stream = tokio::net::TcpStream::connect(&addr)
            .await
            .expect("connect empty socket");
        empty_stream.shutdown().await.expect("shutdown empty socket");
        let mut empty_resp = String::new();
        let _ = empty_stream.read_to_string(&mut empty_resp).await;
        assert!(
            empty_resp.is_empty() || empty_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "unexpected response for empty socket: {empty_resp:?}"
        );

        // 3. Malformed HTTP request line without target.
        let mut malformed_stream = tokio::net::TcpStream::connect(&addr)
            .await
            .expect("connect malformed socket");
        malformed_stream
            .write_all(b"GARBAGE\r\n\r\n")
            .await
            .expect("write malformed request");
        let mut malformed_resp = String::new();
        malformed_stream
            .read_to_string(&mut malformed_resp)
            .await
            .expect("read malformed response");
        assert!(
            malformed_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "expected 400 Bad Request for malformed request, got: {malformed_resp:?}"
        );

        // 4. Malformed URL target that fails origin-form / Url::parse validation.
        let mut bad_url_stream = tokio::net::TcpStream::connect(&addr)
            .await
            .expect("connect bad url socket");
        bad_url_stream
            .write_all(b"GET http://[::1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .expect("write bad url request");
        let mut bad_url_resp = String::new();
        bad_url_stream
            .read_to_string(&mut bad_url_resp)
            .await
            .expect("read bad url response");
        assert!(
            bad_url_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "expected 400 Bad Request for bad url, got: {bad_url_resp:?}"
        );

        // 5. Valid OAuth callback still succeeds on the same listener.
        let mut valid_stream = tokio::net::TcpStream::connect(&addr)
            .await
            .expect("connect valid socket");
        valid_stream
            .write_all(
                b"GET /callback?code=auth-code-ok&state=expected-state-123 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .expect("write valid callback");
        let mut valid_resp = String::new();
        valid_stream
            .read_to_string(&mut valid_resp)
            .await
            .expect("read valid callback response");
        assert!(
            valid_resp.starts_with("HTTP/1.1 200 OK"),
            "expected 200 OK for valid callback, got: {valid_resp:?}"
        );

        let code = server_task
            .await
            .expect("join server task")
            .expect("valid callback code");
        assert_eq!(code, "auth-code-ok");
    }
}
