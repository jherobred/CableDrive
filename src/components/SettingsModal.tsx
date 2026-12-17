import { useEffect, useRef, useState, type FormEvent } from "react";
import { open as openNativeDialog } from "@tauri-apps/plugin-dialog";
import { isTauriRuntime } from "../api/tauri";
import type {
  AppSettings,
  AuthStatus,
  ToolStatus,
  UpdateInfo,
} from "../types/cabledrive";
import { formatBytes } from "../utils/format";
import { AlertIcon, CloseIcon } from "./Icons";

export interface SettingsModalProps {
  open: boolean;
  settings: AppSettings;
  toolStatus: ToolStatus;
  stagingFreeBytes: number;
  authStatus: AuthStatus;
  currentVersion?: string;
  updateInfo?: UpdateInfo | null;
  checkingUpdate?: boolean;
  updatingUpdate?: boolean;
  updateCheckError?: string | null;
  onCheckForUpdate?: () => Promise<UpdateInfo | null | void>;
  onUpdateNow?: () => void | Promise<void>;
  onClose: () => void;
  onSaveSettings: (settings: AppSettings) => Promise<AppSettings | void>;
  onClearThumbnailCache: () => Promise<number>;
  onOpenOAuth: () => void;
}

export function SettingsModal({
  open,
  settings,
  toolStatus,
  stagingFreeBytes,
  authStatus,
  currentVersion = "0.1.0",
  updateInfo = null,
  checkingUpdate = false,
  updatingUpdate = false,
  updateCheckError = null,
  onCheckForUpdate,
  onUpdateNow,
  onClose,
  onSaveSettings,
  onClearThumbnailCache,
  onOpenOAuth,
}: SettingsModalProps) {
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [savedNotice, setSavedNotice] = useState(false);
  const [clearingCache, setClearingCache] = useState(false);
  const [clearedBytes, setClearedBytes] = useState<number | null>(null);
  const [checkedUpdateOnce, setCheckedUpdateOnce] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const dialogRef = useRef<HTMLDivElement | null>(null);
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const latestSettingsRef = useRef(settings);
  latestSettingsRef.current = settings;

  useEffect(() => {
    if (!open) {
      return;
    }

    setDraft(latestSettingsRef.current);
    setSaving(false);
    setSavedNotice(false);
    setClearingCache(false);
    setClearedBytes(null);
    setCheckedUpdateOnce(false);
    setErrorMessage(null);

    previousFocusRef.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    closeButtonRef.current?.focus();

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onCloseRef.current();
        return;
      }
      if (e.key === "Tab" && dialogRef.current) {
        const focusable = Array.from(
          dialogRef.current.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])'
          )
        );
        if (focusable.length === 0) {
          return;
        }
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      if (!document.querySelector('[role="dialog"]')) {
        previousFocusRef.current?.focus();
      }
      previousFocusRef.current = null;
    };
  }, [open]);

  if (!open) {
    return null;
  }

  async function browseExecutable(field: "adbPath" | "ffmpegPath", label: string) {
    setErrorMessage(null);
    if (!isTauriRuntime()) {
      setErrorMessage(
        `File picker is available in the desktop window. Enter the ${label} path directly.`
      );
      return;
    }
    try {
      const selected = await openNativeDialog({
        title: `Select ${label}`,
        multiple: false,
        directory: false,
        filters: [{ name: "Executable", extensions: ["exe"] }],
      });
      if (typeof selected === "string" && selected.trim()) {
        setDraft((prev) => ({ ...prev, [field]: selected.trim() }));
        setSavedNotice(false);
      }
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }

  async function browseStagingDir() {
    setErrorMessage(null);
    if (!isTauriRuntime()) {
      setErrorMessage(
        "Folder picker is available in the desktop window. Enter a folder path directly."
      );
      return;
    }
    try {
      const selected = await openNativeDialog({
        title: "Select Staging Folder",
        multiple: false,
        directory: true,
      });
      if (typeof selected === "string" && selected.trim()) {
        setDraft((prev) => ({ ...prev, stagingDir: selected.trim() }));
        setSavedNotice(false);
      }
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleSave(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    setSaving(true);
    setSavedNotice(false);
    setErrorMessage(null);
    try {
      const normalized: AppSettings = {
        adbPath: draft.adbPath?.trim() ? draft.adbPath.trim() : null,
        ffmpegPath: draft.ffmpegPath?.trim() ? draft.ffmpegPath.trim() : null,
        stagingDir: draft.stagingDir?.trim() ? draft.stagingDir.trim() : null,
        maxConcurrency: draft.maxConcurrency,
        skipDuplicates: draft.skipDuplicates,
      };
      const saved = await onSaveSettings(normalized);
      if (saved) {
        setDraft(saved);
      } else {
        setDraft(normalized);
      }
      setSavedNotice(true);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleClearCache() {
    setClearingCache(true);
    setErrorMessage(null);
    try {
      const freed = await onClearThumbnailCache();
      setClearedBytes(freed);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setClearingCache(false);
    }
  }

  const resolvedVersion = updateInfo?.currentVersion || currentVersion;

  async function handleCheckForUpdate() {
    if (!onCheckForUpdate) {
      return;
    }
    setCheckedUpdateOnce(true);
    await onCheckForUpdate();
  }

  return (
    <div
      role="presentation"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--bg-canvas)]/85 p-6"
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-modal-title"
        className="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface)] text-[var(--text-primary)]"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-4">
          <h2
            id="settings-modal-title"
            className="text-base font-semibold text-[var(--text-primary)]"
          >
            CableDrive Settings
          </h2>
          <button
            ref={closeButtonRef}
            type="button"
            aria-label="Close settings"
            onClick={onClose}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-1.5 text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
          >
            <CloseIcon className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={handleSave} className="flex min-h-0 flex-1 flex-col">
          <div className="flex-1 space-y-5 overflow-y-auto px-5 py-4">
            {errorMessage && (
              <div
                role="alert"
                className="flex items-start gap-2.5 rounded-md border border-[var(--status-error)] bg-[var(--bg-elevated)] p-3 text-xs text-[var(--text-primary)]"
              >
                <AlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-error)]" />
                <p className="m-0 leading-relaxed">{errorMessage}</p>
              </div>
            )}

            {/* Detected Tools */}
            <section className="space-y-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
              <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                Detected Tools
              </h3>

              <div className="space-y-1.5">
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <label
                    htmlFor="settings-adb-path"
                    className="font-medium text-[var(--text-primary)]"
                  >
                    adb.exe override path
                  </label>
                  <span
                    className={`rounded border px-1.5 py-0.5 text-[11px] font-medium ${
                      toolStatus.adbFound
                        ? "border-[var(--status-ok)] text-[var(--status-ok)]"
                        : "border-[var(--status-warn)] text-[var(--status-warn)]"
                    }`}
                  >
                    {toolStatus.adbFound ? "Found" : "Not found"}
                  </span>
                </div>
                {toolStatus.adbPath && (
                  <p className="m-0 break-all text-[11px] text-[var(--text-secondary)]">
                    {toolStatus.adbPath}
                  </p>
                )}
                <div className="flex items-center gap-2">
                  <input
                    id="settings-adb-path"
                    type="text"
                    value={draft.adbPath ?? ""}
                    onChange={(e) => {
                      setDraft((prev) => ({
                        ...prev,
                        adbPath: e.target.value || null,
                      }));
                      setSavedNotice(false);
                    }}
                    placeholder="Auto-detect adb.exe"
                    className="min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-secondary)]"
                  />
                  <button
                    type="button"
                    onClick={() => void browseExecutable("adbPath", "adb.exe")}
                    className="shrink-0 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                  >
                    Browse
                  </button>
                </div>
              </div>

              <div className="space-y-1.5 border-t border-[var(--border-subtle)] pt-3">
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <label
                    htmlFor="settings-ffmpeg-path"
                    className="font-medium text-[var(--text-primary)]"
                  >
                    ffmpeg.exe override path
                  </label>
                  <span
                    className={`rounded border px-1.5 py-0.5 text-[11px] font-medium ${
                      toolStatus.ffmpegFound
                        ? "border-[var(--status-ok)] text-[var(--status-ok)]"
                        : "border-[var(--status-warn)] text-[var(--status-warn)]"
                    }`}
                  >
                    {toolStatus.ffmpegFound ? "Found" : "Not found"}
                  </span>
                </div>
                {toolStatus.ffmpegPath && (
                  <p className="m-0 break-all text-[11px] text-[var(--text-secondary)]">
                    {toolStatus.ffmpegPath}
                  </p>
                )}
                <div className="flex items-center gap-2">
                  <input
                    id="settings-ffmpeg-path"
                    type="text"
                    value={draft.ffmpegPath ?? ""}
                    onChange={(e) => {
                      setDraft((prev) => ({
                        ...prev,
                        ffmpegPath: e.target.value || null,
                      }));
                      setSavedNotice(false);
                    }}
                    placeholder="Auto-detect ffmpeg.exe"
                    className="min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-secondary)]"
                  />
                  <button
                    type="button"
                    onClick={() =>
                      void browseExecutable("ffmpegPath", "ffmpeg.exe")
                    }
                    className="shrink-0 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                  >
                    Browse
                  </button>
                </div>
              </div>
            </section>

            {/* Staging Folder */}
            <section className="space-y-2 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <label
                  htmlFor="settings-staging-dir"
                  className="font-semibold text-[var(--text-primary)]"
                >
                  Staging Folder
                </label>
                <span className="text-[var(--text-secondary)]">
                  <span className="tabular-nums font-medium text-[var(--text-primary)]">
                    {formatBytes(stagingFreeBytes)}
                  </span>{" "}
                  free
                </span>
              </div>
              <div className="flex items-center gap-2">
                <input
                  id="settings-staging-dir"
                  type="text"
                  value={draft.stagingDir ?? ""}
                  onChange={(e) => {
                    setDraft((prev) => ({
                      ...prev,
                      stagingDir: e.target.value || null,
                    }));
                    setSavedNotice(false);
                  }}
                  placeholder="%LOCALAPPDATA%\CableDrive\staging"
                  className="min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-secondary)]"
                />
                <button
                  type="button"
                  onClick={() => void browseStagingDir()}
                  className="shrink-0 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                >
                  Browse Folder
                </button>
              </div>
              <p className="m-0 text-[11px] text-[var(--text-secondary)]">
                Temporary cache for phone pulls before upload. Defaults to %LOCALAPPDATA%\CableDrive\staging.
              </p>
            </section>

            {/* Upload Concurrency & Duplicate Handling */}
            <section className="space-y-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
              <div>
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  Upload Concurrency
                </div>
                <div
                  role="group"
                  aria-label="Upload concurrency"
                  className="mt-2 inline-flex rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5"
                >
                  {([1, 2, 3] as const).map((count) => {
                    const active = draft.maxConcurrency === count;
                    return (
                      <button
                        key={count}
                        type="button"
                        aria-pressed={active}
                        aria-label={`${count} concurrent ${
                          count === 1 ? "upload" : "uploads"
                        }`}
                        onClick={() => {
                          setDraft((prev) => ({
                            ...prev,
                            maxConcurrency: count,
                          }));
                          setSavedNotice(false);
                        }}
                        className={`rounded px-3.5 py-1 text-xs font-medium transition-colors ${
                          active
                            ? "bg-[var(--accent-hover)] text-[var(--text-primary)]"
                            : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                        }`}
                      >
                        <span className="tabular-nums">{count}</span>
                      </button>
                    );
                  })}
                </div>
                <p className="mt-1.5 text-[11px] text-[var(--text-secondary)]">
                  <span className="tabular-nums">2</span> is recommended for large{" "}
                  <span className="tabular-nums">4</span>K videos.
                </p>
              </div>

              <div className="border-t border-[var(--border-subtle)] pt-3">
                <label
                  htmlFor="settings-skip-duplicates"
                  className="flex items-center gap-2.5 text-xs text-[var(--text-primary)]"
                >
                  <input
                    id="settings-skip-duplicates"
                    type="checkbox"
                    checked={draft.skipDuplicates}
                    onChange={(e) => {
                      setDraft((prev) => ({
                        ...prev,
                        skipDuplicates: e.target.checked,
                      }));
                      setSavedNotice(false);
                    }}
                    className="h-4 w-4 rounded border-[var(--border-subtle)] accent-[var(--accent-hover)]"
                  />
                  <span>
                    Skip files already in target Drive folder (exact name and size)
                  </span>
                </label>
              </div>
            </section>

            {/* Cache & Account */}
            <section className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
              <div>
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  Cache &amp; Account
                </div>
                <p className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                  {authStatus.signedIn
                    ? `Signed in as ${authStatus.email || authStatus.name || "Google Drive user"}`
                    : "Not signed in to Google Drive"}
                </p>
                {clearedBytes !== null && (
                  <p role="status" className="mt-1 text-xs text-[var(--status-ok)]">
                    Freed{" "}
                    <span className="tabular-nums font-medium">
                      {formatBytes(clearedBytes)}
                    </span>{" "}
                    from thumbnail cache.
                  </p>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={clearingCache}
                  onClick={() => void handleClearCache()}
                  className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
                >
                  {clearingCache ? "Clearing..." : "Clear Thumbnail Cache"}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenOAuth();
                  }}
                  className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                >
                  Manage Google Sign-in
                </button>
              </div>
            </section>

            {/* App Version */}
            <section className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
              <div className="space-y-0.5">
                <div className="flex items-center gap-2 text-xs">
                  <span className="font-semibold text-[var(--text-primary)]">
                    App Version
                  </span>
                  <span className="tabular-nums font-medium text-[var(--text-secondary)]">
                    v{resolvedVersion}
                  </span>
                </div>
                {checkingUpdate ? (
                  <p className="m-0 text-[11px] text-[var(--text-secondary)]">
                    Checking for updates...
                  </p>
                ) : updateCheckError ? (
                  <p role="alert" className="m-0 text-[11px] text-[var(--status-error)]">
                    {updateCheckError}
                  </p>
                ) : updateInfo?.updateAvailable ? (
                  <p className="m-0 text-[11px] font-medium text-[var(--accent)]">
                    Update{" "}
                    <span className="tabular-nums">
                      v{updateInfo.latestVersion}
                    </span>{" "}
                    available
                  </p>
                ) : (checkedUpdateOnce || updateInfo !== null) ? (
                  <p role="status" className="m-0 text-[11px] text-[var(--status-ok)]">
                    Up to date
                  </p>
                ) : null}
              </div>

              <div className="flex items-center gap-2">
                {updateInfo?.updateAvailable && (
                  <button
                    type="button"
                    disabled={updatingUpdate}
                    onClick={() => {
                      onClose();
                      void onUpdateNow?.();
                    }}
                    className="rounded-md bg-[var(--accent)] px-3 py-1.5 text-xs font-semibold text-white transition-colors hover:bg-[var(--accent-hover)] disabled:opacity-50"
                  >
                    {updatingUpdate ? "Updating..." : "Update Now"}
                  </button>
                )}

                <button
                  type="button"
                  disabled={checkingUpdate || !onCheckForUpdate}
                  onClick={() => void handleCheckForUpdate()}
                  className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
                >
                  {checkingUpdate ? "Checking..." : "Check for Updates"}
                </button>
              </div>
            </section>
          </div>

          <div className="flex items-center justify-between gap-3 border-t border-[var(--border-subtle)] px-5 py-3.5">
            <div className="min-w-0 text-xs">
              {savedNotice && (
                <span role="status" className="text-[var(--status-ok)]">
                  Settings saved.
                </span>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onClose}
                className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3.5 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
              >
                Close
              </button>
              <button
                type="submit"
                disabled={saving}
                className="rounded-md bg-[var(--accent-hover)] px-4 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:opacity-50"
              >
                {saving ? "Saving..." : "Save Settings"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}
