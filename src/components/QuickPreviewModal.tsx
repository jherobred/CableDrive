import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  getDrivePreviewFile,
  getPreviewFile,
  openExternalUrl,
  transcodeDrivePreviewVideo,
  transcodePreviewVideo,
} from "../api/tauri";
import type { DriveMediaItem, MediaItem } from "../types/cabledrive";
import {
  formatBytes,
  formatDateTime,
  formatDuration,
  getMediaFormatLabel,
} from "../utils/format";
import {
  AlertIcon,
  CheckIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CloseIcon,
  ExternalLinkIcon,
  InfoIcon,
  PhotoIcon,
  RotateRightIcon,
  VideoIcon,
  ZoomInIcon,
  ZoomOutIcon,
} from "./Icons";

export type PreviewableMediaItem = MediaItem | DriveMediaItem;

function isDriveMediaItem(
  item: PreviewableMediaItem
): item is DriveMediaItem {
  return "folderId" in item;
}

export interface QuickPreviewModalProps<
  T extends PreviewableMediaItem = MediaItem,
> {
  item: T | null;
  items?: T[];
  thumbnailUrl?: string | null;
  selected?: boolean;
  destinationName?: string | null;
  onToggleSelect?: (id: string) => void;
  onSelectItem?: (item: T) => void;
  onRefreshThumbnail?: (item: T) => void;
  onClose: () => void;
}

const MIN_ZOOM = 1;
const MAX_ZOOM = 8;
const ZOOM_STEP = 1.25;
const WHEEL_ZOOM_STEP = 1.15;
const DOUBLE_CLICK_ZOOM = 2.5;
const DRAG_CLOSE_THRESHOLD_PX = 6;

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    target.isContentEditable
  );
}

export function QuickPreviewModal<
  T extends PreviewableMediaItem = MediaItem,
