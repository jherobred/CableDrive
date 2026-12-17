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
import { openExternalUrl } from "../api/tauri";
import type {
  AuthStatus,
  Destination,
  DriveMediaItem,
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
  DriveFolderIcon,
  ExpandIcon,
  ExternalLinkIcon,
  PhotoIcon,
  RefreshIcon,
  SearchIcon,
  VideoIcon,
} from "./Icons";

export interface DriveGalleryProps {
  authStatus: AuthStatus;
  destination: Destination | null;
  items: DriveMediaItem[];
  loading: boolean;
  loadingMore: boolean;
  hasMore: boolean;
  error: string | null;
  mediaFilter: MediaFilter;
  searchQuery: string;
  sortBy: MediaSortBy;
  groupByDate: boolean;
  thumbnailUrls: Record<string, string | null>;
  onMediaFilterChange: (filter: MediaFilter) => void;
  onSearchQueryChange: (query: string) => void;
  onSortByChange: (sort: MediaSortBy) => void;
  onToggleGroupByDate: (grouped: boolean) => void;
  onResetFilters: () => void;
  onRefresh: () => void;
  onLoadMore: () => void;
  onRequestThumbnail: (item: DriveMediaItem) => void;
  onOpenPreview: (item: DriveMediaItem) => void;
  onOpenOAuth: () => void;
}

type DriveVirtualRow =
  | {
      type: "date-header";
      key: string;
      label: string;
      count: number;
    }
  | {
      type: "grid-row";
      key: string;
      items: Array<{ item: DriveMediaItem; flatIndex: number }>;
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

interface DriveMediaTileProps {
  item: DriveMediaItem;
  flatIndex: number;
  thumbnailUrl: string | null | undefined;
  onRequestThumbnail: (item: DriveMediaItem) => void;
  onOpenPreview: (item: DriveMediaItem) => void;
  onTileKeyDown: (
    e: KeyboardEvent<HTMLButtonElement>,
    flatIndex: number,
    item: DriveMediaItem
  ) => void;
}

function DriveMediaTile({
  item,
  flatIndex,
  thumbnailUrl,
  onRequestThumbnail,
  onOpenPreview,
  onTileKeyDown,
}: DriveMediaTileProps) {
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
    <div className="group relative aspect-square w-full overflow-hidden rounded-md border border-[#262B36] bg-[#14171D] hover:border-[#3B82F6]">
      <button
        type="button"
        data-drive-grid-index={flatIndex}
        aria-label={`Preview ${item.filename}`}
        onClick={() => onOpenPreview(item)}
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
          className="pointer-events-none absolute right-2 top-2 inline-flex h-6 w-6 items-center justify-center rounded border border-[#262B36] bg-[#0D0F12]/90 text-[#F3F5F8] opacity-0 transition-opacity group-hover:opacity-100"
        >
          <ExpandIcon className="h-3.5 w-3.5" />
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
    </div>
  );
}

