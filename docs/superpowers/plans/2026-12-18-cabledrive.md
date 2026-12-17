# CableDrive Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build CableDrive, a Windows Tauri 2 desktop app that connects to an Android phone over USB (ADB Fast Mode + Windows MTP/WPD fallback), lets the user visually browse and select photos and videos, paste or bookmark any Google Drive folder link, and reliably upload large 4K videos via resumable chunked transfers with system-tray background continuation.

**Architecture:** Tauri 2 (`src-tauri` Rust core + `src` React 19 / TypeScript / Tailwind CSS v4 frontend). The Rust backend owns device hot-plug polling and read-only media access behind a `PhoneTransport` trait (ADB primary via MediaStore/pull, WPD COM STA fallback), an LRU thumbnail cache, DPAPI-encrypted Google OAuth PKCE credentials, SQLite WAL state persistence, and a 2-slot concurrent resumable Drive API v3 uploader. The React UI renders a dark media studio workbench with a virtualized media grid, Drive folder bookmark rail, 3-step OAuth setup wizard, sticky action dock, and expandable transfer queue drawer.

**Tech Stack:** Tauri 2, Rust (`tokio`, `reqwest`, `rusqlite`, `windows`, `image`, `sha2`, `base64`, `url`), React 19, TypeScript, Vite, Tailwind CSS v4, `@tanstack/react-virtual`, Vitest + React Testing Library.

**Spec:** `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\docs\superpowers\specs\2026-12-18-cabledrive-design.md`

## Global Constraints

- Platform: Windows 10/11 (x64), native WebView2 runtime, single-instance desktop app (`tauri-plugin-single-instance`).
- v1 runtime target: Personal Windows PC using installed `adb.exe` (`%LOCALAPPDATA%\Android\Sdk\platform-tools\adb.exe` or `PATH`) and `ffmpeg.exe` (`PATH`), with manual overrides in Settings.
- All phone operations (ADB and MTP) are strictly read-only. Never delete files from the phone.
- Google OAuth scope MUST be `https://www.googleapis.com/auth/drive` (not `drive.file`) and Drive API calls MUST pass `supportsAllDrives=true`.
- OAuth access/refresh tokens and client secrets MUST be encrypted at rest with Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`), never stored in plaintext or logged.
- Non-final Google Drive resumable upload chunks MUST be multiples of `262,144` bytes (`8 MiB` standard, `16 MiB` for files `>= 500 MiB`).
- Local app state lives in `%LOCALAPPDATA%\CableDrive\` (`state.db`, `tokens.dpapi`, `thumbs\`, `staging\`).
- Visual design follows Dark Media Studio tokens (`#0D0F12` canvas, `#14171D` surface, `#1C2028` elevated, `#262B36` border, `#F3F5F8` primary text, `#9AA3B2` secondary text, `#3B82F6` cobalt accent, `Plus Jakarta Sans` + `IBM Plex Mono` tabular numerals only for numbers). Zero decorative gradients, glows, emoji in UI chrome, or em dashes in UI copy. Full keyboard navigation, `:focus-visible`, and `prefers-reduced-motion` support.
- Commits use plain messages with no co-author trailer.

## Review Focus

1. **Android filenames with spaces, apostrophes, and Unicode over ADB and Drive duplicate queries:** A photo or video named `Mom's 4K Clip (2026) 🎥.mp4` must survive ADB shell listing/pulling without word-splitting and must escape `'` and `\` inside Google Drive `q=` queries. (Pinned in Task 3 and Task 5.)
2. **Drive `308 Resume Incomplete` with missing `Range` header (zero bytes committed):** When a connection drops before Google commits the first chunk, Drive returns HTTP `308` with NO `Range` header; the uploader must treat the committed offset as `0`, not fail parsing. (Pinned in Task 4.)
3. **Google Drive URL variants and read-only shared folders:** Pasted links with `/u/1/folders/<id>?usp=drive_link`, `/open?id=<id>`, or view-only permissions (`canAddChildren: false`) must parse accurately and reject read-only folders with an explicit Editor-access message. (Pinned in Task 3.)
4. **ADB + MTP duplicate physical device visibility and MTP low-disk fail-fast:** Plugging in an Android phone with USB Debugging + File Transfer active exposes it on both ADB and WPD; ADB must win without showing two devices, and MTP transfers with `< file_size + 1 GiB` free space must fail fast before pulling. (Pinned in Task 4 and Task 5.)
5. **Interrupted transfers surviving app crash or reboot:** Any `uploading` or `staging` rows left in SQLite on startup must transition cleanly to `paused` and preserve their `session_uri` and `bytes_uploaded` so the user can resume without restarting from zero. (Pinned in Task 2 and Task 9.)

---

## File Structure

### Rust Backend (`src-tauri/src/`)
- `main.rs` — Windows desktop entry point calling `cabledrive_lib::run()`.
- `lib.rs` — Tauri builder, plugins (`single-instance`, `dialog`, `opener`, `notification`), custom `thumb://` protocol, tray + window close hook, managed `AppState`.
- `models.rs` — Shared serializable structs (`DeviceInfo`, `DeviceStatus`, `MediaItem`, `Destination`, `TransferTask`, `TransferState`, `TransferProgressEvent`, `AppSettings`, `AuthStatus`).
- `storage/db.rs` — SQLite WAL connection, migrations, CRUD for `destinations`, `transfer_tasks`, `settings`, and startup recovery.
- `storage/vault.rs` — Windows DPAPI encryption/decryption for `tokens.dpapi` and OAuth client secret.
- `drive/url_parser.rs` — Google Drive folder URL & bare ID extractor.
- `drive/oauth.rs` — `client_secret.json` parser, PKCE S256 loopback OAuth server, token exchange, refresh, and userinfo fetch.
- `drive/client.rs` — Drive API v3 folder resolver (`canAddChildren`, `supportsAllDrives=true`) and duplicate checker.
- `drive/resumable.rs` — Resumable upload protocol client (session start, chunk range math, `308` offset query, exponential backoff, `404`/`410` recreate).
- `device/transport.rs` — `PhoneTransport` trait, shared media extension classification, MIME lookup.
- `device/adb.rs` — `adb.exe` auto-discovery, `adb devices -l` parsing, MediaStore `content query` + `find` fallback, `adb pull` / `adb exec-out cat`.
- `device/wpd.rs` — Windows COM STA worker thread for WPD/MTP enumeration, `WPD_RESOURCE_THUMBNAIL`, and `GetStream` pull.
- `device/manager.rs` — 2s background hot-plug poller, ADB-over-MTP deduplication, active transport routing.
- `thumbs/engine.rs` — Bounded 500 MB LRU disk cache, cancellable viewport thumbnail worker (WPD native -> ADB image resize -> FFmpeg `t=1s` frame).
- `transfer/manager.rs` — 2-slot concurrent upload scheduler, serialized USB pull lock, disk-space guard, pause/resume/cancel/retry, throttled progress emitter, staging cleanup.
- `tray.rs` — System tray icon, live menu updates, background continuation, and Windows toast notifications.
- `commands.rs` — All `#[tauri::command]` handlers exposed to the frontend.

