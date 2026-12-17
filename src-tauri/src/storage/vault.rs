use std::ffi::c_void;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub account_email: Option<String>,
    pub account_name: Option<String>,
}

pub fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    let cb_data = u32::try_from(plain.len())
        .map_err(|_| "DPAPI input buffer exceeds u32::MAX bytes".to_string())?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cb_data,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: `in_blob` points to valid `plain` bytes for the duration of the call,
    // `out_blob` is stack-allocated, and its buffer is copied and freed via `LocalFree`.
    unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    }
    .map_err(|e| format!("CryptProtectData failed: {e}"))?;

    let protected = unsafe { copy_and_free_blob(&out_blob) };
    Ok(protected)
}

pub fn unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    let cb_data = u32::try_from(cipher.len())
        .map_err(|_| "DPAPI cipher buffer exceeds u32::MAX bytes".to_string())?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cb_data,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: `in_blob` points to valid `cipher` bytes for the duration of the call,
    // `out_blob` is stack-allocated, and its buffer is copied and freed via `LocalFree`.
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    }
    .map_err(|e| format!("CryptUnprotectData failed: {e}"))?;

    let plain = unsafe { copy_and_free_blob(&out_blob) };
    Ok(plain)
}

/// Copies bytes out of a Win32 DPAPI output blob and frees the Win32-allocated buffer.
unsafe fn copy_and_free_blob(blob: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let result = if blob.cbData == 0 || blob.pbData.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec()
    };
    if !blob.pbData.is_null() {
        let _ = LocalFree(HLOCAL(blob.pbData as *mut c_void));
    }
    result
}

pub fn save_tokens(path: &Path, tokens: &StoredTokens) -> Result<(), String> {
    let json = serde_json::to_vec(tokens)
        .map_err(|e| format!("failed to serialize tokens: {e}"))?;
    let encrypted = protect_bytes(&json)?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create token directory {}: {e}", parent.display()))?;
        }
    }

    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("tokens.dpapi"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = path.with_file_name(tmp_name);

    let write_res = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("failed to create temp token file {}: {e}", tmp_path.display()))?;
        file.write_all(&encrypted)
            .map_err(|e| format!("failed to write temp token file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("failed to flush temp token file: {e}"))?;
        drop(file);
        std::fs::rename(&tmp_path, path).map_err(|e| {
            format!(
                "failed to rename temp token file {} -> {}: {e}",
                tmp_path.display(),
                path.display()
            )
        })
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res
}

pub fn load_tokens(path: &Path) -> Result<Option<StoredTokens>, String> {
    let cipher = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("failed to read token file {}: {e}", path.display())),
    };

    let plain = unprotect_bytes(&cipher)?;
    let tokens = serde_json::from_slice::<StoredTokens>(&plain)
        .map_err(|e| format!("failed to deserialize decrypted tokens: {e}"))?;
    Ok(Some(tokens))
}

pub fn clear_tokens(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("failed to clear token file {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpapi_roundtrip_and_ciphertext_not_plaintext() {
        let temp_dir = std::env::temp_dir().join(format!(
            "cabledrive-vault-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let token_file = temp_dir.join("tokens.dpapi");

        let tokens = StoredTokens {
            access_token: "ya29.secret-access-token-value-12345".to_string(),
            refresh_token: "1//0g-secret-refresh-token-value-67890".to_string(),
            expires_at: 1_800_000_000,
            account_email: Some("user@example.com".to_string()),
            account_name: Some("Test User".to_string()),
        };

        save_tokens(&token_file, &tokens).expect("save tokens");

        let raw_bytes = std::fs::read(&token_file).expect("read encrypted token file");
        assert!(
            !raw_bytes
                .windows(tokens.access_token.len())
                .any(|w| w == tokens.access_token.as_bytes()),
            "ciphertext must not contain plaintext access_token"
        );
        assert!(
            !raw_bytes
                .windows(tokens.refresh_token.len())
                .any(|w| w == tokens.refresh_token.as_bytes()),
            "ciphertext must not contain plaintext refresh_token"
        );

        let loaded = load_tokens(&token_file)
            .expect("load tokens")
            .expect("tokens present");
        assert_eq!(loaded, tokens);

        clear_tokens(&token_file).expect("clear tokens");
        assert_eq!(load_tokens(&token_file).expect("load cleared"), None);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_protect_unprotect_empty_and_corrupt_ciphertext() {
        let cipher = protect_bytes(b"").expect("protect empty");
        let plain = unprotect_bytes(&cipher).expect("unprotect empty");
        assert!(plain.is_empty());

        assert!(unprotect_bytes(b"not-valid-dpapi-ciphertext").is_err());
    }
}
