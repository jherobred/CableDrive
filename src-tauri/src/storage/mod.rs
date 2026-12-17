pub mod db;
pub mod vault;

use std::path::{Path, PathBuf};

/// Resolves `%LOCALAPPDATA%\CableDrive` and ensures the root, `thumbs/`, and `staging/` directories exist.
pub fn app_data_dir() -> Result<PathBuf, String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "LOCALAPPDATA environment variable is not set".to_string())?;
    let base = PathBuf::from(local_app_data).join("CableDrive");
    std::fs::create_dir_all(&base)
        .map_err(|e| format!("failed to create app data dir {}: {e}", base.display()))?;
    std::fs::create_dir_all(thumbs_dir(&base))
        .map_err(|e| format!("failed to create thumbs dir: {e}"))?;
    std::fs::create_dir_all(default_staging_dir(&base))
        .map_err(|e| format!("failed to create staging dir: {e}"))?;
    Ok(base)
}

pub fn thumbs_dir(base: &Path) -> PathBuf {
    base.join("thumbs")
}

pub fn default_staging_dir(base: &Path) -> PathBuf {
    base.join("staging")
}

pub fn db_path(base: &Path) -> PathBuf {
    base.join("state.db")
}

pub fn tokens_path(base: &Path) -> PathBuf {
    base.join("tokens.dpapi")
}

pub fn updates_dir(base: &Path) -> PathBuf {
    base.join("updates")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_storage_path_helpers() {
        let base = PathBuf::from("C:\\Users\\Test\\AppData\\Local\\CableDrive");
        assert_eq!(thumbs_dir(&base), base.join("thumbs"));
        assert_eq!(default_staging_dir(&base), base.join("staging"));
        assert_eq!(db_path(&base), base.join("state.db"));
        assert_eq!(tokens_path(&base), base.join("tokens.dpapi"));
        assert_eq!(updates_dir(&base), base.join("updates"));
    }
}
