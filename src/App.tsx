import { useCallback, useEffect, useMemo } from "react";
import { ActionDock } from "./components/ActionDock";
import { DriveGallery } from "./components/DriveGallery";
import { AlertIcon, CloseIcon } from "./components/Icons";
import { LeftRail } from "./components/LeftRail";
import { MediaGallery } from "./components/MediaGallery";
import { OAuthSetupModal } from "./components/OAuthSetupModal";
import { QuickPreviewModal } from "./components/QuickPreviewModal";
import { SettingsModal } from "./components/SettingsModal";
import { TopBar } from "./components/TopBar";
import { TransferQueueDrawer } from "./components/TransferQueueDrawer";
import { AppStoreProvider, useAppStore } from "./store/useAppStore";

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

function StudioShell() {
  const store = useAppStore();
  const {
    activeView,
    setPreviewItem,
    setDrivePreviewItem,
    toggleSelectItem,
    setOAuthOpen,
    setSettingsOpen,
    setQueueOpen,
    selectAllVisible,
    clearSelection,
    modals,
    previewItem,
    drivePreviewItem,
    filteredMediaItems,
    selectedIds,
  } = store;

  const pausedCount = store.transfers.filter(
    (task) => task.state === "paused"
  ).length;
  const visibleMediaBytes = useMemo(
    () =>
      filteredMediaItems.reduce((sum, item) => sum + item.sizeBytes, 0),
    [filteredMediaItems]
  );
  const showTopRecoveryStrip =
    !modals.queueOpen && pausedCount > 0 && !store.recoveryBannerDismissed;

  const handleClosePreview = useCallback(() => {
    setPreviewItem(null);
  }, [setPreviewItem]);

  const handleCloseDrivePreview = useCallback(() => {
    setDrivePreviewItem(null);
  }, [setDrivePreviewItem]);

  const handleTogglePreviewSelect = useCallback(
    (id: string) => {
      toggleSelectItem(id);
    },
    [toggleSelectItem]
  );

  const handleOpenOAuth = useCallback(() => {
    setOAuthOpen(true);
  }, [setOAuthOpen]);

  const handleCloseOAuth = useCallback(() => {
    setOAuthOpen(false);
  }, [setOAuthOpen]);

  const handleOpenSettings = useCallback(() => {
    setSettingsOpen(true);
  }, [setSettingsOpen]);

  const handleCloseSettings = useCallback(() => {
    setSettingsOpen(false);
  }, [setSettingsOpen]);

  const handleCloseQueue = useCallback(() => {
    setQueueOpen(false);
  }, [setQueueOpen]);

  const handleToggleQueue = useCallback(() => {
    setQueueOpen(!modals.queueOpen);
  }, [modals.queueOpen, setQueueOpen]);

  useEffect(() => {
    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      const anyModalOpen =
        modals.oauthOpen ||
        modals.settingsOpen ||
        previewItem !== null ||
        drivePreviewItem !== null;
      if (anyModalOpen) {
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        if (
          activeView !== "phone" ||
          isEditableElement(e.target) ||
          filteredMediaItems.length === 0
        ) {
          return;
        }
        e.preventDefault();
        selectAllVisible();
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        setSettingsOpen(true);
        return;
      }

      if (
        e.key === "Escape" &&
        !modals.queueOpen &&
        selectedIds.size > 0 &&
        !isEditableElement(e.target)
      ) {
        clearSelection();
      }
    };

    window.addEventListener("keydown", handleGlobalKeyDown);
    return () => window.removeEventListener("keydown", handleGlobalKeyDown);
  }, [
    activeView,
    clearSelection,
    drivePreviewItem,
    filteredMediaItems.length,
    modals.oauthOpen,
    modals.queueOpen,
    modals.settingsOpen,
    previewItem,
    selectAllVisible,
    selectedIds.size,
    setSettingsOpen,
  ]);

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
        onOpenOAuth={handleOpenOAuth}
        onOpenSettings={handleOpenSettings}
      />

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <LeftRail
          activeView={store.activeView}
          mediaItems={store.mediaItems}
          driveMediaItems={store.driveMediaItems}
          mediaFilter={store.mediaFilter}
          driveMediaFilter={store.driveMediaFilter}
          activeAlbum={store.activeAlbum}
          destinations={store.destinations}
          activeDestinationId={store.activeDestinationId}
          authStatus={store.authStatus}
          updateInfo={store.updateInfo}
          updating={store.updatingUpdate}
          updateProgress={store.updateProgress}
          updateError={store.updateError}
          onChangeView={store.setActiveView}
          onUpdateNow={store.installUpdateAction}
          onMediaFilterChange={store.setMediaFilter}
          onDriveMediaFilterChange={store.setDriveMediaFilter}
          onAlbumChange={store.setActiveAlbum}
          onResolveFolder={store.resolveFolderAction}
          onSaveDestination={store.saveDestinationAction}
          onSelectDestination={store.setActiveDestinationId}
          onOpenDestinationInDriveView={store.openDriveDestinationAction}
          onTogglePinDestination={store.togglePinDestinationAction}
          onDeleteDestination={store.deleteDestinationAction}
          onOpenOAuth={handleOpenOAuth}
        />

        <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          {showTopRecoveryStrip && (
            <div
              role="status"
              className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--status-warn)] bg-[var(--bg-elevated)] px-4 py-2 text-xs text-[var(--text-primary)]"
            >
              <div className="flex min-w-0 items-center gap-2">
                <AlertIcon className="h-4 w-4 shrink-0 text-[var(--status-warn)]" />
                <span>
                  {`${pausedCount} unfinished ${
                    pausedCount === 1 ? "transfer" : "transfers"
                  } ready to resume`}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <button
                  type="button"
                  onClick={() => void store.resumeAllTransfersAction()}
                  className="rounded bg-[var(--accent-hover)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))]"
                >
                  Resume All
                </button>
                <button
                  type="button"
                  onClick={() => setQueueOpen(true)}
                  className="rounded border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                >
                  View Queue
                </button>
                <button
                  type="button"
                  aria-label="Dismiss unfinished transfers notice"
                  onClick={store.dismissRecoveryBanner}
                  className="rounded p-1 text-[var(--text-secondary)] hover:bg-[var(--bg-surface)] hover:text-[var(--text-primary)]"
                >
                  <CloseIcon className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          )}

          {store.uploadError && (
            <div
              role="alert"
              className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--status-error)] bg-[var(--bg-elevated)] px-4 py-2 text-xs text-[var(--text-primary)]"
            >
              <div className="flex min-w-0 items-center gap-2">
                <AlertIcon className="h-4 w-4 shrink-0 text-[var(--status-error)]" />
                <span>{store.uploadError}</span>
              </div>
              <button
                type="button"
                aria-label="Dismiss upload error"
                onClick={store.clearUploadError}
                className="rounded p-1 text-[var(--text-secondary)] hover:bg-[var(--bg-surface)] hover:text-[var(--text-primary)]"
              >
                <CloseIcon className="h-3.5 w-3.5" />
              </button>
            </div>
          )}

          {store.activeView === "drive" ? (
            <DriveGallery
              authStatus={store.authStatus}
              destination={store.activeDestination}
              items={store.driveMediaItems}
              loading={store.driveLoading}
              loadingMore={store.driveLoadingMore}
              hasMore={store.driveNextPageToken !== null}
              error={store.driveError}
              mediaFilter={store.driveMediaFilter}
              searchQuery={store.driveSearchQuery}
              sortBy={store.driveSortBy}
              groupByDate={store.groupByDate}
              thumbnailUrls={store.driveThumbnailUrls}
              onMediaFilterChange={store.setDriveMediaFilter}
              onSearchQueryChange={store.setDriveSearchQuery}
              onSortByChange={store.setDriveSortBy}
              onToggleGroupByDate={store.setGroupByDate}
              onResetFilters={store.resetDriveFilters}
              onRefresh={() => void store.refreshDriveFolderAction()}
              onLoadMore={() => void store.loadMoreDriveMediaAction()}
              onRequestThumbnail={store.requestDriveThumbnailForItem}
              onOpenPreview={store.setDrivePreviewItem}
              onOpenOAuth={handleOpenOAuth}
            />
          ) : (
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
              groupByDate={store.groupByDate}
              thumbnailUrls={store.thumbnailUrls}
              onMediaFilterChange={store.setMediaFilter}
              onSearchQueryChange={store.setSearchQuery}
              onSortByChange={store.setSortBy}
              onToggleGroupByDate={store.setGroupByDate}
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
          )}
        </main>
      </div>

      <TransferQueueDrawer
        open={modals.queueOpen}
        transfers={store.transfers}
        transferSpeeds={store.transferSpeeds}
        activeDestination={store.activeDestination}
        onClose={handleCloseQueue}
        onPause={store.pauseTransferAction}
        onResume={store.resumeTransferAction}
        onRetry={store.retryTransferAction}
        onCancel={store.cancelTransferAction}
        onPauseAll={store.pauseAllTransfersAction}
        onResumeAll={store.resumeAllTransfersAction}
        onCancelAll={store.cancelAllTransfersAction}
        onRetryAllFailed={store.retryAllFailedTransfersAction}
        onClearFinished={store.clearCompletedTransfersAction}
        onClearCancelled={store.clearCancelledTransfersAction}
      />

      <ActionDock
        selectedCount={store.selectedIds.size}
        selectedBytes={store.selectedBytes}
        visibleMediaCount={filteredMediaItems.length}
        visibleMediaBytes={visibleMediaBytes}
        destinations={store.destinations}
        activeDestinationId={store.activeDestinationId}
        skipDuplicates={store.settings.skipDuplicates}
        deleteAfterUpload={store.deleteAfterUpload}
        activeView={store.activeView}
        authStatus={store.authStatus}
        transfers={store.transfers}
        queueOpen={modals.queueOpen}
        uploading={store.uploading}
        onClearSelection={store.clearSelection}
        onSelectAllVisible={store.selectAllVisible}
        onSelectDestination={store.setActiveDestinationId}
        onToggleSkipDuplicates={(skip) =>
          void store.toggleSkipDuplicatesAction(skip)
        }
        onToggleDeleteAfterUpload={store.setDeleteAfterUpload}
        onToggleQueue={handleToggleQueue}
        onStartUpload={store.startUploadAction}
        onUploadAllVisible={store.uploadAllVisibleAction}
        onRequireAuth={handleOpenOAuth}
      />

      <QuickPreviewModal
        item={previewItem}
        items={filteredMediaItems}
        thumbnailUrl={
          previewItem ? store.thumbnailUrls[previewItem.id] : null
        }
        selected={
          previewItem ? store.selectedIds.has(previewItem.id) : false
        }
        onToggleSelect={handleTogglePreviewSelect}
        onSelectItem={setPreviewItem}
        onRefreshThumbnail={store.refreshThumbnail}
        onClose={handleClosePreview}
      />

      <QuickPreviewModal
        item={drivePreviewItem}
        items={store.filteredDriveMediaItems}
        thumbnailUrl={
          drivePreviewItem
            ? store.driveThumbnailUrls[drivePreviewItem.id]
            : null
        }
        destinationName={
          store.activeDestination
            ? store.activeDestination.customLabel ||
              store.activeDestination.driveName
            : null
        }
        onSelectItem={setDrivePreviewItem}
        onClose={handleCloseDrivePreview}
      />

      <OAuthSetupModal
        open={modals.oauthOpen}
        authStatus={store.authStatus}
        onClose={handleCloseOAuth}
        onImportClientJson={store.importOAuthClientJsonAction}
        onSaveClientManual={store.saveOAuthClientManualAction}
        onStartSignIn={store.startGoogleSignInAction}
        onSignOut={store.signOutGoogleAction}
        onResetConfig={store.resetOAuthConfigAction}
      />

      <SettingsModal
        open={modals.settingsOpen}
        settings={store.settings}
        toolStatus={store.toolStatus}
        stagingFreeBytes={store.stagingFreeBytes}
        authStatus={store.authStatus}
        updateInfo={store.updateInfo}
        checkingUpdate={store.checkingUpdate}
        updatingUpdate={store.updatingUpdate}
        updateCheckError={store.updateError}
        onCheckForUpdate={store.checkForUpdateAction}
        onUpdateNow={store.installUpdateAction}
        onClose={handleCloseSettings}
        onSaveSettings={store.saveSettingsAction}
        onClearThumbnailCache={store.clearThumbnailCacheAction}
        onOpenOAuth={handleOpenOAuth}
      />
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
