import { useEffect, useRef, useState } from "react";
import { getPreviewFile } from "../api/tauri";
import type { MediaItem } from "../types/cabledrive";
import {
  formatBytes,
  formatDateTime,
  formatDuration,
} from "../utils/format";
import { CloseIcon, PhotoIcon, VideoIcon } from "./Icons";

export interface QuickPreviewModalProps {
  item: MediaItem | null;
  thumbnailUrl?: string | null;
  selected: boolean;
  onToggleSelect: (id: string) => void;
  onClose: () => void;
}

export function QuickPreviewModal({
  item,
  thumbnailUrl,
  selected,
  onToggleSelect,
  onClose,
}: QuickPreviewModalProps) {
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const activeItemId = item?.id ?? null;

  useEffect(() => {
    if (!activeItemId) {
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
      previousFocusRef.current?.focus();
      previousFocusRef.current = null;
    };
  }, [activeItemId]);

  useEffect(() => {
    if (!item) {
      setPreviewUrl(null);
      setLoading(false);
      setError(null);
      return;
    }

    if (item.mediaType !== "photo") {
      setPreviewUrl(null);
      setLoading(false);
      setError(null);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);
    setPreviewUrl(null);

    void getPreviewFile(item)
      .then((url) => {
        if (!cancelled) {
          setPreviewUrl(url);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [item]);

  if (!item) {
    return null;
  }

  const displayImageUrl =
    item.mediaType === "photo" ? previewUrl || thumbnailUrl || null : thumbnailUrl || null;
  const resolutionLabel =
    item.width && item.height ? `${item.width} x ${item.height}` : null;
  const durationLabel =
    item.mediaType === "video" ? formatDuration(item.durationMs) : "";

  return (
    <div
      role="presentation"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-[#0D0F12]/85 p-6"
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="quick-preview-title"
        className="flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-lg border border-[#262B36] bg-[#14171D] md:flex-row"
      >
        {/* Visual Preview Surface */}
        <div className="relative flex min-h-[300px] flex-1 items-center justify-center bg-[#0D0F12] p-4">
          {displayImageUrl ? (
            <img
              src={displayImageUrl}
              alt={item.filename}
              className="max-h-[70vh] max-w-full rounded object-contain"
            />
          ) : (
            <div className="flex flex-col items-center justify-center gap-2 text-[#9AA3B2]">
              {item.mediaType === "video" ? (
                <VideoIcon className="h-10 w-10" />
              ) : (
                <PhotoIcon className="h-10 w-10" />
              )}
              <span className="text-xs">
                {item.mediaType === "video"
                  ? "Video thumbnail unavailable"
                  : "Preview image unavailable"}
              </span>
            </div>
          )}

          {loading && (
            <div
              role="status"
              className="absolute bottom-3 left-3 rounded border border-[#262B36] bg-[#14171D] px-2.5 py-1 text-xs text-[#F3F5F8]"
            >
              Loading full photo preview...
            </div>
          )}
        </div>

        {/* Metadata Sidebar */}
        <div className="flex w-full shrink-0 flex-col justify-between border-t border-[#262B36] bg-[#14171D] p-5 md:w-80 md:border-l md:border-t-0">
          <div className="min-w-0">
            <div className="flex items-start justify-between gap-2">
              <h2
                id="quick-preview-title"
                className="min-w-0 break-all text-sm font-semibold text-[#F3F5F8]"
              >
                {item.filename}
              </h2>
              <button
                ref={closeButtonRef}
                type="button"
                aria-label="Close preview"
                onClick={onClose}
                className="shrink-0 rounded border border-[#262B36] bg-[#1C2028] p-1.5 text-[#9AA3B2] transition-colors hover:border-[#3B82F6] hover:text-[#F3F5F8]"
              >
                <CloseIcon className="h-4 w-4" />
              </button>
            </div>

            {error && (
              <p
                role="alert"
                className="mt-3 rounded border border-[#F59E0B] bg-[#1C2028] p-2.5 text-xs leading-relaxed text-[#F3F5F8]"
              >
                {error}
              </p>
            )}

            {item.mediaType === "video" && (
              <p className="mt-3 rounded border border-[#262B36] bg-[#1C2028] p-2.5 text-xs leading-relaxed text-[#9AA3B2]">
                Video playback happens after upload in Google Drive or locally on
                your phone.
              </p>
            )}

            <dl className="mt-4 space-y-3 text-xs">
              <div>
                <dt className="text-[#9AA3B2]">Album</dt>
                <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                  {item.album || "Other"}
                </dd>
              </div>

              <div>
                <dt className="text-[#9AA3B2]">File size</dt>
                <dd className="tabular-nums mt-0.5 font-medium text-[#F3F5F8]">
                  {formatBytes(item.sizeBytes)}
                </dd>
              </div>

              {resolutionLabel && (
                <div>
                  <dt className="text-[#9AA3B2]">Resolution</dt>
                  <dd className="tabular-nums mt-0.5 font-medium text-[#F3F5F8]">
                    {resolutionLabel}
                  </dd>
                </div>
              )}

              {durationLabel && (
                <div>
                  <dt className="text-[#9AA3B2]">Duration</dt>
                  <dd className="tabular-nums mt-0.5 font-medium text-[#F3F5F8]">
                    {durationLabel}
                  </dd>
                </div>
              )}

              <div>
                <dt className="text-[#9AA3B2]">Captured</dt>
                <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                  {formatDateTime(item.modifiedEpoch)}
                </dd>
              </div>

              <div>
                <dt className="text-[#9AA3B2]">Phone path</dt>
                <dd className="mt-0.5 break-all text-[11px] text-[#9AA3B2]">
                  {item.devicePath}
                </dd>
              </div>
            </dl>
          </div>

          <div className="mt-5 flex items-center gap-2 border-t border-[#262B36] pt-4">
            <button
              type="button"
              onClick={() => onToggleSelect(item.id)}
              className={`flex-1 rounded-md px-3 py-2 text-xs font-medium transition-colors ${
                selected
                  ? "border border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                  : "bg-[#2563EB] text-[#F3F5F8] hover:bg-[#1D4ED8]"
              }`}
            >
              {selected ? "Selected for Upload" : "Select for Upload"}
            </button>
            <button
              type="button"
              onClick={onClose}
              className="rounded-md border border-[#262B36] bg-[#1C2028] px-3 py-2 text-xs font-medium text-[#F3F5F8] hover:border-[#3B82F6]"
            >
              Close
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
