import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { DeviceInfo, MediaItem } from "../../types/cabledrive";
import { MediaGallery, type MediaGalleryProps } from "../MediaGallery";

function makeDevice(overrides: Partial<DeviceInfo> = {}): DeviceInfo {
  return {
    id: "dev-1",
    serial: "R5CR123ABC",
    model: "Pixel 9 Pro",
    transport: "adb",
    state: "connected",
    message: null,
    ...overrides,
  };
}

function makeItem(overrides: Partial<MediaItem> = {}): MediaItem {
  return {
    id: "media-1",
    deviceSerial: "R5CR123ABC",
    transport: "adb",
    devicePath: "/sdcard/DCIM/Camera/IMG_001.jpg",
    filename: "IMG_001.jpg",
    album: "Camera",
    mediaType: "photo",
    mimeType: "image/jpeg",
    sizeBytes: 4_200_000,
    modifiedEpoch: Math.floor(new Date(2026, 11, 17, 14, 30, 0).getTime() / 1000),
    durationMs: null,
    width: 4032,
    height: 3024,
    ...overrides,
  };
}

function makeProps(overrides: Partial<MediaGalleryProps> = {}): MediaGalleryProps {
  return {
    device: makeDevice(),
    items: [],
    scanning: false,
    scanProgress: null,
    scanError: null,
    selectedIds: new Set<string>(),
    activeAlbum: null,
    mediaFilter: "all",
    searchQuery: "",
    sortBy: "newest",
    thumbnailUrls: {},
    onMediaFilterChange: vi.fn(),
    onSearchQueryChange: vi.fn(),
    onSortByChange: vi.fn(),
    onToggleSelectItem: vi.fn(),
    onToggleSelectDay: vi.fn(),
    onSelectAll: vi.fn(),
    onClearSelection: vi.fn(),
    onResetFilters: vi.fn(),
    onRefreshDevice: vi.fn(),
    onRescanDevice: vi.fn(),
    onRequestThumbnail: vi.fn(),
    onOpenPreview: vi.fn(),
    ...overrides,
  };
}

