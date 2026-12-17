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
import { SettingsModal } from "../SettingsModal";
import { TopBar } from "../TopBar";
import { UpdateModal } from "../UpdateModal";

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

describe("Update flow components", () => {
  it("hides the update button in TopBar when no update is available", () => {
    const { rerender } = render(
      <TopBar
        devices={[]}
        activeDevice={null}
        refreshingDevices={false}
        authStatus={signedOutAuth}
        updateInfo={null}
        onOpenUpdate={vi.fn()}
        onSelectDevice={vi.fn()}
        onRefreshDevices={vi.fn()}
        onOpenOAuth={vi.fn()}
        onOpenSettings={vi.fn()}
      />
    );

    expect(
      screen.queryByRole("button", { name: /Update v/i })
    ).not.toBeInTheDocument();

    rerender(
      <TopBar
        devices={[]}
        activeDevice={null}
        refreshingDevices={false}
        authStatus={signedOutAuth}
        updateInfo={makeUpdateInfo({
          latestVersion: "0.1.0",
          updateAvailable: false,
        })}
        onOpenUpdate={vi.fn()}
        onSelectDevice={vi.fn()}
        onRefreshDevices={vi.fn()}
        onOpenOAuth={vi.fn()}
        onOpenSettings={vi.fn()}
      />
    );

    expect(
      screen.queryByRole("button", { name: /Update v/i })
    ).not.toBeInTheDocument();
  });

  it("shows the blue update button in TopBar only when updateAvailable is true and opens UpdateModal on click", async () => {
    const user = userEvent.setup();
    const info = makeUpdateInfo();

    function UpdateHost() {
      const [open, setOpen] = useState(false);
      return (
        <div>
          <TopBar
            devices={[]}
            activeDevice={null}
            refreshingDevices={false}
            authStatus={signedOutAuth}
            updateInfo={info}
            onOpenUpdate={() => setOpen(true)}
            onSelectDevice={vi.fn()}
            onRefreshDevices={vi.fn()}
            onOpenOAuth={vi.fn()}
            onOpenSettings={vi.fn()}
          />
          <UpdateModal
            open={open}
            updateInfo={info}
            updateProgress={null}
            updateError={null}
            onClose={() => setOpen(false)}
            onDownloadAndInstall={vi.fn()}
          />
        </div>
      );
    }

    render(<UpdateHost />);

    const updateBtn = screen.getByRole("button", { name: /Update v0\.2\.0/i });
    expect(updateBtn).toBeInTheDocument();
    expect(updateBtn).toHaveClass("bg-[var(--accent)]", "text-white");

    await user.click(updateBtn);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByText("CableDrive Update Available")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("renders release notes, download progress, and triggers install in UpdateModal", async () => {
    const user = userEvent.setup();
    const info = makeUpdateInfo();
    const onDownloadAndInstall = vi.fn();

    const { rerender } = render(
      <UpdateModal
        open={true}
        updateInfo={info}
        updateProgress={null}
        updateError={null}
        onClose={vi.fn()}
        onDownloadAndInstall={onDownloadAndInstall}
      />
    );

    expect(screen.getByText("v0.1.0")).toHaveClass("tabular-nums");
    expect(screen.getByText("v0.2.0")).toHaveClass("tabular-nums");
    expect(screen.getByText(/Faster MTP scan/)).toBeInTheDocument();
    expect(
      screen.getByText(/In-app GitHub Release updater/)
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /View on GitHub/i }));
    expect(mockOpenExternalUrl).toHaveBeenCalledWith(info.releaseUrl);

    const installBtn = screen.getByRole("button", {
      name: /Download & Install/i,
    });
    await user.click(installBtn);
    expect(onDownloadAndInstall).toHaveBeenCalledTimes(1);

    const progress: UpdateDownloadProgress = {
      downloadedBytes: 5_242_880,
      totalBytes: 10_485_760,
      status: "downloading",
    };

    rerender(
      <UpdateModal
        open={true}
        updateInfo={info}
        updateProgress={progress}
        updateError={null}
        onClose={vi.fn()}
        onDownloadAndInstall={onDownloadAndInstall}
      />
    );

    expect(screen.getByText("Downloading installer...")).toBeInTheDocument();
    expect(screen.getByText(/5\.0 MB \/ 10\.0 MB \(50%\)/)).toHaveClass(
      "tabular-nums"
    );
    expect(screen.getByRole("progressbar")).toHaveAttribute(
      "aria-valuenow",
      "50"
    );
    expect(
      screen.getByRole("button", { name: /Downloading\.\.\./i })
    ).toBeDisabled();

    rerender(
      <UpdateModal
        open={true}
        updateInfo={info}
        updateProgress={null}
        updateError="Installer SHA-256 verification failed."
        onClose={vi.fn()}
        onDownloadAndInstall={onDownloadAndInstall}
      />
    );

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Installer SHA-256 verification failed."
    );
  });

  it("shows app version and check for updates action in SettingsModal", async () => {
    const user = userEvent.setup();
    const availableUpdate = makeUpdateInfo();
    const onCheckForUpdate = vi.fn().mockResolvedValue(availableUpdate);
    const onOpenUpdateModal = vi.fn();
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
          onOpenUpdateModal={onOpenUpdateModal}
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

    const availableBtn = screen.getByRole("button", {
      name: /Update v0\.2\.0 available/i,
    });
    await user.click(availableBtn);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onOpenUpdateModal).toHaveBeenCalledTimes(1);
  });
});
