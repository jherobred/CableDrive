# CableDrive Design Document

Date: 2026-12-18
Status: Draft (Pending Approval)
Location: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive`

## 1. Intent and Why

Moving photos and large 4K videos from an Android phone to a specific Google Drive folder on Windows is unreliable today. Uploading directly from the phone is slow and drops in the background, Windows Explorer MTP stalls or hangs on multi-gigabyte video files, and Google Drive for Desktop hides real transfer progress and does not accept pasted shared Drive folder links.

CableDrive is a dedicated Windows desktop app that connects to an Android phone over USB, displays the phone's photos and videos in a fast visual browser, lets the user paste or bookmark any Google Drive folder link, and uploads selected files using Google Drive's resumable chunked upload protocol so multi-gigabyte 4K videos finish reliably without restarting from zero.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Connect to an Android phone over USB on Windows with automatic hot-plug detection.
- Support both **ADB Fast Mode** (primary, fast and reliable for large 4K videos) and **Windows MTP / WPD Fallback** (works even when USB Debugging is off).
- Provide a clean, modern dark media studio UI to browse photos and videos by album, media type, or date group with visual thumbnails.
- Accept any pasted Google Drive folder URL (personal or shared folder with write permission), resolve and verify write access, and allow bookmarking favorite folders for reuse.
- Upload files via Google Drive API v3 resumable chunked uploads with persistent session state so network drops, pauses, or app restarts resume from the last uploaded byte.
- Keep original files untouched on the phone (Copy only).
- Include an in-app 3-step Google OAuth setup guide so the user can drop or import their Google Cloud Desktop `client_secret.json` and sign in via browser.

### Non-Goals
- iPhone / iOS USB transfer.
- Two-way sync, background automatic sync without user selection, or scheduled backups.
- Deleting files from the phone (move mode is intentionally excluded for v1 safety).
- Photo/video editing, transcoding, or compression (files always upload at original quality).
- Built-in Google Cloud project provisioning or bundling shared third-party OAuth credentials.

### Anti-Goals
- Failing silently or restarting a 4 GB video upload from 0% after a brief Wi-Fi hiccup.
- Locking up the UI while scanning phone folders or generating thumbnails.
- Cluttering the workspace with unrelated dashboard metrics, charts, or fake activity feeds.
- Requiring the user to edit config files manually to add Google OAuth credentials or locate `adb.exe`.

## 3. Constraints

- **Platform**: Windows 10/11 (x64), native WebView2 runtime, single-instance desktop app.
- **Runtime Target (v1)**: Personal Windows PC first. Auto-detects already-installed `adb.exe` (`%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe` or `PATH`) and `ffmpeg.exe` (`PATH`), with manual path overrides in Settings rather than bundling heavy sidecar binaries.
- **Google Drive API Scope**: Must request `https://www.googleapis.com/auth/drive` (not `drive.file`) because `drive.file` cannot resolve or upload into arbitrary existing or shared Google Drive folder URLs pasted by the user.
- **Resumable Chunk Alignment**: Google Drive API v3 requires non-final resumable upload chunks to be multiples of 256 KiB (262,144 bytes).
- **Security**: OAuth refresh and access tokens must never be stored in plaintext JSON or SQLite. Protect tokens at rest using Windows DPAPI (`CryptProtectData` / Windows Credential Manager). Never log tokens or client secrets.
- **No Destructive Phone Operations**: All ADB and MTP operations are strictly read-only.

## 4. Approaches Considered

### O1 (Selected): Tauri 2 + React + Rust with ADB Fast Mode, Windows MTP Fallback, and Native Google Drive API v3 Resumable Uploads
- **Architecture**: Tauri 2 native desktop shell (`~10 MB`), React + TypeScript + Tailwind CSS UI, Rust backend managing ADB/WPD device access, SQLite queue persistence, thumbnail cache, and async chunked HTTP uploads.
- **Pros**: Matches the user's installed toolchain (`node`, `cargo`, `adb`), gives native Windows COM WPD fallback alongside ADB, handles multi-GB streaming and concurrent thumbnailing without UI lag, and gives full byte-level control over Drive resumable uploads.
- **Trade-offs**: Requires Rust compilation during development and a one-time Google Cloud Desktop OAuth setup (mitigated by the in-app 3-step wizard).

