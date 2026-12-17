import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  observeElementRect as defaultObserveElementRect,
  useVirtualizer,
  type Rect,
  type Virtualizer,
} from "@tanstack/react-virtual";
import { openExternalUrl } from "../api/tauri";
import type { TransferSpeedEntry } from "../store/useAppStore";
import type {
  Destination,
  TransferState,
  TransferTask,
} from "../types/cabledrive";
import {
  formatBytes,
  formatDateTime,
  formatEta,
  formatSpeed,
} from "../utils/format";
import {
  AlertIcon,
  ChevronDownIcon,
  ExternalLinkIcon,
  PauseIcon,
  PlayIcon,
  RetryIcon,
} from "./Icons";

export interface TransferQueueDrawerProps {
  open: boolean;
  transfers: TransferTask[];
  transferSpeeds: Record<string, TransferSpeedEntry>;
  activeDestination: Destination | null;
  onClose: () => void;
  onPause: (taskId: string) => void | Promise<unknown>;
  onResume: (taskId: string) => void | Promise<unknown>;
  onRetry: (taskId: string) => void | Promise<unknown>;
  onCancel: (taskId: string) => void | Promise<unknown>;
  onPauseAll: () => void | Promise<unknown>;
  onResumeAll: () => void | Promise<unknown>;
  onCancelAll?: () => void | Promise<unknown>;
  onRetryAllFailed?: () => void | Promise<unknown>;
  onClearFinished: () => void | Promise<unknown>;
  onClearCancelled?: () => void | Promise<unknown>;
}

type QueueStatusFilter = "all" | "active" | "paused" | "failed" | "done";
type BulkActionBusy =
  | null
  | "pausing"
  | "resuming"
  | "cancelling"
  | "retrying"
  | "clearing";

const STAGE_LABELS: Record<TransferState, string> = {
  queued: "Queued",
  staging: "Pulling via USB",
  uploading: "Uploading",
  paused: "Paused",
  verifying: "Verifying",
  completed: "Verified in Drive",
  skipped: "Skipped (already in Drive)",
  failed: "Failed",
  cancelled: "Cancelled",
};

function getStageColorClass(state: TransferState): string {
  switch (state) {
    case "completed":
      return "text-[var(--status-ok)]";
    case "failed":
      return "text-[var(--status-error)]";
    case "paused":
      return "text-[var(--status-warn)]";
    case "staging":
    case "uploading":
    case "verifying":
      return "text-[color-mix(in_srgb,var(--accent)_65%,var(--text-primary))]";
    default:
      return "text-[var(--text-secondary)]";
  }
}

function getProgressBarColor(state: TransferState): string {
  switch (state) {
    case "completed":
      return "bg-[var(--status-ok)]";
    case "failed":
      return "bg-[var(--status-error)]";
    case "paused":
      return "bg-[var(--status-warn)]";
    default:
      return "bg-[var(--accent)]";
  }
}

function isPausable(state: TransferState): boolean {
  return state === "queued" || state === "staging" || state === "uploading";
}

function isCancellable(state: TransferState): boolean {
  return (
    state === "queued" ||
    state === "staging" ||
    state === "uploading" ||
    state === "paused"
  );
}

function isBulkCancellable(state: TransferState): boolean {
  return isCancellable(state) || state === "failed";
}

function isFinished(state: TransferState): boolean {
  return state === "completed" || state === "skipped" || state === "cancelled";
}

function isActiveGroupState(state: TransferState): boolean {
  return (
    state === "queued" ||
    state === "staging" ||
    state === "uploading" ||
    state === "verifying"
  );
}