### React Frontend (`src/`)
- `styles/tokens.css` — All CSS custom properties for the Dark Media Studio palette, radii, spacing, and typography.
- `styles/global.css` — Base styles, `:focus-visible`, `cursor: pointer`, `prefers-reduced-motion`, tabular-nums helper.
- `types/cabledrive.ts` — TypeScript mirrors of `models.rs` types and event payloads.
- `api/tauri.ts` — Typed wrappers around `@tauri-apps/api/core` `invoke` and `@tauri-apps/api/event` `listen`.
- `store/useAppStore.ts` — Central app state (device, media items, filters, selection, destinations, auth, transfer queue, settings, modals).
- `components/TopBar.tsx` — Wordmark, live USB device pill + mode badge + reconnect/selector, Google account button, Settings button.
- `components/LeftRail.tsx` — Phone media summary, album list with real counts, Drive URL paste input with live validation, saved bookmarks list.
- `components/MediaGallery.tsx` — Filter/search/sort toolbar, date-grouped virtualized thumbnail grid (`@tanstack/react-virtual`), video badges, keyboard selection, and explicit Disconnected/Unauthorized/Scanning/Empty states.
- `components/QuickPreviewModal.tsx` — Lightbox preview and full metadata sheet (`Escape` closable).
- `components/OAuthSetupModal.tsx` — In-app 3-step Google Cloud OAuth setup wizard (`client_secret.json` dropzone + manual fallback + sign-in).
- `components/SettingsModal.tsx` — ADB/FFmpeg path overrides, staging directory picker with free-space readout, concurrency (1-3), thumbnail cache clear, OAuth reset.
- `components/ActionDock.tsx` — Sticky bottom selection summary, active Drive target selector, `Skip duplicates` toggle, `Upload to Drive` CTA, queue drawer toggle.
- `components/TransferQueueDrawer.tsx` — Expandable queue panel with startup recovery banner, aggregate speed/ETA, per-item progress/controls, and Open in Drive link.
- `App.tsx` — Root 3-zone workbench shell and global keyboard shortcuts.

---

### Task 1: Project Scaffold, Dependencies, Shared Models & Design Tokens

**Files:**
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\.gitignore`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\package.json`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\tsconfig.json`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\vite.config.ts`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\vitest.config.ts`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\index.html`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src\styles\tokens.css`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src\styles\global.css`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src\types\cabledrive.ts`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src\main.tsx`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src\App.tsx`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\Cargo.toml`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\tauri.conf.json`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\build.rs`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\capabilities\default.json`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\icons\*` (app icon PNG/ICO generated cleanly)
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\src\main.rs`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\src\lib.rs`
- Create: `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive\src-tauri\src\models.rs`

**Interfaces:**
- Produces (Rust `models.rs` & TS `src/types/cabledrive.ts` camelCase JSON):
  - `TransportMode`: `Adb | Mtp`
  - `DeviceConnectionState`: `Disconnected | Unauthorized | Offline | Connected`
  - `DeviceInfo { id, serial, model, transport, state, message }`
  - `MediaType`: `Photo | Video`
  - `MediaItem { id, device_serial, transport, device_path, filename, album, media_type, mime_type, size_bytes, modified_epoch, duration_ms, width, height }`
  - `Destination { id, folder_id, drive_name, custom_label, url, is_shared_drive, pinned, last_used_at, created_at }`
  - `TransferState`: `Queued | Staging | Uploading | Paused | Verifying | Completed | Skipped | Failed | Cancelled`
  - `TransferTask { id, device_serial, transport, device_path, filename, mime_type, total_bytes, staged_path, destination_folder_id, destination_name, session_uri, bytes_uploaded, drive_file_id, state, error_message, created_at, updated_at }`
  - `TransferProgressEvent { task_id, state, bytes_uploaded, total_bytes, speed_bps, eta_seconds, error_message, drive_file_id }`
  - `AuthStatus { configured, signed_in, email, name, client_id_hint }`
  - `AppSettings { adb_path, ffmpeg_path, staging_dir, max_concurrency, skip_duplicates }`

