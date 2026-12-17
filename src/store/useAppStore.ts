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
  applyInPlaceUpdate,
  cancelAllTransfers,
  cancelTransfer,
  checkForUpdate,
  clearCancelledTransfers,
  clearCompletedTransfers,
  clearThumbnailCache,
  DEFAULT_AUTH_STATUS,
  DEFAULT_SETTINGS,
  DEFAULT_TOOL_STATUS,
  deleteDestination,
  enqueueTransfers,
  getAuthStatus,
  getCachedDriveThumbnails,
  getCachedThumbnails,
  getDevices,
  getSettings,
  getStagingFreeBytes,
  getToolStatus,
  importOauthClientJson,
  isTauriRuntime,
  listDestinations,
  listDriveFolderMedia,
  listTransfers,
  onDeviceChanged,
  onPhoneMediaDeleted,
  onScanBatch,
  onScanProgress,
  onTransferProgress,
  onUpdateDownloadProgress,
  pauseAllTransfers,
  pauseTransfer,
  refreshDevices,
  requestDriveThumbnail,
  requestThumbnail,
  resetOauthConfig,
  resolveDriveFolder,
  resumeAllTransfers,
  resumeTransfer,
  retryAllFailedTransfers,
  retryTransfer,
  saveDestination,
  saveOauthClientManual,
  saveSettings,
  scanDeviceMedia,
  signOutGoogle,
  startGoogleSignIn,
  togglePinDestination,
  type SaveDestinationInput,
} from "../api/tauri";
import type {
  AppSettings,
  AuthStatus,
  Destination,
  DeviceInfo,
  DriveMediaItem,
  MediaItem,
  ResolvedFolder,
  ScanProgressEvent,
  ToolStatus,
  TransferTask,
  UpdateDownloadProgress,
  UpdateInfo,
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
  activeView: "phone" | "drive";
  setActiveView: (view: "phone" | "drive") => void;
  devices: DeviceInfo[];
  activeDeviceId: string | null;
  activeDevice: DeviceInfo | null;
  mediaItems: MediaItem[];
  filteredMediaItems: MediaItem[];
  driveMediaItems: DriveMediaItem[];
  filteredDriveMediaItems: DriveMediaItem[];
  driveLoading: boolean;
  driveLoadingMore: boolean;
  driveNextPageToken: string | null;
  driveError: string | null;
  driveMediaFilter: MediaFilter;
  driveSearchQuery: string;
  driveSortBy: MediaSortBy;
  driveThumbnailUrls: Record<string, string | null>;
  drivePreviewItem: DriveMediaItem | null;
  scanProgress: ScanProgressEvent | null;
  scanning: boolean;
  scanError: string | null;
  refreshingDevices: boolean;
  selectedIds: Set<string>;
  activeAlbum: string | null;
  mediaFilter: MediaFilter;
  searchQuery: string;
  sortBy: MediaSortBy;
  groupByDate: boolean;
  deleteAfterUpload: boolean;
  destinations: Destination[];
  activeDestinationId: string | null;
  activeDestination: Destination | null;
  selectedBytes: number;
  authStatus: AuthStatus;
  transfers: TransferTask[];
  transferSpeeds: Record<string, TransferSpeedEntry>;
  uploading: boolean;
  uploadError: string | null;
  recoveryBannerDismissed: boolean;
  settings: AppSettings;
  toolStatus: ToolStatus;
  stagingFreeBytes: number;
  previewItem: MediaItem | null;
  modals: AppModalsState;
  thumbnailUrls: Record<string, string | null>;
  updateInfo: UpdateInfo | null;
  checkingUpdate: boolean;
  updatingUpdate: boolean;
  updateProgress: UpdateDownloadProgress | null;
  updateError: string | null;
  checkForUpdateAction: () => Promise<UpdateInfo | null>;
  installUpdateAction: () => Promise<void>;
  setActiveDeviceId: (id: string | null) => void;
  refreshDevicesAction: () => Promise<void>;
  rescanActiveDevice: () => Promise<void>;
  setActiveAlbum: (album: string | null) => void;
  setMediaFilter: (filter: MediaFilter) => void;
  setSearchQuery: (query: string) => void;
  setSortBy: (sort: MediaSortBy) => void;
  setGroupByDate: (grouped: boolean) => void;
  setDeleteAfterUpload: (enabled: boolean) => void;
  resetFilters: () => void;
  setDriveMediaFilter: (filter: MediaFilter) => void;
  setDriveSearchQuery: (query: string) => void;
  setDriveSortBy: (sort: MediaSortBy) => void;
  resetDriveFilters: () => void;
  setDrivePreviewItem: (item: DriveMediaItem | null) => void;
  requestDriveThumbnailForItem: (item: DriveMediaItem) => void;
  refreshDriveFolderAction: () => Promise<void>;
  loadMoreDriveMediaAction: () => Promise<void>;
  openDriveDestinationAction: (destinationId: string) => void;
  toggleSelectItem: (id: string, shiftKey?: boolean) => void;
  toggleSelectDay: (ids: string[]) => void;
  selectAllVisible: () => void;
  clearSelection: () => void;
  requestThumbnailForItem: (item: MediaItem) => void;
  refreshThumbnail: (item: MediaItem) => void;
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
  importOAuthClientJsonAction: (jsonContent: string) => Promise<AuthStatus>;
  saveOAuthClientManualAction: (
    clientId: string,
    clientSecret: string
  ) => Promise<AuthStatus>;
  startGoogleSignInAction: () => Promise<AuthStatus>;
  signOutGoogleAction: () => Promise<AuthStatus>;
  resetOAuthConfigAction: () => Promise<AuthStatus>;
  saveSettingsAction: (nextSettings: AppSettings) => Promise<AppSettings>;
  toggleSkipDuplicatesAction: (skip: boolean) => Promise<void>;
  startUploadAction: () => Promise<void>;
  uploadAllVisibleAction: () => Promise<void>;
  clearUploadError: () => void;
  dismissRecoveryBanner: () => void;
  pauseTransferAction: (taskId: string) => Promise<void>;
  resumeTransferAction: (taskId: string) => Promise<void>;
  retryTransferAction: (taskId: string) => Promise<void>;
  cancelTransferAction: (taskId: string) => Promise<void>;
  pauseAllTransfersAction: () => Promise<void>;
  resumeAllTransfersAction: () => Promise<void>;
  cancelAllTransfersAction: () => Promise<number>;
  retryAllFailedTransfersAction: () => Promise<number>;
  clearCompletedTransfersAction: () => Promise<number>;
  clearCancelledTransfersAction: () => Promise<number>;
  refreshAuthStatus: () => Promise<AuthStatus>;
  refreshDestinations: () => Promise<Destination[]>;
  refreshTransfers: () => Promise<TransferTask[]>;
  refreshSettings: () => Promise<AppSettings>;
  refreshStagingFreeBytes: () => Promise<number>;
  refreshToolStatus: () => Promise<ToolStatus>;
}

const MAX_CONCURRENT_THUMBS = 8;
const MAX_PENDING_THUMBS = 96;
const GROUP_BY_DATE_STORAGE_KEY = "cabledrive-group-by-date";

function readInitialGroupByDate(): boolean {
  if (typeof window === "undefined") {
    return true;
  }
  try {
    const stored = window.localStorage.getItem(GROUP_BY_DATE_STORAGE_KEY);
    if (stored === "false") {
      return false;
    }
    if (stored === "true") {
      return true;
    }
    return true;
  } catch {
    return true;
  }
}

function popLatestQueuedThumb<T>(
  queue: Map<string, T>
): [string, T] | undefined {
  let latest: [string, T] | undefined;
  for (const entry of queue.entries()) {
    latest = entry;
  }
  if (latest) {
    queue.delete(latest[0]);
  }
  return latest;
}

