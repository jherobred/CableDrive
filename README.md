# CableDrive

Windows desktop app for browsing Android photos and videos over USB and uploading them to any Google Drive folder with resumable chunked transfers.

![CableDrive Workbench](docs/screenshots/workbench.png)

![Resumable Transfer Queue](docs/screenshots/queue.png)

![CableDrive Setup Installer](docs/screenshots/installer.png)

## Download

Get the latest Windows build from [GitHub Releases](https://github.com/jherobred/CableDrive/releases/latest):

- **`CableDrive-Setup-<version>.exe`**: Designed dark studio installer and uninstaller (per-user install, no admin prompt, Start Menu and optional Desktop shortcut, Windows Apps entry).
- **`CableDrive-<version>-portable.exe`**: Standalone executable with nothing to install.
- **`SHA256SUMS.txt`**: SHA-256 checksums for every release binary.

> Windows SmartScreen may show a warning on first launch because the release binaries are unsigned. Click **More info** then **Run anyway** if you choose to run the prebuilt binary, or build from source below.

## Key Features

- **ADB Fast Mode + Windows MTP/WPD Fallback**: Detects connected Android phones automatically over USB, prioritizing ADB when USB Debugging is enabled and falling back to Windows Portable Devices (MTP) when it is off.
- **Paste & Bookmark Any Drive Folder**: Accepts personal My Drive and Shared Drive folder URLs or IDs, verifies write permissions (`canAddChildren`), and saves bookmarks locally in SQLite.
- **Visual Date-Grouped Thumbnail Browser**: Virtualized media grid grouped by capture date with album counts, media type filters, filename search, whole-day selection, and quick photo preview.
- **Resumable Chunked Uploads**: Uploads files using 8 MiB chunks (16 MiB for files 500 MiB or larger) over Google Drive API v3, recovering byte offsets (`308 Resume Incomplete`) across network drops, pauses, and app restarts.
- **Windows System Tray Continuation**: Closing the window during active uploads minimizes CableDrive to the system tray and notifies on batch completion or failure.
- **DPAPI Encrypted Credentials**: Protects OAuth tokens and client secrets at rest using Windows DPAPI (`CryptProtectData`).
- **Read-Only Phone Access**: All ADB and MTP operations are copy-only and never delete or modify files on the phone.
- **In-App Update Check**: Checks GitHub Releases in the background and surfaces a cobalt blue `Update` button in the top bar only when a newer version is available, verifying downloaded installers against `SHA256SUMS.txt` before launching.

## Requirements

- Windows 10 or Windows 11 (x64) with Microsoft Edge WebView2 Runtime
- Android phone connected via USB
- Optional: Android SDK Platform Tools (`adb.exe`) and `ffmpeg.exe` on `PATH` (or configured in Settings) for ADB Fast Mode and video frame thumbnails

## Google Drive OAuth Setup

CableDrive uses your own Google Cloud Desktop OAuth client (guided in-app):

1. Open Google Cloud Console, select or create a project, and enable the **Google Drive API**.
2. Configure the OAuth Consent Screen (External, add your Google account under Test Users) and create an **OAuth client ID** with Application type set to **Desktop app**, then download the JSON file.
3. Import `client_secret_*.json` (or enter the Client ID and Client Secret) in CableDrive and click **Sign in with Google**.

## Build & Run from Source

```powershell
npm install
npm run tauri dev
```

Build the designed Windows installer, portable `.exe`, and `SHA256SUMS.txt` into `release/`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
```

Run tests:

```powershell
npm test
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path installer/Cargo.toml
```

## Tech Stack & License

- **Backend**: Tauri 2, Rust (`tokio`, `reqwest`, `rusqlite`, `windows`, `image`)
- **Frontend**: React 19, TypeScript, Vite, Tailwind CSS v4, `@tanstack/react-virtual`
- **License**: [MIT](LICENSE)
