import type { MediaItem, MediaType } from "../types/cabledrive";

export interface MediaDateGroup<T = MediaItem> {
  dateKey: string;
  label: string;
  items: T[];
}

export type MediaFilter = "all" | "video" | "photo";
export type MediaSortBy = "newest" | "largest" | "name";

const DATE_HEADING_FORMATTER = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
});

const DATE_TIME_FORMATTER = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
  hour: "numeric",
  minute: "2-digit",
});

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }

  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unitIndex = 0;

  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }

  if (unitIndex === 0) {
    return `${Math.round(value)} B`;
  }
  if (unitIndex === 1) {
    return `${value < 10 ? value.toFixed(1) : Math.round(value)} KB`;
  }
  return `${value.toFixed(1)} ${units[unitIndex]}`;
}

export function formatDuration(durationMs: number | null | undefined): string {
  if (durationMs === null || durationMs === undefined || !Number.isFinite(durationMs) || durationMs < 0) {
    return "";
  }

  const totalSeconds = Math.floor(durationMs / 1000);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;

  const pad = (n: number) => String(n).padStart(2, "0");
  if (hours > 0) {
    return `${hours}:${pad(minutes)}:${pad(seconds)}`;
  }
  return `${pad(minutes)}:${pad(seconds)}`;
}

export function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return "0 B/s";
  }
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0) {
    return "";
  }

  const rounded = Math.ceil(seconds);
  if (rounded < 60) {
    return `${rounded}s`;
  }

  const hours = Math.floor(rounded / 3600);
  const minutes = Math.floor((rounded % 3600) / 60);
  const remSeconds = rounded % 60;

  if (hours > 0) {
    return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  }
  return `${minutes}m ${String(remSeconds).padStart(2, "0")}s`;
}