function isBrowserDemoMode(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  const hasTauri =
    typeof isTauriRuntime === "function"
      ? isTauriRuntime()
      : Boolean(
          (window as unknown as { __TAURI_INTERNALS__?: unknown })
            .__TAURI_INTERNALS__
        );
  if (hasTauri) {
    return false;
  }
  try {
    return new URLSearchParams(window.location.search).get("demo") === "1";
  } catch {
    return false;
  }
}

function isBrowserDemoUpdateFlag(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  try {
    return new URLSearchParams(window.location.search).get("update") === "1";
  } catch {
    return false;
  }
}

function createDemoUpdateInfo(): UpdateInfo {
  return {
    currentVersion: "0.1.0",
    latestVersion: "0.2.0",
    updateAvailable: true,
    releaseUrl: "https://github.com/jherobred/CableDrive/releases/tag/v0.2.0",
    portableUrl:
      "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/CableDrive-0.2.0-portable.exe",
    portableName: "CableDrive-0.2.0-portable.exe",
    installerUrl:
      "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/CableDrive_0.2.0_x64-setup.exe",
    installerName: "CableDrive_0.2.0_x64-setup.exe",
    checksumUrl:
      "https://github.com/jherobred/CableDrive/releases/download/v0.2.0/SHA256SUMS.txt",
    releaseNotes:
      "- Faster USB media scanning\n- In-app GitHub Release update checker\n- Clean installer upgrade handoff",
  };
}