### O2 (Rejected): Python + `pywebview` with ADB and Google Drive API
- **Trade-offs**: Faster initial scripting without Rust compiles, but lacks clean native Windows WPD/MTP bindings, produces heavier packaged binaries, and handles high-throughput concurrent thumbnail generation and streaming less smoothly than Rust.

### O3 (Rejected): Tauri 2 Writing to Local Google Drive for Desktop Mount (`G:\`)
- **Trade-offs**: Avoids Google OAuth setup, but breaks pasted shared Google Drive folder URLs and gives up per-file resumable upload visibility and recovery on large 4K videos.

## 5. System Architecture

```text
+-------------------------------------------------------------------+
|                      React + TypeScript UI                        |
|  TopBar (Device + Auth) | Left Rail (Albums + Drive Bookmarks)    |
|  Virtualized Media Grid | Bottom Action Dock + Queue Drawer       |
+---------------------------------+---------------------------------+
                                  | Tauri IPC (Commands + Events)
+---------------------------------v---------------------------------+
|                           Rust Core                               |
|  +------------------+  +------------------+  +-----------------+  |
|  | Device Manager   |  | Thumbnail Engine |  | Drive Client    |  |
|  | - ADB Transport  |  | - Disk LRU Cache |  | - PKCE OAuth    |  |
|  | - WPD/MTP Fallbk |  | - WPD / ADB /    |  | - Folder Lookup |  |
|  | - Hot-plug Poll  |  |   FFmpeg Frames  |  | - Resumable PUT |  |
|  +--------+---------+  +--------+---------+  +--------+--------+  |
|           |                     |                     |           |
|           +---------------------+---------------------+           |
|                                 |                                 |
|                 +---------------v---------------+                 |
|                 |   SQLite State + DPAPI Vault  |                 |
|                 |  destinations, queue, history |                 |
|                 +-------------------------------+                 |
+-------------------------------------------------------------------+
```

### 5.1 Android USB Device & Transport Layer

The backend abstracts phone access behind a `PhoneTransport` trait with two implementations:

1. **ADB Transport (Primary — Fast Mode)**
   - **Discovery**: Auto-resolves `adb.exe` in order: saved user setting -> `PATH` -> `%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe`.
   - **Hot-Plug Polling**: Background Tokio task checks connected devices every 2 seconds and emits `device-changed` events with state: `disconnected`, `unauthorized` (prompts user to tap "Allow USB debugging" on phone), `offline`, or `connected` (model name, serial, transport mode `adb`).
   - **Media Indexing (MediaStore primary + filesystem fallback)**: Queries Android's MediaStore (`content://media/external/images/media` and `content://media/external/video/media`) in read-only mode to cover both internal storage and external microSD cards in a single fast pass, returning real `_data` (device path), `_display_name`, `bucket_display_name` (album), `mime_type`, `_size`, `date_modified`/`date_taken`, `duration` (videos), `width`, and `height`. Filters out system/cache thumbnails (`.thumbnails`, `Android/data`). Falls back to `adb shell find` + `stat` across `/sdcard/{DCIM,Pictures,Movies,Download}` and `/storage/<UUID>/{DCIM,Pictures,Movies,Download}` if MediaStore query is restricted on a device.
   - **File Pull**: Uses `adb pull` into local staging (or direct `adb exec-out cat` fallback when local disk space is tight).

2. **Windows Portable Devices / MTP Transport (Fallback — Standard USB)**
   - Activated automatically when no authorized ADB device is connected, or when the user's phone has USB Debugging disabled (plugged in under "File Transfer / Android Auto" mode).
   - Uses Windows COM WPD APIs (`IPortableDeviceManager`, `IPortableDevice`, `IPortableDeviceContent`, `IPortableDeviceResources`) via the `windows` crate on a dedicated COM STA worker thread.
   - Enumerates all phone storage roots (internal storage and external SD card) and media folders (`DCIM`, `Pictures`, `Movies`, `Download`), reading object ID, filename, size, and modified date.
   - Streams object bytes via `IPortableDeviceResources::GetStream` into local staging.
   - UI clearly indicates `Standard USB (MTP)` and offers a subtle dismissible tip explaining how enabling USB Debugging unlocks faster 4K transfers and richer video metadata.

