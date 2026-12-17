import {
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  clearThumbnailCache,
  DEFAULT_AUTH_STATUS,
  DEFAULT_SETTINGS,
  DEFAULT_TOOL_STATUS,
  deleteDestination,
  getAuthStatus,
  getDevices,
  getSettings,
  getStagingFreeBytes,
  getToolStatus,
  listDestinations,
  listTransfers,
  onDeviceChanged,
  onScanProgress,
  onTransferProgress,
  refreshDevices,
  requestThumbnail,
  resolveDriveFolder,
  saveDestination,
  scanDeviceMedia,
  togglePinDestination,
  type SaveDestinationInput,
} from "../api/tauri";
import type {
  AppSettings,
  AuthStatus,
  Destination,
  DeviceInfo,
  MediaItem,
  ResolvedFolder,
  ScanProgressEvent,
  ToolStatus,
  TransferTask,
} from "../types/cabledrive";
import {
  filterAndSortMedia,
  type MediaFilter,
  type MediaSortBy,
} from "../utils/format";

export interface AppModalsState {
  oauthOpen: boolean;
  settingsOpen: boolean;
  queueOpen: boolean;
}

export interface TransferSpeedEntry {
  speedBps: number;
  etaSeconds: number | null;
}

export interface AppStoreContextValue {
  devices: DeviceInfo[];
  activeDeviceId: string | null;
  activeDevice: DeviceInfo | null;
  mediaItems: MediaItem[];
  filteredMediaItems: MediaItem[];
  scanProgress: ScanProgressEvent | null;
  scanning: boolean;
  scanError: string | null;
  refreshingDevices: boolean;
  selectedIds: Set<string>;
  activeAlbum: string | null;
  mediaFilter: MediaFilter;
  searchQuery: string;
  sortBy: MediaSortBy;
  destinations: Destination[];
  activeDestinationId: string | null;
  authStatus: AuthStatus;
  transfers: TransferTask[];
  transferSpeeds: Record<string, TransferSpeedEntry>;
  settings: AppSettings;
  toolStatus: ToolStatus;
  stagingFreeBytes: number;
  previewItem: MediaItem | null;
  modals: AppModalsState;
  thumbnailUrls: Record<string, string | null>;
  setActiveDeviceId: (id: string | null) => void;
  refreshDevicesAction: () => Promise<void>;
  rescanActiveDevice: () => Promise<void>;
  setActiveAlbum: (album: string | null) => void;
  setMediaFilter: (filter: MediaFilter) => void;
  setSearchQuery: (query: string) => void;
  setSortBy: (sort: MediaSortBy) => void;
  resetFilters: () => void;
  toggleSelectItem: (id: string, shiftKey?: boolean) => void;
  toggleSelectDay: (ids: string[]) => void;
  selectAllVisible: () => void;
  clearSelection: () => void;
  requestThumbnailForItem: (item: MediaItem) => void;
  clearThumbnailCacheAction: () => Promise<number>;
  resolveFolderAction: (url: string) => Promise<ResolvedFolder>;
  saveDestinationAction: (input: SaveDestinationInput) => Promise<Destination>;
  deleteDestinationAction: (id: string) => Promise<void>;
  togglePinDestinationAction: (id: string, pinned: boolean) => Promise<void>;
  setActiveDestinationId: (id: string | null) => void;
  setPreviewItem: (item: MediaItem | null) => void;
  setOAuthOpen: (open: boolean) => void;
  setSettingsOpen: (open: boolean) => void;
  setQueueOpen: (open: boolean) => void;
  setAuthStatus: (status: AuthStatus) => void;
  setSettings: (settings: AppSettings) => void;
  setTransfers: (transfers: TransferTask[]) => void;
  refreshAuthStatus: () => Promise<AuthStatus>;
  refreshDestinations: () => Promise<Destination[]>;
  refreshTransfers: () => Promise<TransferTask[]>;
  refreshSettings: () => Promise<AppSettings>;
  refreshStagingFreeBytes: () => Promise<number>;
  refreshToolStatus: () => Promise<ToolStatus>;
}

