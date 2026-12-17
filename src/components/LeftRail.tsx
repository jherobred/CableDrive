import {
  useEffect,
  useMemo,
  useState,
  type ClipboardEvent,
  type FormEvent,
} from "react";
import { openExternalUrl } from "../api/tauri";
import type {
  AuthStatus,
  Destination,
  DriveMediaItem,
  MediaItem,
  ResolvedFolder,
  UpdateDownloadProgress,
  UpdateInfo,
} from "../types/cabledrive";
import type { MediaFilter } from "../utils/format";
import {
  AlertIcon,
  CloseIcon,
  DriveFolderIcon,
  ExpandIcon,
  ExternalLinkIcon,
  PhotoIcon,
  PinIcon,
  TrashIcon,
  UpdateIcon,
  UsbIcon,
  VideoIcon,
} from "./Icons";

export interface LeftRailProps {
  activeView?: "phone" | "drive";
  mediaItems: MediaItem[];
  driveMediaItems?: DriveMediaItem[];
  mediaFilter: MediaFilter;
  driveMediaFilter?: MediaFilter;
  activeAlbum: string | null;
  destinations: Destination[];
  activeDestinationId: string | null;
  authStatus: AuthStatus;
  updateInfo?: UpdateInfo | null;
  updating?: boolean;
  updateProgress?: UpdateDownloadProgress | null;
  updateError?: string | null;
  onChangeView?: (view: "phone" | "drive") => void;
  onUpdateNow?: () => void | Promise<void>;
  onMediaFilterChange: (filter: MediaFilter) => void;
  onDriveMediaFilterChange?: (filter: MediaFilter) => void;
  onAlbumChange: (album: string | null) => void;
  onResolveFolder: (url: string) => Promise<ResolvedFolder>;
  onSaveDestination: (input: {
    folderId: string;
    driveName: string;
    customLabel?: string | null;
    url: string;
    isSharedDrive: boolean;
  }) => Promise<Destination>;
  onSelectDestination: (id: string) => void;
  onOpenDestinationInDriveView?: (id: string) => void;
  onTogglePinDestination: (id: string, pinned: boolean) => Promise<void>;
  onDeleteDestination: (id: string) => Promise<void>;
  onOpenOAuth: () => void;
}

interface AlbumEntry {
  name: string;
  count: number;
}

function looksLikeDriveUrl(value: string): boolean {
  const trimmed = value.trim();
  return /^(https?:\/\/)?(drive|docs)\.google\.com\//i.test(trimmed);
}