function makeDemoThumb(title: string, accentRgb: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 320"><rect width="320" height="320" fill="rgb(20,23,29)"/><rect x="18" y="18" width="284" height="284" rx="10" fill="rgb(28,32,40)" stroke="rgb(38,43,54)" stroke-width="2"/><circle cx="105" cy="156" r="22" fill="${accentRgb}" opacity="0.85"/><path d="M40 248 L122 162 L182 214 L224 176 L280 248 Z" fill="${accentRgb}" opacity="0.55"/><text x="160" y="110" text-anchor="middle" fill="rgb(243,245,248)" font-family="sans-serif" font-size="16" font-weight="600">${title}</text></svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

function createBrowserDemoState() {
  const day1 = Math.floor(new Date(2026, 11, 17, 17, 42, 0).getTime() / 1000);
  const day2 = Math.floor(new Date(2026, 11, 16, 16, 10, 0).getTime() / 1000);
  const devices: DeviceInfo[] = [
    {
      id: "demo-pixel-9",
      serial: "R5CR9988DEMO",
      model: "Pixel 9 Pro",
      transport: "adb",
      state: "connected",
      message: null,
    },
  ];
  const mediaItems: MediaItem[] = [
    {
      id: "demo-m1",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/4K_Sunset_Dock.mp4",
      filename: "4K_Sunset_Dock.mp4",
      album: "Camera",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 4_402_341_478,
      modifiedEpoch: day1,
      durationMs: 258_000,
      width: 3840,
      height: 2160,
    },
    {
      id: "demo-m2",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_20261217_174205.jpg",
      filename: "IMG_20261217_174205.jpg",
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 6_710_886,
      modifiedEpoch: day1 - 600,
      durationMs: null,
      width: 4032,
      height: 3024,
    },
    {
      id: "demo-m3",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/Studio_BTS_Clip.mp4",
      filename: "Studio_BTS_Clip.mp4",
      album: "Camera",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 1_503_238_553,
      modifiedEpoch: day1 - 3600,
      durationMs: 92_000,
      width: 3840,
      height: 2160,
    },
    {
      id: "demo-m4",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_20261217_141510.jpg",
      filename: "IMG_20261217_141510.jpg",
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 5_242_880,
      modifiedEpoch: day1 - 7200,
      durationMs: null,
      width: 4032,
      height: 3024,
    },
    {
      id: "demo-m5",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/Movies/Screenrecordings/Screen_Recording_01.mp4",
      filename: "Screen_Recording_01.mp4",
      album: "Screenrecordings",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 713_031_680,
      modifiedEpoch: day2 + 3600,
      durationMs: 145_000,
      width: 2400,
      height: 1080,
    },
    {
      id: "demo-m6",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_20261216_192201.jpg",
      filename: "IMG_20261216_192201.jpg",
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 4_823_449,
      modifiedEpoch: day2 + 1200,
      durationMs: null,
      width: 4032,
      height: 3024,
    },
    {
      id: "demo-m7",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/Timelapse_Harbor.mp4",
      filename: "Timelapse_Harbor.mp4",
      album: "Camera",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 2_362_232_012,
      modifiedEpoch: day2,
      durationMs: 184_000,
      width: 3840,
      height: 2160,
    },
    {
      id: "demo-m8",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_20261216_161044.jpg",
      filename: "IMG_20261216_161044.jpg",
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 5_976_883,
      modifiedEpoch: day2 - 900,
      durationMs: null,
      width: 4032,
      height: 3024,
    },
  ];
  const thumbnailUrls: Record<string, string | null> = {
    "demo-m1": makeDemoThumb("4K_Sunset", "rgb(59,130,246)"),
    "demo-m2": makeDemoThumb("IMG_174205", "rgb(34,197,94)"),
    "demo-m3": makeDemoThumb("Studio_BTS", "rgb(245,158,11)"),
    "demo-m4": makeDemoThumb("IMG_141510", "rgb(59,130,246)"),
    "demo-m5": makeDemoThumb("Screen_01", "rgb(154,163,178)"),
    "demo-m6": makeDemoThumb("IMG_192201", "rgb(34,197,94)"),
    "demo-m7": makeDemoThumb("Timelapse", "rgb(59,130,246)"),
    "demo-m8": makeDemoThumb("IMG_161044", "rgb(245,158,11)"),
  };
  const destinations: Destination[] = [
    {
      id: "demo-dest-1",
      folderId: "1DemoCameraBackupsFolder",
      driveName: "2026 Camera Backups",
      customLabel: null,
      url: "https://drive.google.com/drive/folders/1DemoCameraBackupsFolder",
      isSharedDrive: false,
      pinned: true,
      lastUsedAt: day1,
      createdAt: day2,
    },
    {
      id: "demo-dest-2",
      folderId: "1Demo4KRawSharedDrive",
      driveName: "4K Raw Footage",
      customLabel: null,
      url: "https://drive.google.com/drive/folders/1Demo4KRawSharedDrive",
      isSharedDrive: true,
      pinned: false,
      lastUsedAt: day2,
      createdAt: day2 - 86400,
    },
  ];
  const authStatus: AuthStatus = {
    configured: true,
    signedIn: true,
    email: "alex@example.com",
    name: "Alex Rivera",
    clientIdHint: "948271635042...nt.com",
  };
  const transfers: TransferTask[] = [
    {
      id: "demo-t1",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/4K_Sunset_Dock.mp4",
      filename: "4K_Sunset_Dock.mp4",
      mimeType: "video/mp4",
      totalBytes: 4_402_341_478,
      stagedPath: null,
      destinationFolderId: "1DemoCameraBackupsFolder",
      destinationName: "2026 Camera Backups",
      sessionUri: "https://www.googleapis.com/upload/drive/v3/files?upload_id=demo1",
      bytesUploaded: 1_932_735_283,
      driveFileId: null,
      state: "uploading",
      errorMessage: null,
      deleteAfterUpload: false,
      createdAt: day1,
      updatedAt: day1 + 25,
    },
    {
      id: "demo-t2",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/Studio_BTS_Clip.mp4",
      filename: "Studio_BTS_Clip.mp4",
      mimeType: "video/mp4",
      totalBytes: 1_503_238_553,
      stagedPath: null,
      destinationFolderId: "1DemoCameraBackupsFolder",
      destinationName: "2026 Camera Backups",
      sessionUri: "https://www.googleapis.com/upload/drive/v3/files?upload_id=demo2",
      bytesUploaded: 440_401_920,
      driveFileId: null,
      state: "paused",
      errorMessage: null,
      deleteAfterUpload: false,
      createdAt: day1 - 120,
      updatedAt: day1 - 60,
    },
    {
      id: "demo-t3",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_20261217_174205.jpg",
      filename: "IMG_20261217_174205.jpg",
      mimeType: "image/jpeg",
      totalBytes: 6_710_886,
      stagedPath: null,
      destinationFolderId: "1DemoCameraBackupsFolder",
      destinationName: "2026 Camera Backups",
      sessionUri: null,
      bytesUploaded: 6_710_886,
      driveFileId: "1DemoUploadedDriveFileId",
      state: "completed",
      errorMessage: null,
      deleteAfterUpload: false,
      createdAt: day1 - 300,
      updatedAt: day1 - 290,
    },
    {
      id: "demo-t4",
      deviceSerial: "R5CR9988DEMO",
      transport: "adb",
      devicePath: "/sdcard/Movies/Screenrecordings/Screen_Recording_01.mp4",
      filename: "Screen_Recording_01.mp4",
      mimeType: "video/mp4",
      totalBytes: 713_031_680,
      stagedPath: null,
      destinationFolderId: "1Demo4KRawSharedDrive",
      destinationName: "4K Raw Footage",
      sessionUri: null,
      bytesUploaded: 0,
      driveFileId: null,
      state: "failed",
      errorMessage: "Network connection reset while uploading chunk.",
      deleteAfterUpload: false,
      createdAt: day1 - 500,
      updatedAt: day1 - 480,
    },
  ];
  const transferSpeeds: Record<string, TransferSpeedEntry> = {
    "demo-t1": { speedBps: 28_400_000, etaSeconds: 87 },
  };
  const toolStatus: ToolStatus = {
    adbFound: true,
    adbPath: "C:\\platform-tools\\adb.exe",
    ffmpegFound: true,
    ffmpegPath: "C:\\ffmpeg\\bin\\ffmpeg.exe",
  };

  const driveMediaItems: DriveMediaItem[] = [
    {
      id: "demo-drive-1",
      folderId: "1DemoCameraBackupsFolder",
      filename: "4K_Sunset_Dock.mp4",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 4_402_341_478,
      modifiedEpoch: day1,
      durationMs: 258_000,
      width: 3840,
      height: 2160,
      thumbnailLink: null,
      webViewLink: "https://drive.google.com/file/d/demo-drive-1/view",
    },
    {
      id: "demo-drive-2",
      folderId: "1DemoCameraBackupsFolder",
      filename: "RAW_Studio_Portrait.dng",
      mediaType: "photo",
      mimeType: "image/x-adobe-dng",
      sizeBytes: 34_603_008,
      modifiedEpoch: day1 - 1200,
      durationMs: null,
      width: 4080,
      height: 3072,
      thumbnailLink: null,
      webViewLink: "https://drive.google.com/file/d/demo-drive-2/view",
    },
    {
      id: "demo-drive-3",
      folderId: "1DemoCameraBackupsFolder",
      filename: "IMG_20261216_192201.jpg",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 4_823_449,
      modifiedEpoch: day2 + 1200,
      durationMs: null,
      width: 4032,
      height: 3024,
      thumbnailLink: null,
      webViewLink: "https://drive.google.com/file/d/demo-drive-3/view",
    },
  ];
  const driveThumbnailUrls: Record<string, string | null> = {
    "demo-drive-1": makeDemoThumb("Drive_4K", "rgb(59,130,246)"),
    "demo-drive-2": makeDemoThumb("RAW_DNG", "rgb(245,158,11)"),
    "demo-drive-3": makeDemoThumb("Drive_JPG", "rgb(34,197,94)"),
  };

  return {
    devices,
    mediaItems,
    thumbnailUrls,
    driveMediaItems,
    driveThumbnailUrls,
    destinations,
    authStatus,
    transfers,
    transferSpeeds,
    toolStatus,
    stagingFreeBytes: 148_500_000_000,
    selectedIds: new Set(["demo-m3", "demo-m4"]),
  };
}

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
  const demoModeRef = useRef<boolean>(isBrowserDemoMode());
  const demoMode = demoModeRef.current;

  const [activeView, setActiveView] = useState<"phone" | "drive">("phone");
  const [devices, setDevices] = useState<DeviceInfo[]>([]);
  const [activeDeviceId, setActiveDeviceId] = useState<string | null>(null);
  const [mediaItems, setMediaItemsState] = useState<MediaItem[]>([]);
  const [scanProgress, setScanProgress] = useState<ScanProgressEvent | null>(null);
  const [scanning, setScanning] = useState(false);
  const [scanError, setScanError] = useState<string | null>(null);
  const [refreshingDevices, setRefreshingDevices] = useState(false);

  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [activeAlbum, setActiveAlbum] = useState<string | null>(null);
  const [mediaFilter, setMediaFilter] = useState<MediaFilter>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [sortBy, setSortBy] = useState<MediaSortBy>("newest");
  const [groupByDate, setGroupByDateState] = useState<boolean>(
    readInitialGroupByDate
  );
  const [deleteAfterUpload, setDeleteAfterUpload] = useState(false);

  const [driveMediaItems, setDriveMediaItems] = useState<DriveMediaItem[]>([]);
  const [driveLoading, setDriveLoading] = useState(false);
  const [driveLoadingMore, setDriveLoadingMore] = useState(false);
  const [driveNextPageToken, setDriveNextPageToken] = useState<string | null>(
    null
  );
  const [driveError, setDriveError] = useState<string | null>(null);
  const [driveMediaFilter, setDriveMediaFilter] = useState<MediaFilter>("all");
  const [driveSearchQuery, setDriveSearchQuery] = useState("");
  const [driveSortBy, setDriveSortBy] = useState<MediaSortBy>("newest");
  const [driveThumbnailUrls, setDriveThumbnailUrls] = useState<
    Record<string, string | null>
  >({});
  const [drivePreviewItem, setDrivePreviewItem] =
    useState<DriveMediaItem | null>(null);

  const [destinations, setDestinations] = useState<Destination[]>([]);
  const [activeDestinationId, setActiveDestinationId] = useState<string | null>(null);
  const [authStatus, setAuthStatus] = useState<AuthStatus>(DEFAULT_AUTH_STATUS);
  const [transfers, setTransfersState] = useState<TransferTask[]>([]);
  const [transferSpeeds, setTransferSpeeds] = useState<Record<string, TransferSpeedEntry>>({});
  const [uploading, setUploading] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [recoveryBannerDismissed, setRecoveryBannerDismissed] = useState(false);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [toolStatus, setToolStatus] = useState<ToolStatus>(DEFAULT_TOOL_STATUS);
  const [stagingFreeBytes, setStagingFreeBytes] = useState<number>(0);

  const [previewItem, setPreviewItem] = useState<MediaItem | null>(null);
  const [modals, setModals] = useState<AppModalsState>({
    oauthOpen: false,
    settingsOpen: false,
    queueOpen: false,
  });
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updatingUpdate, setUpdatingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] =
    useState<UpdateDownloadProgress | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);

  const [thumbnailUrls, setThumbnailUrls] = useState<Record<string, string | null>>({});

  const activeDeviceIdRef = useRef<string | null>(null);
  activeDeviceIdRef.current = activeDeviceId;

  const mountedRef = useRef(true);
  const mediaItemsRef = useRef<MediaItem[]>([]);
  const transfersRef = useRef<TransferTask[]>([]);
  const syncingTransfersRef = useRef(false);
  const installingUpdateRef = useRef(false);

  const setMediaItems = useCallback(
    (next: MediaItem[] | ((prev: MediaItem[]) => MediaItem[])) => {
      const resolved =
        typeof next === "function" ? next(mediaItemsRef.current) : next;
      mediaItemsRef.current = resolved;
      setMediaItemsState(resolved);
    },
    []
  );

  const setTransfers = useCallback((nextTransfers: TransferTask[]) => {
    transfersRef.current = nextTransfers;
    setTransfersState(nextTransfers);
  }, []);

  const lastAnchorIdRef = useRef<string | null>(null);
  const scanSeqRef = useRef(0);
  const activeScanIdRef = useRef<string | null>(null);
  const lastScannedKeyRef = useRef<string | null>(null);

  const thumbEpochRef = useRef(0);
  const thumbUrlsRef = useRef<Record<string, string | null>>({});
  const thumbInFlightRef = useRef<Set<string>>(new Set());
  const thumbQueueRef = useRef<Map<string, MediaItem>>(new Map());
  const activeThumbWorkersRef = useRef(0);

  const driveLoadSeqRef = useRef(0);
  const lastLoadedDriveFolderRef = useRef<string | null>(null);
  const dirtyDriveFoldersRef = useRef<Set<string>>(new Set());
  const driveThumbEpochRef = useRef(0);
  const driveThumbUrlsRef = useRef<Record<string, string | null>>({});
  const driveThumbInFlightRef = useRef<Set<string>>(new Set());
  const driveThumbQueueRef = useRef<Map<string, DriveMediaItem>>(new Map());
  const activeDriveThumbWorkersRef = useRef(0);

  const resetThumbnails = useCallback(() => {
    thumbEpochRef.current += 1;
    thumbUrlsRef.current = {};
    thumbInFlightRef.current.clear();
    thumbQueueRef.current.clear();
    setThumbnailUrls({});
  }, []);

  const resetDriveThumbnails = useCallback(() => {
    driveThumbEpochRef.current += 1;
    driveThumbUrlsRef.current = {};
    driveThumbInFlightRef.current.clear();
    driveThumbQueueRef.current.clear();
    setDriveThumbnailUrls({});
  }, []);

  const hydrateCachedDriveThumbnails = useCallback(
    async (items: DriveMediaItem[], epoch: number) => {
      if (demoMode || items.length === 0) {
        return;
      }
      const missing = items.filter(
        (item) => driveThumbUrlsRef.current[item.id] === undefined
      );
      if (missing.length === 0) {
        return;
      }
      try {
        const cached = await getCachedDriveThumbnails(missing);
        if (
          !mountedRef.current ||
          epoch !== driveThumbEpochRef.current ||
          !cached ||
          typeof cached !== "object"
        ) {
          return;
        }
        const updates: Record<string, string> = {};
        let hasUpdates = false;
        for (const [id, url] of Object.entries(cached)) {
          if (url && driveThumbUrlsRef.current[id] === undefined) {
            driveThumbUrlsRef.current[id] = url;
            driveThumbQueueRef.current.delete(id);
            updates[id] = url;
            hasUpdates = true;
          }
        }
        if (hasUpdates) {
          setDriveThumbnailUrls((prev) => ({ ...prev, ...updates }));
        }
      } catch {
        // Ignore Drive cache lookup failure; lazy queue handles on-demand thumbnails
      }
    },
    [demoMode]
  );

  const hydrateCachedThumbnails = useCallback(
    async (items: MediaItem[], epoch: number) => {
      if (demoMode || items.length === 0) {
        return;
      }
      const missing = items.filter(
        (item) => thumbUrlsRef.current[item.id] === undefined
      );
      if (missing.length === 0) {
        return;
      }
      try {
        const cached = await getCachedThumbnails(missing);
        if (
          !mountedRef.current ||
          epoch !== thumbEpochRef.current ||
          !cached ||
          typeof cached !== "object"
        ) {
          return;
        }
        const updates: Record<string, string> = {};
        let hasUpdates = false;
        for (const [id, url] of Object.entries(cached)) {
          if (url && thumbUrlsRef.current[id] === undefined) {
            thumbUrlsRef.current[id] = url;
            thumbQueueRef.current.delete(id);
            updates[id] = url;
            hasUpdates = true;
          }
        }
        if (hasUpdates) {
          setThumbnailUrls((prev) => ({ ...prev, ...updates }));
        }
      } catch {
        // Ignore cache lookup failure; lazy queue handles on-demand thumbnails
      }
    },
    [demoMode]
  );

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

  const filteredDriveMediaItems = useMemo(
    () =>
      filterAndSortMedia(driveMediaItems, {
        activeAlbum: null,
        mediaFilter: driveMediaFilter,
        searchQuery: driveSearchQuery,
        sortBy: driveSortBy,
      }),
    [driveMediaItems, driveMediaFilter, driveSearchQuery, driveSortBy]
  );

  const activeDestination = useMemo(
    () => destinations.find((d) => d.id === activeDestinationId) ?? null,
    [destinations, activeDestinationId]
  );

  const selectedBytes = useMemo(() => {
    if (selectedIds.size === 0) {
      return 0;
    }
    let total = 0;
    for (const item of mediaItems) {
      if (selectedIds.has(item.id)) {
        total += item.sizeBytes;
      }
    }
    return total;
  }, [mediaItems, selectedIds]);

  const runScanForDevice = useCallback(
    async (deviceId: string) => {
      if (demoMode) {
        return;
      }
      const seq = ++scanSeqRef.current;
      const scanId = `scan-${Date.now()}-${seq}`;
      activeScanIdRef.current = scanId;
      setScanning(true);
      setScanError(null);
      setScanProgress({ scanned: 0, folder: "" });
      setMediaItems([]);
      setSelectedIds(new Set());
      lastAnchorIdRef.current = null;
      resetThumbnails();
      const scanThumbEpoch = thumbEpochRef.current;

      try {
        const items = await scanDeviceMedia(deviceId, scanId);
        if (seq !== scanSeqRef.current || activeDeviceIdRef.current !== deviceId) {
          return;
        }
        activeScanIdRef.current = null;
        setMediaItems(items);
        void hydrateCachedThumbnails(items, scanThumbEpoch);
      } catch (err) {
        if (seq !== scanSeqRef.current || activeDeviceIdRef.current !== deviceId) {
          return;
        }
        activeScanIdRef.current = null;
        setScanError(err instanceof Error ? err.message : String(err));
      } finally {
        if (seq === scanSeqRef.current) {
          activeScanIdRef.current = null;
          setScanning(false);
          setScanProgress(null);
        }
      }
    },
    [demoMode, hydrateCachedThumbnails, resetThumbnails, setMediaItems]
  );

  useEffect(() => {
    if (demoMode) {
      return;
    }
    if (!activeDevice || activeDevice.state !== "connected") {
      lastScannedKeyRef.current = null;
      activeScanIdRef.current = null;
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
  }, [activeDevice, demoMode, resetThumbnails, runScanForDevice, setMediaItems]);

  const loadDriveFolderPage = useCallback(
    async (folderId: string, pageToken: string | null, append: boolean) => {
      if (demoMode) {
        return;
      }
      const seq = ++driveLoadSeqRef.current;
      if (append) {
        setDriveLoadingMore(true);
      } else {
        setDriveLoading(true);
        setDriveError(null);
        setDriveMediaItems([]);
        setDriveNextPageToken(null);
        setDrivePreviewItem(null);
        resetDriveThumbnails();
      }
      const thumbEpoch = driveThumbEpochRef.current;

      try {
        const page = await listDriveFolderMedia(folderId, pageToken);
        if (!mountedRef.current || seq !== driveLoadSeqRef.current) {
          return;
        }
        lastLoadedDriveFolderRef.current = folderId;
        dirtyDriveFoldersRef.current.delete(folderId);
        setDriveNextPageToken(page.nextPageToken);
        setDriveMediaItems((prev) => {
          if (!append) {
            return page.items;
          }
          const seen = new Set(prev.map((item) => item.id));
          const additions = page.items.filter((item) => !seen.has(item.id));
          return additions.length > 0 ? [...prev, ...additions] : prev;
        });
        void hydrateCachedDriveThumbnails(page.items, thumbEpoch);
      } catch (err) {
        if (!mountedRef.current || seq !== driveLoadSeqRef.current) {
          return;
        }
        setDriveError(err instanceof Error ? err.message : String(err));
      } finally {
        if (mountedRef.current && seq === driveLoadSeqRef.current) {
          setDriveLoading(false);
          setDriveLoadingMore(false);
        }
      }
    },
    [demoMode, hydrateCachedDriveThumbnails, resetDriveThumbnails]
  );

  useEffect(() => {
    if (demoMode || activeView !== "drive") {
      return;
    }
    if (!authStatus.signedIn || !activeDestination) {
      driveLoadSeqRef.current += 1;
      lastLoadedDriveFolderRef.current = null;
      setDriveLoading(false);
      setDriveLoadingMore(false);
      setDriveError(null);
      setDriveMediaItems([]);
      setDriveNextPageToken(null);
      setDrivePreviewItem(null);
      resetDriveThumbnails();
      return;
    }
    const folderId = activeDestination.folderId;
    const isDirty = dirtyDriveFoldersRef.current.has(folderId);
    if (lastLoadedDriveFolderRef.current === folderId && !isDirty) {
      return;
    }
    void loadDriveFolderPage(folderId, null, false);
  }, [
    activeDestination,
    activeView,
    authStatus.signedIn,
    demoMode,
    loadDriveFolderPage,
    resetDriveThumbnails,
  ]);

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
    if (demoMode) {
      const demo = createBrowserDemoState();
      setDevices(demo.devices);
      setActiveDeviceId(demo.devices[0]?.id ?? null);
      setMediaItems(demo.mediaItems);
      thumbUrlsRef.current = demo.thumbnailUrls;
      setThumbnailUrls(demo.thumbnailUrls);
      setDriveMediaItems(demo.driveMediaItems);
      driveThumbUrlsRef.current = demo.driveThumbnailUrls;
      setDriveThumbnailUrls(demo.driveThumbnailUrls);
      setDestinations(demo.destinations);
      setActiveDestinationId(demo.destinations[0]?.id ?? null);
      setAuthStatus(demo.authStatus);
      setTransfers(demo.transfers);
      setTransferSpeeds(demo.transferSpeeds);
      setToolStatus(demo.toolStatus);
      setStagingFreeBytes(demo.stagingFreeBytes);
      setSelectedIds(demo.selectedIds);
      if (isBrowserDemoUpdateFlag()) {
        setUpdateInfo(createDemoUpdateInfo());
      } else {
        setUpdateInfo(null);
      }
      return;
    }

    let active = true;
    mountedRef.current = true;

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

    void checkForUpdate()
      .then((info) => {
        if (active) {
          setUpdateInfo(info);
        }
      })
      .catch(() => {});

    const unlisteners: Array<() => void> = [];

    void onUpdateDownloadProgress((progress) => {
      if (active) {
        setUpdateProgress(progress);
      }
    }).then((unlisten) => {
      if (active) {
        unlisteners.push(unlisten);
      } else {
        unlisten();
      }
    });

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

    void onScanBatch((event) => {
      if (!active) {
        return;
      }
      if (!activeScanIdRef.current || event.scanId !== activeScanIdRef.current) {
        return;
      }
      setScanProgress((prev) => {
        if (prev && prev.scanned > event.scanned) {
          return prev;
        }
        return { scanned: event.scanned, folder: event.folder };
      });
      if (event.items.length > 0) {
        setMediaItems((prev) => {
          const seen = new Set(prev.map((item) => item.id));
          const additions: MediaItem[] = [];
          for (const item of event.items) {
            if (!seen.has(item.id)) {
              seen.add(item.id);
              additions.push(item);
            }
          }
          return additions.length > 0 ? [...prev, ...additions] : prev;
        });
        void hydrateCachedThumbnails(event.items, thumbEpochRef.current);
      }
    }).then((unlisten) => {
      if (active) {
        unlisteners.push(unlisten);
      } else {
        unlisten();
      }
    });

    void onPhoneMediaDeleted((ev) => {
      if (!active) {
        return;
      }
      const removedIds = new Set<string>();
      const nextMedia = mediaItemsRef.current.filter((item) => {
        const isMatch =
          item.deviceSerial === ev.deviceSerial &&
          item.devicePath === ev.devicePath;
        if (isMatch) {
          removedIds.add(item.id);
        }
        return !isMatch;
      });

      if (removedIds.size > 0) {
        setMediaItems(nextMedia);
        for (const id of removedIds) {
          thumbQueueRef.current.delete(id);
        }
        setSelectedIds((prev) => {
          let hasDeleted = false;
          for (const id of removedIds) {
            if (prev.has(id)) {
              hasDeleted = true;
              break;
            }
          }
          if (!hasDeleted) {
            return prev;
          }
          const next = new Set(prev);
          for (const id of removedIds) {
            next.delete(id);
          }
          return next;
        });
        if (lastAnchorIdRef.current && removedIds.has(lastAnchorIdRef.current)) {
          lastAnchorIdRef.current = null;
        }
      }

      setPreviewItem((curr) => {
        if (
          curr &&
          ((curr.deviceSerial === ev.deviceSerial &&
            curr.devicePath === ev.devicePath) ||
            removedIds.has(curr.id))
        ) {
          return null;
        }
        return curr;
      });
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
      setTransferSpeeds((prev) => {
        if (progress.state === "uploading") {
          return {
            ...prev,
            [progress.taskId]: {
              speedBps: progress.speedBps,
              etaSeconds: progress.etaSeconds,
            },
          };
        }
        if (!(progress.taskId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[progress.taskId];
        return next;
      });

      const current = transfersRef.current;
      const known = current.some((task) => task.id === progress.taskId);

      if (known) {
        const nextTransfers = current.map((task) => {
          if (task.id !== progress.taskId) {
            return task;
          }
          if (progress.state === "completed") {
            dirtyDriveFoldersRef.current.add(task.destinationFolderId);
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
      mountedRef.current = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [
    applyDevicesUpdate,
    demoMode,
    hydrateCachedThumbnails,
    setMediaItems,
    setTransfers,
  ]);

  const pumpThumbnailQueue = useCallback(() => {
    while (
      activeThumbWorkersRef.current < MAX_CONCURRENT_THUMBS &&
      thumbQueueRef.current.size > 0
    ) {
      const nextEntry = popLatestQueuedThumb(thumbQueueRef.current);
      if (!nextEntry) {
        break;
      }
      const [itemId, item] = nextEntry;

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
        .catch((err: unknown) => {
          if (epoch !== thumbEpochRef.current) {
            return;
          }
          thumbUrlsRef.current[itemId] = null;
          setThumbnailUrls((prev) =>
            prev[itemId] === null ? prev : { ...prev, [itemId]: null }
          );
          // Backend defers MTP full-file thumbnail pulls while uploads use the phone: retry later.
          if (String(err).includes("while uploads are using the phone")) {
            setTimeout(() => {
              if (epoch !== thumbEpochRef.current) {
                return;
              }
              delete thumbUrlsRef.current[itemId];
              setThumbnailUrls((prev) => {
                if (prev[itemId] !== null) {
                  return prev;
                }
                const next = { ...prev };
                delete next[itemId];
                return next;
              });
            }, 30_000);
          }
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

  const refreshThumbnail = useCallback(
    (item: MediaItem) => {
      if (demoMode) {
        return;
      }
      if (thumbUrlsRef.current[item.id]) {
        return;
      }
      if (item.id in thumbUrlsRef.current) {
        delete thumbUrlsRef.current[item.id];
        setThumbnailUrls((prev) => {
          if (!(item.id in prev) || prev[item.id]) {
            return prev;
          }
          const next = { ...prev };
          delete next[item.id];
          return next;
        });
      }
      requestThumbnailForItem(item);
    },
    [demoMode, requestThumbnailForItem]
  );

  const pumpDriveThumbnailQueue = useCallback(() => {
    while (
      activeDriveThumbWorkersRef.current < MAX_CONCURRENT_THUMBS &&
      driveThumbQueueRef.current.size > 0
    ) {
      const nextEntry = popLatestQueuedThumb(driveThumbQueueRef.current);
      if (!nextEntry) {
        break;
      }
      const [itemId, item] = nextEntry;

      if (
        itemId in driveThumbUrlsRef.current ||
        driveThumbInFlightRef.current.has(itemId)
      ) {
        continue;
      }

      const epoch = driveThumbEpochRef.current;
      driveThumbInFlightRef.current.add(itemId);
      activeDriveThumbWorkersRef.current += 1;

      void requestDriveThumbnail(item)
        .then((url) => {
          if (epoch !== driveThumbEpochRef.current) {
            return;
          }
          driveThumbUrlsRef.current[itemId] = url;
          setDriveThumbnailUrls((prev) =>
            prev[itemId] === url ? prev : { ...prev, [itemId]: url }
          );
        })
        .catch(() => {
          if (epoch !== driveThumbEpochRef.current) {
            return;
          }
          driveThumbUrlsRef.current[itemId] = null;
          setDriveThumbnailUrls((prev) =>
            prev[itemId] === null ? prev : { ...prev, [itemId]: null }
          );
        })
        .finally(() => {
          driveThumbInFlightRef.current.delete(itemId);
          activeDriveThumbWorkersRef.current = Math.max(
            0,
            activeDriveThumbWorkersRef.current - 1
          );
          pumpDriveThumbnailQueue();
        });
    }
  }, []);

  const requestDriveThumbnailForItem = useCallback(
    (item: DriveMediaItem) => {
      if (
        item.id in driveThumbUrlsRef.current ||
        driveThumbInFlightRef.current.has(item.id)
      ) {
        return;
      }
      if (driveThumbQueueRef.current.has(item.id)) {
        driveThumbQueueRef.current.delete(item.id);
      }
      driveThumbQueueRef.current.set(item.id, item);

      while (driveThumbQueueRef.current.size > MAX_PENDING_THUMBS) {
        const oldestKey = driveThumbQueueRef.current.keys().next().value as
          | string
          | undefined;
        if (oldestKey === undefined) {
          break;
        }
        driveThumbQueueRef.current.delete(oldestKey);
      }

      pumpDriveThumbnailQueue();
    },
    [pumpDriveThumbnailQueue]
  );

  const refreshDriveFolderAction = useCallback(async () => {
    if (demoMode || !authStatus.signedIn || !activeDestination) {
      return;
    }
    await loadDriveFolderPage(activeDestination.folderId, null, false);
  }, [activeDestination, authStatus.signedIn, demoMode, loadDriveFolderPage]);

  const loadMoreDriveMediaAction = useCallback(async () => {
    if (
      demoMode ||
      !authStatus.signedIn ||
      !activeDestination ||
      !driveNextPageToken ||
      driveLoading ||
      driveLoadingMore ||
      driveError // stop continuous loading after a failed page until Refresh
    ) {
      return;
    }
    await loadDriveFolderPage(
      activeDestination.folderId,
      driveNextPageToken,
      true
    );
  }, [
    activeDestination,
    authStatus.signedIn,
    demoMode,
    driveLoading,
    driveError,
    driveLoadingMore,
    driveNextPageToken,
    loadDriveFolderPage,
  ]);

  const openDriveDestinationAction = useCallback((destinationId: string) => {
    setActiveDestinationId(destinationId);
    setActiveView("drive");
  }, []);

  const resetDriveFilters = useCallback(() => {
    setDriveMediaFilter("all");
    setDriveSearchQuery("");
  }, []);

  const clearThumbnailCacheAction = useCallback(async () => {
    if (demoMode) {
      return 24_500_000;
    }
    const cleared = await clearThumbnailCache();
    resetThumbnails();
    resetDriveThumbnails();
    return cleared;
  }, [demoMode, resetDriveThumbnails, resetThumbnails]);

  const refreshDevicesAction = useCallback(async () => {
    if (demoMode) {
      return;
    }
    setRefreshingDevices(true);
    try {
      const nextDevices = await refreshDevices();
      applyDevicesUpdate(nextDevices);
    } finally {
      setRefreshingDevices(false);
    }
  }, [applyDevicesUpdate, demoMode]);

  const rescanActiveDevice = useCallback(async () => {
    if (demoMode) {
      return;
    }
    if (!activeDevice || activeDevice.state !== "connected") {
      return;
    }
    lastScannedKeyRef.current = `${activeDevice.id}:${activeDevice.transport}:${activeDevice.state}`;
    await runScanForDevice(activeDevice.id);
  }, [activeDevice, demoMode, runScanForDevice]);

  const setGroupByDate = useCallback((grouped: boolean) => {
    setGroupByDateState(grouped);
    if (typeof window !== "undefined") {
      try {
        window.localStorage.setItem(
          GROUP_BY_DATE_STORAGE_KEY,
          grouped ? "true" : "false"
        );
      } catch {
        // Ignore storage persistence failures in restricted environments
      }
    }
  }, []);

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

  const resolveFolderAction = useCallback(
    async (url: string) => {
      if (demoMode) {
        return {
          folderId: `demo-folder-${Date.now()}`,
          name: "Shared Studio Folder",
          webViewLink: url,
          isSharedDrive: false,
          canAddChildren: true,
        };
      }
      return resolveDriveFolder(url);
    },
    [demoMode]
  );

  const saveDestinationAction = useCallback(
    async (input: SaveDestinationInput) => {
      if (demoMode) {
        const saved: Destination = {
          id: `demo-dest-${Date.now()}`,
          folderId: input.folderId,
          driveName: input.driveName,
          customLabel: input.customLabel ?? null,
          url: input.url,
          isSharedDrive: input.isSharedDrive,
          pinned: false,
          lastUsedAt: Math.floor(Date.now() / 1000),
          createdAt: Math.floor(Date.now() / 1000),
        };
        setDestinations((prev) => [saved, ...prev]);
        setActiveDestinationId(saved.id);
        return saved;
      }
      const saved = await saveDestination(input);
      await refreshDestinations();
      setActiveDestinationId(saved.id);
      return saved;
    },
    [demoMode, refreshDestinations]
  );

  const deleteDestinationAction = useCallback(
    async (id: string) => {
      if (demoMode) {
        setDestinations((prev) => {
          const next = prev.filter((d) => d.id !== id);
          setActiveDestinationId((curr) =>
            curr === id ? (next[0]?.id ?? null) : curr
          );
          return next;
        });
        return;
      }
      await deleteDestination(id);
      await refreshDestinations();
    },
    [demoMode, refreshDestinations]
  );

  const togglePinDestinationAction = useCallback(
    async (id: string, pinned: boolean) => {
      if (demoMode) {
        setDestinations((prev) =>
          prev.map((d) => (d.id === id ? { ...d, pinned } : d))
        );
        return;
      }
      await togglePinDestination(id, pinned);
      await refreshDestinations();
    },
    [demoMode, refreshDestinations]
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

  const checkForUpdateAction = useCallback(async () => {
    if (demoMode) {
      const next: UpdateInfo = isBrowserDemoUpdateFlag()
        ? createDemoUpdateInfo()
        : {
            currentVersion: "0.1.0",
            latestVersion: "0.1.0",
            updateAvailable: false,
            releaseUrl: "https://github.com/jherobred/CableDrive/releases",
            portableUrl: null,
            portableName: null,
            installerUrl: null,
            installerName: null,
            checksumUrl: null,
            releaseNotes: null,
          };
      setUpdateInfo(next);
      setUpdateError(null);
      return next;
    }

    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const info = await checkForUpdate();
      setUpdateInfo(info);
      return info;
    } catch (err) {
      setUpdateError(err instanceof Error ? err.message : String(err));
      return null;
    } finally {
      setCheckingUpdate(false);
    }
  }, [demoMode]);

  const installUpdateAction = useCallback(async () => {
    if (
      !updateInfo ||
      !updateInfo.updateAvailable ||
      installingUpdateRef.current
    ) {
      return;
    }
    installingUpdateRef.current = true;
    setUpdatingUpdate(true);
    setUpdateError(null);
    setUpdateProgress({
      downloadedBytes: 0,
      totalBytes: null,
      status: "downloading",
    });
    try {
      await applyInPlaceUpdate(updateInfo);
    } catch (err) {
      setUpdateProgress(null);
      setUpdateError(err instanceof Error ? err.message : String(err));
    } finally {
      installingUpdateRef.current = false;
      setUpdatingUpdate(false);
    }
  }, [updateInfo]);

  const importOAuthClientJsonAction = useCallback(
    async (jsonContent: string) => {
      if (demoMode) {
        const next: AuthStatus = {
          configured: true,
          signedIn: false,
          email: null,
          name: null,
          clientIdHint: "demo-client...nt.com",
        };
        setAuthStatus(next);
        return next;
      }
      const next = await importOauthClientJson(jsonContent);
      setAuthStatus(next);
      return next;
    },
    [demoMode]
  );

  const saveOAuthClientManualAction = useCallback(
    async (clientId: string, clientSecret: string) => {
      if (demoMode) {
        const next: AuthStatus = {
          configured: true,
          signedIn: false,
          email: null,
          name: null,
          clientIdHint:
            clientId.length > 18
              ? `${clientId.slice(0, 12)}...${clientId.slice(-6)}`
              : clientId,
        };
        setAuthStatus(next);
        return next;
      }
      const next = await saveOauthClientManual(clientId, clientSecret);
      setAuthStatus(next);
      return next;
    },
    [demoMode]
  );

  const startGoogleSignInAction = useCallback(async () => {
    if (demoMode) {
      const next: AuthStatus = {
        configured: true,
        signedIn: true,
        email: "alex@example.com",
        name: "Alex Rivera",
        clientIdHint: authStatus.clientIdHint || "948271635042...nt.com",
      };
      setAuthStatus(next);
      return next;
    }
    const next = await startGoogleSignIn();
    setAuthStatus(next);
    return next;
  }, [authStatus.clientIdHint, demoMode]);

  const signOutGoogleAction = useCallback(async () => {
    if (demoMode) {
      const next: AuthStatus = {
        configured: authStatus.configured,
        signedIn: false,
        email: null,
        name: null,
        clientIdHint: authStatus.clientIdHint,
      };
      setAuthStatus(next);
      return next;
    }
    const next = await signOutGoogle();
    setAuthStatus(next);
    return next;
  }, [authStatus.clientIdHint, authStatus.configured, demoMode]);

  const resetOAuthConfigAction = useCallback(async () => {
    if (demoMode) {
      setAuthStatus(DEFAULT_AUTH_STATUS);
      return DEFAULT_AUTH_STATUS;
    }
    const next = await resetOauthConfig();
    setAuthStatus(next);
    return next;
  }, [demoMode]);

  const saveSettingsAction = useCallback(
    async (nextSettings: AppSettings) => {
      if (demoMode) {
        setSettings(nextSettings);
        return nextSettings;
      }
      const saved = await saveSettings(nextSettings);
      setSettings(saved);
      void refreshToolStatus();
      void refreshStagingFreeBytes();
      return saved;
    },
    [demoMode, refreshStagingFreeBytes, refreshToolStatus]
  );

  const toggleSkipDuplicatesAction = useCallback(
    async (skip: boolean) => {
      const nextSettings: AppSettings = {
        ...settings,
        skipDuplicates: skip,
      };
      setSettings(nextSettings);
      if (demoMode) {
        return;
      }
      try {
        const saved = await saveSettings(nextSettings);
        setSettings(saved);
      } catch {
        // Keep local toggle responsive; explicit Settings save surfaces persistence errors
      }
    },
    [demoMode, settings]
  );

  const clearUploadError = useCallback(() => {
    setUploadError(null);
  }, []);

  const dismissRecoveryBanner = useCallback(() => {
    setRecoveryBannerDismissed(true);
  }, []);

  const enqueueMediaItems = useCallback(
    async (itemsToUpload: MediaItem[]) => {
      const dest = destinations.find((d) => d.id === activeDestinationId);
      if (!dest || itemsToUpload.length === 0) {
        return;
      }

      setUploading(true);
      setUploadError(null);
      try {
        if (demoMode) {
          const now = Math.floor(Date.now() / 1000);
          const created: TransferTask[] = itemsToUpload.map((item, idx) => ({
            id: `demo-enqueue-${now}-${idx}`,
            deviceSerial: item.deviceSerial,
            transport: item.transport,
            devicePath: item.devicePath,
            filename: item.filename,
            mimeType: item.mimeType,
            totalBytes: item.sizeBytes,
            stagedPath: null,
            destinationFolderId: dest.folderId,
            destinationName: dest.customLabel || dest.driveName,
            sessionUri: null,
            bytesUploaded: 0,
            driveFileId: null,
            state: "queued",
            errorMessage: null,
            deleteAfterUpload,
            createdAt: now,
            updatedAt: now,
          }));
          setTransfers([...created, ...transfersRef.current]);
          setSelectedIds(new Set());
          setModals((prev) => ({ ...prev, queueOpen: true }));
          return;
        }

        await enqueueTransfers(
          itemsToUpload,
          dest.id,
          settings.skipDuplicates,
          deleteAfterUpload
        );
        await refreshTransfers();
        setSelectedIds(new Set());
        lastAnchorIdRef.current = null;
        setModals((prev) => ({ ...prev, queueOpen: true }));
      } catch (err) {
        setUploadError(err instanceof Error ? err.message : String(err));
      } finally {
        setUploading(false);
      }
    },
    [
      activeDestinationId,
      deleteAfterUpload,
      demoMode,
      destinations,
      refreshTransfers,
      setTransfers,
      settings.skipDuplicates,
    ]
  );

  const startUploadAction = useCallback(async () => {
    const itemsToUpload = mediaItems.filter((item) => selectedIds.has(item.id));
    await enqueueMediaItems(itemsToUpload);
  }, [enqueueMediaItems, mediaItems, selectedIds]);

  const uploadAllVisibleAction = useCallback(async () => {
    await enqueueMediaItems(filteredMediaItems);
  }, [enqueueMediaItems, filteredMediaItems]);

  const pauseTransferAction = useCallback(
    async (taskId: string) => {
      if (demoMode) {
        setTransfers(
          transfersRef.current.map((t) =>
            t.id === taskId ? { ...t, state: "paused" } : t
          )
        );
        return;
      }
      await pauseTransfer(taskId);
      await refreshTransfers();
    },
    [demoMode, refreshTransfers, setTransfers]
  );

  const resumeTransferAction = useCallback(
    async (taskId: string) => {
      if (demoMode) {
        setTransfers(
          transfersRef.current.map((t) =>
            t.id === taskId ? { ...t, state: "uploading" } : t
          )
        );
        return;
      }
      await resumeTransfer(taskId);
      await refreshTransfers();
    },
    [demoMode, refreshTransfers, setTransfers]
  );

  const retryTransferAction = useCallback(
    async (taskId: string) => {
      if (demoMode) {
        setTransfers(
          transfersRef.current.map((t) =>
            t.id === taskId
              ? { ...t, state: "queued", errorMessage: null }
              : t
          )
        );
        return;
      }
      await retryTransfer(taskId);
      await refreshTransfers();
    },
    [demoMode, refreshTransfers, setTransfers]
  );

  const cancelTransferAction = useCallback(
    async (taskId: string) => {
      if (demoMode) {
        setTransfers(
          transfersRef.current.map((t) =>
            t.id === taskId ? { ...t, state: "cancelled" } : t
          )
        );
        return;
      }
      await cancelTransfer(taskId);
      await refreshTransfers();
    },
    [demoMode, refreshTransfers, setTransfers]
  );

  const pauseAllTransfersAction = useCallback(async () => {
    if (demoMode) {
      setTransfers(
        transfersRef.current.map((t) =>
          t.state === "queued" ||
          t.state === "staging" ||
          t.state === "uploading"
            ? { ...t, state: "paused" }
            : t
        )
      );
      return;
    }
    await pauseAllTransfers();
    await refreshTransfers();
  }, [demoMode, refreshTransfers, setTransfers]);

  const resumeAllTransfersAction = useCallback(async () => {
    if (demoMode) {
      setTransfers(
        transfersRef.current.map((t) =>
          t.state === "paused" ? { ...t, state: "uploading" } : t
        )
      );
      setRecoveryBannerDismissed(true);
      setModals((prev) => ({ ...prev, queueOpen: true }));
      return;
    }
    await resumeAllTransfers();
    await refreshTransfers();
    setRecoveryBannerDismissed(true);
  }, [demoMode, refreshTransfers, setTransfers]);

  const cancelAllTransfersAction = useCallback(async () => {
    if (demoMode) {
      let count = 0;
      const now = Math.floor(Date.now() / 1000);
      setTransfers(
        transfersRef.current.map((t) => {
          if (
            t.state === "queued" ||
            t.state === "staging" ||
            t.state === "uploading" ||
            t.state === "paused" ||
            t.state === "failed"
          ) {
            count += 1;
            return {
              ...t,
              state: "cancelled",
              errorMessage: null,
              updatedAt: now,
            };
          }
          return t;
        })
      );
      setTransferSpeeds({});
      return count;
    }
    const cancelled = await cancelAllTransfers();
    setTransferSpeeds({});
    await refreshTransfers();
    return cancelled;
  }, [demoMode, refreshTransfers, setTransfers]);

  const retryAllFailedTransfersAction = useCallback(async () => {
    if (demoMode) {
      let count = 0;
      setTransfers(
        transfersRef.current.map((t) => {
          if (t.state === "failed") {
            count += 1;
            return { ...t, state: "queued", errorMessage: null };
          }
          return t;
        })
      );
      return count;
    }
    const retried = await retryAllFailedTransfers();
    await refreshTransfers();
    return retried;
  }, [demoMode, refreshTransfers, setTransfers]);

  const clearCompletedTransfersAction = useCallback(async () => {
    if (demoMode) {
      const before = transfersRef.current.length;
      const next = transfersRef.current.filter(
        (t) =>
          t.state !== "completed" &&
          t.state !== "skipped" &&
          t.state !== "cancelled"
      );
      setTransfers(next);
      return before - next.length;
    }
    const removed = await clearCompletedTransfers();
    await refreshTransfers();
    return removed;
  }, [demoMode, refreshTransfers, setTransfers]);

  const clearCancelledTransfersAction = useCallback(async () => {
    if (demoMode) {
      const before = transfersRef.current.length;
      const next = transfersRef.current.filter((t) => t.state !== "cancelled");
      setTransfers(next);
      return before - next.length;
    }
    const removed = await clearCancelledTransfers();
    await refreshTransfers();
    return removed;
  }, [demoMode, refreshTransfers, setTransfers]);

  const value = useMemo<AppStoreContextValue>(
    () => ({
      activeView,
      setActiveView,
      devices,
      activeDeviceId,
      activeDevice,
      mediaItems,
      filteredMediaItems,
      driveMediaItems,
      filteredDriveMediaItems,
      driveLoading,
      driveLoadingMore,
      driveNextPageToken,
      driveError,
      driveMediaFilter,
      driveSearchQuery,
      driveSortBy,
      driveThumbnailUrls,
      drivePreviewItem,
      scanProgress,
      scanning,
      scanError,
      refreshingDevices,
      selectedIds,
      activeAlbum,
      mediaFilter,
      searchQuery,
      sortBy,
      groupByDate,
      deleteAfterUpload,
      destinations,
      activeDestinationId,
      activeDestination,
      selectedBytes,
      authStatus,
      transfers,
      transferSpeeds,
      uploading,
      uploadError,
      recoveryBannerDismissed,
      settings,
      toolStatus,
      stagingFreeBytes,
      previewItem,
      modals,
      thumbnailUrls,
      updateInfo,
      checkingUpdate,
      updatingUpdate,
      updateProgress,
      updateError,
      checkForUpdateAction,
      installUpdateAction,
      setActiveDeviceId,
      refreshDevicesAction,
      rescanActiveDevice,
      setActiveAlbum,
      setMediaFilter,
      setSearchQuery,
      setSortBy,
      setGroupByDate,
      setDeleteAfterUpload,
      resetFilters,
      setDriveMediaFilter,
      setDriveSearchQuery,
      setDriveSortBy,
      resetDriveFilters,
      setDrivePreviewItem,
      requestDriveThumbnailForItem,
      refreshDriveFolderAction,
      loadMoreDriveMediaAction,
      openDriveDestinationAction,
      toggleSelectItem,
      toggleSelectDay,
      selectAllVisible,
      clearSelection,
      requestThumbnailForItem,
      refreshThumbnail,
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
      importOAuthClientJsonAction,
      saveOAuthClientManualAction,
      startGoogleSignInAction,
      signOutGoogleAction,
      resetOAuthConfigAction,
      saveSettingsAction,
      toggleSkipDuplicatesAction,
      startUploadAction,
      uploadAllVisibleAction,
      clearUploadError,
      dismissRecoveryBanner,
      pauseTransferAction,
      resumeTransferAction,
      retryTransferAction,
      cancelTransferAction,
      pauseAllTransfersAction,
      resumeAllTransfersAction,
      cancelAllTransfersAction,
      retryAllFailedTransfersAction,
      clearCompletedTransfersAction,
      clearCancelledTransfersAction,
      refreshAuthStatus,
      refreshDestinations,
      refreshTransfers,
      refreshSettings,
      refreshStagingFreeBytes,
      refreshToolStatus,
    }),
    [
      activeView,
      devices,
      activeDeviceId,
      activeDevice,
      mediaItems,
      filteredMediaItems,
      driveMediaItems,
      filteredDriveMediaItems,
      driveLoading,
      driveLoadingMore,
      driveNextPageToken,
      driveError,
      driveMediaFilter,
      driveSearchQuery,
      driveSortBy,
      driveThumbnailUrls,
      drivePreviewItem,
      scanProgress,
      scanning,
      scanError,
      refreshingDevices,
      selectedIds,
      activeAlbum,
      mediaFilter,
      searchQuery,
      sortBy,
      groupByDate,
      deleteAfterUpload,
      destinations,
      activeDestinationId,
      activeDestination,
      selectedBytes,
      authStatus,
      transfers,
      transferSpeeds,
      uploading,
      uploadError,
      recoveryBannerDismissed,
      settings,
      toolStatus,
      stagingFreeBytes,
      previewItem,
      modals,
      thumbnailUrls,
      updateInfo,
      checkingUpdate,
      updatingUpdate,
      updateProgress,
      updateError,
      checkForUpdateAction,
      installUpdateAction,
      refreshDevicesAction,
      rescanActiveDevice,
      setGroupByDate,
      resetFilters,
      resetDriveFilters,
      requestDriveThumbnailForItem,
      refreshDriveFolderAction,
      loadMoreDriveMediaAction,
      openDriveDestinationAction,
      toggleSelectItem,
      toggleSelectDay,
      selectAllVisible,
      clearSelection,
      requestThumbnailForItem,
      refreshThumbnail,
      clearThumbnailCacheAction,
      resolveFolderAction,
      saveDestinationAction,
      deleteDestinationAction,
      togglePinDestinationAction,
      setOAuthOpen,
      setSettingsOpen,
      setQueueOpen,
      setTransfers,
      importOAuthClientJsonAction,
      saveOAuthClientManualAction,
      startGoogleSignInAction,
      signOutGoogleAction,
      resetOAuthConfigAction,
      saveSettingsAction,
      toggleSkipDuplicatesAction,
      startUploadAction,
      uploadAllVisibleAction,
      clearUploadError,
      dismissRecoveryBanner,
      pauseTransferAction,
      resumeTransferAction,
      retryTransferAction,
      cancelTransferAction,
      pauseAllTransfersAction,
      resumeAllTransfersAction,
      cancelAllTransfersAction,
      retryAllFailedTransfersAction,
      clearCompletedTransfersAction,
      clearCancelledTransfersAction,
      refreshAuthStatus,
      refreshDestinations,
      refreshTransfers,
      refreshSettings,
      refreshStagingFreeBytes,
      refreshToolStatus,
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
