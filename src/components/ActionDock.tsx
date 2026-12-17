import { useEffect, useState } from "react";
import type { AuthStatus, Destination, TransferTask } from "../types/cabledrive";
import { formatBytes } from "../utils/format";
import { AlertIcon, ChevronDownIcon, ChevronUpIcon, UploadIcon } from "./Icons";

export interface ActionDockProps {
  selectedCount: number;
  selectedBytes: number;
  destinations: Destination[];
  activeDestinationId: string | null;
  skipDuplicates: boolean;
  deleteAfterUpload?: boolean;
  activeView?: "phone" | "drive";
  authStatus: AuthStatus;
  transfers: TransferTask[];
  queueOpen: boolean;
  uploading?: boolean;
  onClearSelection: () => void;
  onSelectDestination: (id: string) => void;
  onToggleSkipDuplicates: (skip: boolean) => void;
  onToggleDeleteAfterUpload?: (deleteAfterUpload: boolean) => void;
  onToggleQueue: () => void;
  onStartUpload: () => void | Promise<unknown>;
  onRequireAuth: () => void;
}

function isActiveTransfer(task: TransferTask): boolean {
  return (
    task.state === "queued" ||
    task.state === "staging" ||
    task.state === "uploading" ||
    task.state === "verifying"
  );
}

