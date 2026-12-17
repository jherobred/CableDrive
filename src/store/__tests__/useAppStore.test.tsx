import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  DeviceInfo,
  MediaItem,
  PhoneMediaDeletedEvent,
  ScanBatchEvent,
  TransferProgressEvent,
  TransferTask,
  UpdateInfo,
} from "../../types/cabledrive";
import { AppStoreProvider, useAppStore } from "../useAppStore";

let progressHandler: ((event: TransferProgressEvent) => void) | null = null;
let scanBatchHandler: ((event: ScanBatchEvent) => void) | null = null;
let phoneMediaDeletedHandler: ((event: PhoneMediaDeletedEvent) => void) | null =
  null;
const mockCheckForUpdate = vi.fn<() => Promise<UpdateInfo>>();
const mockApplyInPlaceUpdate = vi.fn<(info: UpdateInfo) => Promise<void>>();
const mockGetDevices = vi.fn<() => Promise<DeviceInfo[]>>();
const mockScanDeviceMedia =
  vi.fn<(deviceId: string, scanId?: string) => Promise<MediaItem[]>>();
const mockGetCachedThumbnails =
  vi.fn<(items: MediaItem[]) => Promise<Record<string, string>>>();
const mockRequestThumbnail = vi.fn<(item: MediaItem) => Promise<string | null>>();

const mockTask: TransferTask = {
  id: "task-1",
  deviceSerial: "R5CR123ABC",
  transport: "adb",
  devicePath: "/sdcard/DCIM/Camera/IMG_001.jpg",
  filename: "IMG_001.jpg",
  mimeType: "image/jpeg",
  totalBytes: 2048,
  stagedPath: null,
  destinationFolderId: "folder-1",
  destinationName: "Camera Roll",
  sessionUri: null,
  bytesUploaded: 0,
  driveFileId: null,
  state: "queued",
  errorMessage: null,
  deleteAfterUpload: false,
  createdAt: 1765972800,
  updatedAt: 1765972800,
};

const mockListTransfers = vi.fn<() => Promise<TransferTask[]>>();

vi.mock("../../api/tauri", () => ({
  DEFAULT_AUTH_STATUS: {
    configured: false,
    signedIn: false,
    email: null,
    name: null,
    clientIdHint: null,
  },
  DEFAULT_SETTINGS: {
    adbPath: null,
    ffmpegPath: null,
    stagingDir: null,
    maxConcurrency: 2,
    skipDuplicates: true,
  },
  DEFAULT_TOOL_STATUS: {
    adbFound: false,
    adbPath: null,
    ffmpegFound: false,
    ffmpegPath: null,
  },
  getDevices: () => mockGetDevices(),
  refreshDevices: vi.fn().mockResolvedValue([]),
  scanDeviceMedia: (deviceId: string, scanId?: string) =>
    mockScanDeviceMedia(deviceId, scanId),
  getCachedThumbnails: (items: MediaItem[]) => mockGetCachedThumbnails(items),
  requestThumbnail: (item: MediaItem) => mockRequestThumbnail(item),
  listDriveFolderMedia: vi.fn().mockResolvedValue({ items: [], nextPageToken: null }),
  getCachedDriveThumbnails: vi.fn().mockResolvedValue({}),
  requestDriveThumbnail: vi.fn().mockResolvedValue(null),
  getDrivePreviewFile: vi.fn(),
  transcodeDrivePreviewVideo: vi.fn(),
  getAuthStatus: vi.fn().mockResolvedValue({
    configured: false,
    signedIn: false,
    email: null,
    name: null,
    clientIdHint: null,
  }),
  listDestinations: vi.fn().mockResolvedValue([]),
  listTransfers: () => mockListTransfers(),
  getSettings: vi.fn().mockResolvedValue({
    adbPath: null,
    ffmpegPath: null,
    stagingDir: null,
    maxConcurrency: 2,
    skipDuplicates: true,
  }),
  getStagingFreeBytes: vi.fn().mockResolvedValue(0),
  getToolStatus: vi.fn().mockResolvedValue({
    adbFound: false,
    adbPath: null,
    ffmpegFound: false,
    ffmpegPath: null,
  }),
  clearThumbnailCache: vi.fn().mockResolvedValue(0),
  resolveDriveFolder: vi.fn(),
  saveDestination: vi.fn(),
  deleteDestination: vi.fn(),
  togglePinDestination: vi.fn(),
  isTauriRuntime: vi.fn().mockReturnValue(false),
  importOauthClientJson: vi.fn(),
  saveOauthClientManual: vi.fn(),
  startGoogleSignIn: vi.fn(),
  signOutGoogle: vi.fn(),
  resetOauthConfig: vi.fn(),
  enqueueTransfers: vi.fn().mockResolvedValue([]),
  pauseTransfer: vi.fn(),
  resumeTransfer: vi.fn(),
  retryTransfer: vi.fn(),
  cancelTransfer: vi.fn(),
  pauseAllTransfers: vi.fn(),
  resumeAllTransfers: vi.fn(),
  clearCompletedTransfers: vi.fn().mockResolvedValue(0),
  saveSettings: vi.fn(),
  checkForUpdate: () => mockCheckForUpdate(),
  applyInPlaceUpdate: (info: UpdateInfo) => mockApplyInPlaceUpdate(info),
  downloadAndLaunchUpdate: vi.fn().mockResolvedValue(undefined),
  onDeviceChanged: vi.fn().mockResolvedValue(() => {}),
  onScanProgress: vi.fn().mockResolvedValue(() => {}),
  onScanBatch: vi
    .fn()
    .mockImplementation(async (cb: (event: ScanBatchEvent) => void) => {
      scanBatchHandler = cb;
      return () => {
        scanBatchHandler = null;
      };
    }),
  onPhoneMediaDeleted: vi
    .fn()
    .mockImplementation(async (cb: (event: PhoneMediaDeletedEvent) => void) => {
      phoneMediaDeletedHandler = cb;
      return () => {
        phoneMediaDeletedHandler = null;
      };
    }),
  onUpdateDownloadProgress: vi.fn().mockResolvedValue(() => {}),
  onTransferProgress: vi.fn().mockImplementation(async (cb: (event: TransferProgressEvent) => void) => {
    progressHandler = cb;
    return () => {
      progressHandler = null;
    };
  }),
}));

