import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import {
  observeElementRect as defaultObserveElementRect,
  useVirtualizer,
  type Rect,
  type Virtualizer,
} from "@tanstack/react-virtual";
import type {
  DeviceInfo,
  MediaItem,
  ScanProgressEvent,
} from "../types/cabledrive";
import {
  buildEmptyFilterMessage,
  filterAndSortMedia,
  formatBytes,
  formatDuration,
  getSpecialPhotoFormatBadge,
  groupMediaByDate,
  type MediaFilter,
  type MediaSortBy,
} from "../utils/format";
import {
  AlertIcon,
  CheckIcon,
  CloseIcon,
  ExpandIcon,
  PhotoIcon,
  SearchIcon,
  UsbIcon,
  VideoIcon,
} from "./Icons";

export interface MediaGalleryProps {
  device: DeviceInfo | null;
  items: MediaItem[];
  scanning: boolean;
  scanProgress: ScanProgressEvent | null;
  scanError?: string | null;
  selectedIds: Set<string>;
  activeAlbum: string | null;
  mediaFilter: MediaFilter;
  searchQuery: string;
  sortBy: MediaSortBy;
  groupByDate?: boolean;
  thumbnailUrls: Record<string, string | null>;
  onMediaFilterChange: (filter: MediaFilter) => void;
  onSearchQueryChange: (query: string) => void;
  onSortByChange: (sort: MediaSortBy) => void;
  onToggleGroupByDate?: (grouped: boolean) => void;
  onToggleSelectItem: (id: string, shiftKey?: boolean) => void;
  onToggleSelectDay: (ids: string[]) => void;
  onSelectAll: () => void;
  onClearSelection: () => void;
  onResetFilters: () => void;
  onRefreshDevice: () => void;
  onRescanDevice?: () => void;
  onRequestThumbnail: (item: MediaItem) => void;
  onOpenPreview: (item: MediaItem) => void;
}

type VirtualRow =
  | {
      type: "date-header";
      key: string;
      label: string;
      itemIds: string[];
    }
  | {
      type: "grid-row";
      key: string;
      items: Array<{ item: MediaItem; flatIndex: number }>;
    };

const DEFAULT_JSDOM_COLUMNS = 4;
const DATE_HEADER_HEIGHT = 44;
const GRID_GAP_PX = 12;
const HORIZONTAL_PADDING_PX = 32;

function computeColumnCount(containerWidth: number): number {
  if (containerWidth <= 0) {
    return DEFAULT_JSDOM_COLUMNS;
  }
  const usable = Math.max(240, containerWidth - HORIZONTAL_PADDING_PX);
  return Math.max(2, Math.min(8, Math.floor((usable + GRID_GAP_PX) / 168)));
}

function computeTileSize(containerWidth: number, columns: number): number {
  if (containerWidth <= 0) {
    return 168;
  }
  const usable = Math.max(240, containerWidth - HORIZONTAL_PADDING_PX);
  return Math.max(112, (usable - (columns - 1) * GRID_GAP_PX) / columns);
}

interface MediaTileProps {
  item: MediaItem;
  flatIndex: number;
  selected: boolean;
  thumbnailUrl: string | null | undefined;
  onToggleSelectItem: (id: string, shiftKey?: boolean) => void;
  onRequestThumbnail: (item: MediaItem) => void;
  onOpenPreview: (item: MediaItem) => void;
  onTileKeyDown: (e: KeyboardEvent<HTMLButtonElement>, flatIndex: number, item: MediaItem) => void;
}