- [ ] **Step 1: Initialize git repository and create package.json, Vite/Vitest/TS configs, and Cargo.toml**
  - Initialize `git init` in `C:\Users\J30N\.gemini\antigravity\scratch\CableDrive` with `.gitignore` excluding `node_modules/`, `dist/`, `src-tauri/target/`, `*.db`, `*.dpapi`, `client_secret*.json`.
  - Configure `package.json` with React 19, `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, `@tauri-apps/plugin-opener`, `@tauri-apps/plugin-notification`, `@tanstack/react-virtual`, `tailwindcss` v4 + `@tailwindcss/vite`, `lucide-react`? Wait: check antislop R-04—use custom crisp geometric SVG icons (or minimal purposeful SVGs in `src/components/Icons.tsx`) tailored to USB/Drive/video media instead of generic stock Lucide sets!
  - Configure `Cargo.toml` with Tauri 2 (`tray-icon`, `protocol-asset`), `tauri-plugin-single-instance`, `tauri-plugin-dialog`, `tauri-plugin-opener`, `tauri-plugin-notification`, `tokio` (full), `reqwest` (rustls-tls, json, stream), `rusqlite` (bundled), `serde`, `serde_json`, `sha2`, `hex`, `base64`, `url`, `rand`, `chrono`, `thiserror`, `image`, `uuid`, and `windows` (`Win32_Security_Cryptography`, `Win32_Devices_PortableDevices`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, `Win32_Storage_FileSystem`, `Win32_Foundation`).

- [ ] **Step 2: Create `models.rs` with serialization round-trip test and `src/types/cabledrive.ts`**
  - Write unit test `test_models_camel_case_serialization` in `models.rs` asserting `MediaItem`, `TransferTask`, and `DeviceInfo` serialize to expected camelCase keys matching TypeScript.

- [ ] **Step 3: Create Dark Media Studio CSS tokens (`src/styles/tokens.css`, `src/styles/global.css`), `index.html`, and minimal `App.tsx` shell**
  - Declare all color, surface, border, typography (`Plus Jakarta Sans`, `IBM Plex Mono`), and radius tokens in `:root`.
  - Include `:focus-visible`, base `cursor: pointer` on interactive elements, `overflow-x: clip`, and `prefers-reduced-motion: reduce`.

- [ ] **Step 4: Install npm packages and verify both Rust and Frontend toolchains compile**
  - Run: `npm install`
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml models::tests`
  - Run: `npm run build`
  - Expected: `models::tests` PASS, `npm run build` exits 0.

- [ ] **Step 5: Commit**
  - `git add -A && git commit -m "chore: scaffold CableDrive Tauri 2 app, models, and dark studio tokens"`

---

### Task 2: SQLite State Store & Windows DPAPI Token Vault

**Files:**
- Create: `src-tauri/src/storage/mod.rs`
- Create: `src-tauri/src/storage/db.rs`
- Create: `src-tauri/src/storage/vault.rs`
- Modify: `src-tauri/src/lib.rs` (declare `pub mod storage;`)

**Interfaces:**
- Consumes: `models::{Destination, TransferTask, TransferState, AppSettings}`
- Produces:
  - `storage::app_data_dir() -> Result<PathBuf, String>` (resolves `%LOCALAPPDATA%\CableDrive` and ensures `thumbs/` & `staging/` exist)
  - `storage::db::Database::open(path: &Path) -> Result<Self, String>`
  - `Database::open_in_memory() -> Result<Self, String>`
  - `Database::recover_interrupted_transfers(&self) -> Result<usize, String>` (updates `uploading` and `staging` rows to `paused`, preserving `session_uri` and `bytes_uploaded`)
  - `Database::upsert_destination(&self, dest: &Destination) -> Result<Destination, String>`
  - `Database::list_destinations(&self) -> Result<Vec<Destination>, String>`
  - `Database::delete_destination(&self, id: &str) -> Result<(), String>`
  - `Database::toggle_pin_destination(&self, id: &str, pinned: bool) -> Result<(), String>`
  - `Database::insert_transfer(&self, task: &TransferTask) -> Result<(), String>`
  - `Database::list_transfers(&self) -> Result<Vec<TransferTask>, String>`
  - `Database::get_transfer(&self, id: &str) -> Result<Option<TransferTask>, String>`
  - `Database::update_transfer_progress(&self, id: &str, state: TransferState, bytes_uploaded: u64, session_uri: Option<&str>, staged_path: Option<&str>, drive_file_id: Option<&str>, error_message: Option<&str>) -> Result<(), String>`
  - `Database::delete_transfer(&self, id: &str) -> Result<(), String>`
  - `Database::get_setting(&self, key: &str) -> Result<Option<String>, String>`
  - `Database::set_setting(&self, key: &str, value: &str) -> Result<(), String>`
  - `Database::load_settings(&self) -> Result<AppSettings, String>`
  - `Database::save_settings(&self, settings: &AppSettings) -> Result<(), String>`
  - `storage::vault::protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String>` (Windows DPAPI `CryptProtectData`)
  - `storage::vault::unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String>` (Windows DPAPI `CryptUnprotectData`)
  - `storage::vault::save_tokens(path: &Path, tokens: &StoredTokens) -> Result<(), String>`
  - `storage::vault::load_tokens(path: &Path) -> Result<Option<StoredTokens>, String>`
  - `storage::vault::clear_tokens(path: &Path) -> Result<(), String>`

- [ ] **Step 1: Write failing tests in `db.rs` and `vault.rs`**
  - `test_destination_crud_and_pin_ordering`: inserts two destinations, pins second, verifies pinned sorts first and delete removes row.
  - `test_recover_interrupted_transfers_preserves_session_uri` *(Review Focus #5)*: inserts tasks in `Uploading`, `Staging`, `Queued`, `Completed`; calls `recover_interrupted_transfers()`; asserts count == 2, `Uploading` and `Staging` become `Paused` with original `session_uri` and `bytes_uploaded` intact, while `Queued` and `Completed` remain unchanged.
  - `test_dpapi_roundtrip_and_ciphertext_not_plaintext`: encrypts JSON token struct via `protect_bytes`, asserts ciphertext does not contain raw refresh token substring, decrypts via `unprotect_bytes` and verifies equality.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml storage::`
  - Expected: FAIL (module not implemented).

- [ ] **Step 3: Implement `storage/db.rs` and `storage/vault.rs`**
  - Enable SQLite `PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;`.
  - Implement DPAPI calls using `windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB}` with `LocalFree` cleanup.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml storage::`
  - Expected: All 3+ tests PASS.

