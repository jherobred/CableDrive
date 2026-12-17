import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AuthStatus,
  Destination,
  DriveMediaItem,
} from "../../types/cabledrive";
import { DriveGallery } from "../DriveGallery";
import { QuickPreviewModal } from "../QuickPreviewModal";

const mockGetDrivePreviewFile = vi.fn<(item: DriveMediaItem) => Promise<string>>();
const mockTranscodeDrivePreviewVideo =
  vi.fn<(item: DriveMediaItem) => Promise<string>>();
const mockOpenExternalUrl = vi.fn<(url: string) => Promise<void>>();

vi.mock("../../api/tauri", () => ({
  getPreviewFile: vi.fn(),
  transcodePreviewVideo: vi.fn(),
  getDrivePreviewFile: (item: DriveMediaItem) => mockGetDrivePreviewFile(item),
  transcodeDrivePreviewVideo: (item: DriveMediaItem) =>
    mockTranscodeDrivePreviewVideo(item),
  openExternalUrl: (url: string) => mockOpenExternalUrl(url),
}));

const signedOutAuth: AuthStatus = {
  configured: false,
  signedIn: false,
  email: null,
  name: null,
  clientIdHint: null,
};

const signedInAuth: AuthStatus = {
  configured: true,
  signedIn: true,
  email: "alex@example.com",
  name: "Alex Rivera",
  clientIdHint: "948271635042...nt.com",
};

function makeDestination(overrides: Partial<Destination> = {}): Destination {
  return {
    id: "dest-1",
    folderId: "1DriveFolderXYZ",
    driveName: "2026 Camera Backups",
    customLabel: null,
    url: "https://drive.google.com/drive/folders/1DriveFolderXYZ",
    isSharedDrive: false,
    pinned: true,
    lastUsedAt: 1765972800,
    createdAt: 1765972800,
    ...overrides,
  };
}

function makeDriveItem(
  overrides: Partial<DriveMediaItem> = {}
): DriveMediaItem {
  return {
    id: "drive-file-1",
    folderId: "1DriveFolderXYZ",
    filename: "4K_Sunset_Dock.mp4",
    mediaType: "video",
    mimeType: "video/mp4",
    sizeBytes: 1_932_735_283,
    modifiedEpoch: Math.floor(
      new Date(2026, 11, 17, 15, 30, 0).getTime() / 1000
    ),
    durationMs: 258_000,
    width: 3840,
    height: 2160,
    thumbnailLink: "https://lh3.googleusercontent.com/thumb=s220",
    webViewLink: "https://drive.google.com/file/d/drive-file-1/view",
    ...overrides,
  };
}