function MediaTile({
  item,
  flatIndex,
  selected,
  thumbnailUrl,
  onToggleSelectItem,
  onRequestThumbnail,
  onOpenPreview,
  onTileKeyDown,
}: MediaTileProps) {
  const [imageBroken, setImageBroken] = useState(false);

  useEffect(() => {
    setImageBroken(false);
  }, [thumbnailUrl]);

  useEffect(() => {
    if (thumbnailUrl === undefined) {
      onRequestThumbnail(item);
    }
  }, [item, onRequestThumbnail, thumbnailUrl]);

  const showImage = Boolean(thumbnailUrl) && !imageBroken;
  const durationLabel =
    item.mediaType === "video" ? formatDuration(item.durationMs) : "";
  const sizeLabel = formatBytes(item.sizeBytes);
  const specialFormatBadge = getSpecialPhotoFormatBadge(item);

  return (
    <div
      className={`group relative aspect-square w-full overflow-hidden rounded-md border bg-[#14171D] ${
        selected
          ? "border-[#3B82F6] ring-2 ring-[#3B82F6]"
          : "border-[#262B36] hover:border-[#3B82F6]"
      }`}
    >
      <button
        type="button"
        data-grid-index={flatIndex}
        aria-pressed={selected}
        aria-label={`${selected ? "Deselect" : "Select"} ${item.filename}`}
        onClick={(e) => onToggleSelectItem(item.id, e.shiftKey)}
        onDoubleClick={() => onOpenPreview(item)}
        onKeyDown={(e) => onTileKeyDown(e, flatIndex, item)}
        className="relative block h-full w-full overflow-hidden rounded-md text-left"
      >
        {showImage ? (
          <img
            src={thumbnailUrl ?? undefined}
            alt={item.filename}
            draggable={false}
            onError={() => setImageBroken(true)}
            className="h-full w-full object-cover"
          />
        ) : (
          <div className="flex h-full w-full flex-col items-center justify-center gap-1.5 bg-[#14171D] px-2 text-center">
            {item.mediaType === "video" ? (
              <VideoIcon className="h-6 w-6 text-[#9AA3B2]" />
            ) : (
              <PhotoIcon className="h-6 w-6 text-[#9AA3B2]" />
            )}
            <span className="max-w-full truncate text-[11px] text-[#9AA3B2]">
              {item.filename}
            </span>
          </div>
        )}

        <span
          aria-hidden="true"
          className={`absolute left-2 top-2 inline-flex h-5 w-5 items-center justify-center rounded border ${
            selected
              ? "border-[#2563EB] bg-[#2563EB] text-[#F3F5F8]"
              : "border-[#9AA3B2] bg-[#0D0F12]/90 text-transparent group-hover:border-[#F3F5F8]"
          }`}
        >
          <CheckIcon className="h-3.5 w-3.5" />
        </span>

        {specialFormatBadge && (
          <span className="pointer-events-none absolute bottom-2 left-2 rounded border border-[#262B36] bg-[#0D0F12]/90 px-1.5 py-0.5 text-[10px] font-semibold tracking-wide text-[#F3F5F8]">
            {specialFormatBadge}
          </span>
        )}

        {item.mediaType === "video" && (
          <div className="absolute inset-x-0 bottom-0 flex items-center justify-between gap-2 bg-[#0D0F12]/90 px-2 py-1 text-[11px] text-[#F3F5F8]">
            {durationLabel ? (
              <span className="tabular-nums font-medium">{durationLabel}</span>
            ) : (
              <span className="font-medium">VIDEO</span>
            )}
            <span className="tabular-nums text-[#9AA3B2]">{sizeLabel}</span>
          </div>
        )}
      </button>

      <button
        type="button"
        aria-label={`Preview ${item.filename}`}
        title={`Preview ${item.filename}`}
        onClick={() => onOpenPreview(item)}
        className="absolute right-2 top-2 z-10 inline-flex h-6 w-6 items-center justify-center rounded border border-[#262B36] bg-[#0D0F12]/90 text-[#F3F5F8] transition-colors hover:border-[#3B82F6] hover:bg-[#1C2028]"
      >
        <ExpandIcon className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

export function MediaGallery({
  device,
  items,
  scanning,
  scanProgress,
  scanError = null,
  selectedIds,
  activeAlbum,
  mediaFilter,
  searchQuery,
  sortBy,
  groupByDate = true,
  thumbnailUrls,
  onMediaFilterChange,
  onSearchQueryChange,
  onSortByChange,
  onToggleGroupByDate,
  onToggleSelectItem,
  onToggleSelectDay,
  onSelectAll,
  onClearSelection,
  onResetFilters,
  onRefreshDevice,
  onRescanDevice,
  onRequestThumbnail,
  onOpenPreview,
}: MediaGalleryProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState(0);
  const [mtpBannerDismissed, setMtpBannerDismissed] = useState(false);

  const setScrollContainer = useCallback((node: HTMLDivElement | null) => {
    scrollRef.current = node;
    setScrollEl(node);
  }, []);

  useEffect(() => {
    setMtpBannerDismissed(false);
  }, [device?.id, device?.transport]);

  useEffect(() => {
    if (!scrollEl || typeof ResizeObserver === "undefined") {
      return;
    }

    const updateWidth = () => {
      setContainerWidth(scrollEl.clientWidth);
    };

    updateWidth();
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) {
        setContainerWidth(entry.contentRect.width);
      } else {
        updateWidth();
      }
    });
    observer.observe(scrollEl);
    return () => observer.disconnect();
  }, [scrollEl]);

  const columns = useMemo(
    () => computeColumnCount(containerWidth),
    [containerWidth]
  );

  const visibleItems = useMemo(
    () =>
      filterAndSortMedia(items, {
        activeAlbum,
        mediaFilter,
        searchQuery,
        sortBy,
      }),
    [items, activeAlbum, mediaFilter, searchQuery, sortBy]
  );

  const dateGroups = useMemo(
    () => (groupByDate ? groupMediaByDate(visibleItems) : []),
    [groupByDate, visibleItems]
  );

  const { rows, tilePositionByFlatIndex } = useMemo(() => {
    const builtRows: VirtualRow[] = [];
    const positions = new Map<
      number,
      { rowIndex: number; colIndex: number; rowItemFlatIndexes: number[] }
    >();
    let flatIndex = 0;

    const appendGridRows = (sourceItems: MediaItem[], keyPrefix: string) => {
      for (let i = 0; i < sourceItems.length; i += columns) {
        const chunk = sourceItems.slice(i, i + columns);
        const rowIndex = builtRows.length;
        const rowEntries = chunk.map((item, colIndex) => {
          const entry = { item, flatIndex };
          flatIndex += 1;
          return { entry, colIndex };
        });
        const rowItemFlatIndexes = rowEntries.map((r) => r.entry.flatIndex);

        for (const { entry, colIndex } of rowEntries) {
          positions.set(entry.flatIndex, {
            rowIndex,
            colIndex,
            rowItemFlatIndexes,
          });
        }

        builtRows.push({
          type: "grid-row",
          key: `row:${keyPrefix}:${i}`,
          items: rowEntries.map((r) => r.entry),
        });
      }
    };

    if (!groupByDate) {
      appendGridRows(visibleItems, "continuous");
      return { rows: builtRows, tilePositionByFlatIndex: positions };
    }

    for (const group of dateGroups) {
      const groupIds = group.items.map((item) => item.id);
      builtRows.push({
        type: "date-header",
        key: `hdr:${group.dateKey}`,
        label: group.label,
        itemIds: groupIds,
      });
      appendGridRows(group.items, group.dateKey);
    }

    return { rows: builtRows, tilePositionByFlatIndex: positions };
  }, [columns, dateGroups, groupByDate, visibleItems]);

  const tileSize = useMemo(
    () => computeTileSize(containerWidth, columns),
    [containerWidth, columns]
  );

  const observeElementRect = useCallback(
    (
      instance: Virtualizer<HTMLDivElement, HTMLDivElement>,
      cb: (rect: Rect) => void
    ) => {
      return defaultObserveElementRect(instance, (rect) => {
        if (rect.width === 0 && rect.height === 0) {
          cb({ width: 900, height: 720 });
        } else {
          cb(rect);
        }
      });
    },
    []
  );

  const virtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => rows[index]?.key ?? index,
    estimateSize: (index) => {
      const row = rows[index];
      if (!row || row.type === "date-header") {
        return DATE_HEADER_HEIGHT;
      }
      return Math.round(tileSize + GRID_GAP_PX);
    },
    initialRect: { width: 900, height: 720 },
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
    overscan: 3,
  });

  const focusFlatIndex = useCallback(
    (targetFlatIndex: number) => {
      const pos = tilePositionByFlatIndex.get(targetFlatIndex);
      if (!pos) {
        return;
      }
      virtualizer.scrollToIndex(pos.rowIndex, { align: "auto" });
      const selector = `[data-grid-index="${targetFlatIndex}"]`;
      const focusNow = () => {
        const el = scrollRef.current?.querySelector<HTMLButtonElement>(selector);
        el?.focus();
      };
      focusNow();
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(focusNow);
      }
    },
    [tilePositionByFlatIndex, virtualizer]
  );

  const handleTileKeyDown = useCallback(
    (e: KeyboardEvent<HTMLButtonElement>, flatIndex: number, item: MediaItem) => {
      if (e.key === " " || e.key === "Enter") {
        e.preventDefault();
        onOpenPreview(item);
        return;
      }

      const total = visibleItems.length;
      if (total === 0) {
        return;
      }

      if (e.key === "ArrowRight") {
        e.preventDefault();
        if (flatIndex + 1 < total) {
          focusFlatIndex(flatIndex + 1);
        }
        return;
      }

      if (e.key === "ArrowLeft") {
        e.preventDefault();
        if (flatIndex > 0) {
          focusFlatIndex(flatIndex - 1);
        }
        return;
      }

      if (e.key === "Home") {
        e.preventDefault();
        focusFlatIndex(0);
        return;
      }

      if (e.key === "End") {
        e.preventDefault();
        focusFlatIndex(total - 1);
        return;
      }

      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const currentPos = tilePositionByFlatIndex.get(flatIndex);
        if (!currentPos) {
          return;
        }
        const delta = e.key === "ArrowDown" ? 1 : -1;
        for (
          let r = currentPos.rowIndex + delta;
          r >= 0 && r < rows.length;
          r += delta
        ) {
          const row = rows[r];
          if (row.type === "grid-row" && row.items.length > 0) {
            const targetCol = Math.min(
              currentPos.colIndex,
              row.items.length - 1
            );
            focusFlatIndex(row.items[targetCol].flatIndex);
            return;
          }
        }
      }
    },
    [focusFlatIndex, onOpenPreview, rows, tilePositionByFlatIndex, visibleItems.length]
  );

  if (!device || device.state === "disconnected") {
    return (
      <section
        aria-label="Phone media gallery"
        className="flex flex-1 items-center justify-center p-6"
        style={{ backgroundColor: "var(--bg-canvas)" }}
      >
        <div
          className="w-full max-w-md rounded-lg border p-6"
          style={{
            backgroundColor: "var(--bg-surface)",
            borderColor: "var(--border-subtle)",
          }}
        >
          <div className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-md border border-[#262B36] bg-[#1C2028] text-[#F3F5F8]">
            <UsbIcon className="h-5 w-5" />
          </div>
          <h1 className="text-base font-semibold text-[#F3F5F8]">
            Connect an Android phone
          </h1>
          <ol className="mt-3 space-y-2 text-sm text-[#9AA3B2]">
            <li>1. Plug your Android phone in via USB cable.</li>
            <li>2. Set USB mode to File Transfer.</li>
            <li>3. Optional: enable USB Debugging for Fast Mode.</li>
          </ol>
          <button
            type="button"
            onClick={onRefreshDevice}
            className="mt-5 inline-flex items-center justify-center rounded-md bg-[#2563EB] px-4 py-2 text-sm font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8]"
          >
            Check USB
          </button>
        </div>
      </section>
    );
  }

  if (device.state === "unauthorized" || device.state === "offline") {
    const defaultPrompt =
      device.state === "unauthorized"
        ? "Unlock your phone and tap Allow on the USB debugging prompt."
        : "Your USB connection went offline. Reconnect the cable or toggle File Transfer.";
    return (
      <section
        aria-label="Phone media gallery"
        className="flex flex-1 items-center justify-center p-6"
        style={{ backgroundColor: "var(--bg-canvas)" }}
      >
        <div
          className="w-full max-w-md rounded-lg border border-[#F59E0B] p-6"
          style={{ backgroundColor: "var(--bg-surface)" }}
        >
          <div className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-md border border-[#F59E0B] bg-[#1C2028] text-[#F59E0B]">
            <AlertIcon className="h-5 w-5" />
          </div>
          <h1 className="text-base font-semibold text-[#F3F5F8]">
            {device.state === "unauthorized"
              ? "USB debugging authorization required"
              : "USB device offline"}
          </h1>
          <p className="mt-2 text-sm leading-relaxed text-[#9AA3B2]">
            {device.message || defaultPrompt}
          </p>
          <button
            type="button"
            onClick={onRefreshDevice}
            className="mt-5 inline-flex items-center justify-center rounded-md bg-[#2563EB] px-4 py-2 text-sm font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8]"
          >
            Retry Detection
          </button>
        </div>
      </section>
    );
  }

  const hasActiveFilters =
    mediaFilter !== "all" || activeAlbum !== null || searchQuery.trim() !== "";

  return (
    <section
      aria-label="Phone media gallery"
      className="flex min-h-0 flex-1 flex-col overflow-hidden"
      style={{ backgroundColor: "var(--bg-canvas)" }}
    >
      {device.transport === "mtp" && !mtpBannerDismissed && (
        <div
          role="status"
          className="flex shrink-0 items-center justify-between gap-3 border-b border-[#F59E0B] bg-[#1C2028] px-4 py-2.5 text-xs text-[#F3F5F8]"
        >
          <div className="flex min-w-0 items-center gap-2">
            <AlertIcon className="h-4 w-4 shrink-0 text-[#F59E0B]" />
            <span>
              Connected over Standard USB (MTP). Turn on USB Debugging on your
              phone for faster 4K transfers and video durations.
            </span>
          </div>
          <button
            type="button"
            aria-label="Dismiss USB speed notice"
            onClick={() => setMtpBannerDismissed(true)}
            className="shrink-0 rounded p-1 text-[#9AA3B2] hover:bg-[#14171D] hover:text-[#F3F5F8]"
          >
            <CloseIcon className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* Toolbar */}
      <div
        className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b px-4 py-2.5"
        style={{
          backgroundColor: "var(--bg-surface)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div className="flex flex-wrap items-center gap-2.5">
          <div
            role="group"
            aria-label="Filter by media type"
            className="inline-flex rounded-md border border-[#262B36] bg-[#0D0F12] p-0.5"
          >
            {(
              [
                { value: "all", label: "All" },
                { value: "video", label: "Videos" },
                { value: "photo", label: "Photos" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.value}
                type="button"
                aria-pressed={mediaFilter === opt.value}
                onClick={() => onMediaFilterChange(opt.value)}
                className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                  mediaFilter === opt.value
                    ? "bg-[#2563EB] text-[#F3F5F8]"
                    : "text-[#9AA3B2] hover:text-[#F3F5F8]"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="relative flex items-center">
            <label htmlFor="media-search-input" className="sr-only">
              Search media by filename
            </label>
            <SearchIcon className="pointer-events-none absolute left-2.5 h-3.5 w-3.5 text-[#9AA3B2]" />
            <input
              id="media-search-input"
              type="search"
              value={searchQuery}
              onChange={(e) => onSearchQueryChange(e.target.value)}
              placeholder="Search filenames..."
              className="h-8 w-52 rounded-md border border-[#262B36] bg-[#0D0F12] pl-8 pr-3 text-xs text-[#F3F5F8] placeholder:text-[#9AA3B2]"
            />
          </div>

          <div className="flex items-center gap-1.5">
            <label htmlFor="media-sort-select" className="text-xs text-[#9AA3B2]">
              Sort
            </label>
            <select
              id="media-sort-select"
              value={sortBy}
              onChange={(e) => onSortByChange(e.target.value as MediaSortBy)}
              className="h-8 rounded-md border border-[#262B36] bg-[#0D0F12] px-2.5 py-0 text-xs leading-normal text-[#F3F5F8]"
            >
              <option value="newest">Newest</option>
              <option value="largest">Largest</option>
              <option value="name">Name</option>
            </select>
          </div>

          <div
            role="group"
            aria-label="Grid layout"
            className="inline-flex rounded-md border border-[#262B36] bg-[#0D0F12] p-0.5"
          >
            <button
              type="button"
              aria-pressed={groupByDate}
              onClick={() => onToggleGroupByDate?.(true)}
              className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                groupByDate
                  ? "bg-[#2563EB] text-[#F3F5F8]"
                  : "text-[#9AA3B2] hover:text-[#F3F5F8]"
              }`}
            >
              Dates
            </button>
            <button
              type="button"
              aria-pressed={!groupByDate}
              onClick={() => onToggleGroupByDate?.(false)}
              className={`rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                !groupByDate
                  ? "bg-[#2563EB] text-[#F3F5F8]"
                  : "text-[#9AA3B2] hover:text-[#F3F5F8]"
              }`}
            >
              Continuous
            </button>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={visibleItems.length === 0}
            onClick={onSelectAll}
            className="h-8 rounded-md border border-[#262B36] bg-[#1C2028] px-3 text-xs font-medium text-[#F3F5F8] transition-colors hover:border-[#3B82F6] disabled:opacity-50"
          >
            {visibleItems.length > 0 ? (
              <span>
                Select All (
                <span className="tabular-nums">{visibleItems.length}</span>)
              </span>
            ) : (
              "Select All"
            )}
          </button>
          <button
            type="button"
            disabled={selectedIds.size === 0}
            onClick={onClearSelection}
            className="h-8 rounded-md border border-[#262B36] bg-[#1C2028] px-3 text-xs font-medium text-[#9AA3B2] transition-colors hover:border-[#3B82F6] hover:text-[#F3F5F8] disabled:opacity-50"
          >
            {selectedIds.size > 0 ? (
              <span>
                Clear (<span className="tabular-nums">{selectedIds.size}</span>)
              </span>
            ) : (
              "Clear"
            )}
          </button>
        </div>
      </div>

      {/* Scanning inline progress */}
      {scanning && (
        <div
          role="status"
          className="shrink-0 border-b border-[#262B36] bg-[#14171D] px-4 py-2.5"
        >
          <div className="flex items-center justify-between gap-3 text-xs">
            <span className="text-[#F3F5F8]">
              {scanProgress && scanProgress.folder
                ? `Scanning ${scanProgress.folder}... `
                : "Scanning connected device... "}
              {scanProgress && (
                <span className="font-medium text-[#60A5FA]">
                  <span className="tabular-nums">{scanProgress.scanned}</span>{" "}
                  files found
                </span>
              )}
            </span>
          </div>
          <div className="mt-2 h-1.5 w-full overflow-hidden rounded bg-[#262B36]">
            <div className="h-full w-1/3 bg-[#3B82F6]" />
          </div>
        </div>
      )}

      {/* Main Content */}
      {scanError && !scanning && items.length === 0 ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="w-full max-w-md rounded-lg border border-[#EF4444] bg-[#14171D] p-6">
            <h2 className="text-sm font-semibold text-[#F3F5F8]">
              Device scan failed
            </h2>
            <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
              {scanError}
            </p>
            <button
              type="button"
              onClick={onRescanDevice || onRefreshDevice}
              className="mt-4 rounded-md bg-[#2563EB] px-3.5 py-1.5 text-xs font-medium text-[#F3F5F8] hover:bg-[#1D4ED8]"
            >
              Retry Scan
            </button>
          </div>
        </div>
      ) : !scanning && visibleItems.length === 0 ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="w-full max-w-md rounded-lg border border-[#262B36] bg-[#14171D] p-6">
            {hasActiveFilters ? (
              <>
                <h2 className="text-sm font-semibold text-[#F3F5F8]">
                  No matching media
                </h2>
                <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
                  {buildEmptyFilterMessage({
                    mediaFilter,
                    searchQuery,
                    activeAlbum,
                  })}
                </p>
                <button
                  type="button"
                  onClick={onResetFilters}
                  className="mt-4 rounded-md bg-[#2563EB] px-3.5 py-1.5 text-xs font-medium text-[#F3F5F8] hover:bg-[#1D4ED8]"
                >
                  Reset Filters
                </button>
              </>
            ) : (
              <>
                <h2 className="text-sm font-semibold text-[#F3F5F8]">
                  No photos or videos found
                </h2>
                <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
                  Checked DCIM, Pictures, Movies, and Download on this phone.
                  Make sure USB mode is set to File Transfer and unlock the
                  screen.
                </p>
                <button
                  type="button"
                  onClick={onRescanDevice || onRefreshDevice}
                  className="mt-4 rounded-md bg-[#2563EB] px-3.5 py-1.5 text-xs font-medium text-[#F3F5F8] hover:bg-[#1D4ED8]"
                >
                  Rescan Device
                </button>
              </>
            )}
          </div>
        </div>
      ) : (
        <div
          ref={setScrollContainer}
          className="min-h-0 flex-1 overflow-y-auto px-4 py-3"
        >
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualizer.getVirtualItems().map((virtualRow) => {
              const row = rows[virtualRow.index];
              if (!row) {
                return null;
              }

              return (
                <div
                  key={virtualRow.key}
                  data-index={virtualRow.index}
                  ref={virtualizer.measureElement}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                >
                  {row.type === "date-header" ? (
                    <div className="flex h-11 items-center justify-between gap-3">
                      <div className="flex items-baseline gap-2.5">
                        <h2 className="text-sm font-semibold text-[#F3F5F8]">
                          {row.label}
                        </h2>
                        <span className="tabular-nums text-xs text-[#9AA3B2]">
                          {row.itemIds.length}
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => onToggleSelectDay(row.itemIds)}
                        className="rounded border border-[#262B36] bg-[#14171D] px-2.5 py-1 text-xs font-medium text-[#9AA3B2] transition-colors hover:border-[#3B82F6] hover:text-[#F3F5F8]"
                      >
                        {row.itemIds.every((id) => selectedIds.has(id))
                          ? "Unselect day"
                          : "Select day"}
                      </button>
                    </div>
                  ) : (
                    <div
                      className="grid pb-3"
                      style={{
                        gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                        gap: `${GRID_GAP_PX}px`,
                      }}
                    >
                      {row.items.map(({ item, flatIndex }) => (
                        <MediaTile
                          key={item.id}
                          item={item}
                          flatIndex={flatIndex}
                          selected={selectedIds.has(item.id)}
                          thumbnailUrl={thumbnailUrls[item.id]}
                          onToggleSelectItem={onToggleSelectItem}
                          onRequestThumbnail={onRequestThumbnail}
                          onOpenPreview={onOpenPreview}
                          onTileKeyDown={handleTileKeyDown}
                        />
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </section>
  );
}