export function LeftRail({
  activeView = "phone",
  mediaItems,
  driveMediaItems = [],
  mediaFilter,
  driveMediaFilter = "all",
  activeAlbum,
  destinations,
  activeDestinationId,
  authStatus,
  updateInfo = null,
  updating = false,
  updateProgress = null,
  updateError = null,
  onChangeView,
  onUpdateNow,
  onMediaFilterChange,
  onDriveMediaFilterChange,
  onAlbumChange,
  onResolveFolder,
  onSaveDestination,
  onSelectDestination,
  onOpenDestinationInDriveView,
  onTogglePinDestination,
  onDeleteDestination,
  onOpenOAuth,
}: LeftRailProps) {
  const [urlInput, setUrlInput] = useState("");
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [resolvedFolder, setResolvedFolder] = useState<ResolvedFolder | null>(
    null
  );
  const [resolvedSourceUrl, setResolvedSourceUrl] = useState("");
  const [folderError, setFolderError] = useState<string | null>(null);
  const [needsAuthPrompt, setNeedsAuthPrompt] = useState(false);
  const [bookmarkError, setBookmarkError] = useState<string | null>(null);

  useEffect(() => {
    if (authStatus.signedIn && needsAuthPrompt) {
      setNeedsAuthPrompt(false);
      setFolderError(null);
    }
  }, [authStatus.signedIn, needsAuthPrompt]);

  const counts = useMemo(() => {
    let videos = 0;
    let photos = 0;
    const albumCounts = new Map<string, number>();

    for (const item of mediaItems) {
      if (item.mediaType === "video") {
        videos += 1;
      } else {
        photos += 1;
      }
      const albumName = item.album || "Other";
      albumCounts.set(albumName, (albumCounts.get(albumName) ?? 0) + 1);
    }

    const albums: AlbumEntry[] = Array.from(albumCounts.entries())
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));

    return {
      all: mediaItems.length,
      videos,
      photos,
      albums,
    };
  }, [mediaItems]);

  const driveCounts = useMemo(() => {
    let videos = 0;
    let photos = 0;
    for (const item of driveMediaItems) {
      if (item.mediaType === "video") {
        videos += 1;
      } else {
        photos += 1;
      }
    }
    return {
      all: driveMediaItems.length,
      videos,
      photos,
    };
  }, [driveMediaItems]);

  async function validateFolderUrl(rawUrl: string) {
    const trimmed = rawUrl.trim();
    if (!trimmed) {
      setFolderError("Paste a Google Drive folder link or folder ID first.");
      setResolvedFolder(null);
      setNeedsAuthPrompt(false);
      return;
    }

    if (!authStatus.signedIn) {
      setResolvedFolder(null);
      setNeedsAuthPrompt(true);
      setFolderError(
        "Connect your Google Drive account to validate folder permissions."
      );
      return;
    }

    setChecking(true);
    setFolderError(null);
    setNeedsAuthPrompt(false);
    setResolvedFolder(null);

    try {
      const folder = await onResolveFolder(trimmed);
      setResolvedFolder(folder);
      setResolvedSourceUrl(folder.webViewLink || trimmed);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setFolderError(msg);
      if (/sign in|oauth|configured|expired/i.test(msg)) {
        setNeedsAuthPrompt(true);
      }
    } finally {
      setChecking(false);
    }
  }

  function handleFormSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    void validateFolderUrl(urlInput);
  }

  function handlePaste(e: ClipboardEvent<HTMLInputElement>) {
    const pasted = e.clipboardData.getData("text").trim();
    if (!pasted) {
      return;
    }
    if (looksLikeDriveUrl(pasted)) {
      e.preventDefault();
      setUrlInput(pasted);
      void validateFolderUrl(pasted);
    }
  }

  async function handleSaveResolved() {
    if (!resolvedFolder) {
      return;
    }
    setSaving(true);
    setFolderError(null);
    try {
      await onSaveDestination({
        folderId: resolvedFolder.folderId,
        driveName: resolvedFolder.name,
        url: resolvedSourceUrl,
        isSharedDrive: resolvedFolder.isSharedDrive,
      });
      setResolvedFolder(null);
      setResolvedSourceUrl("");
      setUrlInput("");
    } catch (err) {
      setFolderError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleTogglePin(dest: Destination) {
    setBookmarkError(null);
    try {
      await onTogglePinDestination(dest.id, !dest.pinned);
    } catch (err) {
      setBookmarkError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleDelete(dest: Destination) {
    setBookmarkError(null);
    try {
      await onDeleteDestination(dest.id);
    } catch (err) {
      setBookmarkError(err instanceof Error ? err.message : String(err));
    }
  }

  const showUpdateFooter = updateInfo?.updateAvailable === true;
  const isUpdating = Boolean(updating || updateProgress !== null);
  const totalBytes = updateProgress?.totalBytes ?? null;
  const updatePercent =
    updateProgress && totalBytes && totalBytes > 0
      ? Math.min(
          100,
          Math.round((updateProgress.downloadedBytes / totalBytes) * 100)
        )
      : null;
  const updateStatus = updateProgress?.status ?? "downloading";
  const isPostDownload =
    updateStatus === "verifying" ||
    updateStatus === "applying" ||
    updateStatus === "restarting";
  const progressBarWidth = isPostDownload
    ? 100
    : updatePercent !== null
      ? updatePercent
      : 15;

  return (
    <aside
      aria-label="Media filters and Drive targets"
      className="flex w-[256px] shrink-0 flex-col overflow-hidden border-r"
      style={{
        backgroundColor: "var(--bg-surface)",
        borderColor: "var(--border-subtle)",
      }}
    >
      <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-3.5">
        {/* Workspace View Switcher: Phone vs Google Drive */}
        {onChangeView && (
          <div
            role="tablist"
            aria-label="Library source"
            className="grid grid-cols-2 gap-1 rounded-md border border-[#262B36] bg-[#0D0F12] p-1"
          >
            <button
              type="button"
              role="tab"
              aria-selected={activeView === "phone"}
              onClick={() => onChangeView("phone")}
              className={`flex items-center justify-center gap-1.5 rounded px-2 py-1.5 text-xs font-medium transition-colors ${
                activeView === "phone"
                  ? "bg-[#2563EB] text-[#F3F5F8]"
                  : "text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
              }`}
            >
              <UsbIcon className="h-3.5 w-3.5 shrink-0" />
              <span>Phone</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeView === "drive"}
              onClick={() => onChangeView("drive")}
              className={`flex items-center justify-center gap-1.5 rounded px-2 py-1.5 text-xs font-medium transition-colors ${
                activeView === "drive"
                  ? "bg-[#2563EB] text-[#F3F5F8]"
                  : "text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
              }`}
            >
              <DriveFolderIcon className="h-3.5 w-3.5 shrink-0" />
              <span>Google Drive</span>
            </button>
          </div>
        )}

        {/* Active Library Filters */}
        {activeView === "drive" ? (
          <section aria-labelledby="rail-drive-media-heading">
            <h2
              id="rail-drive-media-heading"
              className="mb-2 px-1.5 text-xs font-semibold text-[#9AA3B2]"
            >
              Drive Media
            </h2>
            <div className="flex flex-col gap-1">
              <button
                type="button"
                aria-pressed={driveMediaFilter === "all"}
                onClick={() => onDriveMediaFilterChange?.("all")}
                className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                  driveMediaFilter === "all"
                    ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                    : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
                }`}
              >
                <span>All Drive Media</span>
                <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                  {driveCounts.all}
                </span>
              </button>

              <button
                type="button"
                aria-pressed={driveMediaFilter === "video"}
                onClick={() => onDriveMediaFilterChange?.("video")}
                className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                  driveMediaFilter === "video"
                    ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                    : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
                }`}
              >
                <span className="flex items-center gap-2">
                  <VideoIcon className="h-3.5 w-3.5 shrink-0" />
                  <span>Videos</span>
                </span>
                <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                  {driveCounts.videos}
                </span>
              </button>

              <button
                type="button"
                aria-pressed={driveMediaFilter === "photo"}
                onClick={() => onDriveMediaFilterChange?.("photo")}
                className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                  driveMediaFilter === "photo"
                    ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                    : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
                }`}
              >
                <span className="flex items-center gap-2">
                  <PhotoIcon className="h-3.5 w-3.5 shrink-0" />
                  <span>Photos</span>
                </span>
                <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                  {driveCounts.photos}
                </span>
              </button>
            </div>
          </section>
        ) : (
          <>
        {/* Phone Media */}
        <section aria-labelledby="rail-phone-media-heading">
          <h2
            id="rail-phone-media-heading"
            className="mb-2 px-1.5 text-xs font-semibold text-[#9AA3B2]"
          >
            Phone Media
          </h2>
          <div className="flex flex-col gap-1">
            <button
              type="button"
              aria-pressed={mediaFilter === "all" && activeAlbum === null}
              onClick={() => {
                onMediaFilterChange("all");
                onAlbumChange(null);
              }}
              className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                mediaFilter === "all" && activeAlbum === null
                  ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                  : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
              }`}
            >
              <span>All Media</span>
              <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                {counts.all}
              </span>
            </button>

            <button
              type="button"
              aria-pressed={mediaFilter === "video"}
              onClick={() => onMediaFilterChange("video")}
              className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                mediaFilter === "video"
                  ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                  : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
              }`}
            >
              <span className="flex items-center gap-2">
                <VideoIcon className="h-3.5 w-3.5 shrink-0" />
                <span>Videos</span>
              </span>
              <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                {counts.videos}
              </span>
            </button>

            <button
              type="button"
              aria-pressed={mediaFilter === "photo"}
              onClick={() => onMediaFilterChange("photo")}
              className={`flex items-center justify-between rounded-md border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                mediaFilter === "photo"
                  ? "border-[#3B82F6] bg-[#1C2028] text-[#F3F5F8]"
                  : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
              }`}
            >
              <span className="flex items-center gap-2">
                <PhotoIcon className="h-3.5 w-3.5 shrink-0" />
                <span>Photos</span>
              </span>
              <span className="tabular-nums text-[11px] text-[#9AA3B2]">
                {counts.photos}
              </span>
            </button>
          </div>
        </section>

        {/* Albums */}
        <section
          aria-labelledby="rail-albums-heading"
          className="border-t pt-4"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="mb-2 flex items-center justify-between px-1.5">
            <h2
              id="rail-albums-heading"
              className="text-xs font-semibold text-[#9AA3B2]"
            >
              Albums
            </h2>
            {activeAlbum !== null && (
              <button
                type="button"
                onClick={() => onAlbumChange(null)}
                className="text-[11px] font-medium text-[#60A5FA] hover:underline"
              >
                All
              </button>
            )}
          </div>

          {counts.albums.length === 0 ? (
            <p className="px-1.5 text-xs text-[#9AA3B2]">
              Albums appear after scanning a connected device.
            </p>
          ) : (
            <div className="flex max-h-48 flex-col gap-1 overflow-y-auto pr-0.5">
              {counts.albums.map((album) => {
                const isActive = activeAlbum === album.name;
                return (
                  <button
                    key={album.name}
                    type="button"
                    aria-pressed={isActive}
                    onClick={() => onAlbumChange(isActive ? null : album.name)}
                    className={`flex items-center justify-between gap-2 rounded-md border px-2.5 py-1.5 text-left text-xs transition-colors ${
                      isActive
                        ? "border-[#3B82F6] bg-[#1C2028] font-medium text-[#F3F5F8]"
                        : "border-transparent text-[#9AA3B2] hover:bg-[#1C2028] hover:text-[#F3F5F8]"
                    }`}
                  >
                    <span className="truncate">{album.name}</span>
                    <span className="tabular-nums shrink-0 text-[11px] text-[#9AA3B2]">
                      {album.count}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </section>
          </>
        )}

        {/* Drive Targets */}
        <section
          aria-labelledby="rail-drive-targets-heading"
          className="border-t pt-4"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <h2
            id="rail-drive-targets-heading"
            className="mb-2 px-1.5 text-xs font-semibold text-[#9AA3B2]"
          >
            Drive Targets
          </h2>

          <form onSubmit={handleFormSubmit} className="flex flex-col gap-2">
            <label htmlFor="drive-folder-url-input" className="sr-only">
              Paste Google Drive folder link
            </label>
            <div className="flex items-center gap-1.5">
              <input
                id="drive-folder-url-input"
                type="text"
                value={urlInput}
                onChange={(e) => {
                  setUrlInput(e.target.value);
                  if (folderError) {
                    setFolderError(null);
                    setNeedsAuthPrompt(false);
                  }
                }}
                onPaste={handlePaste}
                placeholder="Paste Drive folder link..."
                className="min-w-0 flex-1 rounded-md border border-[#262B36] bg-[#0D0F12] px-2.5 py-1.5 text-xs text-[#F3F5F8] placeholder:text-[#9AA3B2]"
              />
              <button
                type="submit"
                disabled={checking || !urlInput.trim()}
                className="shrink-0 rounded-md border border-[#262B36] bg-[#1C2028] px-2.5 py-1.5 text-xs font-medium text-[#F3F5F8] transition-colors hover:border-[#3B82F6] disabled:opacity-50"
              >
                {checking ? "..." : "Check"}
              </button>
            </div>
          </form>

          {folderError && (
            <div
              role="alert"
              className="mt-2.5 rounded-md border border-[#EF4444] bg-[#1C2028] p-2.5 text-xs text-[#F3F5F8]"
            >
              <div className="flex items-start gap-2">
                <AlertIcon className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[#EF4444]" />
                <p className="m-0 leading-relaxed">{folderError}</p>
              </div>
              {needsAuthPrompt && (
                <button
                  type="button"
                  onClick={onOpenOAuth}
                  className="mt-2 w-full rounded bg-[#2563EB] px-2.5 py-1.5 text-xs font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8]"
                >
                  Connect Google Drive
                </button>
              )}
            </div>
          )}

          {resolvedFolder && (
            <div
              className="mt-2.5 rounded-md border border-[#3B82F6] bg-[#1C2028] p-2.5"
              aria-live="polite"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="flex min-w-0 items-start gap-2">
                  <DriveFolderIcon className="mt-0.5 h-4 w-4 shrink-0 text-[#3B82F6]" />
                  <div className="min-w-0">
                    <div className="truncate text-xs font-semibold text-[#F3F5F8]">
                      {resolvedFolder.name}
                    </div>
                    {resolvedFolder.isSharedDrive && (
                      <span className="mt-1 inline-block rounded border border-[#262B36] bg-[#14171D] px-1.5 py-0.5 text-[10px] font-medium text-[#9AA3B2]">
                        Shared Drive
                      </span>
                    )}
                  </div>
                </div>
                <button
                  type="button"
                  aria-label="Dismiss folder preview"
                  onClick={() => setResolvedFolder(null)}
                  className="rounded p-0.5 text-[#9AA3B2] hover:text-[#F3F5F8]"
                >
                  <CloseIcon className="h-3.5 w-3.5" />
                </button>
              </div>

              <button
                type="button"
                disabled={saving}
                onClick={() => void handleSaveResolved()}
                className="mt-2.5 w-full rounded bg-[#2563EB] px-2.5 py-1.5 text-xs font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8] disabled:opacity-50"
              >
                {saving ? "Saving..." : "Save & Use"}
              </button>
            </div>
          )}

          {bookmarkError && (
            <p role="alert" className="mt-2 text-xs text-[#EF4444]">
              {bookmarkError}
            </p>
          )}

          <div className="mt-3 flex flex-col gap-1.5">
            {destinations.length === 0 ? (
              <p className="rounded-md border border-dashed border-[#262B36] px-2.5 py-3 text-xs leading-relaxed text-[#9AA3B2]">
                Paste any Google Drive folder link above to save a destination.
              </p>
            ) : (
              destinations.map((dest) => {
                const displayName = dest.customLabel || dest.driveName;
                const isActive = dest.id === activeDestinationId;
                return (
                  <div
                    key={dest.id}
                    className={`flex items-center gap-1 rounded-md border p-1.5 transition-colors ${
                      isActive
                        ? "border-[#3B82F6] bg-[#1C2028]"
                        : "border-[#262B36] bg-[#14171D] hover:bg-[#1C2028]"
                    }`}
                  >
                    <button
                      type="button"
                      aria-pressed={isActive}
                      onClick={() => onSelectDestination(dest.id)}
                      className="flex min-w-0 flex-1 items-center gap-2 rounded px-1 py-0.5 text-left"
                    >
                      <DriveFolderIcon
                        className={`h-4 w-4 shrink-0 ${
                          isActive ? "text-[#3B82F6]" : "text-[#9AA3B2]"
                        }`}
                      />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-xs font-medium text-[#F3F5F8]">
                          {displayName}
                        </span>
                        {dest.isSharedDrive && (
                          <span className="block text-[10px] text-[#9AA3B2]">
                            Shared Drive
                          </span>
                        )}
                      </span>
                    </button>

                    <div className="flex shrink-0 items-center gap-0.5">
                      {onOpenDestinationInDriveView && activeView === "phone" && (
                        <button
                          type="button"
                          aria-label={`Browse ${displayName} in app`}
                          title="Browse folder in app"
                          onClick={() => onOpenDestinationInDriveView(dest.id)}
                          className="rounded p-1 text-[#9AA3B2] transition-colors hover:bg-[#14171D] hover:text-[#3B82F6]"
                        >
                          <ExpandIcon className="h-3.5 w-3.5" />
                        </button>
                      )}

                      <button
                        type="button"
                        aria-label={
                          dest.pinned
                            ? `Unpin ${displayName}`
                            : `Pin ${displayName}`
                        }
                        aria-pressed={dest.pinned}
                        title={dest.pinned ? "Unpin bookmark" : "Pin bookmark"}
                        onClick={() => void handleTogglePin(dest)}
                        className={`rounded p-1 transition-colors ${
                          dest.pinned
                            ? "text-[#F59E0B] hover:bg-[#14171D]"
                            : "text-[#9AA3B2] hover:bg-[#14171D] hover:text-[#F3F5F8]"
                        }`}
                      >
                        <PinIcon className="h-3.5 w-3.5" />
                      </button>

                      <button
                        type="button"
                        aria-label={`Open ${displayName} in Google Drive`}
                        title="Open in Google Drive"
                        onClick={() => void openExternalUrl(dest.url)}
                        className="rounded p-1 text-[#9AA3B2] transition-colors hover:bg-[#14171D] hover:text-[#F3F5F8]"
                      >
                        <ExternalLinkIcon className="h-3.5 w-3.5" />
                      </button>

                      <button
                        type="button"
                        aria-label={`Delete ${displayName}`}
                        title="Remove destination"
                        onClick={() => void handleDelete(dest)}
                        className="rounded p-1 text-[#9AA3B2] transition-colors hover:bg-[#14171D] hover:text-[#EF4444]"
                      >
                        <TrashIcon className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </section>
      </div>

      {showUpdateFooter && updateInfo && (
        <div className="shrink-0 border-t border-[var(--border-subtle)] p-3.5">
          {updateError && (
            <div
              role="alert"
              className="mb-2 rounded-[var(--radius-md)] border border-[var(--status-error)] bg-[var(--bg-elevated)] p-2 text-[11px] leading-relaxed text-[var(--text-primary)]"
            >
              <div className="flex items-start gap-1.5">
                <AlertIcon className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--status-error)]" />
                <p className="m-0 min-w-0 break-words">{updateError}</p>
              </div>
              <button
                type="button"
                onClick={() => void openExternalUrl(updateInfo.releaseUrl)}
                className="mt-1.5 inline-flex items-center gap-1 font-medium text-[var(--accent)] hover:underline"
              >
                <span>View on GitHub</span>
                <ExternalLinkIcon className="h-3 w-3 shrink-0" />
              </button>
            </div>
          )}

          <button
            type="button"
            disabled={isUpdating}
            title={`Update to CableDrive v${updateInfo.latestVersion}`}
            onClick={() => void onUpdateNow?.()}
            className="flex w-full items-center justify-between gap-2 rounded-[var(--radius-md)] bg-[var(--accent)] px-3 py-2 text-xs font-semibold text-white transition-colors hover:bg-[var(--accent-hover)] disabled:opacity-75"
          >
            {isUpdating ? (
              <span className="flex items-center gap-2">
                <UpdateIcon className="h-3.5 w-3.5 shrink-0" />
                {updateStatus === "verifying" ? (
                  <span>Verifying...</span>
                ) : updateStatus === "restarting" ? (
                  <span>Restarting...</span>
                ) : updateStatus === "applying" ? (
                  <span>Applying...</span>
                ) : updatePercent !== null ? (
                  <span>
                    Updating{" "}
                    <span className="tabular-nums">{updatePercent}%</span>...
                  </span>
                ) : (
                  <span>Updating...</span>
                )}
              </span>
            ) : (
              <>
                <span className="flex items-center gap-2">
                  <UpdateIcon className="h-3.5 w-3.5 shrink-0" />
                  <span>Update Now</span>
                </span>
                <span className="rounded bg-white/15 px-1.5 py-0.5 text-[11px] font-medium text-white">
                  v<span className="tabular-nums">{updateInfo.latestVersion}</span>
                </span>
              </>
            )}
          </button>

          {isUpdating && (
            <div
              role="progressbar"
              aria-label="Update download progress"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={
                updatePercent ?? (isPostDownload ? 100 : undefined)
              }
              className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-[var(--bg-canvas)]"
            >
              <div
                className="h-full bg-[var(--accent)] transition-[width] duration-150"
                style={{ width: `${progressBarWidth}%` }}
              />
            </div>
          )}
        </div>
      )}
    </aside>
  );
}
