use url::Url;

pub fn extract_folder_id(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Please enter a Google Drive folder link or folder ID.".to_string());
    }

    if trimmed.len() >= 15 && is_valid_id_chars(trimmed) {
        return Ok(trimmed.to_string());
    }

    let parsed = Url::parse(trimmed).or_else(|err| {
        if trimmed.starts_with("drive.google.com/") || trimmed.starts_with("docs.google.com/") {
            Url::parse(&format!("https://{trimmed}")).map_err(|_| err)
        } else {
            Err(err)
        }
    });

    let url = parsed.map_err(|_| "Invalid Google Drive folder URL or ID.".to_string())?;

    match url.host_str() {
        Some("docs.google.com") => {
            return Err(
                "This is a Google Docs, Sheets, or Slides link, not a Google Drive folder link."
                    .to_string(),
            );
        }
        Some("drive.google.com") => {}
        _ => {
            return Err("URL must be a drive.google.com folder link.".to_string());
        }
    }

    if url.path().contains("/file/d/") {
        return Err("This link points to a file, not a Google Drive folder.".to_string());
    }

    let segments: Vec<&str> = url
        .path_segments()
        .map(|segs| segs.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    let candidate = match segments.as_slice() {
        ["drive", "folders", id, ..] => Some((*id).to_string()),
        ["drive", "mobile", "folders", id, ..] => Some((*id).to_string()),
        ["drive", "u", user_index, "folders", id, ..]
            if !user_index.is_empty() && user_index.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some((*id).to_string())
        }
        ["open"] => url
            .query_pairs()
            .find(|(k, _)| k == "id")
            .map(|(_, v)| v.into_owned()),
        _ => None,
    };

    match candidate {
        Some(id) if is_valid_id_chars(&id) => Ok(id),
        Some(_) => Err("Invalid Google Drive folder ID in URL.".to_string()),
        None => Err("Could not find a Google Drive folder ID in that URL.".to_string()),
    }
}

fn is_valid_id_chars(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_folder_id_variants() {
        assert_eq!(
            extract_folder_id(
                "https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz"
            )
            .unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );
        assert_eq!(
            extract_folder_id(
                "https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz/"
            )
            .unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );
        assert_eq!(
            extract_folder_id(
                "https://drive.google.com/drive/u/1/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz?usp=drive_link"
            )
            .unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );
        assert_eq!(
            extract_folder_id(
                "https://drive.google.com/drive/mobile/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz#section"
            )
            .unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );
        assert_eq!(
            extract_folder_id("https://drive.google.com/open?id=1AbCdEfGhIjKlMnOpQrStUvWxYz")
                .unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );
        assert_eq!(
            extract_folder_id("1AbCdEfGhIjKlMnOpQrStUvWxYz").unwrap(),
            "1AbCdEfGhIjKlMnOpQrStUvWxYz"
        );

        assert!(extract_folder_id(
            "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz/view"
        )
        .is_err());
        assert!(extract_folder_id(
            "https://docs.google.com/document/d/1AbCdEfGhIjKlMnOpQrStUvWxYz/edit"
        )
        .is_err());
        assert!(extract_folder_id("not a valid link").is_err());
        assert!(extract_folder_id("short").is_err());
        assert!(extract_folder_id("").is_err());
    }
}