function TransferProbe() {
  const { transfers } = useAppStore();
  return (
    <div data-testid="transfers">
      {transfers.map((t) => `${t.id}:${t.state}:${t.bytesUploaded}`).join(",")}
    </div>
  );
}

describe("useAppStore transfer progress sync", () => {
  beforeEach(() => {
    progressHandler = null;
    scanBatchHandler = null;
    phoneMediaDeletedHandler = null;
    window.localStorage.clear();
    window.history.replaceState(null, "", "/");
    mockListTransfers.mockReset();
    mockListTransfers.mockResolvedValue([mockTask]);
    mockGetDevices.mockReset();
    mockGetDevices.mockResolvedValue([]);
    mockScanDeviceMedia.mockReset();
    mockScanDeviceMedia.mockResolvedValue([]);
    mockGetCachedThumbnails.mockReset();
    mockGetCachedThumbnails.mockResolvedValue({});
    mockRequestThumbnail.mockReset();
    mockRequestThumbnail.mockResolvedValue(null);
    mockApplyInPlaceUpdate.mockReset();
    mockApplyInPlaceUpdate.mockResolvedValue(undefined);
    mockCheckForUpdate.mockReset();
    mockCheckForUpdate.mockResolvedValue({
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
    });
  });

  it("updates known transfers from progress events without re-fetching listTransfers", async () => {
    render(
      <AppStoreProvider>
        <TransferProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("transfers")).toHaveTextContent(
        "task-1:queued:0"
      );
    });
    expect(mockListTransfers).toHaveBeenCalledTimes(1);

    await waitFor(() => {
      expect(progressHandler).not.toBeNull();
    });

    act(() => {
      progressHandler?.({
        taskId: "task-1",
        state: "uploading",
        bytesUploaded: 512,
        totalBytes: 2048,
        speedBps: 1024,
        etaSeconds: 2,
        errorMessage: null,
        driveFileId: null,
      });
    });

    act(() => {
      progressHandler?.({
        taskId: "task-1",
        state: "uploading",
        bytesUploaded: 1024,
        totalBytes: 2048,
        speedBps: 1024,
        etaSeconds: 1,
        errorMessage: null,
        driveFileId: null,
      });
    });

    expect(screen.getByTestId("transfers")).toHaveTextContent(
      "task-1:uploading:1024"
    );
    expect(mockListTransfers).toHaveBeenCalledTimes(1);

    const addedTask: TransferTask = { ...mockTask, id: "task-new" };
    mockListTransfers.mockResolvedValueOnce([mockTask, addedTask]);

    act(() => {
      progressHandler?.({
        taskId: "task-new",
        state: "staging",
        bytesUploaded: 0,
        totalBytes: 2048,
        speedBps: 0,
        etaSeconds: null,
        errorMessage: null,
        driveFileId: null,
      });
    });

    await waitFor(() => {
      expect(mockListTransfers).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(screen.getByTestId("transfers")).toHaveTextContent(
        "task-new:queued:0"
      );
    });
  });

  it("swallows startup checkForUpdate errors silently and gates demo update on ?demo=1&update=1", async () => {
    mockCheckForUpdate.mockRejectedValueOnce(new Error("offline"));

    function UpdateProbe() {
      const { updateInfo, updateError } = useAppStore();
      return (
        <div>
          <span data-testid="update-available">
            {updateInfo ? String(updateInfo.updateAvailable) : "null"}
          </span>
          <span data-testid="update-version">
            {updateInfo ? updateInfo.latestVersion : "none"}
          </span>
          <span data-testid="update-error">{updateError ?? "none"}</span>
        </div>
      );
    }

    const { unmount } = render(
      <AppStoreProvider>
        <UpdateProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(mockCheckForUpdate).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByTestId("update-available")).toHaveTextContent("null");
    expect(screen.getByTestId("update-error")).toHaveTextContent("none");
    unmount();

    window.history.replaceState(null, "", "/?demo=1");
    const demoDefault = render(
      <AppStoreProvider>
        <UpdateProbe />
      </AppStoreProvider>
    );
    expect(screen.getByTestId("update-available")).toHaveTextContent("null");
    demoDefault.unmount();

    window.history.replaceState(null, "", "/?demo=1&update=1");
    const demoWithUpdate = render(
      <AppStoreProvider>
        <UpdateProbe />
      </AppStoreProvider>
    );
    expect(screen.getByTestId("update-available")).toHaveTextContent("true");
    expect(screen.getByTestId("update-version")).toHaveTextContent("0.2.0");
    demoWithUpdate.unmount();

    window.history.replaceState(null, "", "/");
  });

  it("refreshThumbnail clears a negative cache entry and re-requests the thumbnail", async () => {
    const vidItem: MediaItem = {
      id: "vid-refresh-1",
      deviceSerial: "R5CR123ABC",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/Clip.mp4",
      filename: "Clip.mp4",
      album: "Camera",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 25_000_000,
      modifiedEpoch: 1765972800,
      durationMs: 12_000,
      width: 1920,
      height: 1080,
    };

    mockGetDevices.mockResolvedValueOnce([
      {
        id: "dev-1",
        serial: "R5CR123ABC",
        model: "Pixel 9",
        transport: "adb",
        state: "connected",
        message: null,
      },
    ]);
    mockScanDeviceMedia.mockResolvedValueOnce([vidItem]);
    mockRequestThumbnail
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce("http://thumb.localhost/vid-refresh-1.jpg");

    function ThumbProbe() {
      const { mediaItems, thumbnailUrls, requestThumbnailForItem, refreshThumbnail } =
        useAppStore();
      const target = mediaItems[0];
      return (
        <div>
          <span data-testid="thumb-val">
            {target
              ? thumbnailUrls[target.id] === undefined
                ? "undefined"
                : String(thumbnailUrls[target.id])
              : "none"}
          </span>
          <button
            type="button"
            onClick={() => target && requestThumbnailForItem(target)}
          >
            Request
          </button>
          <button
            type="button"
            onClick={() => target && refreshThumbnail(target)}
          >
            Refresh
          </button>
        </div>
      );
    }

    render(
      <AppStoreProvider>
        <ThumbProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("thumb-val")).toHaveTextContent("undefined");
    });

    act(() => {
      screen.getByRole("button", { name: "Request" }).click();
    });

    await waitFor(() => {
      expect(screen.getByTestId("thumb-val")).toHaveTextContent("null");
    });
    expect(mockRequestThumbnail).toHaveBeenCalledTimes(1);

    act(() => {
      screen.getByRole("button", { name: "Refresh" }).click();
    });

    await waitFor(() => {
      expect(screen.getByTestId("thumb-val")).toHaveTextContent(
        "http://thumb.localhost/vid-refresh-1.jpg"
      );
    });
    expect(mockRequestThumbnail).toHaveBeenCalledTimes(2);
  });

  it("streams scan-batch items with disk-cache hydration and removes deleted items on phone-media-deleted", async () => {
    const item1: MediaItem = {
      id: "stream-1",
      deviceSerial: "R5CR123ABC",
      transport: "adb",
      devicePath: "/sdcard/DCIM/Camera/IMG_1.jpg",
      filename: "IMG_1.jpg",
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 1000,
      modifiedEpoch: 1765972800,
      durationMs: null,
      width: 4000,
      height: 3000,
    };
    const item2: MediaItem = {
      ...item1,
      id: "stream-2",
      devicePath: "/sdcard/DCIM/Camera/IMG_2.jpg",
      filename: "IMG_2.jpg",
    };

    mockGetDevices.mockResolvedValueOnce([
      {
        id: "dev-1",
        serial: "R5CR123ABC",
        model: "Pixel 9",
        transport: "adb",
        state: "connected",
        message: null,
      },
    ]);

    let capturedScanId: string | undefined;
    let resolveScan!: (items: MediaItem[]) => void;
    mockScanDeviceMedia.mockImplementationOnce((_deviceId, scanId) => {
      capturedScanId = scanId;
      return new Promise<MediaItem[]>((resolve) => {
        resolveScan = resolve;
      });
    });

    mockGetCachedThumbnails.mockResolvedValueOnce({
      "stream-1": "http://thumb.localhost/cached1.jpg",
    });

    function StreamProbe() {
      const {
        mediaItems,
        scanning,
        thumbnailUrls,
        selectedIds,
        previewItem,
        toggleSelectItem,
        setPreviewItem,
      } = useAppStore();
      return (
        <div>
          <span data-testid="scanning">{String(scanning)}</span>
          <span data-testid="media-ids">
            {mediaItems.map((m) => m.id).join(",")}
          </span>
          <span data-testid="thumb-1">
            {thumbnailUrls["stream-1"] ?? "none"}
          </span>
          <span data-testid="selected-ids">
            {Array.from(selectedIds).join(",")}
          </span>
          <span data-testid="preview-id">{previewItem?.id ?? "none"}</span>
          <button
            type="button"
            onClick={() => {
              toggleSelectItem("stream-1");
              setPreviewItem(mediaItems[0] ?? null);
            }}
          >
            SelectAndPreview
          </button>
        </div>
      );
    }

    render(
      <AppStoreProvider>
        <StreamProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(mockScanDeviceMedia).toHaveBeenCalledTimes(1);
    });
    expect(capturedScanId).toMatch(/^scan-\d+-\d+$/);
    expect(screen.getByTestId("scanning")).toHaveTextContent("true");

    act(() => {
      scanBatchHandler?.({
        scanId: "wrong-scan-id",
        items: [item2],
        scanned: 1,
        folder: "Camera",
      });
      scanBatchHandler?.({
        scanId: capturedScanId!,
        items: [item1],
        scanned: 1,
        folder: "Camera",
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId("media-ids")).toHaveTextContent("stream-1");
      expect(screen.getByTestId("thumb-1")).toHaveTextContent(
        "http://thumb.localhost/cached1.jpg"
      );
    });
    expect(mockGetCachedThumbnails).toHaveBeenCalledWith([item1]);

    act(() => {
      resolveScan([item1, item2]);
    });

    await waitFor(() => {
      expect(screen.getByTestId("scanning")).toHaveTextContent("false");
      expect(screen.getByTestId("media-ids")).toHaveTextContent(
        "stream-1,stream-2"
      );
    });
    expect(screen.getByTestId("thumb-1")).toHaveTextContent(
      "http://thumb.localhost/cached1.jpg"
    );

    act(() => {
      screen.getByRole("button", { name: "SelectAndPreview" }).click();
    });
    expect(screen.getByTestId("selected-ids")).toHaveTextContent("stream-1");
    expect(screen.getByTestId("preview-id")).toHaveTextContent("stream-1");

    act(() => {
      phoneMediaDeletedHandler?.({
        deviceSerial: "R5CR123ABC",
        devicePath: "/sdcard/DCIM/Camera/IMG_1.jpg",
        taskId: "task-del-1",
      });
    });

    expect(screen.getByTestId("media-ids")).toHaveTextContent("stream-2");
    expect(screen.getByTestId("selected-ids")).toHaveTextContent("");
    expect(screen.getByTestId("preview-id")).toHaveTextContent("none");
  });

  it("prioritizes most-recently-requested thumbnails with 8 concurrent workers (LIFO)", async () => {
    const items: MediaItem[] = Array.from({ length: 11 }, (_, idx) => ({
      id: `m-${idx}`,
      deviceSerial: "R5CR123ABC",
      transport: "adb",
      devicePath: `/sdcard/DCIM/Camera/IMG_${idx}.jpg`,
      filename: `IMG_${idx}.jpg`,
      album: "Camera",
      mediaType: "photo",
      mimeType: "image/jpeg",
      sizeBytes: 1000,
      modifiedEpoch: 1765972800 - idx,
      durationMs: null,
      width: 4000,
      height: 3000,
    }));

    mockGetDevices.mockResolvedValueOnce([
      {
        id: "dev-1",
        serial: "R5CR123ABC",
        model: "Pixel 9",
        transport: "adb",
        state: "connected",
        message: null,
      },
    ]);
    mockScanDeviceMedia.mockResolvedValueOnce(items);

    const pendingResolvers = new Map<string, (val: string | null) => void>();
    const dispatchOrder: string[] = [];
    mockRequestThumbnail.mockImplementation((item) => {
      dispatchOrder.push(item.id);
      return new Promise<string | null>((resolve) => {
        pendingResolvers.set(item.id, resolve);
      });
    });

    function LifoProbe() {
      const { mediaItems, requestThumbnailForItem } = useAppStore();
      return (
        <button
          type="button"
          onClick={() => {
            for (const item of mediaItems) {
              requestThumbnailForItem(item);
            }
          }}
        >
          QueueAll
        </button>
      );
    }

    render(
      <AppStoreProvider>
        <LifoProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(mockScanDeviceMedia).toHaveBeenCalledTimes(1);
    });

    await act(async () => {
      screen.getByRole("button", { name: "QueueAll" }).click();
    });

    // First 8 items fill the 8 concurrent worker slots; items 8, 9, 10 sit queued
    expect(dispatchOrder).toEqual([
      "m-0",
      "m-1",
      "m-2",
      "m-3",
      "m-4",
      "m-5",
      "m-6",
      "m-7",
    ]);

    // Completing worker 0 should pop from the end of the queue (m-10, not m-8)
    await act(async () => {
      pendingResolvers.get("m-0")?.("http://thumb.localhost/0.jpg");
    });

    expect(dispatchOrder[8]).toBe("m-10");
  });

  it("persists groupByDate in localStorage and calls applyInPlaceUpdate on installUpdateAction", async () => {
    const availableInfo: UpdateInfo = {
      currentVersion: "0.1.2",
      latestVersion: "0.2.0",
      updateAvailable: true,
      releaseUrl: "https://github.com/jherobred/CableDrive/releases/tag/v0.2.0",
      portableUrl: "https://example.com/CableDrive-0.2.0-portable.exe",
      portableName: "CableDrive-0.2.0-portable.exe",
      installerUrl: null,
      installerName: null,
      checksumUrl: null,
      releaseNotes: null,
    };
    mockCheckForUpdate.mockResolvedValueOnce(availableInfo);

    function SettingsUpdateProbe() {
      const { groupByDate, setGroupByDate, installUpdateAction, updateInfo } =
        useAppStore();
      return (
        <div>
          <span data-testid="grouped">{String(groupByDate)}</span>
          <span data-testid="has-update">
            {String(Boolean(updateInfo?.updateAvailable))}
          </span>
          <button type="button" onClick={() => setGroupByDate(false)}>
            SetContinuous
          </button>
          <button type="button" onClick={() => void installUpdateAction()}>
            DoUpdate
          </button>
        </div>
      );
    }

    render(
      <AppStoreProvider>
        <SettingsUpdateProbe />
      </AppStoreProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId("has-update")).toHaveTextContent("true");
    });
    expect(screen.getByTestId("grouped")).toHaveTextContent("true");

    act(() => {
      screen.getByRole("button", { name: "SetContinuous" }).click();
    });
    expect(screen.getByTestId("grouped")).toHaveTextContent("false");
    expect(window.localStorage.getItem("cabledrive-group-by-date")).toBe(
      "false"
    );

    await act(async () => {
      screen.getByRole("button", { name: "DoUpdate" }).click();
    });
    expect(mockApplyInPlaceUpdate).toHaveBeenCalledWith(availableInfo);
  });
});
