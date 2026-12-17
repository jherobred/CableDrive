import { useCallback, useEffect } from "react";
import { CloseIcon } from "./components/Icons";
import { LeftRail } from "./components/LeftRail";
import { MediaGallery } from "./components/MediaGallery";
import { QuickPreviewModal } from "./components/QuickPreviewModal";
import { TopBar } from "./components/TopBar";
import { AppStoreProvider, useAppStore } from "./store/useAppStore";

function PlaceholderNoticeDialog({
  title,
  body,
  onClose,
}: {
  title: string;
  body: string;
  onClose: () => void;
}) {
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  return (
    <div
      role="presentation"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-[#0D0F12]/80 p-6"
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="slot-dialog-title"
        className="w-full max-w-md rounded-lg border border-[#262B36] bg-[#14171D] p-5"
      >
        <div className="flex items-center justify-between gap-3">
          <h2 id="slot-dialog-title" className="text-sm font-semibold text-[#F3F5F8]">
            {title}
          </h2>
          <button
            type="button"
            aria-label="Close dialog"
            onClick={onClose}
            className="rounded border border-[#262B36] bg-[#1C2028] p-1 text-[#9AA3B2] hover:text-[#F3F5F8]"
          >
            <CloseIcon className="h-4 w-4" />
          </button>
        </div>
        <p className="mt-2.5 text-xs leading-relaxed text-[#9AA3B2]">{body}</p>
      </div>
    </div>
  );
}

function StudioShell() {
  const store = useAppStore();
  const { setPreviewItem, toggleSelectItem, setOAuthOpen, setSettingsOpen } =
    store;

  const handleClosePreview = useCallback(() => {
    setPreviewItem(null);
  }, [setPreviewItem]);

  const handleTogglePreviewSelect = useCallback(
    (id: string) => {
      toggleSelectItem(id);
    },
    [toggleSelectItem]
  );

  const handleCloseOAuth = useCallback(() => {
    setOAuthOpen(false);
  }, [setOAuthOpen]);

  const handleCloseSettings = useCallback(() => {
    setSettingsOpen(false);
  }, [setSettingsOpen]);

  return (
    <div
      className="flex h-screen flex-col overflow-hidden"
      style={{
        backgroundColor: "var(--bg-canvas)",
        color: "var(--text-primary)",
      }}
    >
      <TopBar
        devices={store.devices}
        activeDevice={store.activeDevice}
        refreshingDevices={store.refreshingDevices}
        authStatus={store.authStatus}
        onSelectDevice={store.setActiveDeviceId}
        onRefreshDevices={() => void store.refreshDevicesAction()}
        onOpenOAuth={() => store.setOAuthOpen(true)}
        onOpenSettings={() => store.setSettingsOpen(true)}
      />

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <LeftRail
          mediaItems={store.mediaItems}
          mediaFilter={store.mediaFilter}
          activeAlbum={store.activeAlbum}
          destinations={store.destinations}
          activeDestinationId={store.activeDestinationId}
          authStatus={store.authStatus}
          onMediaFilterChange={store.setMediaFilter}
          onAlbumChange={store.setActiveAlbum}
          onResolveFolder={store.resolveFolderAction}
          onSaveDestination={store.saveDestinationAction}
          onSelectDestination={store.setActiveDestinationId}
          onTogglePinDestination={store.togglePinDestinationAction}
          onDeleteDestination={store.deleteDestinationAction}
          onOpenOAuth={() => store.setOAuthOpen(true)}
        />

        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          <MediaGallery
            device={store.activeDevice}
            items={store.mediaItems}
            scanning={store.scanning}
            scanProgress={store.scanProgress}
            scanError={store.scanError}
            selectedIds={store.selectedIds}
            activeAlbum={store.activeAlbum}
            mediaFilter={store.mediaFilter}
            searchQuery={store.searchQuery}
            sortBy={store.sortBy}
            thumbnailUrls={store.thumbnailUrls}
            onMediaFilterChange={store.setMediaFilter}
            onSearchQueryChange={store.setSearchQuery}
            onSortByChange={store.setSortBy}
            onToggleSelectItem={store.toggleSelectItem}
            onToggleSelectDay={store.toggleSelectDay}
            onSelectAll={store.selectAllVisible}
            onClearSelection={store.clearSelection}
            onResetFilters={store.resetFilters}
            onRefreshDevice={() => void store.refreshDevicesAction()}
            onRescanDevice={() => void store.rescanActiveDevice()}
            onRequestThumbnail={store.requestThumbnailForItem}
            onOpenPreview={store.setPreviewItem}
          />
        </main>
      </div>

      <QuickPreviewModal
        item={store.previewItem}
        thumbnailUrl={
          store.previewItem ? store.thumbnailUrls[store.previewItem.id] : null
        }
        selected={
          store.previewItem ? store.selectedIds.has(store.previewItem.id) : false
        }
        onToggleSelect={handleTogglePreviewSelect}
        onClose={handleClosePreview}
      />

      {/* Task 9 replaces these modal slots with OAuthSetupModal, SettingsModal, ActionDock, and TransferQueueDrawer */}
      {store.modals.oauthOpen && (
        <PlaceholderNoticeDialog
          title="Google Drive Account"
          body="Google OAuth setup wizard will open here once wired in the next step."
          onClose={handleCloseOAuth}
        />
      )}

      {store.modals.settingsOpen && (
        <PlaceholderNoticeDialog
          title="CableDrive Settings"
          body="Settings panel will open here once wired in the next step."
          onClose={handleCloseSettings}
        />
      )}
    </div>
  );
}

export default function App() {
  return (
    <AppStoreProvider>
      <StudioShell />
    </AppStoreProvider>
  );
}