describe("DriveGallery and Google Drive preview", () => {
  beforeEach(() => {
    mockGetDrivePreviewFile.mockReset();
    mockGetDrivePreviewFile.mockResolvedValue(
      "http://thumb.localhost/drive-stream/drive-file-1.mp4"
    );
    mockTranscodeDrivePreviewVideo.mockReset();
    mockTranscodeDrivePreviewVideo.mockResolvedValue(
      "http://thumb.localhost/preview/drive-file-1-compat.mp4"
    );
    mockOpenExternalUrl.mockReset();
    mockOpenExternalUrl.mockResolvedValue(undefined);
  });

  it("prompts to connect Google Drive when signed out", async () => {
    const user = userEvent.setup();
    const onOpenOAuth = vi.fn();

    render(
      <DriveGallery
        authStatus={signedOutAuth}
        destination={null}
        items={[]}
        loading={false}
        loadingMore={false}
        hasMore={false}
        error={null}
        mediaFilter="all"
        searchQuery=""
        sortBy="newest"
        groupByDate={true}
        thumbnailUrls={{}}
        onMediaFilterChange={vi.fn()}
        onSearchQueryChange={vi.fn()}
        onSortByChange={vi.fn()}
        onToggleGroupByDate={vi.fn()}
        onResetFilters={vi.fn()}
        onRefresh={vi.fn()}
        onLoadMore={vi.fn()}
        onRequestThumbnail={vi.fn()}
        onOpenPreview={vi.fn()}
        onOpenOAuth={onOpenOAuth}
      />
    );

    const btn = screen.getByRole("button", { name: "Connect Google Drive" });
    await user.click(btn);
    expect(onOpenOAuth).toHaveBeenCalledTimes(1);
  });

  it("renders Drive items, toggles continuous mode, loads more pages, and opens preview on click", async () => {
    const user = userEvent.setup();
    const onToggleGroupByDate = vi.fn();
    const onLoadMore = vi.fn();
    const onOpenPreview = vi.fn();

    const video = makeDriveItem();
    const rawPhoto = makeDriveItem({
      id: "drive-file-2",
      filename: "Portrait_001.dng",
      mediaType: "photo",
      mimeType: "image/x-adobe-dng",
      sizeBytes: 34_603_008,
      durationMs: null,
      modifiedEpoch: Math.floor(
        new Date(2026, 11, 15, 11, 0, 0).getTime() / 1000
      ),
    });

    const { rerender } = render(
      <DriveGallery
        authStatus={signedInAuth}
        destination={makeDestination()}
        items={[video, rawPhoto]}
        loading={false}
        loadingMore={false}
        hasMore={true}
        error={null}
        mediaFilter="all"
        searchQuery=""
        sortBy="newest"
        groupByDate={true}
        thumbnailUrls={{
          "drive-file-1": "http://thumb.localhost/drive-1.jpg",
          "drive-file-2": "http://thumb.localhost/drive-2.jpg",
        }}
        onMediaFilterChange={vi.fn()}
        onSearchQueryChange={vi.fn()}
        onSortByChange={vi.fn()}
        onToggleGroupByDate={onToggleGroupByDate}
        onResetFilters={vi.fn()}
        onRefresh={vi.fn()}
        onLoadMore={onLoadMore}
        onRequestThumbnail={vi.fn()}
        onOpenPreview={onOpenPreview}
        onOpenOAuth={vi.fn()}
      />
    );

    expect(screen.getByText("2026 Camera Backups")).toBeInTheDocument();
    expect(screen.getByText("Dec 17, 2026")).toBeInTheDocument();
    expect(screen.getByText("Dec 15, 2026")).toBeInTheDocument();
    expect(screen.getByText("DNG")).toBeInTheDocument();
    expect(screen.getByText("04:18")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Continuous" }));
    expect(onToggleGroupByDate).toHaveBeenCalledWith(false);

    rerender(
      <DriveGallery
        authStatus={signedInAuth}
        destination={makeDestination()}
        items={[video, rawPhoto]}
        loading={false}
        loadingMore={false}
        hasMore={true}
        error={null}
        mediaFilter="all"
        searchQuery=""
        sortBy="newest"
        groupByDate={false}
        thumbnailUrls={{
          "drive-file-1": "http://thumb.localhost/drive-1.jpg",
          "drive-file-2": "http://thumb.localhost/drive-2.jpg",
        }}
        onMediaFilterChange={vi.fn()}
        onSearchQueryChange={vi.fn()}
        onSortByChange={vi.fn()}
        onToggleGroupByDate={onToggleGroupByDate}
        onResetFilters={vi.fn()}
        onRefresh={vi.fn()}
        onLoadMore={onLoadMore}
        onRequestThumbnail={vi.fn()}
        onOpenPreview={onOpenPreview}
        onOpenOAuth={vi.fn()}
      />
    );

    expect(screen.queryByText("Dec 17, 2026")).not.toBeInTheDocument();
    expect(screen.queryByText("Dec 15, 2026")).not.toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "Preview 4K_Sunset_Dock.mp4" })
    );
    expect(onOpenPreview).toHaveBeenCalledWith(video);

    expect(
      screen.queryByRole("button", { name: "Load more media" })
    ).not.toBeInTheDocument();
    expect(onLoadMore).toHaveBeenCalled();
  });

  it("streams Google Drive videos in QuickPreviewModal with details sidebar open and transcode fallback", async () => {
    const user = userEvent.setup();
    const driveVideo = makeDriveItem();

    const { container } = render(
      <QuickPreviewModal
        item={driveVideo}
        items={[driveVideo]}
        thumbnailUrl="http://thumb.localhost/drive-1.jpg"
        destinationName="2026 Camera Backups"
        onSelectItem={vi.fn()}
        onClose={vi.fn()}
      />
    );

    expect(screen.getByText("Google Drive (2026 Camera Backups)")).toBeInTheDocument();
    expect(screen.getByText("drive-file-1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Select for Upload/i })).not.toBeInTheDocument();

    await waitFor(() => {
      const videoEl = container.querySelector("video");
      expect(videoEl).not.toBeNull();
      expect(videoEl).toHaveAttribute(
        "src",
        "http://thumb.localhost/drive-stream/drive-file-1.mp4"
      );
    });
    expect(mockGetDrivePreviewFile).toHaveBeenCalledWith(driveVideo);

    const videoEl = container.querySelector("video") as HTMLVideoElement;
    fireEvent.error(videoEl);

    await user.click(
      screen.getByRole("button", { name: "Convert for Playback (H.264)" })
    );
    expect(mockTranscodeDrivePreviewVideo).toHaveBeenCalledWith(driveVideo);

    await waitFor(() => {
      const converted = container.querySelector("video");
      expect(converted).toHaveAttribute(
        "src",
        "http://thumb.localhost/preview/drive-file-1-compat.mp4"
      );
    });
  });
});