export function ActionDock({
  selectedCount,
  selectedBytes,
  destinations,
  activeDestinationId,
  skipDuplicates,
  deleteAfterUpload = false,
  activeView = "phone",
  authStatus,
  transfers,
  queueOpen,
  uploading = false,
  onClearSelection,
  onSelectDestination,
  onToggleSkipDuplicates,
  onToggleDeleteAfterUpload,
  onToggleQueue,
  onStartUpload,
  onRequireAuth,
}: ActionDockProps) {
  const [confirmMoveOpen, setConfirmMoveOpen] = useState(false);

  const queueTransfers = transfers.filter((task) => task.state !== "cancelled");
  const activeTransfersCount = queueTransfers.filter(isActiveTransfer).length;
  const hasSelection = selectedCount > 0;
  const activeDestination =
    destinations.find((dest) => dest.id === activeDestinationId) ?? null;
  const hasDestination = Boolean(activeDestination);
  const uploadDisabled = !hasSelection || !hasDestination || uploading;

  useEffect(() => {
    if (!confirmMoveOpen) {
      return;
    }
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setConfirmMoveOpen(false);
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [confirmMoveOpen]);

  useEffect(() => {
    if (!hasSelection || !deleteAfterUpload) {
      setConfirmMoveOpen(false);
    }
  }, [deleteAfterUpload, hasSelection]);

  let disabledReason: string | undefined;
  if (!hasSelection && !hasDestination) {
    disabledReason = "Select media items and a Google Drive folder first.";
  } else if (!hasSelection) {
    disabledReason = "Select one or more photos or videos to upload.";
  } else if (!hasDestination) {
    disabledReason = "Select or paste a Google Drive folder first.";
  }

  function handleUploadClick() {
    if (uploadDisabled) {
      return;
    }
    if (!authStatus.signedIn) {
      onRequireAuth();
      return;
    }
    if (deleteAfterUpload) {
      setConfirmMoveOpen(true);
      return;
    }
    void onStartUpload();
  }

  function handleConfirmMoveUpload() {
    setConfirmMoveOpen(false);
    void onStartUpload();
  }

  const destinationDisplayName = activeDestination
    ? activeDestination.customLabel || activeDestination.driveName
    : "Google Drive";

  return (
    <>
    <footer
      aria-label="Upload action bar"
      className="flex min-h-[64px] shrink-0 flex-wrap items-center justify-between gap-4 border-t border-[var(--border-subtle)] bg-[var(--bg-surface)] px-4 py-2"
    >
      {/* Left: Selection readout */}
      <div className="flex items-center gap-2.5 text-xs">
        {hasSelection ? (
          <>
            <span className="text-[var(--text-primary)]">
              <span className="tabular-nums font-semibold">{selectedCount}</span>{" "}
              selected (
              <span className="tabular-nums font-medium">
                {formatBytes(selectedBytes)}
              </span>
              )
            </span>
            <button
              type="button"
              onClick={onClearSelection}
              className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              Clear
            </button>
          </>
        ) : (
          <span className="text-[var(--text-secondary)]">
            {activeView === "drive"
              ? "Browsing Google Drive folder"
              : "No media selected"}
          </span>
        )}
      </div>

      {/* Center: Destination selector + duplicate & move handling */}
      <div className="flex flex-wrap items-center gap-3 text-xs">
        {destinations.length > 0 ? (
          <div className="flex items-center gap-2">
            <label
              htmlFor="action-dock-destination"
              className="text-[var(--text-secondary)]"
            >
              Drive folder
            </label>
            <select
              id="action-dock-destination"
              value={activeDestinationId ?? ""}
              onChange={(e) => onSelectDestination(e.target.value)}
              className="h-9 max-w-[220px] rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-0 text-xs font-medium leading-normal text-[var(--text-primary)]"
            >
              {!activeDestinationId && (
                <option value="">Select a folder...</option>
              )}
              {destinations.map((dest) => (
                <option key={dest.id} value={dest.id}>
                  {dest.customLabel || dest.driveName}
                </option>
              ))}
            </select>
          </div>
        ) : (
          <span className="text-[var(--text-secondary)]">
            Select or paste a Drive folder in the left rail
          </span>
        )}

        <label
          htmlFor="action-dock-skip-duplicates"
          className="flex items-center gap-2 text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
        >
          <input
            id="action-dock-skip-duplicates"
            type="checkbox"
            checked={skipDuplicates}
            onChange={(e) => onToggleSkipDuplicates(e.target.checked)}
            className="h-3.5 w-3.5 rounded border-[var(--border-subtle)] accent-[var(--accent-hover)]"
          />
          <span>Skip duplicates</span>
        </label>

        {onToggleDeleteAfterUpload && (
          <label
            htmlFor="action-dock-delete-after-upload"
            title="Remove each file from your phone only after Google Drive confirms the upload and exact file size"
            className={`flex items-center gap-2 rounded-md border px-2 py-1 transition-colors ${
              deleteAfterUpload
                ? "border-[var(--status-warn)] bg-[var(--bg-elevated)] font-medium text-[var(--status-warn)]"
                : "border-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            }`}
          >
            <input
              id="action-dock-delete-after-upload"
              type="checkbox"
              checked={deleteAfterUpload}
              onChange={(e) => onToggleDeleteAfterUpload(e.target.checked)}
              className="h-3.5 w-3.5 rounded border-[var(--border-subtle)] accent-[var(--status-warn)]"
            />
            <span>Remove from phone after upload</span>
          </label>
        )}
      </div>

      {/* Right: Queue toggle & primary Upload button */}
      <div className="flex items-center gap-2.5">
        {disabledReason && (
          <span className="hidden text-[11px] text-[var(--text-secondary)] lg:inline">
            {!hasSelection ? "Select media" : "Select Drive folder"}
          </span>
        )}

        <button
          type="button"
          aria-expanded={queueOpen}
          onClick={onToggleQueue}
          className="inline-flex h-9 items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
        >
          <span>
            {activeTransfersCount > 0 ? (
              <>
                Queue (
                <span className="tabular-nums">{activeTransfersCount}</span>{" "}
                active)
              </>
            ) : queueTransfers.length > 0 ? (
              <>
                Queue (
                <span className="tabular-nums">{queueTransfers.length}</span>)
              </>
            ) : (
              "Queue"
            )}
          </span>
          {queueOpen ? (
            <ChevronDownIcon className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
          ) : (
            <ChevronUpIcon className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
          )}
        </button>

        <button
          type="button"
          disabled={uploadDisabled}
          title={disabledReason}
          onClick={handleUploadClick}
          className="inline-flex h-9 items-center gap-2 rounded-md border border-[var(--accent)] bg-[var(--accent-hover)] px-4 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:border-[var(--border-subtle)] disabled:bg-[var(--bg-elevated)] disabled:text-[var(--text-secondary)]"
        >
          <UploadIcon className="h-3.5 w-3.5" />
          <span>
            {uploading
              ? "Starting..."
              : deleteAfterUpload
                ? "Upload & Remove"
                : "Upload to Drive"}
          </span>
        </button>
      </div>
    </footer>

    {confirmMoveOpen && (
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="confirm-move-dialog-title"
        className="fixed inset-0 z-50 flex items-center justify-center bg-[#0D0F12]/80 p-4"
        onClick={(e) => {
          if (e.target === e.currentTarget) {
            setConfirmMoveOpen(false);
          }
        }}
      >
        <div className="w-full max-w-md rounded-lg border border-[var(--status-warn)] bg-[var(--bg-surface)] p-5 text-[var(--text-primary)]">
          <div className="flex items-start gap-3">
            <div className="mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--status-warn)] bg-[var(--bg-elevated)] text-[var(--status-warn)]">
              <AlertIcon className="h-4 w-4" />
            </div>
            <div className="min-w-0 flex-1">
              <h2
                id="confirm-move-dialog-title"
                className="text-sm font-semibold text-[var(--text-primary)]"
              >
                Remove files from phone after upload?
              </h2>
              <p className="mt-2 text-xs leading-relaxed text-[var(--text-secondary)]">
                <span className="tabular-nums font-semibold text-[var(--text-primary)]">
                  {selectedCount}
                </span>{" "}
                {selectedCount === 1 ? "file" : "files"} (
                <span className="tabular-nums font-medium text-[var(--text-primary)]">
                  {formatBytes(selectedBytes)}
                </span>
                ) will be uploaded to{" "}
                <span className="font-medium text-[var(--text-primary)]">
                  {destinationDisplayName}
                </span>{" "}
                and deleted from your phone only after Google Drive confirms the
                upload and exact file size.
              </p>
            </div>
          </div>

          <div className="mt-5 flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={() => setConfirmMoveOpen(false)}
              className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={handleConfirmMoveUpload}
              className="rounded-md bg-[var(--accent-hover)] px-3.5 py-1.5 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))]"
            >
              Upload & Remove
            </button>
          </div>
        </div>
      </div>
    )}
    </>
  );
}
