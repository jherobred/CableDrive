import { useState } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type {
  AppSettings,
  AuthStatus,
  ToolStatus,
  UpdateDownloadProgress,
  UpdateInfo,
} from "../../types/cabledrive";
import { LeftRail, type LeftRailProps } from "../LeftRail";
import { SettingsModal } from "../SettingsModal";
import { TopBar } from "../TopBar";

const mockOpenExternalUrl = vi.fn().mockResolvedValue(undefined);

vi.mock("../../api/tauri", () => ({
  isTauriRuntime: vi.fn().mockReturnValue(false),
  openExternalUrl: (...args: unknown[]) => mockOpenExternalUrl(...args),
}));

const signedOutAuth: AuthStatus = {
  configured: false,
  signedIn: false,
  email: null,
  name: null,
  clientIdHint: null,
};

function makeUpdateInfo(overrides: Partial<UpdateInfo> = {}): UpdateInfo {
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
    releaseNotes: "- Faster MTP scan\n- In-app GitHub Release updater",
    ...overrides,
  };
}

function makeLeftRailProps(
  overrides: Partial<LeftRailProps> = {}
): LeftRailProps {
  return {
    mediaItems: [],
    mediaFilter: "all",
    activeAlbum: null,
    destinations: [],
    activeDestinationId: null,
    authStatus: signedOutAuth,
    updateInfo: null,
    updating: false,
    updateProgress: null,
    updateError: null,
    onUpdateNow: vi.fn(),
    onMediaFilterChange: vi.fn(),
    onAlbumChange: vi.fn(),
    onResolveFolder: vi.fn(),
    onSaveDestination: vi.fn(),
    onSelectDestination: vi.fn(),
    onTogglePinDestination: vi.fn(),
    onDeleteDestination: vi.fn(),
    onOpenOAuth: vi.fn(),
    ...overrides,
  };
}

