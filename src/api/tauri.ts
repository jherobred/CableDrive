import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AppSettings,
  AuthStatus,
  Destination,
  DeviceInfo,
  DriveMediaItem,
  DriveMediaPage,
  MediaItem,
  PhoneMediaDeletedEvent,
  ResolvedFolder,
  ScanBatchEvent,
  ScanProgressEvent,
  ToolStatus,
  TransferProgressEvent,
  TransferTask,
  UpdateDownloadProgress,
  UpdateInfo,
} from "../types/cabledrive";

export const DEFAULT_AUTH_STATUS: AuthStatus = {
  configured: false,
  signedIn: false,
  email: null,
  name: null,
  clientIdHint: null,
};

export const DEFAULT_SETTINGS: AppSettings = {
  adbPath: null,
  ffmpegPath: null,
  stagingDir: null,
  maxConcurrency: 2,
  skipDuplicates: true,
};

export const DEFAULT_TOOL_STATUS: ToolStatus = {
  adbFound: false,
  adbPath: null,
  ffmpegFound: false,
  ffmpegPath: null,
};

export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  return Boolean(
    isTauri() ||
      (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__
  );
}

function browserPreviewError(): Error {
  return new Error(
    "CableDrive desktop backend is not attached in browser preview mode."
  );
}

async function invokeOrFallback<T>(
  cmd: string,
  args: Record<string, unknown> | undefined,
  fallback: () => T | Promise<T>
): Promise<T> {
  if (!isTauriRuntime()) {
    return fallback();
  }
  return invoke<T>(cmd, args);
}

export async function getDevices(): Promise<DeviceInfo[]> {
  return invokeOrFallback("get_devices", undefined, () => []);
}

export async function refreshDevices(): Promise<DeviceInfo[]> {
  return invokeOrFallback("refresh_devices", undefined, () => []);
}

export async function scanDeviceMedia(
  deviceId: string,
  scanId?: string
): Promise<MediaItem[]> {
  return invokeOrFallback(
    "scan_device_media",
    scanId !== undefined ? { deviceId, scanId } : { deviceId },
    () => []
  );
}

export async function getCachedThumbnails(
  items: MediaItem[]
): Promise<Record<string, string>> {
  return invokeOrFallback("get_cached_thumbnails", { items }, () => ({}));
}

export async function requestThumbnail(item: MediaItem): Promise<string | null> {
  return invokeOrFallback("request_thumbnail", { item }, () => null);
}

export async function getPreviewFile(item: MediaItem): Promise<string> {
  return invokeOrFallback("get_preview_file", { item }, () => {
    throw browserPreviewError();
  });
}

export async function transcodePreviewVideo(item: MediaItem): Promise<string> {
  return invokeOrFallback("transcode_preview_video", { item }, () => {
    throw browserPreviewError();
  });
}

export async function listDriveFolderMedia(
  folderId: string,
  pageToken?: string | null
): Promise<DriveMediaPage> {
  return invokeOrFallback(
    "list_drive_folder_media",
    { folderId, pageToken: pageToken ?? null },
    () => ({ items: [], nextPageToken: null })
  );
}

export async function getCachedDriveThumbnails(
  items: DriveMediaItem[]
): Promise<Record<string, string>> {
  return invokeOrFallback("get_cached_drive_thumbnails", { items }, () => ({}));
}

export async function requestDriveThumbnail(
  item: DriveMediaItem
): Promise<string | null> {
  return invokeOrFallback("request_drive_thumbnail", { item }, () => null);
}

export async function getDrivePreviewFile(
  item: DriveMediaItem
): Promise<string> {
  return invokeOrFallback("get_drive_preview_file", { item }, () => {
    throw browserPreviewError();
  });
}

export async function transcodeDrivePreviewVideo(
  item: DriveMediaItem
): Promise<string> {
  return invokeOrFallback("transcode_drive_preview_video", { item }, () => {
    throw browserPreviewError();
  });
}

export async function getAuthStatus(): Promise<AuthStatus> {
  return invokeOrFallback("get_auth_status", undefined, () => DEFAULT_AUTH_STATUS);
}

export async function importOauthClientJson(jsonContent: string): Promise<AuthStatus> {
  return invokeOrFallback(
    "import_oauth_client_json",
    { jsonContent },
    () => {
      throw browserPreviewError();
    }
  );
}

export async function saveOauthClientManual(
  clientId: string,
  clientSecret: string
): Promise<AuthStatus> {
  return invokeOrFallback(
    "save_oauth_client_manual",
    { clientId, clientSecret },
    () => {
      throw browserPreviewError();
    }
  );
}

export async function startGoogleSignIn(): Promise<AuthStatus> {
  return invokeOrFallback("start_google_sign_in", undefined, () => {
    throw browserPreviewError();
  });
}

export async function signOutGoogle(): Promise<AuthStatus> {
  return invokeOrFallback("sign_out_google", undefined, () => DEFAULT_AUTH_STATUS);
}

export async function resetOauthConfig(): Promise<AuthStatus> {
  return invokeOrFallback("reset_oauth_config", undefined, () => DEFAULT_AUTH_STATUS);
}

export async function resolveDriveFolder(url: string): Promise<ResolvedFolder> {
  return invokeOrFallback("resolve_drive_folder", { url }, () => {
    throw browserPreviewError();
  });
}

export async function listDestinations(): Promise<Destination[]> {
  return invokeOrFallback("list_destinations", undefined, () => []);
}

export interface SaveDestinationInput {
  folderId: string;
  driveName: string;
  customLabel?: string | null;
  url: string;
  isSharedDrive: boolean;
}