describe("MediaGallery", () => {
  it("renders disconnected onboarding state when no device connected", () => {
    render(<MediaGallery {...makeProps({ device: null, items: [] })} />);

    expect(screen.getByText(/Plug your Android phone in via USB cable/i)).toBeInTheDocument();
    expect(screen.getByText(/Set USB mode to File Transfer/i)).toBeInTheDocument();
    expect(screen.getByText(/enable USB Debugging for Fast Mode/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Check USB/i })).toBeInTheDocument();
    expect(screen.queryByText(/\d+\s*(files|items|photos|videos|MB|GB)/i)).not.toBeInTheDocument();
  });

  it("renders unauthorized prompt with Retry Detection button", async () => {
    const user = userEvent.setup();
    const onRefreshDevice = vi.fn();
    render(
      <MediaGallery
        {...makeProps({
          device: makeDevice({ state: "unauthorized", message: null }),
          onRefreshDevice,
        })}
      />
    );

    expect(
      screen.getByRole("heading", { name: /USB debugging authorization required/i })
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Unlock your phone and tap Allow on the USB debugging prompt/i)
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Retry Detection/i }));
    expect(onRefreshDevice).toHaveBeenCalledTimes(1);
  });

  it("groups media by date and toggles whole day selection", async () => {
    const user = userEvent.setup();
    const onToggleSelectDay = vi.fn();
    const dec17Morning = Math.floor(new Date(2026, 11, 17, 9, 0, 0).getTime() / 1000);
    const dec17Evening = Math.floor(new Date(2026, 11, 17, 18, 0, 0).getTime() / 1000);
    const dec16Noon = Math.floor(new Date(2026, 11, 16, 12, 0, 0).getTime() / 1000);

    const items = [
      makeItem({ id: "item-1", filename: "IMG_001.jpg", modifiedEpoch: dec17Evening }),
      makeItem({ id: "item-2", filename: "IMG_002.jpg", modifiedEpoch: dec17Morning }),
      makeItem({ id: "item-3", filename: "IMG_003.jpg", modifiedEpoch: dec16Noon }),
    ];

    render(<MediaGallery {...makeProps({ items, onToggleSelectDay })} />);

    expect(screen.getByText("Dec 17, 2026")).toBeInTheDocument();
    expect(screen.getByText("Dec 16, 2026")).toBeInTheDocument();

    const selectDayButtons = screen.getAllByRole("button", { name: /Select day/i });
    expect(selectDayButtons).toHaveLength(2);

    await user.click(selectDayButtons[0]);
    expect(onToggleSelectDay).toHaveBeenCalledTimes(1);
    expect(onToggleSelectDay).toHaveBeenCalledWith(["item-1", "item-2"]);
  });

  it("shows empty filter state with Reset Filters action", async () => {
    const user = userEvent.setup();
    const onResetFilters = vi.fn();
    const items = [
      makeItem({ id: "item-1", filename: "IMG_001.jpg" }),
      makeItem({ id: "item-2", filename: "VID_002.mp4", mediaType: "video" }),
    ];

    render(
      <MediaGallery
        {...makeProps({
          items,
          searchQuery: "nonexistent",
          onResetFilters,
        })}
      />
    );

    expect(screen.getByText("No media items match 'nonexistent'.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Reset Filters/i }));
    expect(onResetFilters).toHaveBeenCalledTimes(1);
  });

  it("requests visible thumbnails lazily and formats video metadata overlays", async () => {
    const user = userEvent.setup();
    const onRequestThumbnail = vi.fn();
    const onOpenPreview = vi.fn();

    const videoItem = makeItem({
      id: "vid-1",
      filename: "4K_Clip.mp4",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 1_932_735_283,
      durationMs: 258_000,
    });

    render(
      <MediaGallery
        {...makeProps({
          items: [videoItem],
          onRequestThumbnail,
          onOpenPreview,
        })}
      />
    );

    expect(onRequestThumbnail).toHaveBeenCalledWith(videoItem);
    expect(screen.getByText("04:18")).toBeInTheDocument();
    expect(screen.getByText("1.8 GB")).toBeInTheDocument();

    const tileButton = screen.getByRole("button", { name: /Select 4K_Clip\.mp4/i });
    tileButton.focus();
    await user.keyboard(" ");
    expect(onOpenPreview).toHaveBeenCalledWith(videoItem);

    await user.click(screen.getByRole("button", { name: /Preview 4K_Clip\.mp4/i }));
    expect(onOpenPreview).toHaveBeenCalledTimes(2);
  });

  it("attaches ResizeObserver when scroll container mounts after scan error state", () => {
    const originalResizeObserver = globalThis.ResizeObserver;
    const observedTargets: Element[] = [];
    const disconnectMock = vi.fn();
    const instances: Array<{
      cb: ResizeObserverCallback;
      targets: Set<Element>;
      instance: ResizeObserver;
    }> = [];

    class MockResizeObserver {
      private entry: {
        cb: ResizeObserverCallback;
        targets: Set<Element>;
        instance: ResizeObserver;
      };

      constructor(cb: ResizeObserverCallback) {
        this.entry = { cb, targets: new Set<Element>(), instance: this };
        instances.push(this.entry);
      }
      observe(target: Element) {
        observedTargets.push(target);
        this.entry.targets.add(target);
      }
      unobserve(target: Element) {
        this.entry.targets.delete(target);
      }
      disconnect() {
        this.entry.targets.clear();
        disconnectMock();
      }
    }

    globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;

    try {
      const items = [
        makeItem({ id: "item-1", filename: "IMG_001.jpg" }),
        makeItem({ id: "item-2", filename: "IMG_002.jpg" }),
      ];

      const { rerender, container } = render(
        <MediaGallery
          {...makeProps({
            items: [],
            scanError: "ADB daemon failed to respond.",
          })}
        />
      );

      expect(observedTargets).toHaveLength(0);

      rerender(
        <MediaGallery
          {...makeProps({
            items,
            scanError: null,
          })}
        />
      );

      const scrollContainer = container.querySelector(".overflow-y-auto");
      expect(scrollContainer).not.toBeNull();
      expect(observedTargets).toContain(scrollContainer);

      act(() => {
        for (const item of instances) {
          if (scrollContainer && item.targets.has(scrollContainer)) {
            item.cb(
              [
                {
                  target: scrollContainer,
                  contentRect: { width: 1200, height: 720 },
                } as ResizeObserverEntry,
              ],
              item.instance
            );
          }
        }
      });

      const grid = container.querySelector(".grid");
      expect(grid).toHaveStyle({
        gridTemplateColumns: "repeat(7, minmax(0, 1fr))",
      });

      rerender(
        <MediaGallery
          {...makeProps({
            device: null,
            items: [],
          })}
        />
      );
      expect(disconnectMock).toHaveBeenCalled();
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
    }
  });

  it("applies tabular-nums only to numeric values in scan progress and video overlays", () => {
    const mtpVideo = makeItem({
      id: "vid-mtp",
      transport: "mtp",
      filename: "MTP_Clip.mp4",
      mediaType: "video",
      mimeType: "video/mp4",
      sizeBytes: 1_932_735_283,
      durationMs: null,
    });

    render(
      <MediaGallery
        {...makeProps({
          device: makeDevice({ transport: "mtp" }),
          items: [mtpVideo],
          scanning: true,
          scanProgress: { scanned: 312, folder: "Camera" },
        })}
      />
    );

    const scannedCount = screen.getByText("312");
    expect(scannedCount).toHaveClass("tabular-nums");
    expect(scannedCount.parentElement).not.toHaveClass("tabular-nums");

    const videoLabel = screen.getByText("VIDEO");
    expect(videoLabel).not.toHaveClass("tabular-nums");

    const sizeLabel = screen.getByText("1.8 GB");
    expect(sizeLabel).toHaveClass("tabular-nums");
  });

  it("opens preview on double-click and Enter key and displays RAW/special photo badges", async () => {
    const user = userEvent.setup();
    const onOpenPreview = vi.fn();
    const onToggleSelectItem = vi.fn();

    const dngItem = makeItem({
      id: "raw-1",
      filename: "IMG_100.dng",
      devicePath: "/sdcard/DCIM/Camera/IMG_100.dng",
      mimeType: "image/x-adobe-dng",
    });
    const heicItem = makeItem({
      id: "heic-1",
      filename: "IMG_101.heic",
      devicePath: "/sdcard/DCIM/Camera/IMG_101.heic",
      mimeType: "image/heic",
    });
    const jpgItem = makeItem({
      id: "jpg-1",
      filename: "IMG_102.jpg",
      devicePath: "/sdcard/DCIM/Camera/IMG_102.jpg",
      mimeType: "image/jpeg",
    });

    render(
      <MediaGallery
        {...makeProps({
          items: [dngItem, heicItem, jpgItem],
          onOpenPreview,
          onToggleSelectItem,
        })}
      />
    );

    expect(screen.getByText("DNG")).toBeInTheDocument();
    expect(screen.getByText("HEIC")).toBeInTheDocument();
    expect(screen.queryByText("JPG")).not.toBeInTheDocument();

    const dngTile = screen.getByRole("button", { name: /Select IMG_100\.dng/i });
    await user.dblClick(dngTile);
    expect(onOpenPreview).toHaveBeenCalledWith(dngItem);

    const heicTile = screen.getByRole("button", { name: /Select IMG_101\.heic/i });
    heicTile.focus();
    const selectCallsBeforeEnter = onToggleSelectItem.mock.calls.length;
    await user.keyboard("{Enter}");
    expect(onOpenPreview).toHaveBeenCalledWith(heicItem);
    expect(onToggleSelectItem).toHaveBeenCalledTimes(selectCallsBeforeEnter);
  });

  it("renders continuous grid without date headers when groupByDate is false while keeping sort order", async () => {
    const user = userEvent.setup();
    const onToggleGroupByDate = vi.fn();
    const dec17 = Math.floor(new Date(2026, 11, 17, 15, 0, 0).getTime() / 1000);
    const dec16 = Math.floor(new Date(2026, 11, 16, 12, 0, 0).getTime() / 1000);

    const items = [
      makeItem({
        id: "small-dec17",
        filename: "Beta.jpg",
        sizeBytes: 1_000_000,
        modifiedEpoch: dec17,
      }),
      makeItem({
        id: "largest-dec16",
        filename: "Alpha.jpg",
        sizeBytes: 5_000_000,
        modifiedEpoch: dec16,
      }),
      makeItem({
        id: "mid-dec17",
        filename: "Gamma.jpg",
        sizeBytes: 2_000_000,
        modifiedEpoch: dec17 - 100,
      }),
    ];

    render(
      <MediaGallery
        {...makeProps({
          items,
          sortBy: "largest",
          groupByDate: false,
          onToggleGroupByDate,
        })}
      />
    );

    expect(screen.queryByText("Dec 17, 2026")).not.toBeInTheDocument();
    expect(screen.queryByText("Dec 16, 2026")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Select day/i })
    ).not.toBeInTheDocument();

    const datesBtn = screen.getByRole("button", { name: "Dates" });
    const continuousBtn = screen.getByRole("button", { name: "Continuous" });
    expect(datesBtn).toHaveAttribute("aria-pressed", "false");
    expect(continuousBtn).toHaveAttribute("aria-pressed", "true");

    const tileButtons = screen.getAllByRole("button", {
      name: /^Select .+\.jpg$/i,
    });
    expect(tileButtons.map((btn) => btn.getAttribute("aria-label"))).toEqual([
      "Select Alpha.jpg",
      "Select Gamma.jpg",
      "Select Beta.jpg",
    ]);

    await user.click(datesBtn);
    expect(onToggleGroupByDate).toHaveBeenCalledWith(true);
  });

  it("displays already scanned items live while scanning is still in progress", () => {
    const items = [
      makeItem({ id: "live-1", filename: "IMG_LIVE_1.jpg" }),
      makeItem({ id: "live-2", filename: "IMG_LIVE_2.jpg" }),
    ];

    render(
      <MediaGallery
        {...makeProps({
          items,
          scanning: true,
          scanProgress: { scanned: 17, folder: "Camera" },
        })}
      />
    );

    const statusBanner = screen.getByRole("status");
    expect(within(statusBanner).getByText(/Scanning Camera\.\.\./i)).toBeInTheDocument();
    expect(within(statusBanner).getByText("17")).toHaveClass("tabular-nums");
    expect(
      screen.getByRole("button", { name: "Select IMG_LIVE_1.jpg" })
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Select IMG_LIVE_2.jpg" })
    ).toBeInTheDocument();
  });
});