3. **Device Priority Rule**
   - If the same physical phone is visible over both ADB and MTP, ADB wins automatically so the user never sees duplicate devices.
   - If multiple Android devices are connected, a compact device selector dropdown appears in the top bar.

### 5.2 Thumbnail Pipeline

- Cache location: `%LOCALAPPDATA%\CableDrive\thumbs\<hash>.jpg` (240px max edge, JPEG quality 75, bounded cache with automatic cleanup at 500 MB).
- Requests are queued lazily only for tiles currently near the viewport (cancellable when scrolling or switching albums).
- **Strategy by transport & type**:
  - **MTP**: Requests `WPD_RESOURCE_THUMBNAIL` first (instant, does not copy the full 4K file). If missing on small photos (< 15 MB), pulls image and resizes with Rust `image` crate.
  - **ADB Photos**: Pulls image (or checks MediaStore thumbnail first for large RAW/HEIC), resizes via `image` crate (with `ffmpeg` fallback for HEIC if needed).
  - **ADB Videos**: Checks Android MediaStore video thumbnail first; if unavailable and `ffmpeg` is present on PATH or configured, pulls a small video preview or extracts a frame at `t=1s` cleanly without blocking the UI. If a video thumbnail cannot be generated quickly without pulling a multi-GB file, displays a clean dark video tile with duration/file size metadata until staged.
- Exposed to the React frontend via Tauri's custom asset/protocol (`convertFileSrc` or custom `thumb://` protocol) for fast zero-base64 rendering.

### 5.3 Google Drive Authentication & Destination Management

1. **In-App 3-Step Google OAuth Setup Guide**
   - Triggered on first sign-in when no OAuth client config exists (and accessible from Settings):
     - **Step 1**: Create or select a Google Cloud project and enable **Google Drive API** (with direct external links to Google Cloud Console).
     - **Step 2**: Configure OAuth Consent Screen (External -> add own Gmail under Test Users) and create an OAuth Client ID of type **Desktop app**, then download the JSON file.
     - **Step 3**: Drag-and-drop or browse to import `client_secret_*.json` (or paste Client ID and Client Secret manually). The app validates the JSON structure (`installed.client_id`, `installed.client_secret`) and saves it locally.
   - **Sign-In Flow**: Uses OAuth 2.0 Authorization Code with PKCE (`S256`) and a temporary loopback HTTP listener on `http://127.0.0.1:<port>/callback`. Opens the user's default browser, exchanges the code for tokens, fetches user profile (`name`, `email`, `picture`), and stores tokens encrypted with Windows DPAPI.
   - **Auto-Refresh**: Automatically refreshes expired access tokens before any Drive API request and prompts re-authentication cleanly if refresh is revoked.

2. **Google Drive Folder Link Resolution & Bookmarks**
   - Parses pasted links matching:
     - `https://drive.google.com/drive/folders/<folderId>`
     - `https://drive.google.com/drive/u/<n>/folders/<folderId>`
     - `https://drive.google.com/open?id=<folderId>`
     - Bare Google Drive folder ID (`[a-zA-Z0-9_-]{15,}`)
   - Calls `GET https://www.googleapis.com/drive/v3/files/{folderId}?fields=id,name,mimeType,capabilities(canAddChildren),webViewLink,driveId&supportsAllDrives=true`.
   - Validation states shown explicitly:
     - Valid writable folder: shows resolved Drive folder name, Shared Drive badge if applicable, and a one-click **Save Bookmark** button.
     - Read-only folder (`canAddChildren == false`): clear error explaining that the signed-in Google account needs Editor access.
     - Not found / 403 / not a folder: clear actionable message.
   - Bookmarks persist in SQLite (`destinations` table) with custom optional nickname, Drive folder name, folder ID, URL, and last-used timestamp.

### 5.4 Reliable Resumable Transfer Engine

Designed specifically around multi-gigabyte 4K video reliability:

1. **Just-in-Time Staging + ADB Streaming Fallback**
   - Staging folder: `%LOCALAPPDATA%\CableDrive\staging\` (user-configurable in Settings).
   - **Per-slot staging model (Builder call)**: Each active upload worker slot (up to 2 concurrent) pulls its assigned file just-in-time (`pull -> upload -> delete`) using a serialized USB pull lock so USB bandwidth is not fragmented and local disk is never filled by an entire 50 GB batch at once.
   - Before pulling a file, check available disk space on the staging drive.
   - **Normal path (free space >= file size + 1 GiB)**: Pull the file from the phone into staging first (at full USB speed, showing `Pulling from phone...`), then upload chunks to Drive. Delete the staged temp file immediately once Drive returns HTTP `200`/`201` verified completion (or if the user cancels the task).
   - **Low-disk behavior**:
     - Under **ADB**: Fall back to streaming aligned `8 MiB` chunks directly via `adb exec-out cat` into the resumable PUT session (showing a notice that USB must remain connected).
     - Under **MTP**: Fail fast before pulling with an actionable error ("Not enough free space in staging folder. Change the staging folder in Settings or switch to ADB Fast Mode.") rather than holding fragile COM STA streams open across long HTTP uploads.

2. **Google Drive Resumable Upload Protocol**
   - **Duplicate Check (Optional toggle, enabled by default)**: Before initiating upload, query the target folder for a non-trashed file with the same `name` and exact `size`. If matched, mark as `Skipped (already in Drive)` or let the user choose `Upload anyway` / `Skip duplicates` in the bottom bar.
   - **Session Start**: `POST https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&supportsAllDrives=true` with metadata `{ name, parents: [folderId] }` and `X-Upload-Content-Length` + `X-Upload-Content-Type`. Persist the returned `Location` header as `session_uri` in SQLite immediately.
   - **Chunk Upload**: Upload sequential `8 MiB` chunks (`16 MiB` for files >= 500 MiB) using `PUT <session_uri>` with `Content-Range: bytes <start>-<end>/<total>`.
   - **Byte-Level Resume on Failure / Pause / App Restart**:
     - On network error, timeout, or resume from `paused`: send `PUT <session_uri>` with empty body and `Content-Range: bytes */<total>`.
     - If Drive responds `308 Resume Incomplete` with `Range: bytes=0-<lastByte>`, seek directly to `<lastByte> + 1` and continue.
     - If Drive responds `200`/`201`, mark completed without re-uploading.
     - If Drive responds `404`/`410` (expired session), automatically start a fresh resumable session from byte 0.
     - Retry transient errors (`429`, `500`, `502`, `503`, `504`, socket reset) with exponential backoff (2s, 4s, 8s, 16s, 32s, up to 5 auto-retries before marking `failed` with one-click manual Retry).
   - **Concurrency & Telemetry**:
     - Up to 2 concurrent uploads by default (adjustable 1-3 in Settings).
     - Emits throttled `transfer-progress` events (~4 Hz) with per-file `bytes_uploaded`, `total_bytes`, rolling `speed_bps`, `eta_seconds`, and aggregate queue totals.
   - **Startup Recovery**: On app launch, any previously `uploading` or `staging` tasks in SQLite are restored as `paused` with a clear banner ("3 unfinished transfers ready to resume") so nothing is lost across crashes or reboots.
   - **System Tray Background Uploads & Single Instance**:
     - Uses `tauri-plugin-single-instance` so relaunching CableDrive focuses the existing window instead of spawning a conflicting instance over SQLite/ADB/WPD.
     - Closing the window while uploads are active minimizes CableDrive to the Windows system tray and continues uploading in the background, showing a Windows toast notification when the batch completes or if a task fails.
     - Closing the window when no transfers are active exits cleanly.
     - Tray menu provides: `Show CableDrive`, live status summary (e.g. `Uploading 2 of 5 (64%)`), `Pause All` / `Resume All`, and `Quit` (cleanly checkpoints and pauses any active upload before exiting).

## 6. Visual Design & User Experience

### 6.1 Visual Direction (Dark Media Studio)
- **Why dark**: Media review tools benefit from a low-glare neutral dark canvas so color and exposure of photos and 4K video thumbnails read accurately.
- **Design Dials**: Energy 1 (calm, focused workbench), Rhythm 2 (consistent media grid with distinct top bar, left rail, and action dock), Motion 1-2 (fast functional state feedback only, no decorative loops).
- **Color Tokens** (strictly capped palette):
  - `--bg-canvas`: `#0D0F12` (main gallery ground)
  - `--bg-surface`: `#14171D` (left rail, top bar, queue drawer)
  - `--bg-elevated`: `#1C2028` (inputs, hover surfaces, modals)
  - `--border-subtle`: `#262B36`
  - `--text-primary`: `#F3F5F8` (WCAG AAA on dark)
  - `--text-secondary`: `#9AA3B2` (WCAG AA+ > 6.5:1)
  - `--accent`: `#3B82F6` (primary selection ring, primary Upload button, active progress bar)
  - `--accent-hover`: `#2563EB`
  - `--status-ok`: `#22C55E` (connected ADB, upload verified)
  - `--status-warn`: `#F59E0B` (MTP fallback notice, paused transfer)
  - `--status-error`: `#EF4444` (permission error, failed upload)