export function DriveGallery({
  authStatus,
  destination,
  items,
  loading,
  loadingMore,
  hasMore,
  error,
  mediaFilter,
  searchQuery,
  sortBy,
  groupByDate,
  thumbnailUrls,
  onMediaFilterChange,
  onSearchQueryChange,
  onSortByChange,
  onToggleGroupByDate,
  onResetFilters,
  onRefresh,
  onLoadMore,
  onRequestThumbnail,
  onOpenPreview,
  onOpenOAuth,
}: DriveGalleryProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState(0);

  const setScrollContainer = useCallback((node: HTMLDivElement | null) => {
    scrollRef.current = node;
    setScrollEl(node);
  }, []);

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
        activeAlbum: null,
        mediaFilter,
        searchQuery,
        sortBy,
      }),
    [items, mediaFilter, searchQuery, sortBy]
  );

  const dateGroups = useMemo(
    () => (groupByDate ? groupMediaByDate(visibleItems) : []),
    [groupByDate, visibleItems]
  );

  const { rows, tilePositionByFlatIndex } = useMemo(() => {
    const builtRows: DriveVirtualRow[] = [];
    const positions = new Map<
      number,
      { rowIndex: number; colIndex: number; rowItemFlatIndexes: number[] }
    >();
    let flatIndex = 0;

    const appendGridRows = (
      sourceItems: DriveMediaItem[],
      keyPrefix: string
    ) => {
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
          key: `drive-row:${keyPrefix}:${i}`,
          items: rowEntries.map((r) => r.entry),
        });
      }
    };

    if (!groupByDate) {
      appendGridRows(visibleItems, "continuous");
      return { rows: builtRows, tilePositionByFlatIndex: positions };
    }

    for (const group of dateGroups) {
      builtRows.push({
        type: "date-header",
        key: `drive-hdr:${group.dateKey}`,
        label: group.label,
        count: group.items.length,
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

  // Continuous loading: fetch the next Drive page as the last rows come into view.
  const virtualRows = virtualizer.getVirtualItems();
  const lastVisibleRow = virtualRows[virtualRows.length - 1]?.index ?? -1;
  useEffect(() => {
    if (hasMore && !loadingMore && lastVisibleRow >= rows.length - 3) {
      onLoadMore();
    }
  }, [hasMore, loadingMore, lastVisibleRow, rows.length, onLoadMore]);

  const focusFlatIndex = useCallback(
    (targetFlatIndex: number) => {
      const pos = tilePositionByFlatIndex.get(targetFlatIndex);
      if (!pos) {
        return;
      }
      virtualizer.scrollToIndex(pos.rowIndex, { align: "auto" });
      const selector = `[data-drive-grid-index="${targetFlatIndex}"]`;
      const focusNow = () => {
        const el =
          scrollRef.current?.querySelector<HTMLButtonElement>(selector);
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
    (
      e: KeyboardEvent<HTMLButtonElement>,
      flatIndex: number,
      item: DriveMediaItem
    ) => {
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
    [
      focusFlatIndex,
      onOpenPreview,
      rows,
      tilePositionByFlatIndex,
      visibleItems.length,
    ]
  );

  if (!authStatus.signedIn) {
    return (
      <section
        aria-label="Google Drive media gallery"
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
          <div className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-md border border-[#262B36] bg-[#1C2028] text-[#3B82F6]">
            <DriveFolderIcon className="h-5 w-5" />
          </div>
          <h1 className="text-base font-semibold text-[#F3F5F8]">
            Connect Google Drive to browse media
          </h1>
          <p className="mt-2 text-sm leading-relaxed text-[#9AA3B2]">
            Sign in with your Google Drive account to view and preview uploaded
            photos and videos directly inside CableDrive.
          </p>
          <button
            type="button"
            onClick={onOpenOAuth}
            className="mt-5 inline-flex items-center justify-center rounded-md bg-[#2563EB] px-4 py-2 text-sm font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8]"
          >
            Connect Google Drive
          </button>
        </div>
      </section>
    );
  }

  if (!destination) {
    return (
      <section
        aria-label="Google Drive media gallery"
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
          <div className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-md border border-[#262B36] bg-[#1C2028] text-[#9AA3B2]">
            <DriveFolderIcon className="h-5 w-5" />
          </div>
          <h1 className="text-base font-semibold text-[#F3F5F8]">
            Select a Google Drive folder
          </h1>
          <p className="mt-2 text-sm leading-relaxed text-[#9AA3B2]">
            Paste any Google Drive folder link in the left rail or pick a saved
            Drive target to browse its photos and videos here.
          </p>
        </div>
      </section>
    );
  }

  const folderLabel = destination.customLabel || destination.driveName;
  const hasActiveFilters = mediaFilter !== "all" || searchQuery.trim() !== "";

  return (
    <section
      aria-label="Google Drive media gallery"
      className="flex min-h-0 flex-1 flex-col overflow-hidden"
      style={{ backgroundColor: "var(--bg-canvas)" }}
    >
      {/* Active Folder Header Strip */}
      <div
        className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b px-4 py-2"
        style={{
          backgroundColor: "var(--bg-elevated)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div className="flex min-w-0 items-center gap-2">
          <DriveFolderIcon className="h-4 w-4 shrink-0 text-[#3B82F6]" />
          <h1 className="truncate text-sm font-semibold text-[#F3F5F8]">
            {folderLabel}
          </h1>
          {destination.isSharedDrive && (
            <span className="shrink-0 rounded border border-[#262B36] bg-[#14171D] px-1.5 py-0.5 text-[10px] font-medium text-[#9AA3B2]">
              Shared Drive
            </span>
          )}
          <span className="shrink-0 text-xs text-[#9AA3B2]">
            <span className="tabular-nums font-medium text-[#F3F5F8]">
              {items.length}
              {hasMore ? "+" : ""}
            </span>{" "}
            {items.length === 1 && !hasMore ? "item" : "items"}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <button
            type="button"
            disabled={loading}
            onClick={onRefresh}
            className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[#262B36] bg-[#14171D] px-2.5 text-xs font-medium text-[#F3F5F8] transition-colors hover:border-[#3B82F6] disabled:opacity-50"
          >
            <RefreshIcon className="h-3.5 w-3.5" />
            <span>{loading ? "Loading..." : "Refresh"}</span>
          </button>

          <button
            type="button"
            onClick={() => void openExternalUrl(destination.url)}
            className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[#262B36] bg-[#14171D] px-2.5 text-xs font-medium text-[#9AA3B2] transition-colors hover:border-[#3B82F6] hover:text-[#F3F5F8]"
          >
            <span>Open in Drive</span>
            <ExternalLinkIcon className="h-3 w-3" />
          </button>
        </div>
      </div>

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
            aria-label="Filter Drive media by type"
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
            <label htmlFor="drive-media-search-input" className="sr-only">
              Search Google Drive media by filename
            </label>
            <SearchIcon className="pointer-events-none absolute left-2.5 h-3.5 w-3.5 text-[#9AA3B2]" />
            <input
              id="drive-media-search-input"
              type="search"
              value={searchQuery}
              onChange={(e) => onSearchQueryChange(e.target.value)}
              placeholder="Search Drive folder..."
              className="h-8 w-52 rounded-md border border-[#262B36] bg-[#0D0F12] pl-8 pr-3 text-xs text-[#F3F5F8] placeholder:text-[#9AA3B2]"
            />
          </div>

          <div className="flex items-center gap-1.5">
            <label
              htmlFor="drive-media-sort-select"
              className="text-xs text-[#9AA3B2]"
            >
              Sort
            </label>
            <select
              id="drive-media-sort-select"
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
            aria-label="Drive grid layout"
            className="inline-flex rounded-md border border-[#262B36] bg-[#0D0F12] p-0.5"
          >
            <button
              type="button"
              aria-pressed={groupByDate}
              onClick={() => onToggleGroupByDate(true)}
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
              onClick={() => onToggleGroupByDate(false)}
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
      </div>

      {/* Inline Loading Bar */}
      {loading && (
        <div
          role="status"
          className="shrink-0 border-b border-[#262B36] bg-[#14171D] px-4 py-2 text-xs text-[#F3F5F8]"
        >
          <span>Loading media from {folderLabel}...</span>
          <div className="mt-1.5 h-1 w-full overflow-hidden rounded bg-[#262B36]">
            <div className="h-full w-1/3 bg-[#3B82F6]" />
          </div>
        </div>
      )}

      {/* Main Content */}
      {error && !loading && items.length === 0 ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="w-full max-w-md rounded-lg border border-[#EF4444] bg-[#14171D] p-6">
            <div className="flex items-start gap-2.5">
              <AlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-[#EF4444]" />
              <div className="min-w-0 flex-1">
                <h2 className="text-sm font-semibold text-[#F3F5F8]">
                  Could not load Google Drive folder
                </h2>
                <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
                  {error}
                </p>
                <button
                  type="button"
                  onClick={onRefresh}
                  className="mt-4 rounded-md bg-[#2563EB] px-3.5 py-1.5 text-xs font-medium text-[#F3F5F8] hover:bg-[#1D4ED8]"
                >
                  Retry
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : !loading && visibleItems.length === 0 ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="w-full max-w-md rounded-lg border border-[#262B36] bg-[#14171D] p-6">
            {hasActiveFilters ? (
              <>
                <h2 className="text-sm font-semibold text-[#F3F5F8]">
                  No matching media in Drive folder
                </h2>
                <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
                  {buildEmptyFilterMessage({
                    mediaFilter,
                    searchQuery,
                    activeAlbum: null,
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
                  This Google Drive folder has no photos or videos yet
                </h2>
                <p className="mt-2 text-xs leading-relaxed text-[#9AA3B2]">
                  Photos and videos you upload to {folderLabel} will appear here
                  for quick viewing and video playback.
                </p>
                <button
                  type="button"
                  onClick={onRefresh}
                  className="mt-4 rounded-md border border-[#262B36] bg-[#1C2028] px-3.5 py-1.5 text-xs font-medium text-[#F3F5F8] hover:border-[#3B82F6]"
                >
                  Refresh Folder
                </button>
              </>
            )}
          </div>
        </div>
      ) : (
        <div
          ref={setScrollContainer}
          className="min-h-0 flex-1 overflow-y-auto px-4 pb-6 pt-3"
        >
          {error && items.length > 0 && (
            <div
              role="alert"
              className="mb-3 flex items-center justify-between gap-3 rounded-md border border-[#EF4444] bg-[#14171D] px-3 py-2 text-xs text-[#F3F5F8]"
            >
              <span>{error}</span>
              <button
                type="button"
                onClick={onRefresh}
                className="shrink-0 rounded bg-[#1C2028] px-2.5 py-1 text-xs font-medium text-[#F3F5F8] hover:border-[#3B82F6]"
              >
                Retry
              </button>
            </div>
          )}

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
                  key={row.key}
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
                    <div className="flex h-[44px] items-center justify-between pb-1 pt-2">
                      <h2 className="text-xs font-semibold text-[#F3F5F8]">
                        {row.label}
                        <span className="tabular-nums ml-2 font-normal text-[#9AA3B2]">
                          {row.count}
                        </span>
                      </h2>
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
                        <DriveMediaTile
                          key={item.id}
                          item={item}
                          flatIndex={flatIndex}
                          thumbnailUrl={thumbnailUrls[item.id]}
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

          {loadingMore && (
            <p className="mt-4 text-center text-xs text-[#9AA3B2]" role="status">
              Loading more...
            </p>
          )}
        </div>
      )}
    </section>
  );
}