export async function saveDestination(
  input: SaveDestinationInput
): Promise<Destination> {
  return invokeOrFallback(
    "save_destination",
    {
      folderId: input.folderId,
      driveName: input.driveName,
      customLabel: input.customLabel ?? null,
      url: input.url,
      isSharedDrive: input.isSharedDrive,
    },
    () => {
      throw browserPreviewError();
    }
  );
}

export async function deleteDestination(id: string): Promise<void> {
  return invokeOrFallback("delete_destination", { id }, () => {
    throw browserPreviewError();
  });
}

export async function togglePinDestination(
  id: string,
  pinned: boolean
): Promise<void> {
  return invokeOrFallback("toggle_pin_destination", { id, pinned }, () => {
    throw browserPreviewError();
  });
}

export async function listTransfers(): Promise<TransferTask[]> {
  return invokeOrFallback("list_transfers", undefined, () => []);
}

export async function enqueueTransfers(
  items: MediaItem[],
  destinationId: string,
  skipDuplicates: boolean,
  deleteAfterUpload?: boolean
): Promise<TransferTask[]> {
  return invokeOrFallback(
    "enqueue_transfers",
    {
      items,
      destinationId,
      skipDuplicates,
      deleteAfterUpload: deleteAfterUpload ?? false,
    },
    () => {
      throw browserPreviewError();
    }
  );
}

export async function pauseTransfer(taskId: string): Promise<void> {
  return invokeOrFallback("pause_transfer", { taskId }, () => {
    throw browserPreviewError();
  });
}

export async function resumeTransfer(taskId: string): Promise<void> {
  return invokeOrFallback("resume_transfer", { taskId }, () => {
    throw browserPreviewError();
  });
}

export async function retryTransfer(taskId: string): Promise<void> {
  return invokeOrFallback("retry_transfer", { taskId }, () => {
    throw browserPreviewError();
  });
}

export async function cancelTransfer(taskId: string): Promise<void> {
  return invokeOrFallback("cancel_transfer", { taskId }, () => {
    throw browserPreviewError();
  });
}

export async function pauseAllTransfers(): Promise<void> {
  return invokeOrFallback("pause_all_transfers", undefined, () => {
    throw browserPreviewError();
  });
}

export async function resumeAllTransfers(): Promise<void> {
  return invokeOrFallback("resume_all_transfers", undefined, () => {
    throw browserPreviewError();
  });
}

export async function cancelAllTransfers(): Promise<number> {
  return invokeOrFallback("cancel_all_transfers", undefined, () => {
    throw browserPreviewError();
  });
}

export async function retryAllFailedTransfers(): Promise<number> {
  return invokeOrFallback("retry_all_failed_transfers", undefined, () => {
    throw browserPreviewError();
  });
}

export async function clearCompletedTransfers(): Promise<number> {
  return invokeOrFallback("clear_completed_transfers", undefined, () => 0);
}

export async function clearCancelledTransfers(): Promise<number> {
  return invokeOrFallback("clear_cancelled_transfers", undefined, () => 0);
}

export async function getSettings(): Promise<AppSettings> {
  return invokeOrFallback("get_settings", undefined, () => DEFAULT_SETTINGS);
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  return invokeOrFallback("save_settings", { settings }, () => {
    throw browserPreviewError();
  });
}

export async function getStagingFreeBytes(): Promise<number> {
  return invokeOrFallback("get_staging_free_bytes", undefined, () => 0);
}

export async function clearThumbnailCache(): Promise<number> {
  return invokeOrFallback("clear_thumbnail_cache", undefined, () => 0);
}

export async function getToolStatus(): Promise<ToolStatus> {
  return invokeOrFallback("get_tool_status", undefined, () => DEFAULT_TOOL_STATUS);
}

export async function checkForUpdate(): Promise<UpdateInfo> {
  return invokeOrFallback("check_for_update", undefined, () => ({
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
  }));
}

export async function applyInPlaceUpdate(info: UpdateInfo): Promise<void> {
  return invokeOrFallback("apply_in_place_update", { info }, () => {
    throw browserPreviewError();
  });
}

export async function downloadAndLaunchUpdate(info: UpdateInfo): Promise<void> {
  return invokeOrFallback("download_and_launch_update", { info }, () => {
    throw browserPreviewError();
  });
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    if (typeof window !== "undefined") {
      window.open(url, "_blank", "noopener,noreferrer");
    }
    return;
  }
  await openUrl(url);
}

export async function onDeviceChanged(
  handler: (devices: DeviceInfo[]) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<DeviceInfo[]>("device-changed", (event) => {
    handler(event.payload);
  });
}

export async function onScanProgress(
  handler: (progress: ScanProgressEvent) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<ScanProgressEvent>("scan-progress", (event) => {
    handler(event.payload);
  });
}

export async function onScanBatch(
  handler: (event: ScanBatchEvent) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<ScanBatchEvent>("scan-batch", (event) => {
    handler(event.payload);
  });
}

export async function onPhoneMediaDeleted(
  handler: (event: PhoneMediaDeletedEvent) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<PhoneMediaDeletedEvent>("phone-media-deleted", (event) => {
    handler(event.payload);
  });
}

export async function onTransferProgress(
  handler: (progress: TransferProgressEvent) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<TransferProgressEvent>("transfer-progress", (event) => {
    handler(event.payload);
  });
}

export async function onUpdateDownloadProgress(
  handler: (progress: UpdateDownloadProgress) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<UpdateDownloadProgress>("update-download-progress", (event) => {
    handler(event.payload);
  });
}