- **Typography**:
  - UI Sans: `Plus Jakarta Sans` (bundled locally or system fallback `Segoe UI`), clear geometric legibility without generic defaults.
  - Numeric Mono: `IBM Plex Mono` with `font-variant-numeric: tabular-nums` used strictly for byte counts, speeds (`MB/s`), durations (`04:12`), and ETA so live numbers never jitter horizontally.
- **Craft Rules**:
  - Zero decorative gradients, glassmorphism blur stacks, glowing cards, or emoji in UI chrome.
  - Every `<img>` thumbnail uses fixed `aspect-ratio` containers so the grid never jumps while thumbnails stream in.
  - Full keyboard accessibility (`Tab`, `Enter`/`Space`, `Escape` on modals/lightboxes, visible `:focus-visible` outlines, `prefers-reduced-motion` support).

### 6.2 Screen Layout & Core Flows

```text
+-------------------------------------------------------------------------+
| CableDrive   [● Pixel 8 · USB Fast Mode (ADB)]   [Google: jhems@...] ⚙ |
+-----------------+-------------------------------------------------------+
| PHONE MEDIA     | [All] [Videos] [Photos]   [Search...]   [Newest v]   |
|  All Media  842 |-------------------------------------------------------+
|  Videos     114 | Dec 17, 2026                          [Select day]    |
|  Photos     728 | +--------+ +--------+ +--------+ +--------+ +-------+ |
|                 | | [✓]    | |        | | [✓]    | |        | |       | |
| ALBUMS          | |  VID   | |  IMG   | |  VID   | |  IMG   | |  IMG  | |
|  Camera     690 | | 04:18  | |        | | 12:04  | |        | |       | |
|  Movies      24 | | 1.8 GB | | 4.2 MB | | 4.1 GB | | 3.9 MB | | 5.1MB | |
|  Screenshots 98 | +--------+ +--------+ +--------+ +--------+ +-------+ |
|  Download    30 |                                                       |
|                 | Dec 16, 2026                          [Select day]    |
| DRIVE TARGETS   | +--------+ +--------+ +--------+ +--------+ +-------+ |
| [Paste URL... ] | |        | |        | |        | |        | |       | |
|  ★ Trip 2026    | +--------+ +--------+ +--------+ +--------+ +-------+ |
|  • Raw 4K Clips |                                                       |
+-----------------+-------------------------------------------------------+
| 2 selected (5.90 GB)  ->  [Trip 2026 ▾]   [Skip duplicates ✓] [Upload]  |
+-------------------------------------------------------------------------+
```