const MAX_CONCURRENT_THUMBS = 4;
const MAX_PENDING_THUMBS = 40;

const AppStoreContext = createContext<AppStoreContextValue | null>(null);

function pickPreferredDeviceId(
  devices: DeviceInfo[],
  currentId: string | null
): string | null {
  if (devices.length === 0) {
    return null;
  }
  if (currentId && devices.some((d) => d.id === currentId)) {
    return currentId;
  }
  const connected = devices.find((d) => d.state === "connected");
  return (connected ?? devices[0]).id;
}

export function AppStoreProvider({ children }: { children: ReactNode }) {
  const [devices, setDevices] = useState<DeviceInfo[]>([]);
  const [activeDeviceId, setActiveDeviceId] = useState<string | null>(null);
  const [mediaItems, setMediaItems] = useState<MediaItem[]>([]);
  const [scanProgress, setScanProgress] = useState<ScanProgressEvent | null>(null);
  const [scanning, setScanning] = useState(false);
  const [scanError, setScanError] = useState<string | null>(null);
  const [refreshingDevices, setRefreshingDevices] = useState(false);

  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [activeAlbum, setActiveAlbum] = useState<string | null>(null);
  const [mediaFilter, setMediaFilter] = useState<MediaFilter>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [sortBy, setSortBy] = useState<MediaSortBy>("newest");

  const [destinations, setDestinations] = useState<Destination[]>([]);
  const [activeDestinationId, setActiveDestinationId] = useState<string | null>(null);
  const [authStatus, setAuthStatus] = useState<AuthStatus>(DEFAULT_AUTH_STATUS);
  const [transfers, setTransfersState] = useState<TransferTask[]>([]);
  const [transferSpeeds, setTransferSpeeds] = useState<Record<string, TransferSpeedEntry>>({});
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [toolStatus, setToolStatus] = useState<ToolStatus>(DEFAULT_TOOL_STATUS);
  const [stagingFreeBytes, setStagingFreeBytes] = useState<number>(0);

  const [previewItem, setPreviewItem] = useState<MediaItem | null>(null);
  const [modals, setModals] = useState<AppModalsState>({
    oauthOpen: false,
    settingsOpen: false,
    queueOpen: false,
  });

  const [thumbnailUrls, setThumbnailUrls] = useState<Record<string, string | null>>({});

  const activeDeviceIdRef = useRef<string | null>(null);
  activeDeviceIdRef.current = activeDeviceId;

  const transfersRef = useRef<TransferTask[]>([]);
  const syncingTransfersRef = useRef(false);

  const setTransfers = useCallback((nextTransfers: TransferTask[]) => {
    transfersRef.current = nextTransfers;
    setTransfersState(nextTransfers);
  }, []);

  const lastAnchorIdRef = useRef<string | null>(null);
  const scanSeqRef = useRef(0);
  const lastScannedKeyRef = useRef<string | null>(null);

  const thumbEpochRef = useRef(0);
  const thumbUrlsRef = useRef<Record<string, string | null>>({});
  const thumbInFlightRef = useRef<Set<string>>(new Set());
  const thumbQueueRef = useRef<Map<string, MediaItem>>(new Map());
  const activeThumbWorkersRef = useRef(0);

  const resetThumbnails = useCallback(() => {
    thumbEpochRef.current += 1;
    thumbUrlsRef.current = {};
    thumbInFlightRef.current.clear();
    thumbQueueRef.current.clear();
    setThumbnailUrls({});
  }, []);

  const activeDevice = useMemo(
    () => devices.find((d) => d.id === activeDeviceId) ?? null,
    [devices, activeDeviceId]
  );

  const filteredMediaItems = useMemo(
    () =>
      filterAndSortMedia(mediaItems, {
        activeAlbum,
        mediaFilter,
        searchQuery,
        sortBy,
      }),
    [mediaItems, activeAlbum, mediaFilter, searchQuery, sortBy]
  );

  const runScanForDevice = useCallback(
    async (deviceId: string) => {
      const seq = ++scanSeqRef.current;
      setScanning(true);
      setScanError(null);
      setScanProgress({ scanned: 0, folder: "" });

      try {
        const items = await scanDeviceMedia(deviceId);
        if (seq !== scanSeqRef.current || activeDeviceIdRef.current !== deviceId) {
          return;
        }
        setMediaItems(items);
        setSelectedIds(new Set());
        lastAnchorIdRef.current = null;
        resetThumbnails();
      } catch (err) {
        if (seq !== scanSeqRef.current || activeDeviceIdRef.current !== deviceId) {
          return;
        }
        setScanError(err instanceof Error ? err.message : String(err));
      } finally {
        if (seq === scanSeqRef.current) {
          setScanning(false);
          setScanProgress(null);
        }
      }
    },
    [resetThumbnails]
  );

  useEffect(() => {
    if (!activeDevice || activeDevice.state !== "connected") {
      lastScannedKeyRef.current = null;
      scanSeqRef.current += 1;
      setScanning(false);
      setScanProgress(null);
      setScanError(null);
      setMediaItems([]);
      setSelectedIds(new Set());
      lastAnchorIdRef.current = null;
      resetThumbnails();
      return;
    }

    const scanKey = `${activeDevice.id}:${activeDevice.transport}:${activeDevice.state}`;
    if (lastScannedKeyRef.current === scanKey) {
      return;
    }
    lastScannedKeyRef.current = scanKey;
    void runScanForDevice(activeDevice.id);
  }, [activeDevice, resetThumbnails, runScanForDevice]);

  const applyDevicesUpdate = useCallback((nextDevices: DeviceInfo[]) => {
    setDevices(nextDevices);
    setActiveDeviceId((prev) => pickPreferredDeviceId(nextDevices, prev));
  }, []);

  const refreshAuthStatus = useCallback(async () => {
    const status = await getAuthStatus();
    setAuthStatus(status);
    return status;
  }, []);

  const refreshDestinations = useCallback(async () => {
    const list = await listDestinations();
    setDestinations(list);
    setActiveDestinationId((prev) => {
      if (prev && list.some((d) => d.id === prev)) {
        return prev;
      }
      return list[0]?.id ?? null;
    });
    return list;
  }, []);

  const refreshTransfers = useCallback(async () => {
    const list = await listTransfers();
    setTransfers(list);
    return list;
  }, [setTransfers]);

  const refreshSettings = useCallback(async () => {
    const loaded = await getSettings();
    setSettings(loaded);
    return loaded;
  }, []);

  const refreshStagingFreeBytes = useCallback(async () => {
    const free = await getStagingFreeBytes();
    setStagingFreeBytes(free);
    return free;
  }, []);

  const refreshToolStatus = useCallback(async () => {
    const status = await getToolStatus();
    setToolStatus(status);
    return status;
  }, []);

  useEffect(() => {
    let active = true;

    async function bootstrap() {
      const [
        initialDevices,
        initialAuth,
        initialDestinations,
        initialTransfers,
        initialSettings,
        initialFree,
        initialTools,
      ] = await Promise.allSettled([
        getDevices(),
        getAuthStatus(),
        listDestinations(),
        listTransfers(),
        getSettings(),
        getStagingFreeBytes(),
        getToolStatus(),
      ]);

      if (!active) {
        return;
      }

      if (initialDevices.status === "fulfilled") {
        applyDevicesUpdate(initialDevices.value);
      }
      if (initialAuth.status === "fulfilled") {
        setAuthStatus(initialAuth.value);
      }
      if (initialDestinations.status === "fulfilled") {
        const list = initialDestinations.value;
        setDestinations(list);
        setActiveDestinationId((prev) => prev ?? list[0]?.id ?? null);
      }
      if (initialTransfers.status === "fulfilled") {
        setTransfers(initialTransfers.value);
      }
      if (initialSettings.status === "fulfilled") {
        setSettings(initialSettings.value);
      }
      if (initialFree.status === "fulfilled") {
        setStagingFreeBytes(initialFree.value);
      }
      if (initialTools.status === "fulfilled") {
        setToolStatus(initialTools.value);
      }
    }

    void bootstrap();

    const unlisteners: Array<() => void> = [];

    void onDeviceChanged((nextDevices) => {
      if (active) {
        applyDevicesUpdate(nextDevices);
      }
    }).then((unlisten) => {
      if (active) {
        unlisteners.push(unlisten);
      } else {
        unlisten();
      }
    });

    void onScanProgress((progress) => {
      if (active) {
        setScanProgress(progress);
      }
    }).then((unlisten) => {
      if (active) {
        unlisteners.push(unlisten);
      } else {
        unlisten();
      }
    });

    void onTransferProgress((progress) => {
      if (!active) {
        return;
      }
      setTransferSpeeds((prev) => ({
        ...prev,
        [progress.taskId]: {
          speedBps: progress.speedBps,
          etaSeconds: progress.etaSeconds,
        },
      }));

      const current = transfersRef.current;
      const known = current.some((task) => task.id === progress.taskId);

      if (known) {
        const nextTransfers = current.map((task) => {
          if (task.id !== progress.taskId) {
            return task;
          }
          return {
            ...task,
            state: progress.state,
            bytesUploaded: progress.bytesUploaded,
            totalBytes: progress.totalBytes,
            errorMessage: progress.errorMessage,
            driveFileId: progress.driveFileId ?? task.driveFileId,
            updatedAt: Math.floor(Date.now() / 1000),
          };
        });
        setTransfers(nextTransfers);
      } else if (!syncingTransfersRef.current) {
        syncingTransfersRef.current = true;
        void listTransfers()
          .then((list) => {
            if (active) {
              setTransfers(list);
            }
          })
          .catch(() => {})
          .finally(() => {
            syncingTransfersRef.current = false;
          });
      }
    }).then((unlisten) => {
      if (active) {
        unlisteners.push(unlisten);
      } else {
        unlisten();
      }
    });

    return () => {
      active = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [applyDevicesUpdate, setTransfers]);

  const pumpThumbnailQueue = useCallback(() => {
    while (
      activeThumbWorkersRef.current < MAX_CONCURRENT_THUMBS &&
      thumbQueueRef.current.size > 0
    ) {
      const nextEntry = thumbQueueRef.current.entries().next().value as
        | [string, MediaItem]
        | undefined;
      if (!nextEntry) {
        break;
      }
      const [itemId, item] = nextEntry;
      thumbQueueRef.current.delete(itemId);

      if (
        itemId in thumbUrlsRef.current ||
        thumbInFlightRef.current.has(itemId)
      ) {
        continue;
      }

      const epoch = thumbEpochRef.current;
      thumbInFlightRef.current.add(itemId);
      activeThumbWorkersRef.current += 1;

      void requestThumbnail(item)
        .then((url) => {
          if (epoch !== thumbEpochRef.current) {
            return;
          }
          thumbUrlsRef.current[itemId] = url;
          setThumbnailUrls((prev) =>
            prev[itemId] === url ? prev : { ...prev, [itemId]: url }
          );
        })
        .catch(() => {
          if (epoch !== thumbEpochRef.current) {
            return;
          }
          thumbUrlsRef.current[itemId] = null;
          setThumbnailUrls((prev) =>
            prev[itemId] === null ? prev : { ...prev, [itemId]: null }
          );
        })
        .finally(() => {
          thumbInFlightRef.current.delete(itemId);
          activeThumbWorkersRef.current = Math.max(
            0,
            activeThumbWorkersRef.current - 1
          );
          pumpThumbnailQueue();
        });
    }
  }, []);

  const requestThumbnailForItem = useCallback(
    (item: MediaItem) => {
      if (
        item.id in thumbUrlsRef.current ||
        thumbInFlightRef.current.has(item.id)
      ) {
        return;
      }
      if (thumbQueueRef.current.has(item.id)) {
        thumbQueueRef.current.delete(item.id);
      }
      thumbQueueRef.current.set(item.id, item);

      while (thumbQueueRef.current.size > MAX_PENDING_THUMBS) {
        const oldestKey = thumbQueueRef.current.keys().next().value as
          | string
          | undefined;
        if (oldestKey === undefined) {
          break;
        }
        thumbQueueRef.current.delete(oldestKey);
      }

      pumpThumbnailQueue();
    },
    [pumpThumbnailQueue]
  );

  const clearThumbnailCacheAction = useCallback(async () => {
    const cleared = await clearThumbnailCache();
    resetThumbnails();
    return cleared;
  }, [resetThumbnails]);

  const refreshDevicesAction = useCallback(async () => {
    setRefreshingDevices(true);
    try {
      const nextDevices = await refreshDevices();
      applyDevicesUpdate(nextDevices);
    } finally {
      setRefreshingDevices(false);
    }
  }, [applyDevicesUpdate]);

  const rescanActiveDevice = useCallback(async () => {
    if (!activeDevice || activeDevice.state !== "connected") {
      return;
    }
    lastScannedKeyRef.current = `${activeDevice.id}:${activeDevice.transport}:${activeDevice.state}`;
    await runScanForDevice(activeDevice.id);
  }, [activeDevice, runScanForDevice]);

  const resetFilters = useCallback(() => {
    setActiveAlbum(null);
    setMediaFilter("all");
    setSearchQuery("");
  }, []);

  const toggleSelectItem = useCallback(
    (id: string, shiftKey = false) => {
      setSelectedIds((prev) => {
        const next = new Set(prev);
        if (shiftKey && lastAnchorIdRef.current) {
          const anchorIdx = filteredMediaItems.findIndex(
            (item) => item.id === lastAnchorIdRef.current
          );
          const targetIdx = filteredMediaItems.findIndex((item) => item.id === id);
          if (anchorIdx !== -1 && targetIdx !== -1) {
            const start = Math.min(anchorIdx, targetIdx);
            const end = Math.max(anchorIdx, targetIdx);
            for (let i = start; i <= end; i += 1) {
              next.add(filteredMediaItems[i].id);
            }
            lastAnchorIdRef.current = id;
            return next;
          }
        }

        if (next.has(id)) {
          next.delete(id);
        } else {
          next.add(id);
        }
        lastAnchorIdRef.current = id;
        return next;
      });
    },
    [filteredMediaItems]
  );

  const toggleSelectDay = useCallback((ids: string[]) => {
    if (ids.length === 0) {
      return;
    }
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const allSelected = ids.every((id) => next.has(id));
      if (allSelected) {
        for (const id of ids) {
          next.delete(id);
        }
      } else {
        for (const id of ids) {
          next.add(id);
        }
      }
      return next;
    });
  }, []);

  const selectAllVisible = useCallback(() => {
    setSelectedIds(new Set(filteredMediaItems.map((item) => item.id)));
  }, [filteredMediaItems]);

  const clearSelection = useCallback(() => {
    setSelectedIds(new Set());
    lastAnchorIdRef.current = null;
  }, []);

  const resolveFolderAction = useCallback(async (url: string) => {
    return resolveDriveFolder(url);
  }, []);

  const saveDestinationAction = useCallback(
    async (input: SaveDestinationInput) => {
      const saved = await saveDestination(input);
      await refreshDestinations();
      setActiveDestinationId(saved.id);
      return saved;
    },
    [refreshDestinations]
  );

  const deleteDestinationAction = useCallback(
    async (id: string) => {
      await deleteDestination(id);
      await refreshDestinations();
    },
    [refreshDestinations]
  );

  const togglePinDestinationAction = useCallback(
    async (id: string, pinned: boolean) => {
      await togglePinDestination(id, pinned);
      await refreshDestinations();
    },
    [refreshDestinations]
  );

  const setOAuthOpen = useCallback((open: boolean) => {
    setModals((prev) => ({ ...prev, oauthOpen: open }));
  }, []);

  const setSettingsOpen = useCallback((open: boolean) => {
    setModals((prev) => ({ ...prev, settingsOpen: open }));
  }, []);

  const setQueueOpen = useCallback((open: boolean) => {
    setModals((prev) => ({ ...prev, queueOpen: open }));
  }, []);

  const value = useMemo<AppStoreContextValue>(
    () => ({
      devices,
      activeDeviceId,
      activeDevice,
      mediaItems,
      filteredMediaItems,
      scanProgress,
      scanning,
      scanError,
      refreshingDevices,
      selectedIds,
      activeAlbum,
      mediaFilter,
      searchQuery,
      sortBy,
      destinations,
      activeDestinationId,
      authStatus,
      transfers,
      transferSpeeds,
      settings,
      toolStatus,
      stagingFreeBytes,
      previewItem,
      modals,
      thumbnailUrls,
      setActiveDeviceId,
      refreshDevicesAction,
      rescanActiveDevice,
      setActiveAlbum,
      setMediaFilter,
      setSearchQuery,
      setSortBy,
      resetFilters,
      toggleSelectItem,
      toggleSelectDay,
      selectAllVisible,
      clearSelection,
      requestThumbnailForItem,
      clearThumbnailCacheAction,
      resolveFolderAction,
      saveDestinationAction,
      deleteDestinationAction,
      togglePinDestinationAction,
      setActiveDestinationId,
      setPreviewItem,
      setOAuthOpen,
      setSettingsOpen,
      setQueueOpen,
      setAuthStatus,
      setSettings,
      setTransfers,
      refreshAuthStatus,
      refreshDestinations,
      refreshTransfers,
      refreshSettings,
      refreshStagingFreeBytes,
      refreshToolStatus,
    }),
    [
      devices,
      activeDeviceId,
      activeDevice,
      mediaItems,
      filteredMediaItems,
      scanProgress,
      scanning,
      scanError,
      refreshingDevices,
      selectedIds,
      activeAlbum,
      mediaFilter,
      searchQuery,
      sortBy,
      destinations,
      activeDestinationId,
      authStatus,
      transfers,
      transferSpeeds,
      settings,
      toolStatus,
      stagingFreeBytes,
      previewItem,
      modals,
      thumbnailUrls,
      refreshDevicesAction,
      rescanActiveDevice,
      resetFilters,
      toggleSelectItem,
      toggleSelectDay,
      selectAllVisible,
      clearSelection,
      requestThumbnailForItem,
      clearThumbnailCacheAction,
      resolveFolderAction,
      saveDestinationAction,
      deleteDestinationAction,
      togglePinDestinationAction,
      setOAuthOpen,
      setSettingsOpen,
      setQueueOpen,
      refreshAuthStatus,
      refreshDestinations,
      refreshTransfers,
      refreshSettings,
      refreshStagingFreeBytes,
      refreshToolStatus,
      setTransfers,
    ]
  );

  return createElement(AppStoreContext.Provider, { value }, children);
}

export function useAppStore(): AppStoreContextValue {
  const ctx = useContext(AppStoreContext);
  if (!ctx) {
    throw new Error("useAppStore must be used inside AppStoreProvider.");
  }
  return ctx;
}
