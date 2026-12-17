import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  TransferProgressEvent,
  TransferTask,
  UpdateInfo,
} from "../../types/cabledrive";
import { AppStoreProvider, useAppStore } from "../useAppStore";

let progressHandler: ((event: TransferProgressEvent) => void) | null = null;
const mockCheckForUpdate = vi.fn<() => Promise<UpdateInfo>>();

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
  getDevices: vi.fn().mockResolvedValue([]),
  refreshDevices: vi.fn().mockResolvedValue([]),
  scanDeviceMedia: vi.fn().mockResolvedValue([]),
  requestThumbnail: vi.fn().mockResolvedValue(null),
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
  downloadAndLaunchUpdate: vi.fn().mockResolvedValue(undefined),
  onDeviceChanged: vi.fn().mockResolvedValue(() => {}),
  onScanProgress: vi.fn().mockResolvedValue(() => {}),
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
    window.history.replaceState(null, "", "/");
    mockListTransfers.mockReset();
    mockListTransfers.mockResolvedValue([mockTask]);
    mockCheckForUpdate.mockReset();
    mockCheckForUpdate.mockResolvedValue({
      currentVersion: "0.1.0",
      latestVersion: "0.1.0",
      updateAvailable: false,
      releaseUrl: "https://github.com/jherobred/CableDrive/releases",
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
});
