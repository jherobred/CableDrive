import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaItem } from "../../types/cabledrive";
import { QuickPreviewModal } from "../QuickPreviewModal";

const mockGetPreviewFile = vi.fn<(item: MediaItem) => Promise<string>>();
const mockTranscodePreviewVideo = vi.fn<(item: MediaItem) => Promise<string>>();

vi.mock("../../api/tauri", () => ({
  getPreviewFile: (item: MediaItem) => mockGetPreviewFile(item),
  transcodePreviewVideo: (item: MediaItem) => mockTranscodePreviewVideo(item),
}));

function makeVideoItem(overrides: Partial<MediaItem> = {}): MediaItem {
  return {
    id: "vid-1",
    deviceSerial: "R5CR123ABC",
    transport: "adb",
    devicePath: "/sdcard/DCIM/Camera/4K_Clip.mp4",
    filename: "4K_Clip.mp4",
    album: "Camera",
    mediaType: "video",
    mimeType: "video/mp4",
    sizeBytes: 1_932_735_283,
    modifiedEpoch: Math.floor(
      new Date(2026, 11, 17, 14, 30, 0).getTime() / 1000
    ),
    durationMs: 258_000,
    width: 3840,
    height: 2160,
    ...overrides,
  };
}

function makePhotoItem(overrides: Partial<MediaItem> = {}): MediaItem {
  return {
    id: "pho-1",
    deviceSerial: "R5CR123ABC",
    transport: "adb",
    devicePath: "/sdcard/DCIM/Camera/RAW_042.dng",
    filename: "RAW_042.dng",
    album: "Camera",
    mediaType: "photo",
    mimeType: "image/x-adobe-dng",
    sizeBytes: 34_603_008,
    modifiedEpoch: Math.floor(
      new Date(2026, 11, 17, 12, 15, 0).getTime() / 1000
    ),
    durationMs: null,
    width: 4080,
    height: 3072,
    ...overrides,
  };
}

function createDeferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("QuickPreviewModal", () => {
  beforeEach(() => {
    mockGetPreviewFile.mockReset();
    mockGetPreviewFile.mockResolvedValue(
      "http://thumb.localhost/preview/abc.jpg"
    );
    mockTranscodePreviewVideo.mockReset();
    mockTranscodePreviewVideo.mockResolvedValue(
      "http://thumb.localhost/preview/abc-compat.mp4"
    );
  });

  it("preserves button focus across parent re-renders and avoids font-mono on phone path", async () => {
    const user = userEvent.setup();
    const item = makeVideoItem();

    function Wrapper() {
      const [open, setOpen] = useState(true);
      const [selected, setSelected] = useState(false);

      return (
        <QuickPreviewModal
          item={open ? item : null}
          thumbnailUrl="http://thumb.localhost/abc.jpg"
          selected={selected}
          onToggleSelect={() => setSelected((prev) => !prev)}
          onClose={() => setOpen(false)}
        />
      );
    }

    render(<Wrapper />);

    const closeBtn = screen.getByRole("button", { name: "Close preview" });
    expect(closeBtn).toHaveFocus();

    const selectBtn = screen.getByRole("button", { name: "Select for Upload" });
    selectBtn.focus();
    await user.click(selectBtn);

    const updatedBtn = screen.getByRole("button", {
      name: "Selected for Upload",
    });
    expect(updatedBtn).toHaveFocus();

    for (const el of screen.getAllByText("1.8 GB")) {
      expect(el).toHaveClass("tabular-nums");
    }
    for (const el of screen.getAllByText("3840 x 2160")) {
      expect(el).toHaveClass("tabular-nums");
    }
    for (const el of screen.getAllByText("04:18")) {
      expect(el).toHaveClass("tabular-nums");
    }

    const pathEl = screen.getByText("/sdcard/DCIM/Camera/4K_Clip.mp4");
    expect(pathEl).not.toHaveClass("font-mono");
    expect(pathEl).not.toHaveClass("tabular-nums");

    await user.keyboard("i");
    expect(
      screen.queryByText("/sdcard/DCIM/Camera/4K_Clip.mp4")
    ).not.toBeInTheDocument();

    await waitFor(() => {
      expect(document.querySelector("video")).not.toBeNull();
    });
  });

  it("renders a real video player after getPreviewFile resolves and transcodes on codec error", async () => {
    const user = userEvent.setup();
    const item = makeVideoItem({
      id: "vid-hevc",
      filename: "10bit_Clip.mov",
      devicePath: "/sdcard/DCIM/Camera/10bit_Clip.mov",
      mimeType: "video/quicktime",
    });
    const onRefreshThumbnail = vi.fn();

    const previewDeferred = createDeferred<string>();
    const transcodeDeferred = createDeferred<string>();
    mockGetPreviewFile.mockReturnValueOnce(previewDeferred.promise);
    mockTranscodePreviewVideo.mockReturnValueOnce(transcodeDeferred.promise);

    const { container } = render(
      <QuickPreviewModal
        item={item}
        thumbnailUrl="http://thumb.localhost/vid.jpg"
        selected={false}
        onToggleSelect={vi.fn()}
        onRefreshThumbnail={onRefreshThumbnail}
        onClose={vi.fn()}
      />
    );

    expect(
      screen.getByText("Loading video from phone...")
    ).toBeInTheDocument();

    previewDeferred.resolve("http://thumb.localhost/preview/clip.mov");

    await waitFor(() => {
      expect(container.querySelector("video")).not.toBeNull();
    });

    expect(onRefreshThumbnail).toHaveBeenCalledWith(item);

    const videoEl = container.querySelector("video") as HTMLVideoElement;
    expect(videoEl).toHaveAttribute("controls");
    expect(videoEl).toHaveAttribute(
      "src",
      "http://thumb.localhost/preview/clip.mov"
    );
    expect(videoEl).toHaveAttribute(
      "poster",
      "http://thumb.localhost/vid.jpg"
    );

    fireEvent.error(videoEl);

    expect(
      screen.getByText(
        "This video codec could not play directly in WebView2."
      )
    ).toBeInTheDocument();

    const convertBtn = screen.getByRole("button", {
      name: "Convert for Playback (H.264)",
    });
    await user.click(convertBtn);

    expect(mockTranscodePreviewVideo).toHaveBeenCalledWith(item);
    expect(
      screen.getByRole("button", { name: "Converting video with FFmpeg..." })
    ).toBeDisabled();

    transcodeDeferred.resolve(
      "http://thumb.localhost/preview/clip-compat.mp4"
    );

    await waitFor(() => {
      const updatedVideo = container.querySelector("video");
      expect(updatedVideo).not.toBeNull();
      expect(updatedVideo).toHaveAttribute(
        "src",
        "http://thumb.localhost/preview/clip-compat.mp4"
      );
    });
  });

  it("steps between items with ArrowRight/ArrowLeft and floating prev/next buttons", async () => {
    const user = userEvent.setup();
    const first = makePhotoItem({ id: "m-1", filename: "IMG_001.jpg" });
    const second = makeVideoItem({ id: "m-2", filename: "VID_002.mp4" });
    const third = makePhotoItem({ id: "m-3", filename: "IMG_003.jpg" });
    const items = [first, second, third];

    function GalleryHost() {
      const [active, setActive] = useState<MediaItem | null>(null);
      return (
        <div>
          <button type="button" onClick={() => setActive(first)}>
            Open First
          </button>
          <QuickPreviewModal
            item={active}
            items={items}
            thumbnailUrl={null}
            selected={false}
            onToggleSelect={vi.fn()}
            onSelectItem={setActive}
            onClose={() => setActive(null)}
          />
        </div>
      );
    }

    render(<GalleryHost />);

    const opener = screen.getByRole("button", { name: "Open First" });
    opener.focus();
    await user.click(opener);

    expect(screen.getByRole("heading", { name: "IMG_001.jpg" })).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Previous item" })
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Next item" })
    ).toBeInTheDocument();

    await user.keyboard("{ArrowRight}");
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: "VID_002.mp4" })
      ).toBeInTheDocument();
    });
    expect(
      screen.getByRole("button", { name: "Previous item" })
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Next item" })
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Next item" }));
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: "IMG_003.jpg" })
      ).toBeInTheDocument();
    });
    expect(
      screen.queryByRole("button", { name: "Next item" })
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Previous item" })
    ).toBeInTheDocument();

    await user.keyboard("{ArrowLeft}");
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: "VID_002.mp4" })
      ).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Previous item" }));
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: "IMG_001.jpg" })
      ).toBeInTheDocument();
    });

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(opener).toHaveFocus();
  });

  it("rotates photos with R, resets zoom with 0, toggles Info sidebar with I, and closes on empty backdrop click", async () => {
    const user = userEvent.setup();
    const photo = makePhotoItem();
    const onClose = vi.fn();

    render(
      <QuickPreviewModal
        item={photo}
        thumbnailUrl="http://thumb.localhost/raw042.jpg"
        selected={false}
        onToggleSelect={vi.fn()}
        onClose={onClose}
      />
    );

    await waitFor(() => {
      expect(mockGetPreviewFile).toHaveBeenCalledWith(photo);
    });

    const img = screen.getByRole("img", { name: "RAW_042.dng" });
    expect(img).toHaveStyle({
      transform: "translate(0px, 0px) rotate(0deg) scale(1)",
    });

    expect(screen.getByText("Album")).toBeInTheDocument();
    expect(screen.getByText("File size")).toBeInTheDocument();
    expect(screen.getByText("Phone path")).toBeInTheDocument();
    expect(screen.getByText("DNG")).toBeInTheDocument();
    expect(
      screen.getByText("/sdcard/DCIM/Camera/RAW_042.dng")
    ).toBeInTheDocument();

    await user.keyboard("r");
    expect(img).toHaveStyle({
      transform: "translate(0px, 0px) rotate(90deg) scale(1)",
    });

    await user.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(screen.getByText("125%")).toHaveClass("tabular-nums");
    expect(img).toHaveStyle({
      transform: "translate(0px, 0px) rotate(90deg) scale(1.25)",
    });

    await user.keyboard("0");
    expect(screen.getByText("100%")).toBeInTheDocument();
    expect(img).toHaveStyle({
      transform: "translate(0px, 0px) rotate(0deg) scale(1)",
    });

    await user.keyboard("i");
    expect(screen.queryByText("Phone path")).not.toBeInTheDocument();

    await user.keyboard("I");
    expect(screen.getByText("Phone path")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Info" }));
    expect(screen.queryByText("Phone path")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Info" }));
    expect(screen.getByText("Phone path")).toBeInTheDocument();

    await user.click(screen.getByTestId("preview-stage"));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