- [ ] **Step 5: Commit**
  - `git add src-tauri/src/storage src-tauri/src/lib.rs && git commit -m "feat: add SQLite WAL state store and Windows DPAPI token vault"`

---

### Task 3: Google Drive URL Parser, PKCE OAuth Flow & Folder Resolver

**Files:**
- Create: `src-tauri/src/drive/mod.rs`
- Create: `src-tauri/src/drive/url_parser.rs`
- Create: `src-tauri/src/drive/oauth.rs`
- Create: `src-tauri/src/drive/client.rs`
- Modify: `src-tauri/src/lib.rs` (declare `pub mod drive;`)

**Interfaces:**
- Consumes: `storage::vault::{StoredTokens, protect_bytes, unprotect_bytes, save_tokens, load_tokens}` and `storage::db::Database`
- Produces:
  - `drive::url_parser::extract_folder_id(input: &str) -> Result<String, String>`
  - `drive::oauth::OAuthClientConfig { client_id, client_secret }`
  - `drive::oauth::parse_client_secret_json(json_str: &str) -> Result<OAuthClientConfig, String>`
  - `drive::oauth::generate_pkce_pair() -> (String, String)` (verifier, S256 challenge)
  - `drive::oauth::build_authorize_url(client_id: &str, redirect_uri: &str, challenge: &str, state: &str) -> String` (uses scope `https://www.googleapis.com/auth/drive email profile`, `access_type=offline`, `prompt=consent`)
  - `drive::oauth::run_loopback_sign_in(config: &OAuthClientConfig, open_browser: impl FnOnce(&str) -> Result<(), String>) -> Result<StoredTokens, String>`
  - `drive::oauth::ensure_valid_access_token(http: &reqwest::Client, config: &OAuthClientConfig, tokens_path: &Path) -> Result<String, String>`
  - `drive::client::ResolvedFolder { folder_id, name, web_view_link, is_shared_drive, can_add_children }`
  - `drive::client::escape_drive_query_literal(value: &str) -> String`
  - `drive::client::resolve_folder(http: &reqwest::Client, base_url: &str, access_token: &str, input_url: &str) -> Result<ResolvedFolder, String>`
  - `drive::client::find_duplicate_in_folder(http: &reqwest::Client, base_url: &str, access_token: &str, folder_id: &str, filename: &str, size_bytes: u64) -> Result<Option<String>, String>`

