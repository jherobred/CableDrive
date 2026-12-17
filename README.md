# CableDrive

Windows desktop app and Android companion app for browsing phone photos and videos and uploading them to any Google Drive folder with resumable chunked transfers.

![CableDrive Workbench](docs/screenshots/workbench.png)

![Resumable Transfer Queue](docs/screenshots/queue.png)

![CableDrive Setup Installer](docs/screenshots/installer.png)

## Download

Get the latest Windows and Android builds from [GitHub Releases](https://github.com/jherobred/CableDrive/releases/latest):

- **`CableDrive-Setup-<version>.exe`**: Designed dark studio Windows installer and uninstaller (per-user install, no admin prompt, Start Menu and optional Desktop shortcut, Windows Apps entry).
- **`CableDrive-<version>-portable.exe`**: Standalone Windows executable with nothing to install.
- **`CableDrive-<version>.apk`**: Standalone Android mobile app (Android 10+, sideload APK, reuses the same Google Cloud Desktop OAuth `client_secret_*.json`).
- **`SHA256SUMS.txt`**: SHA-256 checksums for every release binary.

> Windows SmartScreen may show a warning on first launch because the release binaries are unsigned. Click **More info** then **Run anyway** if you choose to run the prebuilt binary, or build from source below.

## Key Features

- **ADB Fast Mode + Windows MTP/WPD Fallback**: Detects connected Android phones automatically over USB, prioritizing ADB when USB Debugging is enabled and falling back to Windows Portable Devices (MTP) when it is off.
- **Live Streaming Phone Scan**: Streams discovered photos and videos into the gallery immediately as the scan progresses instead of waiting for the entire device to finish scanning.
- **Fast Thumbnails & Full-Screen Viewer**: Extracts embedded EXIF/RAW previews and video frames with EXIF orientation correction, 8-worker viewport-priority loading, and a full-screen photo/video viewer with zoom, rotation, keyboard stepping, and a right-side metadata details panel.
- **Dates or Continuous Gallery**: Toggle between date-grouped sections and a continuous seamless media grid while keeping your selected sort order (newest, largest, or name).
- **Built-In Google Drive Media Browser**: Switch to the Google Drive tab in the left rail to browse thumbnails, preview photos/RAW files, and stream uploaded videos directly from your Drive folders without using the Drive web UI.
- **Resumable Chunked Uploads & Optional Move Mode**: Uploads files using 8 MiB chunks (16 MiB for files 500 MiB or larger) over Google Drive API v3, recovering byte offsets (`308 Resume Incomplete`) across network drops, pauses, and app restarts. Optional `Remove from phone after upload` mode deletes files from the phone only after Google Drive confirms the upload and exact byte size.
- **Cancelled Transfers Log**: Keeps cancelled transfers out of the active queue in a dedicated `Cancelled Log` tab.
- **One-Click In-Place Self-Update**: Checks GitHub Releases in the background and shows a blue `Update Now` button on the bottom-left only when a newer version is available, verifying `SHA256SUMS.txt` and updating the app in place in its own directory without re-running the installer.
- **Windows System Tray & DPAPI Vault**: Minimizes to the system tray during active uploads and encrypts OAuth tokens and client secrets at rest with Windows DPAPI (`CryptProtectData`).

## Requirements

- **Windows desktop**: Windows 10 or Windows 11 (x64) with Microsoft Edge WebView2 Runtime, Android phone connected via USB, and optional `adb.exe` / `ffmpeg.exe` on `PATH` (or configured in Settings) for ADB Fast Mode and video frame thumbnails
- **Android app**: Android 10 (API 29) or newer with sideloading enabled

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

Build the Android APK (`android/app/build/outputs/apk/release/app-release.apk`) and run Android unit tests:

```powershell
cd android
.\gradlew.bat testDebugUnitTest assembleRelease
```

Run desktop tests:

```powershell
npm test
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path installer/Cargo.toml
```

## Tech Stack & License

- **Desktop Backend**: Tauri 2, Rust (`tokio`, `reqwest`, `rusqlite`, `windows`, `image`)
- **Desktop Frontend**: React 19, TypeScript, Vite, Tailwind CSS v4, `@tanstack/react-virtual`
- **Android**: Kotlin, Jetpack Compose, Material 3, Android Keystore, SQLite WAL
- **License**: [MIT](LICENSE)
