export type TransportMode = "adb" | "mtp";

export type DeviceConnectionState =
  | "disconnected"
  | "unauthorized"
  | "offline"
  | "connected";

export interface DeviceInfo {
  id: string;
  serial: string;
  model: string;
  transport: TransportMode;
  state: DeviceConnectionState;
  message: string | null;
}

export type MediaType = "photo" | "video";

export interface MediaItem {
  id: string;
  deviceSerial: string;
  transport: TransportMode;
  devicePath: string;
  filename: string;
  album: string;
  mediaType: MediaType;
  mimeType: string;
  sizeBytes: number;
  modifiedEpoch: number;
  durationMs: number | null;
  width: number | null;
  height: number | null;
}

export interface DriveMediaItem {
  id: string;
  folderId: string;
  filename: string;
  mediaType: MediaType;
  mimeType: string;
  sizeBytes: number;
  modifiedEpoch: number;
  durationMs: number | null;
  width: number | null;
  height: number | null;
  thumbnailLink: string | null;
  webViewLink: string | null;
}

export interface DriveMediaPage {
  items: DriveMediaItem[];
  nextPageToken: string | null;
}

export interface Destination {
  id: string;
  folderId: string;
  driveName: string;
  customLabel: string | null;
  url: string;
  isSharedDrive: boolean;
  pinned: boolean;
  lastUsedAt: number | null;
  createdAt: number;
}

export type TransferState =
  | "queued"
  | "staging"
  | "uploading"
  | "paused"
  | "verifying"
  | "completed"
  | "skipped"
  | "failed"
  | "cancelled";

export interface TransferTask {
  id: string;
  deviceSerial: string;
  transport: TransportMode;
  devicePath: string;
  filename: string;
  mimeType: string;
  totalBytes: number;
  stagedPath: string | null;
  destinationFolderId: string;
  destinationName: string;
  sessionUri: string | null;
  bytesUploaded: number;
  driveFileId: string | null;
  state: TransferState;
  errorMessage: string | null;
  deleteAfterUpload: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface TransferProgressEvent {
  taskId: string;
  state: TransferState;
  bytesUploaded: number;
  totalBytes: number;
  speedBps: number;
  etaSeconds: number | null;
  errorMessage: string | null;
  driveFileId: string | null;
}

export interface ScanProgressEvent {
  scanned: number;
  folder: string;
}

export interface ScanBatchEvent {
  scanId: string;
  items: MediaItem[];
  scanned: number;
  folder: string;
}

export interface PhoneMediaDeletedEvent {
  deviceSerial: string;
  devicePath: string;
  taskId: string;
}

export interface AuthStatus {
  configured: boolean;
  signedIn: boolean;
  email: string | null;
  name: string | null;
  clientIdHint: string | null;
}

export interface ResolvedFolder {
  folderId: string;
  name: string;
  webViewLink: string | null;
  isSharedDrive: boolean;
  canAddChildren: boolean;
}

export interface AppSettings {
  adbPath: string | null;
  ffmpegPath: string | null;
  stagingDir: string | null;
  maxConcurrency: number;
  skipDuplicates: boolean;
}

export interface ToolStatus {
  adbFound: boolean;
  adbPath: string | null;
  ffmpegFound: boolean;
  ffmpegPath: string | null;
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseUrl: string;
  portableUrl: string | null;
  portableName: string | null;
  installerUrl: string | null;
  installerName: string | null;
  checksumUrl: string | null;
  releaseNotes: string | null;
}

export interface UpdateDownloadProgress {
  downloadedBytes: number;
  totalBytes: number | null;
  status: string;
}