- [ ] **Step 1: Write failing tests in `url_parser.rs`, `oauth.rs`, and `client.rs`**
  - `test_extract_folder_id_variants` *(Review Focus #3)*: asserts parsing of `https://drive.google.com/drive/folders/1AbC_dEfGhIjKlMnOpQrStUvWx`, `https://drive.google.com/drive/u/1/folders/1AbC_dEfGhIjKlMnOpQrStUvWx?usp=drive_link`, `https://drive.google.com/open?id=1AbC_dEfGhIjKlMnOpQrStUvWx`, bare ID `1AbC_dEfGhIjKlMnOpQrStUvWx`, and rejects a Google Docs file URL or invalid string.
  - `test_parse_client_secret_json_installed_and_invalid`: parses standard Google Cloud `{"installed":{"client_id":...,"client_secret":...}}` and rejects `"web"` or missing fields with clear guidance.
  - `test_authorize_url_includes_full_drive_scope_and_pkce`: verifies `scope` contains `https://www.googleapis.com/auth/drive` and `code_challenge_method=S256`.
  - `test_escape_drive_query_literal_quotes_and_backslashes` *(Review Focus #1)*: asserts `Mom's 4K\Clip.mp4` becomes `Mom\'s 4K\\Clip.mp4`.
  - `test_resolve_folder_rejects_readonly_and_non_folder` *(Review Focus #3)*: runs a lightweight local Tokio `TcpListener` mock HTTP server returning `canAddChildren: false` -> asserts explicit Editor permission error; returns `mimeType: "image/jpeg"` -> asserts not-a-folder error; returns valid Shared Drive folder (`driveId` present) -> asserts `is_shared_drive == true`.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml drive::`
  - Expected: FAIL.

- [ ] **Step 3: Implement `url_parser.rs`, `oauth.rs`, and `client.rs`**
  - Loopback listener binds `127.0.0.1:0`, validates `state` parameter, serves a clean dark HTML confirmation page ("Signed in to CableDrive. You can close this tab."), and shuts down cleanly after 1 request or 5-minute timeout.
  - `resolve_folder` sends `GET {base_url}/drive/v3/files/{folderId}?fields=id,name,mimeType,capabilities(canAddChildren),webViewLink,driveId&supportsAllDrives=true`.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml drive::`
  - Expected: All tests PASS.

- [ ] **Step 5: Commit**
  - `git add src-tauri/src/drive src-tauri/src/lib.rs && git commit -m "feat: add Google Drive URL parser, PKCE OAuth, and folder resolver"`

---

### Task 4: Google Drive Resumable Chunked Upload Engine & Queue Scheduler

**Files:**
- Create: `src-tauri/src/drive/resumable.rs`
- Create: `src-tauri/src/transfer/mod.rs`
- Create: `src-tauri/src/transfer/manager.rs`
- Modify: `src-tauri/src/drive/mod.rs`
- Modify: `src-tauri/src/lib.rs` (declare `pub mod transfer;`)

**Interfaces:**
- Consumes: `drive::client`, `storage::db::Database`, `models::{TransferTask, TransferState, TransferProgressEvent}`
- Produces:
  - `drive::resumable::chunk_size_for(total_bytes: u64) -> usize` (`8 * 1024 * 1024` for `< 500 MiB`, `16 * 1024 * 1024` for `>= 500 MiB`, both multiples of `262,144`)
  - `drive::resumable::parse_range_next_offset(range_header: Option<&str>) -> Result<u64, String>` (returns `0` when header is `None`, returns `end + 1` for `bytes=0-<end>`)
  - `drive::resumable::ResumableUploader`:
    - `start_session(&self, access_token: &str, folder_id: &str, filename: &str, mime_type: &str, total_bytes: u64) -> Result<String, String>`
    - `query_offset(&self, access_token: &str, session_uri: &str, total_bytes: u64) -> Result<ResumeStatus, String>` (`ResumeStatus::{Offset(u64), Completed(String), Expired}`)
    - `upload_file_resumable(...) -> Result<String, TransferError>` (supports cooperative pause/cancel via `CancellationToken`/`AtomicBool`, retries `429`/`5xx`/socket errors with backoff `2,4,8,16,32s` up to 5 retries, recreates session on `404`/`410`, emits byte progress callback)
    - `upload_stream_resumable(...) -> Result<String, TransferError>` (for ADB low-disk fallback streaming aligned `8 MiB` chunks directly from `AsyncRead`)
  - `transfer::manager::TransferManager`:
    - `new(db, vault_path, emit_progress, emit_notify)`
    - `enqueue_batch(&self, items: Vec<MediaItem>, destination: &Destination, skip_duplicates: bool) -> Result<Vec<TransferTask>, String>`
    - `pause_task(&self, task_id: &str)` / `resume_task(&self, task_id: &str)` / `retry_task(&self, task_id: &str)` / `cancel_task(&self, task_id: &str)`
    - `pause_all(&self)` / `resume_all(&self)`
    - `active_count(&self) -> usize`

- [ ] **Step 1: Write failing tests in `resumable.rs` and `transfer/manager.rs`**
  - `test_chunk_size_alignment`: asserts `chunk_size_for(10_000_000) == 8_388_608`, `chunk_size_for(600_000_000) == 16_777_216`, both divisible by `262_144`.
  - `test_parse_range_next_offset_missing_header_returns_zero` *(Review Focus #2)*: asserts `parse_range_next_offset(None) == Ok(0)` and `parse_range_next_offset(Some("bytes=0-8388607")) == Ok(8_388_608)`.
  - `test_resumable_upload_recovers_after_midstream_503_and_resumes_offset`: runs local mock Drive server that drops chunk #2 with `503`, answers `bytes */N` with `308` + `Range: bytes=0-<chunk1_end>`, accepts chunk #2 on retry, and returns `200 {"id":"drive-123"}`; asserts final file bytes match source byte-for-byte.
  - `test_resumable_upload_recreates_session_on_410`: mock server returns `410` on stale `session_uri`, verifies uploader initiates fresh session and completes.
  - `test_mtp_low_disk_fails_fast_without_pulling` *(Review Focus #4)*: checks staging space guard with `TransportMode::Mtp` and insufficient free bytes returns explicit staging-space error before calling transport pull.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml resumable`
  - Expected: FAIL.

- [ ] **Step 3: Implement `drive/resumable.rs` and `transfer/manager.rs`**
  - `TransferManager` enforces a `Semaphore` sized to `max_concurrency` (default 2) for uploads and a `tokio::sync::Mutex<()>` for serialized USB pulls so USB bandwidth is never thrashed.
  - Checks free space via Windows `GetDiskFreeSpaceExW` on staging directory (`free >= total_bytes + 1 GiB`).
  - Cleans up `staged_path` immediately on `Completed` or `Cancelled`.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml drive::resumable transfer::`
  - Expected: All tests PASS.

- [ ] **Step 5: Commit**
  - `git add src-tauri/src/drive src-tauri/src/transfer src-tauri/src/lib.rs && git commit -m "feat: implement resumable chunked Drive uploader and queue manager"`

---

### Task 5: Android USB Transports (ADB Fast Mode + Windows WPD/MTP) & Device Manager

**Files:**
- Create: `src-tauri/src/device/mod.rs`
- Create: `src-tauri/src/device/transport.rs`
- Create: `src-tauri/src/device/adb.rs`
- Create: `src-tauri/src/device/wpd.rs`
- Create: `src-tauri/src/device/manager.rs`
- Modify: `src-tauri/src/lib.rs` (declare `pub mod device;`)

**Interfaces:**
- Consumes: `models::{DeviceInfo, DeviceConnectionState, MediaItem, MediaType, TransportMode}`
- Produces:
  - `device::adb::discover_adb_path(override_path: Option<&str>) -> Option<PathBuf>`
  - `device::adb::parse_adb_devices_output(stdout: &str) -> Vec<DeviceInfo>`
  - `device::adb::parse_mediastore_rows(stdout: &str, serial: &str, media_type: MediaType) -> Vec<MediaItem>`
  - `device::adb::shell_single_quote(path: &str) -> String`
  - `device::wpd::WpdClient` (dedicated COM STA thread with message channel for `list_devices`, `scan_media`, `extract_thumbnail`, `pull_to_file`)
  - `device::manager::DeviceManager`:
    - `deduplicate_devices(adb: Vec<DeviceInfo>, mtp: Vec<DeviceInfo>) -> Vec<DeviceInfo>` (ADB wins over MTP for the same physical device)
    - `start_polling(app_handle, manager)` (2s interval, emits `device-changed` only on state change)
    - `list_devices(&self) -> Vec<DeviceInfo>`
    - `scan_media(&self, device_id: &str, on_progress: impl Fn(usize, &str)) -> Result<Vec<MediaItem>, String>`
    - `pull_file(&self, device_id: &str, device_path: &str, dest_path: &Path) -> Result<(), String>`
    - `stream_adb_file(&self, serial: &str, device_path: &str) -> Result<tokio::process::Child, String>`

- [ ] **Step 1: Write failing tests in `adb.rs` and `manager.rs`**
  - `test_parse_adb_devices_connected_and_unauthorized`: parses `adb devices -l` with connected `model:Pixel_8`, `unauthorized`, and `offline` entries.
  - `test_parse_mediastore_rows_handles_spaces_unicode_sd_card_and_excludes_thumbnails` *(Review Focus #1)*: parses MediaStore output containing `/storage/9C33-6BBD/DCIM/Camera/Mom's 4K Clip 🎥.mp4` (asserting `duration_ms`, `width`, `height`, `album == "Camera"`) and excludes `/sdcard/DCIM/.thumbnails/123.jpg`.
  - `test_shell_single_quote_escapes_apostrophes` *(Review Focus #1)*: asserts `shell_single_quote("/sdcard/DCIM/Mom's video.mp4") == "'/sdcard/DCIM/Mom'\\''s video.mp4'"`.
  - `test_deduplicate_devices_prefers_adb_over_mtp` *(Review Focus #4)*: passes matching ADB device (`Pixel 8`, serial `ABC123`) and MTP device (`Pixel 8` / same serial or model when single device), asserts only the ADB entry is returned.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml device::`
  - Expected: FAIL.

- [ ] **Step 3: Implement `transport.rs`, `adb.rs`, `wpd.rs`, and `manager.rs`**
  - `adb.rs`: hides console windows on Windows via `CREATE_NO_WINDOW` (`0x08000000`) on `Command` / `tokio::process::Command` so no black terminal flashes ever appear!
  - `adb.rs`: MediaStore queries `content query --uri content://media/external/images/media --projection _data:_display_name:bucket_display_name:mime_type:_size:date_modified:datetaken:width:height` and `video/media` (adding `duration`), with `find` + `stat` fallback across `/sdcard/{DCIM,Pictures,Movies,Download}` and `/storage/*/{DCIM,Pictures,Movies,Download}`.
  - `wpd.rs`: initializes COM (`COINIT_APARTMENTTHREADED`) on one dedicated OS thread; enumerates devices via `IPortableDeviceManager`, traverses storage roots -> `DCIM`, `Pictures`, `Movies`, `Download`, reads properties (`WPD_OBJECT_NAME`, `WPD_OBJECT_ORIGINAL_FILE_NAME`, `WPD_OBJECT_SIZE`, `WPD_OBJECT_DATE_MODIFIED`), extracts `WPD_RESOURCE_THUMBNAIL`, and pulls files via `IPortableDeviceResources::GetStream`.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml device::`
  - Expected: All tests PASS.

- [ ] **Step 5: Commit**
  - `git add src-tauri/src/device src-tauri/src/lib.rs && git commit -m "feat: add ADB Fast Mode, Windows WPD MTP fallback, and device manager"`

---

### Task 6: Lazy Thumbnail Engine & Local Cache

**Files:**
- Create: `src-tauri/src/thumbs/mod.rs`
- Create: `src-tauri/src/thumbs/engine.rs`
- Modify: `src-tauri/src/lib.rs` (declare `pub mod thumbs;`)

**Interfaces:**
- Consumes: `device::manager::DeviceManager`, `models::MediaItem`
- Produces:
  - `thumbs::engine::ThumbnailEngine`:
    - `new(cache_dir: PathBuf, max_bytes: u64, ffmpeg_override: Option<String>) -> Self` (`max_bytes = 500 * 1024 * 1024`)
    - `cache_key(serial: &str, device_path: &str, modified_epoch: i64, size_bytes: u64) -> String` (SHA-256 hex)
    - `get_or_generate(&self, device_mgr: &DeviceManager, item: &MediaItem) -> Result<Option<PathBuf>, String>`
    - `evict_if_needed(&self) -> Result<usize, String>` (deletes oldest accessed `.jpg` files when total size > `max_bytes`)
    - `clear_cache(&self) -> Result<u64, String>` (returns bytes freed)

- [ ] **Step 1: Write failing tests in `thumbs/engine.rs`**
  - `test_cache_key_changes_when_mtime_or_size_changes`: asserts deterministic SHA-256 hex and distinct keys on modified size.
  - `test_evict_if_needed_removes_oldest_files`: creates 3 dummy `.jpg` files in a temp dir exceeding a small `max_bytes` cap, calls `evict_if_needed()`, asserts oldest file removed and total size `<= max_bytes`.
  - `test_missing_ffmpeg_returns_none_gracefully_for_video`: configures nonexistent FFmpeg path and verifies video thumbnail request returns `Ok(None)` without erroring.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml thumbs::`
  - Expected: FAIL.

- [ ] **Step 3: Implement `thumbs/engine.rs`**
  - MTP items: fetch `WPD_RESOURCE_THUMBNAIL` directly first; fallback to image pull + `image` crate resize (240px max edge, JPEG q75) for photos `< 15 MB`.
  - ADB photos: pull photo (or MediaStore thumbnail for RAW/large files) and resize with `image` crate (`240px` max edge, JPEG q75); `CREATE_NO_WINDOW` on `ffmpeg` if needed for HEIC.
  - ADB videos: query MediaStore video thumbnail first or extract frame via `ffmpeg -ss 00:00:01 -i <file> -frames:v 1 -vf scale=240:-1` when local/small, returning `Ok(None)` cleanly if pulling a multi-GB video solely for a thumbnail would stall browsing.
  - Deduplicate concurrent in-flight requests for the same `cache_key`.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml thumbs::`
  - Expected: All tests PASS.

- [ ] **Step 5: Commit**
  - `git add src-tauri/src/thumbs src-tauri/src/lib.rs && git commit -m "feat: add bounded LRU thumbnail cache and lazy thumbnail engine"`

---

### Task 7: Tauri IPC Commands, Single-Instance & System Tray Wiring

**Files:**
- Create: `src-tauri/src/commands.rs`
- Create: `src-tauri/src/tray.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/tauri.conf.json` (window title `CableDrive`, 1240x800 default, 960x640 min, asset/thumb protocol config)

**Interfaces:**
- Produces Tauri `invoke` commands:
  - `get_devices() -> Vec<DeviceInfo>`
  - `refresh_devices() -> Vec<DeviceInfo>`
  - `scan_device_media(device_id: String) -> Vec<MediaItem>` (emits `scan-progress` `{ scanned, folder }`)
  - `request_thumbnail(item: MediaItem) -> Option<String>` (returns `thumb://localhost/<key>.jpg` or asset URL)
  - `get_preview_file(item: MediaItem) -> String` (pulls photo into preview temp cache for Quick Preview modal)
  - `get_auth_status() -> AuthStatus`
  - `import_oauth_client_json(json_content: String) -> AuthStatus`
  - `save_oauth_client_manual(client_id: String, client_secret: String) -> AuthStatus`
  - `start_google_sign_in() -> AuthStatus`
  - `sign_out_google() -> AuthStatus`
  - `reset_oauth_config() -> AuthStatus`
  - `resolve_drive_folder(url: String) -> ResolvedFolder`
  - `list_destinations() -> Vec<Destination>`
  - `save_destination(folder_id: String, drive_name: String, custom_label: Option<String>, url: String, is_shared_drive: bool) -> Destination`
  - `delete_destination(id: String) -> ()`
  - `toggle_pin_destination(id: String, pinned: bool) -> ()`
  - `list_transfers() -> Vec<TransferTask>`
  - `enqueue_transfers(items: Vec<MediaItem>, destination_id: String, skip_duplicates: bool) -> Vec<TransferTask>`
  - `pause_transfer(task_id: String)` / `resume_transfer(task_id: String)` / `retry_transfer(task_id: String)` / `cancel_transfer(task_id: String)`
  - `pause_all_transfers()` / `resume_all_transfers()` / `clear_completed_transfers()`
  - `get_settings() -> AppSettings`
  - `save_settings(settings: AppSettings) -> AppSettings`
  - `get_staging_free_bytes() -> u64`
  - `clear_thumbnail_cache() -> u64`
  - `get_tool_status() -> ToolStatus { adb_found, adb_path, ffmpeg_found, ffmpeg_path }`

- [ ] **Step 1: Implement `src-tauri/src/tray.rs`**
  - Register Windows system tray icon with menu items: `Show CableDrive`, disabled status item (`Idle` / `Uploading X of Y`), `Pause All`, `Resume All`, `Quit CableDrive`.
  - Window `CloseRequested` handler: if `transfer_manager.active_count() > 0`, prevent close, hide main window, and show a Windows notification ("CableDrive is still uploading in the background"). If idle, allow exit.
  - Tray `Quit CableDrive`: calls `transfer_manager.pause_all().await`, then exits app cleanly.

- [ ] **Step 2: Implement `src-tauri/src/commands.rs` and wire `src-tauri/src/lib.rs`**
  - Register `tauri-plugin-single-instance` callback to unminimize/show/focus main window when relaunched.
  - Run `db.recover_interrupted_transfers()` at startup before spawning the device poller.
  - Register custom URI scheme protocol `thumb` serving cached JPEGs safely from `%LOCALAPPDATA%\CableDrive\thumbs` (validating hex-only filenames to prevent path traversal).

- [ ] **Step 3: Verify Rust compiles and all backend tests pass**
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml`
  - Run: `cargo check --manifest-path src-tauri/Cargo.toml`
  - Expected: 0 errors, all unit tests PASS.

- [ ] **Step 4: Commit**
  - `git add src-tauri && git commit -m "feat: wire Tauri IPC commands, thumb protocol, single instance, and system tray"`

---

### Task 8: Dark Media Studio UI — Top Bar, Left Rail, Virtualized Gallery & Quick Preview

**Files:**
- Create: `src/api/tauri.ts`
- Create: `src/utils/format.ts` (byte size, duration `MM:SS`, speed `MB/s`, ETA, date grouping)
- Create: `src/components/Icons.tsx` (purposeful minimalist geometric SVG icons for USB, Drive, Video, Photo, Folder, Pin, Pause, Play, Retry, Check, Alert, Settings)
- Create: `src/store/useAppStore.ts`
- Create: `src/components/TopBar.tsx`
- Create: `src/components/LeftRail.tsx`
- Create: `src/components/MediaGallery.tsx`
- Create: `src/components/QuickPreviewModal.tsx`
- Create: `src/components/__tests__/MediaGallery.test.tsx`

**Interfaces:**
- Consumes: Tauri IPC commands from Task 7 via `src/api/tauri.ts`
- Produces: Main workbench layout (Top Bar + Left Rail + Virtualized Gallery + Quick Preview Lightbox) with full state coverage.

- [ ] **Step 1: Write failing frontend tests in `src/components/__tests__/MediaGallery.test.tsx`**
  - `renders disconnected onboarding state when no device connected`: asserts USB connection instructions are shown and no fabricated numbers appear.
  - `renders unauthorized prompt with Retry Detection button`: asserts "Allow" USB debugging instruction and clicking Retry calls `onRefreshDevice`.
  - `groups media by date and toggles whole day selection`: renders 3 items across 2 dates, clicks "Select day" on Dec 17, asserts only Dec 17 items are selected.
  - `shows empty filter state with Reset Filters action`: searches `"nonexistent"`, asserts exact cause text and clicking "Reset Filters" restores items.

- [ ] **Step 2: Run test to verify failure**
  - Run: `npm test -- MediaGallery`
  - Expected: FAIL.

- [ ] **Step 3: Implement `api/tauri.ts`, `utils/format.ts`, `Icons.tsx`, `useAppStore.ts`, `TopBar.tsx`, `LeftRail.tsx`, `MediaGallery.tsx`, and `QuickPreviewModal.tsx`**
  - `MediaGallery`: uses `@tanstack/react-virtual` row virtualization over date-grouped responsive grid rows (`minmax(0, 1fr)`), fixed `aspect-square` tile containers (zero layout shift), lazy thumbnail loading via `IntersectionObserver`/virtual visible range, subtle video duration + tabular-mono size overlay on videos, keyboard arrow/Space navigation, and MTP fallback dismissible notice when `transport === "mtp"`.
  - `LeftRail`: Phone Media (`All Media`, `Videos`, `Photos`), `Albums` list sorted by count, and `Drive Targets` section with paste-URL input (auto-validates on paste or submit, shows resolved folder name + Save Bookmark + permission error inline) and saved bookmarks list (pin/unpin, select active, open in Drive, remove).
  - `QuickPreviewModal`: Escape-closable dialog displaying full photo preview (or video frame + video metadata card) and exact filename, phone path, resolution, size, and date taken.

- [ ] **Step 4: Run tests to verify pass**
  - Run: `npm test -- MediaGallery`
  - Expected: All 4 tests PASS.

- [ ] **Step 5: Commit**
  - `git add src && git commit -m "feat: build dark media studio top bar, left rail, virtualized gallery, and preview"`

---

### Task 9: OAuth 3-Step Setup Wizard, Settings, Action Dock & Transfer Queue Drawer

**Files:**
- Create: `src/components/OAuthSetupModal.tsx`
- Create: `src/components/SettingsModal.tsx`
- Create: `src/components/ActionDock.tsx`
- Create: `src/components/TransferQueueDrawer.tsx`
- Create: `src/components/__tests__/TransferWorkflow.test.tsx`
- Modify: `src/App.tsx` (assemble full 3-zone workbench, modals, keyboard shortcuts, and startup recovery banner)

**Interfaces:**
- Consumes: `useAppStore`, `src/api/tauri.ts`, `src/utils/format.ts`
- Produces: Complete end-to-end CableDrive application UI.

- [ ] **Step 1: Write failing tests in `src/components/__tests__/TransferWorkflow.test.tsx`**
  - `shows startup recovery banner when paused transfers exist on mount` *(Review Focus #5)*: passes 2 paused transfers, asserts "2 unfinished transfers ready to resume" banner and clicking "Resume All" invokes `onResumeAll`.
  - `opens OAuth setup wizard when clicking Upload while not signed in`: selects 1 item + active destination while `auth.signedIn === false`, clicks `Upload to Drive`, asserts OAuth 3-step setup modal opens.
  - `validates client_secret json import and surfaces clear error on invalid json`: drops invalid JSON in Step 3 of `OAuthSetupModal`, asserts visible error state without crashing.
  - `renders per-file progress speed ETA and Pause/Retry controls in TransferQueueDrawer`: renders uploading + failed items, verifies tabular speed/ETA formatting, Pause triggers `onPause`, Retry triggers `onRetry`.

- [ ] **Step 2: Run tests to verify failure**
  - Run: `npm test -- TransferWorkflow`
  - Expected: FAIL.

- [ ] **Step 3: Implement `OAuthSetupModal.tsx`, `SettingsModal.tsx`, `ActionDock.tsx`, `TransferQueueDrawer.tsx`, and complete `App.tsx`**
  - `OAuthSetupModal`: 3 clear steps (1. Enable Google Drive API with direct link to Google Cloud Console, 2. Create Desktop OAuth Client ID + add Gmail as Test User, 3. Drop/pick `client_secret.json` or paste Client ID + Client Secret), followed by one-click **Sign in with Google** button.
  - `ActionDock`: Sticky bottom bar displaying `<N> selected (<total size>)`, active Drive folder picker chip, `Skip duplicates` checkbox (default on), primary `Upload to Drive` button, and Queue drawer button showing live active count/percentage.
  - `TransferQueueDrawer`: Expandable bottom drawer showing aggregate progress bar + live `MB/s` + ETA, startup recovery banner if paused tasks exist on launch, per-file status badges (`Pulling via USB`, `Uploading`, `Paused`, `Verified in Drive`, `Skipped`, `Failed`), Pause/Resume/Retry/Cancel per item, Pause All / Resume All / Clear Completed, and **Open folder in Drive** external link.
  - `SettingsModal`: Shows detected `adb.exe` and `ffmpeg.exe` status + custom path inputs, staging directory picker with real free disk space readout, upload concurrency selector (1 / 2 / 3), Clear Thumbnail Cache button, and Sign Out / Reset Google OAuth Client controls.

- [ ] **Step 4: Run full verification suite (Frontend tests, TypeScript check, Production frontend build, Rust tests, and Tauri debug build)**
  - Run: `npm test`
  - Run: `npx tsc --noEmit`
  - Run: `npm run build`
  - Run: `cargo test --manifest-path src-tauri/Cargo.toml`
  - Run: `npx tauri build --debug --no-bundle` (verifies full Tauri Rust + WebView2 binary links cleanly on Windows)
  - Expected: Every command exits 0 with all unit and component tests passing.

- [ ] **Step 5: Commit**
  - `git add src src-tauri && git commit -m "feat: add OAuth setup guide, settings, action dock, and transfer queue drawer"`
