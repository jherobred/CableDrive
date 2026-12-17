//! Packs the staged app into the installer and embeds the Windows icon, manifest,
//! and VERSIONINFO resources.
//!
//! When `CABLEDRIVE_STAGING` is set and non-empty, the directory is packed into a
//! deterministic zstd-19 tar archive. When unset, `PAYLOAD` is empty and the binary
//! operates as `Uninstall CableDrive.exe`.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let version = app_version(&manifest_dir.join("../src-tauri/tauri.conf.json"));
    println!("cargo:rustc-env=CABLEDRIVE_APP_VERSION={version}");

    println!("cargo:rerun-if-env-changed=CABLEDRIVE_STAGING");
    let payload = match std::env::var_os("CABLEDRIVE_STAGING") {
        Some(dir) if !dir.is_empty() => {
            let dir = PathBuf::from(dir);
            println!("cargo:rerun-if-changed={}", dir.display());
            Some(pack(&dir, &out.join("payload.tar.zst")))
        }
        _ => None,
    };

    let (bytes, files) = payload.unwrap_or((0, 0));
    let include = if payload.is_some() {
        r#"include_bytes!(concat!(env!("OUT_DIR"), "/payload.tar.zst"))"#
    } else {
        "&[]"
    };
    fs::write(
        out.join("payload.rs"),
        format!(
            "/// Staged application archive as zstd-compressed tar. Empty in uninstaller builds.\n\
             pub static PAYLOAD: &[u8] = {include};\n\
             /// Uncompressed byte count across all payload files.\n\
             pub const PAYLOAD_BYTES: u64 = {bytes};\n\
             #[allow(dead_code)]\n\
             pub const PAYLOAD_FILES: u64 = {files};\n"
        ),
    )
    .expect("write payload.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        resources(&manifest_dir, &out, &version, payload.is_some());
    }
}

fn app_version(conf: &Path) -> String {
    println!("cargo:rerun-if-changed={}", conf.display());
    let text = fs::read_to_string(conf).expect("read tauri.conf.json");
    let json: serde_json::Value = serde_json::from_str(&text).expect("parse tauri.conf.json");
    json["version"]
        .as_str()
        .expect("version in tauri.conf.json")
        .to_string()
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, String)>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read staging directory")
        .map(|e| e.expect("read staging entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, base, out);
        } else {
            println!("cargo:rerun-if-changed={}", path.display());
            let rel = path.strip_prefix(base).expect("strip staging base");
            let name = rel.to_string_lossy().replace('\\', "/");
            out.push((path, name));
        }
    }
}

fn pack(dir: &Path, dest: &Path) -> (u64, u64) {
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    assert!(
        !files.is_empty(),
        "CABLEDRIVE_STAGING ({}) is empty",
        dir.display()
    );

    let mut encoder =
        zstd::stream::Encoder::new(BufWriter::new(File::create(dest).expect("create payload")), 19)
            .expect("create zstd encoder");
    let threads = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1);
    encoder.multithread(threads.min(4)).expect("enable zstd mt");
    encoder
        .set_parameter(zstd::stream::raw::CParameter::JobSize(32 << 20))
        .expect("set zstd job size");
    encoder
        .long_distance_matching(true)
        .expect("enable zstd ldm");
    encoder.window_log(24).expect("set zstd window log");
    encoder
        .include_checksum(true)
        .expect("enable zstd checksum");

    let mut tar = tar::Builder::new(encoder);
    tar.mode(tar::HeaderMode::Deterministic);
    let mut total = 0;
    for (path, name) in &files {
        total += fs::metadata(path).expect("stat staged file").len();
        tar.append_path_with_name(path, name)
            .expect("append staged file to tar");
    }
    tar.into_inner()
        .expect("finish tar")
        .finish()
        .expect("finish zstd")
        .flush()
        .expect("flush payload");
    (total, files.len() as u64)
}

fn resources(manifest_dir: &Path, out: &Path, version: &str, setup: bool) {
    let icon = manifest_dir.join("../src-tauri/icons/icon.ico");
    let manifest = manifest_dir.join("app.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());

    let mut parts: Vec<u16> = version
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|p| p.parse().ok())
        .collect();
    parts.resize(4, 0);
    let numeric = format!("{},{},{},{}", parts[0], parts[1], parts[2], parts[3]);
    let (description, file_name) = if setup {
        ("CableDrive Setup", format!("CableDrive-Setup-{version}.exe"))
    } else {
        ("CableDrive Uninstaller", "Uninstall CableDrive.exe".to_string())
    };
    let esc = |p: &Path| {
        p.canonicalize()
            .expect("canonicalize resource path")
            .display()
            .to_string()
            .replace('\\', "\\\\")
    };
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Jhems Robert B. Reduta"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "cabledrive-setup"
      VALUE "LegalCopyright", "Copyright (c) 2026 Jhems Robert B. Reduta. MIT License."
      VALUE "OriginalFilename", "{file_name}"
      VALUE "ProductName", "CableDrive"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = esc(&icon),
        manifest = esc(&manifest),
    );
    let rc_path = out.join("installer.rc");
    fs::write(&rc_path, rc).expect("write installer.rc");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .expect("compile windows resources");
}