export function getMediaDateKey(epochSeconds: number): string {
  if (!Number.isFinite(epochSeconds) || epochSeconds <= 0) {
    return "unknown";
  }
  const date = new Date(epochSeconds * 1000);
  if (Number.isNaN(date.getTime())) {
    return "unknown";
  }
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function formatDateHeading(epochSecondsOrKey: number | string): string {
  if (typeof epochSecondsOrKey === "string") {
    if (epochSecondsOrKey === "unknown" || !epochSecondsOrKey.trim()) {
      return "Unknown Date";
    }
    const parts = epochSecondsOrKey.split("-").map(Number);
    if (parts.length === 3 && parts.every((n) => Number.isFinite(n))) {
      const [year, month, day] = parts;
      const date = new Date(year, month - 1, day);
      if (!Number.isNaN(date.getTime())) {
        return DATE_HEADING_FORMATTER.format(date);
      }
    }
    return epochSecondsOrKey;
  }

  if (!Number.isFinite(epochSecondsOrKey) || epochSecondsOrKey <= 0) {
    return "Unknown Date";
  }

  const date = new Date(epochSecondsOrKey * 1000);
  if (Number.isNaN(date.getTime())) {
    return "Unknown Date";
  }
  return DATE_HEADING_FORMATTER.format(date);
}

export function formatDateTime(epochSeconds: number | null | undefined): string {
  if (!epochSeconds || !Number.isFinite(epochSeconds) || epochSeconds <= 0) {
    return "Unknown";
  }
  const date = new Date(epochSeconds * 1000);
  if (Number.isNaN(date.getTime())) {
    return "Unknown";
  }
  return DATE_TIME_FORMATTER.format(date);
}

export function formatRelativeDate(epochSeconds: number | null | undefined): string {
  if (!epochSeconds || !Number.isFinite(epochSeconds) || epochSeconds <= 0) {
    return "Never";
  }

  const diffSeconds = Math.floor(Date.now() / 1000 - epochSeconds);
  if (diffSeconds < 60) {
    return "Just now";
  }
  if (diffSeconds < 3600) {
    return `${Math.floor(diffSeconds / 60)}m ago`;
  }
  if (diffSeconds < 86400) {
    return `${Math.floor(diffSeconds / 3600)}h ago`;
  }
  if (diffSeconds < 86400 * 7) {
    return `${Math.floor(diffSeconds / 86400)}d ago`;
  }
  return formatDateHeading(epochSeconds);
}

export function groupMediaByDate<T extends { modifiedEpoch: number }>(
  items: T[]
): MediaDateGroup<T>[] {
  const groups = new Map<string, MediaDateGroup<T>>();

  for (const item of items) {
    const dateKey = getMediaDateKey(item.modifiedEpoch);
    const existing = groups.get(dateKey);
    if (existing) {
      existing.items.push(item);
    } else {
      groups.set(dateKey, {
        dateKey,
        label: formatDateHeading(dateKey),
        items: [item],
      });
    }
  }

  return Array.from(groups.values());
}

export function filterAndSortMedia<
  T extends {
    filename: string;
    mediaType: MediaType;
    sizeBytes: number;
    modifiedEpoch: number;
    album?: string;
  },
>(
  items: T[],
  options: {
    activeAlbum: string | null;
    mediaFilter: MediaFilter;
    searchQuery: string;
    sortBy: MediaSortBy;
  }
): T[] {
  const normalizedQuery = options.searchQuery.trim().toLowerCase();

  const filtered = items.filter((item) => {
    if (options.activeAlbum !== null) {
      const albumName = item.album || "Other";
      if (albumName !== options.activeAlbum) {
        return false;
      }
    }
    if (options.mediaFilter !== "all" && item.mediaType !== options.mediaFilter) {
      return false;
    }
    if (normalizedQuery && !item.filename.toLowerCase().includes(normalizedQuery)) {
      return false;
    }
    return true;
  });

  const sorted = [...filtered];
  sorted.sort((a, b) => {
    if (options.sortBy === "largest") {
      return b.sizeBytes - a.sizeBytes || b.modifiedEpoch - a.modifiedEpoch;
    }
    if (options.sortBy === "name") {
      return a.filename.localeCompare(b.filename, undefined, {
        numeric: true,
        sensitivity: "base",
      });
    }
    return (
      b.modifiedEpoch - a.modifiedEpoch ||
      a.filename.localeCompare(b.filename, undefined, { numeric: true })
    );
  });

  return sorted;
}

export function buildEmptyFilterMessage(options: {
  mediaFilter: MediaFilter;
  searchQuery: string;
  activeAlbum: string | null;
}): string {
  const noun =
    options.mediaFilter === "video"
      ? "videos"
      : options.mediaFilter === "photo"
        ? "photos"
        : "media items";
  const trimmedQuery = options.searchQuery.trim();
  const albumSuffix = options.activeAlbum ? ` in ${options.activeAlbum}` : "";

  if (trimmedQuery) {
    return `No ${noun} match '${trimmedQuery}'${albumSuffix}.`;
  }
  return `No ${noun} found${albumSuffix}.`;
}

const SPECIAL_PHOTO_EXTENSIONS = new Set([
  "dng",
  "heic",
  "heif",
  "raw",
  "arw",
  "cr2",
  "cr3",
  "nef",
  "orf",
  "raf",
  "rw2",
  "tif",
  "tiff",
]);

/** Extracts the normalized lowercase extension from a filename or fallback path. */
export function getFileExtension(filename: string, fallbackPath?: string): string {
  const extract = (raw: string | undefined): string => {
    if (!raw) {
      return "";
    }
    const base = raw.split(/[\\/]/).pop() ?? raw;
    const dotIndex = base.lastIndexOf(".");
    if (dotIndex <= 0 || dotIndex === base.length - 1) {
      return "";
    }
    return base.slice(dotIndex + 1).trim().toLowerCase();
  };

  return extract(filename) || extract(fallbackPath);
}

/** Returns an uppercase badge label for RAW and special photo formats, or null for standard photos/videos. */
export function getSpecialPhotoFormatBadge(item: {
  mediaType: MediaType;
  filename: string;
  devicePath?: string;
}): string | null {
  if (item.mediaType !== "photo") {
    return null;
  }
  const ext = getFileExtension(item.filename, item.devicePath);
  if (!ext || !SPECIAL_PHOTO_EXTENSIONS.has(ext)) {
    return null;
  }
  return ext.toUpperCase();
}

/** Returns a concise uppercase format label for the metadata inspector. */
export function getMediaFormatLabel(item: {
  filename: string;
  devicePath?: string;
  mimeType: string;
}): string {
  const ext = getFileExtension(item.filename, item.devicePath);
  if (ext) {
    return ext.toUpperCase();
  }
  return item.mimeType || "Unknown";
}