export function TransferQueueDrawer({
  open,
  transfers,
  transferSpeeds,
  activeDestination,
  onClose,
  onPause,
  onResume,
  onRetry,
  onCancel,
  onPauseAll,
  onResumeAll,
  onCancelAll,
  onRetryAllFailed,
  onClearFinished,
  onClearCancelled,
}: TransferQueueDrawerProps) {
  const [actionError, setActionError] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState<"queue" | "cancelled">("queue");
  const [queueFilter, setQueueFilter] = useState<QueueStatusFilter>("all");
  const [confirmCancelAll, setConfirmCancelAll] = useState(false);
  const [bulkBusy, setBulkBusy] = useState<BulkActionBusy>(null);

  const listScrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) {
      setActionError(null);
      setConfirmCancelAll(false);
      return;
    }
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (confirmCancelAll) {
          e.preventDefault();
          setConfirmCancelAll(false);
          return;
        }
        if (document.querySelector('[role="dialog"]')) {
          return;
        }
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [confirmCancelAll, open, onClose]);

  const queueTransfers = useMemo(
    () => transfers.filter((t) => t.state !== "cancelled"),
    [transfers]
  );
  const cancelledTransfers = useMemo(
    () => transfers.filter((t) => t.state === "cancelled"),
    [transfers]
  );

  const activeGroupCount = useMemo(
    () => queueTransfers.filter((t) => isActiveGroupState(t.state)).length,
    [queueTransfers]
  );
  const pausedCount = useMemo(
    () => queueTransfers.filter((t) => t.state === "paused").length,
    [queueTransfers]
  );
  const failedCount = useMemo(
    () => queueTransfers.filter((t) => t.state === "failed").length,
    [queueTransfers]
  );
  const doneCount = useMemo(
    () =>
      queueTransfers.filter(
        (t) => t.state === "completed" || t.state === "skipped"
      ).length,
    [queueTransfers]
  );

  const filteredQueueTransfers = useMemo(() => {
    switch (queueFilter) {
      case "active":
        return queueTransfers.filter((t) => isActiveGroupState(t.state));
      case "paused":
        return queueTransfers.filter((t) => t.state === "paused");
      case "failed":
        return queueTransfers.filter((t) => t.state === "failed");
      case "done":
        return queueTransfers.filter(
          (t) => t.state === "completed" || t.state === "skipped"
        );
      default:
        return queueTransfers;
    }
  }, [queueFilter, queueTransfers]);

  const activeList =
    activeTab === "cancelled" ? cancelledTransfers : filteredQueueTransfers;

  const observeElementRect = useCallback(
    (
      instance: Virtualizer<HTMLDivElement, HTMLDivElement>,
      cb: (rect: Rect) => void
    ) => {
      return defaultObserveElementRect(instance, (rect) => {
        if (rect.width === 0 && rect.height === 0) {
          cb({ width: 900, height: 260 });
        } else {
          cb(rect);
        }
      });
    },
    []
  );

  const rowVirtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: open ? activeList.length : 0,
    getScrollElement: () => listScrollRef.current,
    getItemKey: (index) => activeList[index]?.id ?? index,
    estimateSize: () => (activeTab === "cancelled" ? 50 : 88),
    initialRect: { width: 900, height: 260 },
    observeElementRect,
    measureElement: (el, _entry, instance) => {
      const height = el.getBoundingClientRect().height;
      if (height > 0) {
        return height;
      }
      const rawIndex = el.getAttribute("data-index");
      const parsedIndex = rawIndex ? Number(rawIndex) : 0;
      return instance.options.estimateSize(parsedIndex);
    },
    overscan: 6,
  });

  const bulkCancellableCount = useMemo(
    () => queueTransfers.filter((t) => isBulkCancellable(t.state)).length,
    [queueTransfers]
  );

  useEffect(() => {
    if (bulkCancellableCount === 0 && confirmCancelAll) {
      setConfirmCancelAll(false);
    }
  }, [bulkCancellableCount, confirmCancelAll]);

  if (!open) {
    return null;
  }

  async function runAction(
    fn: () => void | Promise<unknown>,
    busyKind: BulkActionBusy = null
  ) {
    setActionError(null);
    if (busyKind) {
      setBulkBusy(busyKind);
    }
    try {
      await fn();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      if (busyKind) {
        setBulkBusy(null);
      }
    }
  }

  const pausableCount = queueTransfers.filter((t) => isPausable(t.state)).length;
  const finishedCount = transfers.filter((t) => isFinished(t.state)).length;

  const activeTasks = queueTransfers.filter(
    (t) =>
      t.state === "staging" ||
      t.state === "uploading" ||
      t.state === "verifying"
  );
  const aggregateSpeedBps = activeTasks.reduce(
    (sum, t) => sum + (transferSpeeds[t.id]?.speedBps ?? 0),
    0
  );
  const remainingActiveBytes = activeTasks.reduce(
    (sum, t) => sum + Math.max(0, t.totalBytes - t.bytesUploaded),
    0
  );
  const aggregateEtaSeconds =
    aggregateSpeedBps > 0 && remainingActiveBytes > 0
      ? Math.ceil(remainingActiveBytes / aggregateSpeedBps)
      : null;

  const totalBytesSum = queueTransfers.reduce((sum, t) => sum + t.totalBytes, 0);
  const uploadedBytesSum = queueTransfers.reduce(
    (sum, t) =>
      sum +
      (t.state === "completed" || t.state === "skipped"
        ? t.totalBytes
        : Math.min(t.bytesUploaded, t.totalBytes)),
    0
  );
  const aggregatePercent =
    totalBytesSum > 0
      ? Math.min(100, Math.round((uploadedBytesSum / totalBytesSum) * 100))
      : 0;

  const driveFolderUrl =
    activeDestination?.url ||
    (queueTransfers[0]?.destinationFolderId
      ? `https://drive.google.com/drive/folders/${queueTransfers[0].destinationFolderId}`
      : transfers[0]?.destinationFolderId
        ? `https://drive.google.com/drive/folders/${transfers[0].destinationFolderId}`
        : null);

  return (
    <section
      aria-label="Transfer queue"
      className="flex max-h-[360px] shrink-0 flex-col border-t border-[var(--border-subtle)] bg-[var(--bg-surface)] text-[var(--text-primary)]"
    >
      {/* Startup Recovery Banner */}
      {pausedCount > 0 && (
        <div
          role="status"
          className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--status-warn)] bg-[var(--bg-elevated)] px-4 py-2 text-xs"
        >
          <div className="flex min-w-0 items-center gap-2 text-[var(--text-primary)]">
            <AlertIcon className="h-4 w-4 shrink-0 text-[var(--status-warn)]" />
            <span>
              {`${pausedCount} unfinished ${
                pausedCount === 1 ? "transfer" : "transfers"
              } ready to resume`}
            </span>
          </div>
          <button
            type="button"
            disabled={bulkBusy !== null}
            onClick={() => void runAction(onResumeAll, "resuming")}
            className="shrink-0 rounded bg-[var(--accent-hover)] px-3 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:opacity-50"
          >
            Resume All
          </button>
        </div>
      )}

      {/* Header Summary & Bulk Actions */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-4 py-2.5">
        <div className="flex min-w-0 flex-wrap items-center gap-3">
          <div
            role="tablist"
            aria-label="Transfer views"
            className="inline-flex items-center rounded border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5"
          >
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "queue"}
              onClick={() => setActiveTab("queue")}
              className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                activeTab === "queue"
                  ? "bg-[var(--bg-elevated)] text-[var(--text-primary)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              Queue
              {queueTransfers.length > 0 && (
                <span className="tabular-nums ml-1.5 text-[11px] text-[var(--text-secondary)]">
                  {queueTransfers.length}
                </span>
              )}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "cancelled"}
              onClick={() => setActiveTab("cancelled")}
              className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                activeTab === "cancelled"
                  ? "bg-[var(--bg-elevated)] text-[var(--text-primary)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              Cancelled Log
              {cancelledTransfers.length > 0 && (
                <span className="tabular-nums ml-1.5 text-[11px] text-[var(--text-secondary)]">
                  {cancelledTransfers.length}
                </span>
              )}
            </button>
          </div>

          {activeTab === "queue" && queueTransfers.length > 0 && (
            <div className="flex flex-wrap items-center gap-3 text-xs text-[var(--text-secondary)]">
              <span>
                <span className="tabular-nums font-medium text-[var(--text-primary)]">
                  {doneCount}/{queueTransfers.length}
                </span>{" "}
                files
              </span>
              {aggregateSpeedBps > 0 && (
                <span className="tabular-nums text-[var(--text-primary)]">
                  {formatSpeed(aggregateSpeedBps)}
                </span>
              )}
              {aggregateEtaSeconds !== null && (
                <span>
                  ETA{" "}
                  <span className="tabular-nums text-[var(--text-primary)]">
                    {formatEta(aggregateEtaSeconds)}
                  </span>
                </span>
              )}
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={pausableCount === 0 || bulkBusy !== null}
            onClick={() => {
              setConfirmCancelAll(false);
              void runAction(onPauseAll, "pausing");
            }}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
          >
            {bulkBusy === "pausing" ? "Pausing..." : "Pause All"}
          </button>

          <button
            type="button"
            disabled={pausedCount === 0 || bulkBusy !== null}
            onClick={() => {
              setConfirmCancelAll(false);
              void runAction(onResumeAll, "resuming");
            }}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
          >
            {bulkBusy === "resuming" ? "Resuming..." : "Resume All"}
          </button>

          {onRetryAllFailed && failedCount > 0 && (
            <button
              type="button"
              disabled={bulkBusy !== null}
              onClick={() => {
                setConfirmCancelAll(false);
                void runAction(onRetryAllFailed, "retrying");
              }}
              className="rounded border border-[var(--accent)] bg-[var(--accent-hover)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:opacity-50"
            >
              {bulkBusy === "retrying" ? (
                "Retrying..."
              ) : (
                <>
                  Retry Failed (<span className="tabular-nums">{failedCount}</span>)
                </>
              )}
            </button>
          )}

          {onCancelAll &&
            (confirmCancelAll ? (
              <div className="inline-flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={bulkBusy !== null}
                  onClick={() => {
                    setConfirmCancelAll(false);
                    void runAction(onCancelAll, "cancelling");
                  }}
                  className="rounded border border-[var(--status-error)] bg-[var(--status-error)] px-2.5 py-1 text-xs font-semibold text-white transition-opacity hover:opacity-90 disabled:opacity-50"
                >
                  {bulkBusy === "cancelling" ? (
                    "Cancelling..."
                  ) : (
                    <>
                      Confirm Cancel All (
                      <span className="tabular-nums">{bulkCancellableCount}</span>)
                    </>
                  )}
                </button>
                <button
                  type="button"
                  disabled={bulkBusy !== null}
                  onClick={() => setConfirmCancelAll(false)}
                  className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2 py-1 text-xs font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                >
                  Keep
                </button>
              </div>
            ) : (
              <button
                type="button"
                disabled={bulkCancellableCount === 0 || bulkBusy !== null}
                onClick={() => setConfirmCancelAll(true)}
                className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--status-error)] hover:text-[var(--status-error)] disabled:opacity-50"
              >
                {bulkBusy === "cancelling" ? "Cancelling..." : "Cancel All"}
              </button>
            ))}

          {activeTab === "cancelled" && onClearCancelled ? (
            <button
              type="button"
              disabled={cancelledTransfers.length === 0 || bulkBusy !== null}
              onClick={() => void runAction(onClearCancelled, "clearing")}
              className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-50"
            >
              Clear Cancelled
            </button>
          ) : (
            <button
              type="button"
              disabled={finishedCount === 0 || bulkBusy !== null}
              onClick={() => void runAction(onClearFinished, "clearing")}
              className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-50"
            >
              Clear Finished
            </button>
          )}

          {driveFolderUrl && (
            <button
              type="button"
              onClick={() => void openExternalUrl(driveFolderUrl)}
              className="inline-flex items-center gap-1 rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
            >
              <span>Open in Google Drive</span>
              <ExternalLinkIcon className="h-3 w-3 text-[var(--text-secondary)]" />
            </button>
          )}
          <button
            type="button"
            aria-label="Collapse transfer queue"
            onClick={onClose}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-1 text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
          >
            <ChevronDownIcon className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Queue Status Filter Strip (for quickly inspecting large batches) */}
      {activeTab === "queue" && queueTransfers.length > 0 && (
        <div
          role="group"
          aria-label="Filter queue by status"
          className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-4 py-1.5 text-[11px]"
        >
          {(
            [
              { id: "all", label: "All", count: queueTransfers.length },
              { id: "active", label: "Active", count: activeGroupCount },
              { id: "paused", label: "Paused", count: pausedCount },
              { id: "failed", label: "Failed", count: failedCount },
              { id: "done", label: "Done", count: doneCount },
            ] as const
          ).map((pill) => (
            <button
              key={pill.id}
              type="button"
              aria-pressed={queueFilter === pill.id}
              onClick={() => setQueueFilter(pill.id)}
              className={`inline-flex items-center gap-1.5 rounded px-2 py-0.5 font-medium transition-colors ${
                queueFilter === pill.id
                  ? "bg-[var(--accent-hover)] text-[var(--text-primary)]"
                  : "text-[var(--text-secondary)] hover:bg-[var(--bg-elevated)] hover:text-[var(--text-primary)]"
              }`}
            >
              <span>{pill.label}</span>
              <span className="tabular-nums opacity-85">{pill.count}</span>
            </button>
          ))}
        </div>
      )}

      {/* Aggregate progress bar */}
      {activeTab === "queue" && queueTransfers.length > 0 && (
        <div
          role="progressbar"
          aria-label="Overall transfer progress"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={aggregatePercent}
          className="h-1 w-full shrink-0 bg-[var(--border-subtle)]"
        >
          <div
            className="h-full bg-[var(--accent)] transition-[width]"
            style={{ width: `${aggregatePercent}%` }}
          />
        </div>
      )}

      {/* Virtualized Task List or Cancelled Log */}
      <div
        ref={listScrollRef}
        className="min-h-0 flex-1 overflow-y-auto px-4 py-2.5"
      >
        {actionError && (
          <div
            role="alert"
            className="mb-2 flex items-center gap-2 rounded-md border border-[var(--status-error)] bg-[var(--bg-elevated)] px-3 py-2 text-xs text-[var(--text-primary)]"
          >
            <AlertIcon className="h-3.5 w-3.5 shrink-0 text-[var(--status-error)]" />
            <span>{actionError}</span>
          </div>
        )}

        {activeTab === "cancelled" ? (
          cancelledTransfers.length === 0 ? (
            <p className="py-6 text-center text-xs text-[var(--text-secondary)]">
              No cancelled transfers.
            </p>
          ) : (
            <div
              role="list"
              aria-label="Cancelled transfers log"
              style={{
                height: `${rowVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                const task = cancelledTransfers[virtualRow.index];
                if (!task) {
                  return null;
                }
                return (
                  <div
                    key={task.id}
                    role="listitem"
                    data-index={virtualRow.index}
                    ref={rowVirtualizer.measureElement}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      transform: `translateY(${virtualRow.start}px)`,
                    }}
                    className="pb-1.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-baseline gap-2">
                          <span className="truncate font-medium text-[var(--text-primary)]">
                            {task.filename}
                          </span>
                          <span className="truncate text-[11px] text-[var(--text-secondary)]">
                            to {task.destinationName}
                          </span>
                          <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                            Cancelled
                          </span>
                        </div>
                      </div>
                      <div className="flex shrink-0 flex-wrap items-center gap-3 text-[11px] text-[var(--text-secondary)]">
                        <span>
                          <span className="tabular-nums text-[var(--text-primary)]">
                            {formatBytes(task.bytesUploaded)}
                          </span>{" "}
                          /{" "}
                          <span className="tabular-nums">
                            {formatBytes(task.totalBytes)}
                          </span>
                        </span>
                        <span>{formatDateTime(task.updatedAt)}</span>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )
        ) : queueTransfers.length === 0 ? (
          <p className="py-6 text-center text-xs text-[var(--text-secondary)]">
            No transfers yet. Select photos or videos above and click Upload to
            Drive.
          </p>
        ) : filteredQueueTransfers.length === 0 ? (
          <p className="py-6 text-center text-xs text-[var(--text-secondary)]">
            No transfers match this status filter.
          </p>
        ) : (
          <div
            role="list"
            aria-label="Queued and active transfers"
            style={{
              height: `${rowVirtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {rowVirtualizer.getVirtualItems().map((virtualRow) => {
              const task = filteredQueueTransfers[virtualRow.index];
              if (!task) {
                return null;
              }
              const percent =
                task.totalBytes > 0
                  ? Math.min(
                      100,
                      Math.round((task.bytesUploaded / task.totalBytes) * 100)
                    )
                  : task.state === "completed" || task.state === "skipped"
                    ? 100
                    : 0;
              const speedEntry = transferSpeeds[task.id];
              const showSpeed =
                task.state === "uploading" &&
                speedEntry &&
                speedEntry.speedBps > 0;
              const showEta =
                task.state === "uploading" &&
                speedEntry &&
                speedEntry.etaSeconds !== null &&
                speedEntry.etaSeconds >= 0;

              return (
                <div
                  key={task.id}
                  role="listitem"
                  data-index={virtualRow.index}
                  ref={rowVirtualizer.measureElement}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                  className="pb-2"
                >
                  <div className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-baseline gap-2">
                          <span className="truncate text-xs font-medium text-[var(--text-primary)]">
                            {task.filename}
                          </span>
                          <span className="truncate text-[11px] text-[var(--text-secondary)]">
                            to {task.destinationName}
                          </span>
                          <span
                            className={`text-[11px] font-medium ${getStageColorClass(
                              task.state
                            )}`}
                          >
                            {STAGE_LABELS[task.state]}
                          </span>
                          {task.deleteAfterUpload && (
                            <span
                              title="Removes file from phone after Google Drive verifies upload"
                              className="rounded border border-[var(--status-warn)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--status-warn)]"
                            >
                              Move
                            </span>
                          )}
                        </div>

                        <div className="mt-1.5 flex flex-wrap items-center gap-3 text-[11px] text-[var(--text-secondary)]">
                          <span>
                            <span className="tabular-nums text-[var(--text-primary)]">
                              {formatBytes(task.bytesUploaded)}
                            </span>{" "}
                            /{" "}
                            <span className="tabular-nums">
                              {formatBytes(task.totalBytes)}
                            </span>
                          </span>
                          <span className="tabular-nums">{percent}%</span>
                          {showSpeed && (
                            <span className="tabular-nums text-[var(--text-primary)]">
                              {formatSpeed(speedEntry.speedBps)}
                            </span>
                          )}
                          {showEta && (
                            <span className="tabular-nums">
                              {formatEta(speedEntry.etaSeconds)}
                            </span>
                          )}
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1.5">
                        {isPausable(task.state) && (
                          <button
                            type="button"
                            onClick={() => void runAction(() => onPause(task.id))}
                            className="inline-flex items-center gap-1 rounded border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                          >
                            <PauseIcon className="h-3 w-3" />
                            <span>Pause</span>
                          </button>
                        )}

                        {task.state === "paused" && (
                          <button
                            type="button"
                            onClick={() =>
                              void runAction(() => onResume(task.id))
                            }
                            className="inline-flex items-center gap-1 rounded border border-[var(--accent)] bg-[var(--accent-hover)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))]"
                          >
                            <PlayIcon className="h-3 w-3" />
                            <span>Resume</span>
                          </button>
                        )}

                        {task.state === "failed" && (
                          <button
                            type="button"
                            onClick={() =>
                              void runAction(() => onRetry(task.id))
                            }
                            className="inline-flex items-center gap-1 rounded border border-[var(--accent)] bg-[var(--accent-hover)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))]"
                          >
                            <RetryIcon className="h-3 w-3" />
                            <span>Retry</span>
                          </button>
                        )}

                        {isCancellable(task.state) && (
                          <button
                            type="button"
                            onClick={() =>
                              void runAction(() => onCancel(task.id))
                            }
                            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--status-error)] hover:text-[var(--status-error)]"
                          >
                            Cancel
                          </button>
                        )}

                        {(task.state === "completed" ||
                          task.state === "skipped") &&
                          task.driveFileId && (
                            <a
                              href={`https://drive.google.com/file/d/${task.driveFileId}/view`}
                              target="_blank"
                              rel="noopener noreferrer"
                              onClick={(e) => {
                                e.preventDefault();
                                void openExternalUrl(
                                  `https://drive.google.com/file/d/${task.driveFileId}/view`
                                );
                              }}
                              className="inline-flex items-center gap-1 rounded border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                            >
                              <span>Open</span>
                              <ExternalLinkIcon className="h-3 w-3 text-[var(--text-secondary)]" />
                            </a>
                          )}
                      </div>
                    </div>

                    <div className="mt-2 h-1.5 w-full overflow-hidden rounded bg-[var(--border-subtle)]">
                      <div
                        className={`h-full transition-[width] ${getProgressBarColor(
                          task.state
                        )}`}
                        style={{ width: `${percent}%` }}
                      />
                    </div>

                    {task.state === "failed" && task.errorMessage && (
                      <p
                        role="alert"
                        className="mt-1.5 text-xs text-[var(--status-error)]"
                      >
                        {task.errorMessage}
                      </p>
                    )}

                    {task.state === "completed" && task.errorMessage && (
                      <p
                        role="status"
                        className="mt-1.5 text-xs text-[var(--status-warn)]"
                      >
                        {task.errorMessage}
                      </p>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}