### 6.3 Required UI States
1. **No Phone Connected**: Centered clear onboarding card in the gallery area showing live USB detection status, short instructions ("Plug in your Android phone via USB and set USB mode to File Transfer"), and an expandable note on enabling USB Debugging for Fast Mode.
2. **Phone Unauthorized / Locked**: Explicit status banner with step-by-step action ("Unlock your phone and tap Allow on the USB debugging prompt") plus a **Retry Detection** button.
3. **Scanning Media**: Inline progress bar in the gallery header showing real count of indexed items (`Scanning DCIM... 312 files found`).
4. **Empty / Filtered-to-Zero**: States the exact cause ("No videos match 'beach' in Camera") and provides a one-click **Reset Filters** button.
5. **Not Signed Into Google Drive**: Top bar shows **Connect Google Drive** button; clicking it (or clicking Upload before signing in) opens the clean 3-step OAuth setup modal if no `client_secret.json` is configured, or jumps straight to browser sign-in if configured.
6. **Active Transfer Queue Drawer**: Slides up from the bottom action dock (toggleable anytime). Shows overall progress, live speed (`MB/s`), ETA, per-file stage (`Pulling via USB`, `Uploading 42% · 1.7 / 4.1 GB`, `Paused`, `Verified in Drive`, `Failed`), per-item Pause / Resume / Retry / Remove actions, Pause All / Resume All, and an **Open in Google Drive** link.
7. **Quick Preview Modal**: Clicking the expand icon or pressing `Space` on a focused photo/video opens a lightbox showing full metadata (filename, path on phone, resolution if known, exact file size, capture date) and a larger preview for images.

## 7. Data Persistence

All app state lives in `%LOCALAPPDATA%\CableDrive\`:
- `state.db` (SQLite, WAL mode):
  - `destinations`: `id`, `folder_id` (unique), `drive_name`, `custom_label`, `url`, `is_shared_drive`, `pinned`, `last_used_at`, `created_at`
  - `transfer_tasks`: `id`, `device_serial`, `transport`, `device_path`, `filename`, `mime_type`, `total_bytes`, `staged_path`, `destination_folder_id`, `destination_name`, `session_uri`, `bytes_uploaded`, `drive_file_id`, `state`, `error_message`, `created_at`, `updated_at`
  - `settings`: `key`, `value` (e.g., `adb_path`, `ffmpeg_path`, `staging_dir`, `max_concurrency`, `skip_duplicates`, `oauth_client_id`, `oauth_client_secret_enc`)
- `tokens.dpapi`: DPAPI-encrypted OAuth token payload (`access_token`, `refresh_token`, `expires_at`, `account_email`, `account_name`).
- `thumbs/`: JPEG thumbnail disk cache.
- `staging/`: Temporary pulled files awaiting upload completion.

## 8. Decisions Made vs. Left to the Builder

### Decided by User
- Android only over USB (ADB Fast Mode + Windows MTP fallback).
- Paste any Google Drive folder link and bookmark favorites for reuse.
- Visual thumbnail browser to pick specific items, albums, or dates (Copy only, keep originals on phone).
- Reliable, resumable upload of large 4K videos without stalling.
- Architecture `O1`: Tauri 2 + React + Rust.
- Visual style: Clean dark media studio.
- Google sign-in: In-app 3-step OAuth setup guide with `client_secret.json` import.
- Window close during active uploads: Minimize to Windows system tray and finish uploading in the background with toast notifications.
- v1 runtime target: Personal Windows PC using installed `adb.exe` and `ffmpeg.exe` (auto-detected + configurable in Settings).

### Proposed Defaults (Builder Calls, Easy to Adjust)
- Project name and folder: `CableDrive` at `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive`.
- Media indexing: Android MediaStore primary in ADB mode (covers internal + external microSD and gives real duration/resolution/date taken) with filesystem `find` fallback; MTP scans all storage roots across `DCIM`, `Pictures`, `Movies`, and `Download`.
- Staging model: Just-in-time per-slot `pull -> upload -> delete` with serialized USB pull lock; ADB streams directly on tight disk space while MTP fails fast with a clear staging-space error.
- Upload chunk size: `8 MiB` standard, `16 MiB` for files >= `500 MiB`.
- Default upload concurrency: 2 concurrent transfers (configurable 1-3 in Settings).
- Duplicate handling: Skip exact filename + byte-size matches in the target Drive folder by default, with a toggle to upload anyway.

### Left to the Builder
- Exact Rust crate versions and React component decomposition.
- Virtualized scrolling library choice (e.g., `@tanstack/react-virtual`).
- Automated test structure (Rust unit tests for Drive URL parsing, chunk range math, SQLite queue state machine, resumable protocol mock HTTP tests; frontend component/state tests).
