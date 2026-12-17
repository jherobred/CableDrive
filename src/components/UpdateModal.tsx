import { useEffect, useRef } from "react";
import { openExternalUrl } from "../api/tauri";
import type { UpdateDownloadProgress, UpdateInfo } from "../types/cabledrive";
import { formatBytes } from "../utils/format";
import { AlertIcon, CloseIcon, ExternalLinkIcon, UpdateIcon } from "./Icons";

export interface UpdateModalProps {
  open: boolean;
  updateInfo: UpdateInfo | null;
  updateProgress: UpdateDownloadProgress | null;
  updateError: string | null;
  onClose: () => void;
  onDownloadAndInstall: () => void | Promise<void>;
}

function getProgressStatusLabel(status: string): string {
  if (status === "verifying") {
    return "Verifying installer checksum...";
  }
  if (status === "ready") {
    return "Launching installer...";
  }
  return "Downloading installer...";
}

export function UpdateModal({
  open,
  updateInfo,
  updateProgress,
  updateError,
  onClose,
  onDownloadAndInstall,
}: UpdateModalProps) {
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    if (!open) {
      return;
    }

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

  if (!open || !updateInfo) {
    return null;
  }

  const isDownloading = updateProgress !== null;
  const totalBytes = updateProgress?.totalBytes ?? null;
  const percent =
    updateProgress && totalBytes && totalBytes > 0
      ? Math.min(
          100,
          Math.round((updateProgress.downloadedBytes / totalBytes) * 100)
        )
      : null;

  const canInstall = Boolean(updateInfo.installerUrl) && !isDownloading;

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
        aria-labelledby="update-modal-title"
        className="flex max-h-[85vh] w-full max-w-lg flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--bg-surface)] text-[var(--text-primary)]"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-4">
          <div className="flex items-center gap-2.5">
            <UpdateIcon className="h-4 w-4 text-[var(--accent)]" />
            <h2
              id="update-modal-title"
              className="text-base font-semibold text-[var(--text-primary)]"
            >
              CableDrive Update Available
            </h2>
          </div>
          <button
            ref={closeButtonRef}
            type="button"
            aria-label="Close update dialog"
            onClick={onClose}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-1.5 text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
          >
            <CloseIcon className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto px-5 py-4">
          <div className="flex items-center justify-between rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3.5 py-2.5 text-xs">
            <span className="text-[var(--text-secondary)]">Version</span>
            <div className="flex items-center gap-2">
              <span className="tabular-nums font-medium text-[var(--text-secondary)]">
                v{updateInfo.currentVersion}
              </span>
              <span aria-hidden="true" className="text-[var(--text-secondary)]">
                -&gt;
              </span>
              <span className="tabular-nums font-semibold text-[var(--text-primary)]">
                v{updateInfo.latestVersion}
              </span>
            </div>
          </div>

          <section className="space-y-1.5">
            <h3 className="text-xs font-semibold text-[var(--text-primary)]">
              Release Notes
            </h3>
            <div className="max-h-52 overflow-y-auto whitespace-pre-wrap rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3 text-xs leading-relaxed text-[var(--text-secondary)]">
              {updateInfo.releaseNotes?.trim() ||
                "No release notes provided for this release."}
            </div>
          </section>

          {!updateInfo.installerUrl && (
            <div
              role="status"
              className="rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3 text-xs text-[var(--text-secondary)]"
            >
              No Windows installer asset is attached to this release. Use View
              on GitHub to download manually.
            </div>
          )}

          {updateProgress && (
            <section
              aria-label="Update download progress"
              className="space-y-2 rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3"
            >
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="font-medium text-[var(--text-primary)]">
                  {getProgressStatusLabel(updateProgress.status)}
                </span>
                <span className="tabular-nums text-[var(--text-secondary)]">
                  {formatBytes(updateProgress.downloadedBytes)}
                  {totalBytes !== null
                    ? ` / ${formatBytes(totalBytes)}`
                    : ""}
                  {percent !== null ? ` (${percent}%)` : ""}
                </span>
              </div>
              <div
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={percent ?? undefined}
                className="h-2 w-full overflow-hidden rounded-[var(--radius-sm)] border border-[var(--border-subtle)] bg-[var(--bg-canvas)]"
              >
                <div
                  className="h-full bg-[var(--accent)] transition-[width] duration-150"
                  style={{ width: `${percent ?? 15}%` }}
                />
              </div>
            </section>
          )}

          {updateError && (
            <div
              role="alert"
              className="flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--status-error)] bg-[var(--bg-elevated)] p-3 text-xs text-[var(--text-primary)]"
            >
              <AlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-error)]" />
              <p className="m-0 leading-relaxed">{updateError}</p>
            </div>
          )}
        </div>

        <div className="flex items-center justify-between gap-3 border-t border-[var(--border-subtle)] px-5 py-3.5">
          <button
            type="button"
            onClick={() => void openExternalUrl(updateInfo.releaseUrl)}
            className="inline-flex items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
          >
            <span>View on GitHub</span>
            <ExternalLinkIcon className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            disabled={!canInstall}
            onClick={() => void onDownloadAndInstall()}
            className="inline-flex items-center gap-1.5 rounded-[var(--radius-sm)] bg-[var(--accent)] px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-[var(--accent-hover)] disabled:opacity-50"
          >
            <UpdateIcon className="h-3.5 w-3.5" />
            <span>
              {isDownloading
                ? updateProgress.status === "verifying"
                  ? "Verifying..."
                  : "Downloading..."
                : "Download & Install"}
            </span>
          </button>
        </div>
      </div>
    </div>
  );
}