>({
  item,
  items,
  thumbnailUrl,
  selected = false,
  destinationName = null,
  onToggleSelect,
  onSelectItem,
  onRefreshThumbnail,
  onClose,
}: QuickPreviewModalProps<T>) {
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [transcodedUrl, setTranscodedUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [videoPlaybackError, setVideoPlaybackError] = useState(false);
  const [transcoding, setTranscoding] = useState(false);
  const [transcodeError, setTranscodeError] = useState<string | null>(null);
  const [infoOpen, setInfoOpen] = useState(true);
  const [zoom, setZoom] = useState(MIN_ZOOM);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [rotation, setRotation] = useState(0);
  const [isPanning, setIsPanning] = useState(false);
  const [naturalDims, setNaturalDims] = useState<{
    itemId: string;
    width: number;
    height: number;
  } | null>(null);

  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const pointerDownPosRef = useRef<{ x: number; y: number } | null>(null);
  const panCleanupRef = useRef<(() => void) | null>(null);

  const activeItemId = item?.id ?? null;
  const isOpen = activeItemId !== null;

  const itemList = items ?? [];
  const currentIndex = item
    ? itemList.findIndex((entry) => entry.id === item.id)
    : -1;
  const prevItem =
    onSelectItem && currentIndex > 0 ? itemList[currentIndex - 1] : null;
  const nextItem =
    onSelectItem && currentIndex >= 0 && currentIndex < itemList.length - 1
      ? itemList[currentIndex + 1]
      : null;

  const activeItemIdRef = useRef(activeItemId);
  activeItemIdRef.current = activeItemId;
  const activeMediaTypeRef = useRef(item?.mediaType ?? null);
  activeMediaTypeRef.current = item?.mediaType ?? null;
  const prevItemRef = useRef(prevItem);
  prevItemRef.current = prevItem;
  const nextItemRef = useRef(nextItem);
  nextItemRef.current = nextItem;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const onSelectItemRef = useRef(onSelectItem);
  onSelectItemRef.current = onSelectItem;
  const onRefreshThumbnailRef = useRef(onRefreshThumbnail);
  onRefreshThumbnailRef.current = onRefreshThumbnail;

  const resetTransform = useCallback(() => {
    setZoom(MIN_ZOOM);
    setPan({ x: 0, y: 0 });
    setRotation(0);
    setIsPanning(false);
  }, []);

  const stepZoom = useCallback((factor: number) => {
    setZoom((prev) => {
      const next = Math.min(
        MAX_ZOOM,
        Math.max(MIN_ZOOM, Number((prev * factor).toFixed(3)))
      );
      if (next <= 1.001) {
        setPan({ x: 0, y: 0 });
        return MIN_ZOOM;
      }
      return next;
    });
  }, []);

  const stopPanTracking = useCallback(() => {
    panCleanupRef.current?.();
    panCleanupRef.current = null;
    setIsPanning(false);
  }, []);

  // Stable open/close lifecycle so parent re-renders or prev/next stepping never steal focus.
  useEffect(() => {
    if (!isOpen) {
      setInfoOpen(true);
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
        return;
      }

      if (isEditableElement(e.target)) {
        return;
      }

      if (e.key === "ArrowLeft") {
        if (prevItemRef.current && onSelectItemRef.current) {
          e.preventDefault();
          onSelectItemRef.current(prevItemRef.current);
        }
        return;
      }

      if (e.key === "ArrowRight") {
        if (nextItemRef.current && onSelectItemRef.current) {
          e.preventDefault();
          onSelectItemRef.current(nextItemRef.current);
        }
        return;
      }

      if (e.ctrlKey || e.metaKey || e.altKey) {
        return;
      }

      const lowerKey = e.key.toLowerCase();
      if (lowerKey === "i") {
        e.preventDefault();
        setInfoOpen((prev) => !prev);
        return;
      }

      if (activeMediaTypeRef.current !== "photo") {
        return;
      }

      if (lowerKey === "r") {
        e.preventDefault();
        setRotation((prev) => prev + 90);
        return;
      }

      if (e.key === "0") {
        e.preventDefault();
        setZoom(MIN_ZOOM);
        setPan({ x: 0, y: 0 });
        setRotation(0);
        return;
      }

      if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        stepZoom(ZOOM_STEP);
        return;
      }

      if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        stepZoom(1 / ZOOM_STEP);
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      stopPanTracking();
      previousFocusRef.current?.focus();
      previousFocusRef.current = null;
    };
  }, [isOpen, stepZoom, stopPanTracking]);

  // Recover focus inside dialog if the active nav button unmounts at start/end boundaries.
  useEffect(() => {
    if (!isOpen || !dialogRef.current) {
      return;
    }
    if (!dialogRef.current.contains(document.activeElement)) {
      closeButtonRef.current?.focus();
    }
  }, [isOpen, activeItemId]);

  const itemSourceKey = item
    ? isDriveMediaItem(item)
      ? `drive:${item.folderId}:${item.id}`
      : `phone:${item.deviceSerial}:${item.devicePath}`
    : null;
  const itemModifiedEpoch = item?.modifiedEpoch ?? null;
  const itemSizeBytes = item?.sizeBytes ?? null;
  const itemMediaType = item?.mediaType ?? null;
  const latestItemRef = useRef(item);
  latestItemRef.current = item;

  useEffect(() => {
    const targetItem = latestItemRef.current;
    stopPanTracking();

    if (!targetItem) {
      setPreviewUrl(null);
      setTranscodedUrl(null);
      setLoading(false);
      setError(null);
      setVideoPlaybackError(false);
      setTranscoding(false);
      setTranscodeError(null);
      resetTransform();
      return;
    }

    let cancelled = false;
    setPreviewUrl(null);
    setTranscodedUrl(null);
    setLoading(true);
    setError(null);
    setVideoPlaybackError(false);
    setTranscoding(false);
    setTranscodeError(null);
    resetTransform();

    const fetchPreview = isDriveMediaItem(targetItem)
      ? getDrivePreviewFile(targetItem)
      : getPreviewFile(targetItem);

    void fetchPreview
      .then((url) => {
        if (cancelled) {
          return;
        }
        setPreviewUrl(url);
        if (targetItem.mediaType === "video") {
          onRefreshThumbnailRef.current?.(targetItem);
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
  }, [
    activeItemId,
    itemSourceKey,
    itemModifiedEpoch,
    itemSizeBytes,
    itemMediaType,
    resetTransform,
    stopPanTracking,
  ]);

  useEffect(() => {
    const stageEl = stageRef.current;
    if (!isOpen || itemMediaType !== "photo" || !stageEl) {
      return;
    }

    const handleWheel = (e: WheelEvent) => {
      e.preventDefault();
      stepZoom(e.deltaY < 0 ? WHEEL_ZOOM_STEP : 1 / WHEEL_ZOOM_STEP);
    };

    stageEl.addEventListener("wheel", handleWheel, { passive: false });
    return () => {
      stageEl.removeEventListener("wheel", handleWheel);
    };
  }, [isOpen, itemMediaType, stepZoom]);

  const handleImagePointerDown = (e: ReactPointerEvent<HTMLImageElement>) => {
    if (zoom <= MIN_ZOOM || e.button !== 0) {
      return;
    }
    e.preventDefault();
    stopPanTracking();

    const startX = e.clientX;
    const startY = e.clientY;
    const originX = pan.x;
    const originY = pan.y;
    setIsPanning(true);

    const handleMove = (moveEvent: PointerEvent) => {
      setPan({
        x: originX + moveEvent.clientX - startX,
        y: originY + moveEvent.clientY - startY,
      });
    };

    const handleUp = () => {
      stopPanTracking();
    };

    window.addEventListener("pointermove", handleMove);
    window.addEventListener("pointerup", handleUp);
    window.addEventListener("pointercancel", handleUp);
    panCleanupRef.current = () => {
      window.removeEventListener("pointermove", handleMove);
      window.removeEventListener("pointerup", handleUp);
      window.removeEventListener("pointercancel", handleUp);
    };
  };

  const handleStagePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    pointerDownPosRef.current = { x: e.clientX, y: e.clientY };
  };

  const handleStageClick = (e: ReactMouseEvent<HTMLDivElement>) => {
    const start = pointerDownPosRef.current;
    pointerDownPosRef.current = null;
    if (
      start &&
      Math.hypot(e.clientX - start.x, e.clientY - start.y) >
        DRAG_CLOSE_THRESHOLD_PX
    ) {
      return;
    }
    if (e.target === e.currentTarget) {
      onClose();
    }
  };

  const handlePhotoDoubleClick = (e: ReactMouseEvent<HTMLImageElement>) => {
    e.stopPropagation();
    if (zoom > MIN_ZOOM) {
      setZoom(MIN_ZOOM);
      setPan({ x: 0, y: 0 });
    } else {
      setZoom(DOUBLE_CLICK_ZOOM);
      setPan({ x: 0, y: 0 });
    }
  };

  const handleTranscodeVideo = async () => {
    if (!item || item.mediaType !== "video" || transcoding) {
      return;
    }
    const targetId = item.id;
    setTranscoding(true);
    setTranscodeError(null);
    try {
      const convertedUrl = isDriveMediaItem(item)
        ? await transcodeDrivePreviewVideo(item)
        : await transcodePreviewVideo(item);
      if (activeItemIdRef.current !== targetId) {
        return;
      }
      setTranscodedUrl(convertedUrl);
      setVideoPlaybackError(false);
      setError(null);
    } catch (err) {
      if (activeItemIdRef.current === targetId) {
        setTranscodeError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      if (activeItemIdRef.current === targetId) {
        setTranscoding(false);
      }
    }
  };

  if (!item) {
    return null;
  }

  const driveItem: DriveMediaItem | null = isDriveMediaItem(item) ? item : null;
  const phoneItem: MediaItem | null = isDriveMediaItem(item)
    ? null
    : (item as MediaItem);
  const isVideo = item.mediaType === "video";
  const displayWidth =
    naturalDims && naturalDims.itemId === item.id && naturalDims.width > 0
      ? naturalDims.width
      : item.width;
  const displayHeight =
    naturalDims && naturalDims.itemId === item.id && naturalDims.height > 0
      ? naturalDims.height
      : item.height;
  const resolutionLabel =
    displayWidth && displayHeight ? `${displayWidth} x ${displayHeight}` : null;
  const durationLabel = isVideo ? formatDuration(item.durationMs) : "";
  const formatLabel = getMediaFormatLabel(item);
  const displayImageUrl = !isVideo
    ? previewUrl || thumbnailUrl || null
    : thumbnailUrl || null;
  const videoSrc = isVideo ? transcodedUrl || previewUrl || null : null;
  const zoomPercent = Math.round(zoom * 100);

  return (
    <div
      ref={dialogRef}
      role="dialog"
      aria-modal="true"
      aria-labelledby="quick-preview-title"
      className="fixed inset-0 z-50 flex flex-col bg-[#0D0F12]/95"
    >
      {/* Top Bar */}
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-[#262B36] bg-[#14171D] px-4 py-2.5">
        <div className="flex min-w-0 flex-1 items-center gap-3">
          <button
            ref={closeButtonRef}
            type="button"
            aria-label="Close preview"
            title="Close (Esc)"
            onClick={onClose}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[#262B36] bg-[#1C2028] text-[#9AA3B2] transition-colors hover:border-[#3B82F6] hover:text-[#F3F5F8]"
          >
            <CloseIcon className="h-4 w-4" />
          </button>

          <div className="min-w-0 flex-1">
            <h2
              id="quick-preview-title"
              className="truncate text-sm font-semibold text-[#F3F5F8]"
            >
              {item.filename}
            </h2>
            <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-[#9AA3B2]">
              {resolutionLabel && (
                <span className="tabular-nums">{resolutionLabel}</span>
              )}
              <span className="tabular-nums">
                {formatBytes(item.sizeBytes)}
              </span>
              {durationLabel && (
                <span className="tabular-nums">{durationLabel}</span>
              )}
              <span>{formatDateTime(item.modifiedEpoch)}</span>
              <span>
                {phoneItem
                  ? phoneItem.album || "Other"
                  : destinationName || "Google Drive"}
              </span>
            </div>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          {!isVideo && (
            <div className="flex items-center gap-1 rounded-md border border-[#262B36] bg-[#0D0F12] p-0.5">
              <button
                type="button"
                aria-label="Zoom out"
                title="Zoom out (-)"
                disabled={zoom <= MIN_ZOOM}
                onClick={() => stepZoom(1 / ZOOM_STEP)}
                className="inline-flex h-7 w-7 items-center justify-center rounded text-[#F3F5F8] transition-colors hover:bg-[#1C2028] disabled:opacity-40"
              >
                <ZoomOutIcon className="h-4 w-4" />
              </button>
              <button
                type="button"
                aria-label="Reset zoom and rotation"
                title="Reset view (0)"
                onClick={resetTransform}
                className="inline-flex h-7 min-w-[48px] items-center justify-center rounded px-2 text-xs font-medium text-[#F3F5F8] transition-colors hover:bg-[#1C2028]"
              >
                <span className="tabular-nums">{zoomPercent}%</span>
              </button>
              <button
                type="button"
                aria-label="Zoom in"
                title="Zoom in (+)"
                disabled={zoom >= MAX_ZOOM}
                onClick={() => stepZoom(ZOOM_STEP)}
                className="inline-flex h-7 w-7 items-center justify-center rounded text-[#F3F5F8] transition-colors hover:bg-[#1C2028] disabled:opacity-40"
              >
                <ZoomInIcon className="h-4 w-4" />
              </button>
              <button
                type="button"
                aria-label="Rotate 90 degrees"
                title="Rotate 90 degrees (R)"
                onClick={() => setRotation((prev) => prev + 90)}
                className="inline-flex h-7 w-7 items-center justify-center rounded text-[#F3F5F8] transition-colors hover:bg-[#1C2028]"
              >
                <RotateRightIcon className="h-4 w-4" />
              </button>
            </div>
          )}

          {phoneItem && onToggleSelect && (
            <button
              type="button"
              aria-pressed={selected}
              onClick={() => onToggleSelect(item.id)}
              className={`inline-flex h-8 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition-colors ${
                selected
                  ? "border border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                  : "border border-[#3B82F6] bg-[#2563EB] text-[#F3F5F8] hover:bg-[#1D4ED8]"
              }`}
            >
              {selected && <CheckIcon className="h-3.5 w-3.5 text-[#3B82F6]" />}
              <span>
                {selected ? "Selected for Upload" : "Select for Upload"}
              </span>
            </button>
          )}

          {driveItem?.webViewLink && (
            <button
              type="button"
              onClick={() => void openExternalUrl(driveItem.webViewLink!)}
              className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[#262B36] bg-[#1C2028] px-3 text-xs font-medium text-[#F3F5F8] transition-colors hover:border-[#3B82F6]"
            >
              <span>Open in Drive</span>
              <ExternalLinkIcon className="h-3.5 w-3.5 text-[#9AA3B2]" />
            </button>
          )}

          <button
            type="button"
            aria-label="Info"
            aria-pressed={infoOpen}
            title="Info (I)"
            onClick={() => setInfoOpen((prev) => !prev)}
            className={`inline-flex h-8 items-center gap-1.5 rounded-md border px-2.5 text-xs font-medium transition-colors ${
              infoOpen
                ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                : "border-[#262B36] bg-[#1C2028] text-[#9AA3B2] hover:border-[#3B82F6] hover:text-[#F3F5F8]"
            }`}
          >
            <InfoIcon className="h-4 w-4" />
            <span>Info</span>
          </button>
        </div>
      </header>

      {/* Main Workspace: Cinema Stage + Collapsible Info Drawer */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <div
          ref={stageRef}
          data-testid="preview-stage"
          onPointerDown={handleStagePointerDown}
          onClick={handleStageClick}
          className="relative flex min-w-0 flex-1 items-center justify-center overflow-hidden p-6"
        >
          {isVideo ? (
            videoPlaybackError ? (
              <div
                onClick={(e) => e.stopPropagation()}
                className="flex max-w-md flex-col items-center gap-3 rounded-lg border border-[#262B36] bg-[#14171D] p-6 text-center"
              >
                <AlertIcon className="h-8 w-8 text-[#F59E0B]" />
                <p className="text-sm font-medium text-[#F3F5F8]">
                  This video codec could not play directly in WebView2.
                </p>
                {transcodeError && (
                  <p role="alert" className="text-xs text-[#F59E0B]">
                    {transcodeError}
                  </p>
                )}
                <button
                  type="button"
                  disabled={transcoding}
                  onClick={() => void handleTranscodeVideo()}
                  className="inline-flex h-9 items-center justify-center rounded-md bg-[#2563EB] px-4 text-xs font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8] disabled:opacity-60"
                >
                  {transcoding
                    ? "Converting video with FFmpeg..."
                    : "Convert for Playback (H.264)"}
                </button>
              </div>
            ) : videoSrc ? (
              <video
                key={videoSrc}
                src={videoSrc}
                controls
                autoPlay
                loop
                playsInline
                poster={thumbnailUrl || undefined}
                onLoadedMetadata={(e) => {
                  const vw = e.currentTarget.videoWidth;
                  const vh = e.currentTarget.videoHeight;
                  if (vw > 0 && vh > 0) {
                    setNaturalDims({ itemId: item.id, width: vw, height: vh });
                  }
                }}
                onError={() => {
                  setVideoPlaybackError(true);
                }}
                className="max-h-full max-w-full rounded object-contain"
              />
            ) : displayImageUrl ? (
              <img
                src={displayImageUrl}
                alt={item.filename}
                draggable={false}
                className="pointer-events-none max-h-full max-w-full select-none rounded object-contain opacity-85"
              />
            ) : (
              <div className="pointer-events-none flex flex-col items-center justify-center gap-2 text-[#9AA3B2]">
                <VideoIcon className="h-10 w-10" />
                <span className="text-xs">
                  {loading
                    ? "Preparing video preview..."
                    : "Video preview unavailable"}
                </span>
              </div>
            )
          ) : displayImageUrl ? (
            <img
              ref={imgRef}
              src={displayImageUrl}
              alt={item.filename}
              draggable={false}
              onLoad={(e) => {
                const nw = e.currentTarget.naturalWidth;
                const nh = e.currentTarget.naturalHeight;
                if (nw > 0 && nh > 0) {
                  setNaturalDims({ itemId: item.id, width: nw, height: nh });
                }
              }}
              onPointerDown={handleImagePointerDown}
              onDoubleClick={handlePhotoDoubleClick}
              style={{
                transform: `translate(${pan.x}px, ${pan.y}px) rotate(${rotation}deg) scale(${zoom})`,
              }}
              className={`max-h-full max-w-full select-none rounded object-contain ${
                zoom > MIN_ZOOM
                  ? isPanning
                    ? "cursor-grabbing"
                    : "cursor-grab"
                  : "cursor-zoom-in"
              }`}
            />
          ) : (
            <div className="pointer-events-none flex flex-col items-center justify-center gap-2 text-[#9AA3B2]">
              <PhotoIcon className="h-10 w-10" />
              <span className="text-xs">Preview image unavailable</span>
            </div>
          )}

          {prevItem && onSelectItem && (
            <button
              type="button"
              aria-label="Previous item"
              title="Previous (ArrowLeft)"
              onClick={(e) => {
                e.stopPropagation();
                onSelectItem(prevItem);
              }}
              className="absolute left-4 top-1/2 z-20 inline-flex h-11 w-11 -translate-y-1/2 items-center justify-center rounded-full border border-[#262B36] bg-[#14171D]/90 text-[#F3F5F8] transition-colors hover:border-[#3B82F6] hover:bg-[#1C2028]"
            >
              <ChevronLeftIcon className="h-5 w-5" />
            </button>
          )}

          {nextItem && onSelectItem && (
            <button
              type="button"
              aria-label="Next item"
              title="Next (ArrowRight)"
              onClick={(e) => {
                e.stopPropagation();
                onSelectItem(nextItem);
              }}
              className="absolute right-4 top-1/2 z-20 inline-flex h-11 w-11 -translate-y-1/2 items-center justify-center rounded-full border border-[#262B36] bg-[#14171D]/90 text-[#F3F5F8] transition-colors hover:border-[#3B82F6] hover:bg-[#1C2028]"
            >
              <ChevronRightIcon className="h-5 w-5" />
            </button>
          )}

          {loading && (
            <div
              role="status"
              onClick={(e) => e.stopPropagation()}
              className="absolute bottom-4 left-4 rounded border border-[#262B36] bg-[#14171D] px-3 py-1.5 text-xs text-[#F3F5F8]"
            >
              {driveItem
                ? isVideo
                  ? "Loading video from Google Drive..."
                  : "Loading photo from Google Drive..."
                : isVideo
                  ? "Loading video from phone..."
                  : "Loading full photo..."}
            </div>
          )}

          {error && !loading && (
            <p
              role="alert"
              onClick={(e) => e.stopPropagation()}
              className="absolute bottom-4 left-4 max-w-md rounded border border-[#F59E0B] bg-[#14171D] px-3 py-2 text-xs leading-relaxed text-[#F3F5F8]"
            >
              {error}
            </p>
          )}
        </div>

        {infoOpen && (
          <aside
            aria-label="Media details"
            className="flex w-full shrink-0 flex-col overflow-y-auto border-t border-[#262B36] bg-[#14171D] p-5 md:w-80 md:border-l md:border-t-0"
          >
            <h3 className="text-xs font-semibold uppercase tracking-wider text-[#9AA3B2]">
              File details
            </h3>
            <dl className="mt-4 space-y-3 text-xs">
              <div>
                <dt className="text-[#9AA3B2]">Filename</dt>
                <dd className="mt-0.5 break-all font-medium text-[#F3F5F8]">
                  {item.filename}
                </dd>
              </div>

              <div>
                <dt className="text-[#9AA3B2]">Format</dt>
                <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                  {formatLabel}
                </dd>
              </div>

              {phoneItem ? (
                <div>
                  <dt className="text-[#9AA3B2]">Album</dt>
                  <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                    {phoneItem.album || "Other"}
                  </dd>
                </div>
              ) : (
                <div>
                  <dt className="text-[#9AA3B2]">Source</dt>
                  <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                    {destinationName
                      ? `Google Drive (${destinationName})`
                      : "Google Drive"}
                  </dd>
                </div>
              )}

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
                <dt className="text-[#9AA3B2]">
                  {phoneItem ? "Captured" : "Drive date (sort order)"}
                </dt>
                <dd className="mt-0.5 font-medium text-[#F3F5F8]">
                  {formatDateTime(item.modifiedEpoch)}
                </dd>
              </div>

              {phoneItem ? (
                <div>
                  <dt className="text-[#9AA3B2]">Phone path</dt>
                  <dd className="mt-0.5 break-all text-[11px] text-[#9AA3B2]">
                    {phoneItem.devicePath}
                  </dd>
                </div>
              ) : (
                <div>
                  <dt className="text-[#9AA3B2]">Drive File ID</dt>
                  <dd className="mt-0.5 break-all text-[11px] text-[#9AA3B2]">
                    {item.id}
                  </dd>
                </div>
              )}
            </dl>
          </aside>
        )}
      </div>
    </div>
  );
}