describe("Update flow components", () => {
  it("does not render any update button in TopBar", () => {
    render(
      <TopBar
        devices={[]}
        activeDevice={null}
        refreshingDevices={false}
        authStatus={signedOutAuth}
        onSelectDevice={vi.fn()}
        onRefreshDevices={vi.fn()}
        onOpenOAuth={vi.fn()}
        onOpenSettings={vi.fn()}
      />
    );

    expect(
      screen.queryByRole("button", { name: /Update/i })
    ).not.toBeInTheDocument();
  });

  it("renders no Update Now button in LeftRail when updateInfo is null or updateAvailable is false", () => {
    const { rerender } = render(<LeftRail {...makeLeftRailProps()} />);

    expect(
      screen.queryByRole("button", { name: /Update Now/i })
    ).not.toBeInTheDocument();

    rerender(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: makeUpdateInfo({
            latestVersion: "0.1.0",
            updateAvailable: false,
          }),
        })}
      />
    );

    expect(
      screen.queryByRole("button", { name: /Update Now/i })
    ).not.toBeInTheDocument();
  });

  it("renders bottom-left blue Update Now button in LeftRail, triggers onUpdateNow directly, and displays inline progress and errors", async () => {
    const user = userEvent.setup();
    const info = makeUpdateInfo();
    const onUpdateNow = vi.fn();

    const { rerender } = render(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: info,
          onUpdateNow,
        })}
      />
    );

    const updateBtn = screen.getByRole("button", { name: /Update Now/i });
    expect(updateBtn).toBeInTheDocument();
    expect(updateBtn).toHaveClass(
      "bg-[var(--accent)]",
      "hover:bg-[var(--accent-hover)]",
      "text-white",
      "font-semibold"
    );
    expect(screen.getByText("0.2.0")).toHaveClass("tabular-nums");

    await user.click(updateBtn);
    expect(onUpdateNow).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    const progress: UpdateDownloadProgress = {
      downloadedBytes: 5_242_880,
      totalBytes: 10_485_760,
      status: "downloading",
    };

    rerender(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: info,
          updating: true,
          updateProgress: progress,
          onUpdateNow,
        })}
      />
    );

    const updatingBtn = screen.getByRole("button", {
      name: /Updating 50%\s*\.\.\./i,
    });
    expect(updatingBtn).toBeDisabled();
    expect(updatingBtn).toHaveTextContent("Updating 50%...");

    const percentEl = screen.getByText("50%");
    expect(percentEl).toHaveClass("tabular-nums");
    expect(percentEl.parentElement).not.toHaveClass("tabular-nums");
    expect(screen.getByRole("progressbar")).toHaveAttribute(
      "aria-valuenow",
      "50"
    );

    rerender(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: info,
          updating: true,
          updateProgress: {
            downloadedBytes: 10_485_760,
            totalBytes: 10_485_760,
            status: "verifying",
          },
          onUpdateNow,
        })}
      />
    );
    expect(
      screen.getByRole("button", { name: /Verifying\.\.\./i })
    ).toBeDisabled();

    rerender(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: info,
          updating: true,
          updateProgress: {
            downloadedBytes: 10_485_760,
            totalBytes: 10_485_760,
            status: "restarting",
          },
          onUpdateNow,
        })}
      />
    );
    expect(
      screen.getByRole("button", { name: /Restarting\.\.\./i })
    ).toBeDisabled();

    rerender(
      <LeftRail
        {...makeLeftRailProps({
          updateInfo: info,
          updating: false,
          updateProgress: null,
          updateError: "Update SHA-256 verification failed.",
          onUpdateNow,
        })}
      />
    );

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Update SHA-256 verification failed."
    );
    await user.click(screen.getByRole("button", { name: /View on GitHub/i }));
    expect(mockOpenExternalUrl).toHaveBeenCalledWith(info.releaseUrl);
  });

  it("shows app version, check for updates, and direct Update Now action in SettingsModal", async () => {
    const user = userEvent.setup();
    const availableUpdate = makeUpdateInfo();
    const onCheckForUpdate = vi.fn().mockResolvedValue(availableUpdate);
    const onUpdateNow = vi.fn();
    const onClose = vi.fn();

    const defaultSettings: AppSettings = {
      adbPath: null,
      ffmpegPath: null,
      stagingDir: null,
      maxConcurrency: 2,
      skipDuplicates: true,
    };
    const toolStatus: ToolStatus = {
      adbFound: false,
      adbPath: null,
      ffmpegFound: false,
      ffmpegPath: null,
    };

    function SettingsHost() {
      const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
      return (
        <SettingsModal
          open={true}
          settings={defaultSettings}
          toolStatus={toolStatus}
          stagingFreeBytes={0}
          authStatus={signedOutAuth}
          currentVersion="0.1.0"
          updateInfo={updateInfo}
          onCheckForUpdate={async () => {
            const next = await onCheckForUpdate();
            setUpdateInfo(next);
            return next;
          }}
          onUpdateNow={onUpdateNow}
          onClose={onClose}
          onSaveSettings={vi.fn()}
          onClearThumbnailCache={vi.fn().mockResolvedValue(0)}
          onOpenOAuth={vi.fn()}
        />
      );
    }

    render(<SettingsHost />);

    expect(screen.getByText("App Version")).toBeInTheDocument();
    expect(screen.getByText("v0.1.0")).toHaveClass("tabular-nums");

    await user.click(screen.getByRole("button", { name: /Check for Updates/i }));
    await waitFor(() => {
      expect(onCheckForUpdate).toHaveBeenCalledTimes(1);
    });

    expect(
      screen.getByText((_, node) => node?.textContent === "Update v0.2.0 available")
    ).toBeInTheDocument();
    expect(screen.getByText("v0.2.0")).toHaveClass("tabular-nums");

    const updateNowBtn = screen.getByRole("button", { name: /Update Now/i });
    await user.click(updateNowBtn);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onUpdateNow).toHaveBeenCalledTimes(1);
  });
});
