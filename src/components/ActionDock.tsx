import type { AuthStatus, Destination, TransferTask } from "../types/cabledrive";
import { formatBytes } from "../utils/format";
import { ChevronDownIcon, ChevronUpIcon, UploadIcon } from "./Icons";

export interface ActionDockProps {
  selectedCount: number;
  selectedBytes: number;
  destinations: Destination[];
  activeDestinationId: string | null;
  skipDuplicates: boolean;
  authStatus: AuthStatus;
  transfers: TransferTask[];
  queueOpen: boolean;
  uploading?: boolean;
  onClearSelection: () => void;
  onSelectDestination: (id: string) => void;
  onToggleSkipDuplicates: (skip: boolean) => void;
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
  authStatus,
  transfers,
  queueOpen,
  uploading = false,
  onClearSelection,
  onSelectDestination,
  onToggleSkipDuplicates,
  onToggleQueue,
  onStartUpload,
  onRequireAuth,
}: ActionDockProps) {
  const queueTransfers = transfers.filter((task) => task.state !== "cancelled");
  const activeTransfersCount = queueTransfers.filter(isActiveTransfer).length;
  const hasSelection = selectedCount > 0;
  const hasDestination = Boolean(
    activeDestinationId &&
      destinations.some((dest) => dest.id === activeDestinationId)
  );
  const uploadDisabled = !hasSelection || !hasDestination || uploading;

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
    void onStartUpload();
  }

  return (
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
          <span className="text-[var(--text-secondary)]">No media selected</span>
        )}
      </div>

      {/* Center: Destination selector + duplicate handling */}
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
          <span>{uploading ? "Starting..." : "Upload to Drive"}</span>
        </button>
      </div>
    </footer>
  );
}
