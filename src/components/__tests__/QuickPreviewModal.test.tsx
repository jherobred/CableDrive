import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { MediaItem } from "../../types/cabledrive";
import { QuickPreviewModal } from "../QuickPreviewModal";

vi.mock("../../api/tauri", () => ({
  getPreviewFile: vi.fn().mockResolvedValue("http://thumb.localhost/preview/abc.jpg"),
}));

function makeVideoItem(): MediaItem {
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
    modifiedEpoch: Math.floor(new Date(2026, 11, 17, 14, 30, 0).getTime() / 1000),
    durationMs: 258_000,
    width: 3840,
    height: 2160,
  };
}

describe("QuickPreviewModal", () => {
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

    const updatedBtn = screen.getByRole("button", { name: "Selected for Upload" });
    expect(updatedBtn).toHaveFocus();

    const pathEl = screen.getByText("/sdcard/DCIM/Camera/4K_Clip.mp4");
    expect(pathEl).not.toHaveClass("font-mono");
    expect(pathEl).not.toHaveClass("tabular-nums");

    expect(screen.getByText("1.8 GB")).toHaveClass("tabular-nums");
    expect(screen.getByText("3840 x 2160")).toHaveClass("tabular-nums");
    expect(screen.getByText("04:18")).toHaveClass("tabular-nums");
  });
});
