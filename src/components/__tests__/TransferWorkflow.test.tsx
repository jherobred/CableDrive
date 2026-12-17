import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type {
  AppSettings,
  AuthStatus,
  Destination,
  ToolStatus,
  TransferTask,
} from "../../types/cabledrive";
import { formatEta, formatSpeed } from "../../utils/format";
import { ActionDock } from "../ActionDock";
import { OAuthSetupModal } from "../OAuthSetupModal";
import { SettingsModal } from "../SettingsModal";
import { TransferQueueDrawer } from "../TransferQueueDrawer";

function makeDestination(overrides: Partial<Destination> = {}): Destination {
  return {
    id: "dest-1",
    folderId: "1AbCdEfGhIjKlMnOp",
    driveName: "Camera Backups",
    customLabel: null,
    url: "https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOp",
    isSharedDrive: false,
    pinned: true,
    lastUsedAt: 1765972800,
    createdAt: 1765972800,
    ...overrides,
  };
}

function makeTask(overrides: Partial<TransferTask> = {}): TransferTask {
  return {
    id: "task-1",
    deviceSerial: "R5CR123ABC",
    transport: "adb",
    devicePath: "/sdcard/DCIM/Camera/4K_Clip.mp4",
    filename: "4K_Clip.mp4",
    mimeType: "video/mp4",
    totalBytes: 4_402_341_478,
    stagedPath: null,
    destinationFolderId: "1AbCdEfGhIjKlMnOp",
    destinationName: "Camera Backups",
    sessionUri: null,
    bytesUploaded: 1_846_835_937,
    driveFileId: null,
    state: "uploading",
    errorMessage: null,
    deleteAfterUpload: false,
    createdAt: 1765972800,
    updatedAt: 1765972810,
    ...overrides,
  };
}

const unconfiguredAuth: AuthStatus = {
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

describe("Transfer workflow components", () => {
  it("shows startup recovery banner when paused transfers exist on mount", async () => {
    const user = userEvent.setup();
    const onResumeAll = vi.fn();

    const pausedTasks = [
      makeTask({ id: "t-1", filename: "VID_001.mp4", state: "paused" }),
      makeTask({ id: "t-2", filename: "VID_002.mp4", state: "paused" }),
    ];

    render(
      <TransferQueueDrawer
        open={true}
        transfers={pausedTasks}
        transferSpeeds={{}}
        activeDestination={makeDestination()}
        onClose={vi.fn()}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={onResumeAll}
        onClearFinished={vi.fn()}
      />
    );

    const bannerText = screen.getByText("2 unfinished transfers ready to resume");
    expect(bannerText).toBeInTheDocument();
    expect(bannerText).not.toHaveClass("tabular-nums");

    const resumeButtons = screen.getAllByRole("button", { name: /^Resume All$/i });
    await user.click(resumeButtons[0]);
    expect(onResumeAll).toHaveBeenCalledTimes(1);
  });

  it("opens OAuth setup wizard when clicking Upload while not signed in", async () => {
    const user = userEvent.setup();
    const onRequireAuth = vi.fn();
    const onStartUpload = vi.fn();

    render(
      <ActionDock
        selectedCount={1}
        selectedBytes={5_900_000_000}
        destinations={[makeDestination()]}
        activeDestinationId="dest-1"
        skipDuplicates={true}
        authStatus={unconfiguredAuth}
        transfers={[]}
        queueOpen={false}
        onClearSelection={vi.fn()}
        onSelectDestination={vi.fn()}
        onToggleSkipDuplicates={vi.fn()}
        onToggleQueue={vi.fn()}
        onStartUpload={onStartUpload}
        onRequireAuth={onRequireAuth}
      />
    );

    const uploadBtn = screen.getByRole("button", { name: /Upload to Drive/i });
    expect(uploadBtn).toBeEnabled();

    await user.click(uploadBtn);
    expect(onRequireAuth).toHaveBeenCalledTimes(1);
    expect(onStartUpload).not.toHaveBeenCalled();
  });

  it("validates client_secret json import and surfaces clear error on invalid json", async () => {
    const onImportClientJson = vi.fn().mockResolvedValue(unconfiguredAuth);

    render(
      <OAuthSetupModal
        open={true}
        authStatus={unconfiguredAuth}
        onClose={vi.fn()}
        onImportClientJson={onImportClientJson}
        onSaveClientManual={vi.fn()}
        onStartSignIn={vi.fn()}
        onSignOut={vi.fn()}
        onResetConfig={vi.fn()}
      />
    );

    const fileInput = screen.getByLabelText(/client_secret\.json/i) as HTMLInputElement;

    const badFile = new File(["{ not valid json"], "client_secret.json", {
      type: "application/json",
    });
    fireEvent.change(fileInput, { target: { files: [badFile] } });

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(/Invalid JSON/i);
    });
    expect(onImportClientJson).not.toHaveBeenCalled();

    const webClientJson = JSON.stringify({
      web: {
        client_id: "123.apps.googleusercontent.com",
        client_secret: "secret",
      },
    });
    const webFile = new File([webClientJson], "web_client.json", {
      type: "application/json",
    });
    fireEvent.change(fileInput, { target: { files: [webFile] } });

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(/Desktop app/i);
    });
    expect(onImportClientJson).not.toHaveBeenCalled();

    const installedJson = JSON.stringify({
      installed: {
        client_id: "123.apps.googleusercontent.com",
        client_secret: "secret-abc",
      },
    });
    const validFile = new File([installedJson], "installed_client.json", {
      type: "application/json",
    });
    fireEvent.change(fileInput, { target: { files: [validFile] } });

    await waitFor(() => {
      expect(onImportClientJson).toHaveBeenCalledWith(installedJson);
    });
  });

  it("renders per-file progress speed ETA and Pause/Retry controls in TransferQueueDrawer", async () => {
    const user = userEvent.setup();
    const onPause = vi.fn();
    const onRetry = vi.fn();

    const speedBps = 25_600_000;
    const etaSeconds = 95;
    const uploadingTask = makeTask({
      id: "task-up",
      filename: "Studio_Reel.mp4",
      state: "uploading",
      bytesUploaded: 1_846_835_937,
      totalBytes: 4_402_341_478,
    });
    const failedTask = makeTask({
      id: "task-fail",
      filename: "RAW_042.dng",
      state: "failed",
      bytesUploaded: 0,
      totalBytes: 52_428_800,
      errorMessage: "Google Drive quota exceeded",
    });

    render(
      <TransferQueueDrawer
        open={true}
        transfers={[uploadingTask, failedTask]}
        transferSpeeds={{
          "task-up": { speedBps, etaSeconds },
        }}
        activeDestination={makeDestination()}
        onClose={vi.fn()}
        onPause={onPause}
        onResume={vi.fn()}
        onRetry={onRetry}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onClearFinished={vi.fn()}
      />
    );

    const expectedSpeed = formatSpeed(speedBps);
    const expectedEta = formatEta(etaSeconds);
    expect(screen.getAllByText(expectedSpeed).length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText(expectedEta).length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Google Drive quota exceeded")).toBeInTheDocument();

    const pauseBtn = screen.getByRole("button", { name: /^Pause$/i });
    await user.click(pauseBtn);
    expect(onPause).toHaveBeenCalledWith("task-up");

    const retryBtn = screen.getByRole("button", { name: /^Retry$/i });
    await user.click(retryBtn);
    expect(onRetry).toHaveBeenCalledWith("task-fail");
  });

  it("saves settings and clears thumbnail cache in SettingsModal without stealing focus", async () => {
    const user = userEvent.setup();
    const onSaveSettings = vi.fn().mockImplementation(async (s: AppSettings) => s);
    const onClearThumbnailCache = vi.fn().mockResolvedValue(24_500_000);

    const initialSettings: AppSettings = {
      adbPath: null,
      ffmpegPath: null,
      stagingDir: null,
      maxConcurrency: 2,
      skipDuplicates: true,
    };

    const toolStatus: ToolStatus = {
      adbFound: true,
      adbPath: "C:\\platform-tools\\adb.exe",
      ffmpegFound: false,
      ffmpegPath: null,
    };

    function SettingsHost() {
      const [settings, setSettings] = useState(initialSettings);
      return (
        <SettingsModal
          open={true}
          settings={settings}
          toolStatus={toolStatus}
          stagingFreeBytes={107_374_182_400}
          authStatus={signedInAuth}
          onClose={vi.fn()}
          onSaveSettings={async (next) => {
            const saved = await onSaveSettings(next);
            setSettings(saved);
            return saved;
          }}
          onClearThumbnailCache={onClearThumbnailCache}
          onOpenOAuth={vi.fn()}
        />
      );
    }

    render(<SettingsHost />);

    expect(screen.getByText("C:\\platform-tools\\adb.exe")).not.toHaveClass(
      "tabular-nums"
    );
    expect(screen.getByText("100.0 GB")).toHaveClass("tabular-nums");

    const conc3Btn = screen.getByRole("button", { name: /3 concurrent/i });
    conc3Btn.focus();
    await user.click(conc3Btn);
    expect(conc3Btn).toHaveFocus();

    await user.click(screen.getByRole("button", { name: /Clear Thumbnail Cache/i }));
    await waitFor(() => {
      expect(onClearThumbnailCache).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByText(/23\.4 MB/)).toHaveClass("tabular-nums");

    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    await waitFor(() => {
      expect(onSaveSettings).toHaveBeenCalledWith(
        expect.objectContaining({ maxConcurrency: 3 })
      );
    });
  });

  it("handles OAuth manual entry, Escape close, and parent re-render focus stability", async () => {
    const user = userEvent.setup();
    const onSaveClientManual = vi.fn().mockResolvedValue({
      configured: true,
      signedIn: false,
      email: null,
      name: null,
      clientIdHint: "123456...nt.com",
    });
    const onClose = vi.fn();

    function OAuthHost() {
      const [tick, setTick] = useState(0);
      return (
        <div>
          <button type="button" onClick={() => setTick((t) => t + 1)}>
            Re-render {tick}
          </button>
          <OAuthSetupModal
            open={true}
            authStatus={unconfiguredAuth}
            onClose={onClose}
            onImportClientJson={vi.fn()}
            onSaveClientManual={onSaveClientManual}
            onStartSignIn={vi.fn()}
            onSignOut={vi.fn()}
            onResetConfig={vi.fn()}
          />
        </div>
      );
    }

    render(<OAuthHost />);

    await user.click(
      screen.getByRole("button", { name: /Or enter Client ID and Secret manually/i })
    );

    const clientIdInput = screen.getByLabelText("Client ID");
    const secretInput = screen.getByLabelText("Client Secret");

    await user.type(clientIdInput, "1234567890-test.apps.googleusercontent.com");
    expect(clientIdInput).toHaveFocus();

    await user.type(secretInput, "GOCSPX-test-secret");
    expect(secretInput).toHaveFocus();

    await user.click(screen.getByRole("button", { name: /Save OAuth Client/i }));
    await waitFor(() => {
      expect(onSaveClientManual).toHaveBeenCalledWith(
        "1234567890-test.apps.googleusercontent.com",
        "GOCSPX-test-secret"
      );
    });

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("renders empty state and completed Drive link in TransferQueueDrawer", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();

    const { rerender } = render(
      <TransferQueueDrawer
        open={true}
        transfers={[]}
        transferSpeeds={{}}
        activeDestination={null}
        onClose={onClose}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onClearFinished={vi.fn()}
      />
    );

    expect(
      screen.getByText(
        "No transfers yet. Select photos or videos above and click Upload to Drive."
      )
    ).toBeInTheDocument();

    const completedTask = makeTask({
      id: "task-done",
      filename: "Done_Clip.mp4",
      state: "completed",
      bytesUploaded: 4_402_341_478,
      totalBytes: 4_402_341_478,
      driveFileId: "drive-file-99",
    });

    rerender(
      <TransferQueueDrawer
        open={true}
        transfers={[completedTask]}
        transferSpeeds={{}}
        activeDestination={makeDestination()}
        onClose={onClose}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onClearFinished={vi.fn()}
      />
    );

    expect(screen.getByText("Verified in Drive")).toBeInTheDocument();
    const openLink = screen.getByRole("link", { name: /^Open$/i });
    expect(openLink).toHaveAttribute(
      "href",
      "https://drive.google.com/file/d/drive-file-99/view"
    );

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("moves cancelled transfers out of the active queue into the Cancelled Log tab", async () => {
    const user = userEvent.setup();

    const activeTask = makeTask({
      id: "task-live",
      filename: "Keep_Uploading.mp4",
      state: "uploading",
      bytesUploaded: 500_000_000,
      totalBytes: 1_000_000_000,
    });
    const cancelledTask = makeTask({
      id: "task-cancel",
      filename: "Stopped_Clip.mov",
      state: "cancelled",
      bytesUploaded: 120_000_000,
      totalBytes: 900_000_000,
    });

    render(
      <TransferQueueDrawer
        open={true}
        transfers={[activeTask, cancelledTask]}
        transferSpeeds={{}}
        activeDestination={makeDestination()}
        onClose={vi.fn()}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onClearFinished={vi.fn()}
      />
    );

    // Queue tab shows active task only, not cancelled task
    expect(screen.getByText("Keep_Uploading.mp4")).toBeInTheDocument();
    expect(screen.queryByText("Stopped_Clip.mov")).not.toBeInTheDocument();
    expect(screen.getByText("0/1")).toBeInTheDocument();

    // Switch to Cancelled Log tab
    await user.click(screen.getByRole("tab", { name: /Cancelled Log/i }));
    expect(screen.getByText("Stopped_Clip.mov")).toBeInTheDocument();
    expect(screen.queryByText("Keep_Uploading.mp4")).not.toBeInTheDocument();
  });

  it("requires confirmation in ActionDock when Remove from phone after upload is enabled", async () => {
    const user = userEvent.setup();
    const onStartUpload = vi.fn();

    function MoveDockHost() {
      const [deleteAfterUpload, setDeleteAfterUpload] = useState(false);
      return (
        <ActionDock
          selectedCount={2}
          selectedBytes={1_200_000_000}
          destinations={[makeDestination()]}
          activeDestinationId="dest-1"
          skipDuplicates={true}
          deleteAfterUpload={deleteAfterUpload}
          authStatus={signedInAuth}
          transfers={[]}
          queueOpen={false}
          onClearSelection={vi.fn()}
          onSelectDestination={vi.fn()}
          onToggleSkipDuplicates={vi.fn()}
          onToggleDeleteAfterUpload={setDeleteAfterUpload}
          onToggleQueue={vi.fn()}
          onStartUpload={onStartUpload}
          onRequireAuth={vi.fn()}
        />
      );
    }

    render(<MoveDockHost />);

    const moveCheckbox = screen.getByLabelText(
      /Remove from phone after upload/i
    );
    expect(moveCheckbox).not.toBeChecked();
    await user.click(moveCheckbox);
    expect(moveCheckbox).toBeChecked();

    await user.click(screen.getByRole("button", { name: /Upload & Remove/i }));
    expect(onStartUpload).not.toHaveBeenCalled();
    expect(
      screen.getByText(/Remove files from phone after upload\?/i)
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^Cancel$/i }));
    expect(onStartUpload).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /Upload & Remove/i }));
    const confirmButtons = screen.getAllByRole("button", {
      name: /Upload & Remove/i,
    });
    await user.click(confirmButtons[confirmButtons.length - 1]);
    expect(onStartUpload).toHaveBeenCalledTimes(1);
  });

  it("shows Move badge and non-fatal post-upload delete warnings in TransferQueueDrawer", () => {
    const moveTask = makeTask({
      id: "task-move-1",
      filename: "Moved_Clip.mp4",
      state: "completed",
      bytesUploaded: 1_000_000,
      totalBytes: 1_000_000,
      deleteAfterUpload: true,
      driveFileId: "drive-file-101",
      errorMessage:
        "Uploaded and verified in Google Drive, but could not remove from phone: device unplugged.",
    });

    render(
      <TransferQueueDrawer
        open={true}
        transfers={[moveTask]}
        transferSpeeds={{}}
        activeDestination={makeDestination()}
        onClose={vi.fn()}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onClearFinished={vi.fn()}
      />
    );

    expect(screen.getByText("Move")).toBeInTheDocument();
    expect(
      screen.getByText(/could not remove from phone: device unplugged/i)
    ).toBeInTheDocument();
  });

  it("supports Cancel All confirmation, Retry Failed, Clear Cancelled, and status filters in TransferQueueDrawer", async () => {
    const user = userEvent.setup();
    const onCancelAll = vi.fn().mockResolvedValue(2);
    const onRetryAllFailed = vi.fn().mockResolvedValue(1);
    const onClearCancelled = vi.fn().mockResolvedValue(1);

    const tasks = [
      makeTask({ id: "t-up", filename: "Active_Clip.mp4", state: "uploading" }),
      makeTask({ id: "t-fail", filename: "Failed_Clip.mp4", state: "failed" }),
      makeTask({ id: "t-done", filename: "Done_Clip.mp4", state: "completed" }),
      makeTask({ id: "t-can", filename: "Old_Cancel.mp4", state: "cancelled" }),
    ];

    render(
      <TransferQueueDrawer
        open={true}
        transfers={tasks}
        transferSpeeds={{}}
        activeDestination={makeDestination()}
        onClose={vi.fn()}
        onPause={vi.fn()}
        onResume={vi.fn()}
        onRetry={vi.fn()}
        onCancel={vi.fn()}
        onPauseAll={vi.fn()}
        onResumeAll={vi.fn()}
        onCancelAll={onCancelAll}
        onRetryAllFailed={onRetryAllFailed}
        onClearFinished={vi.fn()}
        onClearCancelled={onClearCancelled}
      />
    );

    // Filter to Failed only
    await user.click(screen.getByRole("button", { name: /^Failed 1$/i }));
    expect(screen.getByText("Failed_Clip.mp4")).toBeInTheDocument();
    expect(screen.queryByText("Active_Clip.mp4")).not.toBeInTheDocument();

    // Retry all failed
    await user.click(screen.getByRole("button", { name: /Retry Failed \(\s*1\s*\)/i }));
    expect(onRetryAllFailed).toHaveBeenCalledTimes(1);

    // Cancel All requires 2-step inline confirmation
    await user.click(screen.getByRole("button", { name: /^Cancel All$/i }));
    expect(onCancelAll).not.toHaveBeenCalled();
    await user.click(
      screen.getByRole("button", { name: /Confirm Cancel All \(\s*2\s*\)/i })
    );
    expect(onCancelAll).toHaveBeenCalledTimes(1);

    // Switch to Cancelled Log tab and clear cancelled
    await user.click(screen.getByRole("tab", { name: /Cancelled Log/i }));
    expect(screen.getByText("Old_Cancel.mp4")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /^Clear Cancelled$/i }));
    expect(onClearCancelled).toHaveBeenCalledTimes(1);
  });

  it("supports one-click Upload All in ActionDock when nothing is selected", async () => {
    const user = userEvent.setup();
    const onUploadAllVisible = vi.fn();

    render(
      <ActionDock
        selectedCount={0}
        selectedBytes={0}
        visibleMediaCount={42}
        visibleMediaBytes={8_000_000_000}
        destinations={[makeDestination()]}
        activeDestinationId="dest-1"
        skipDuplicates={true}
        authStatus={signedInAuth}
        transfers={[]}
        queueOpen={false}
        onClearSelection={vi.fn()}
        onSelectAllVisible={vi.fn()}
        onSelectDestination={vi.fn()}
        onToggleSkipDuplicates={vi.fn()}
        onToggleQueue={vi.fn()}
        onStartUpload={vi.fn()}
        onUploadAllVisible={onUploadAllVisible}
        onRequireAuth={vi.fn()}
      />
    );

    const uploadAllBtn = screen.getByRole("button", {
      name: /Upload All \(\s*42\s*\)/i,
    });
    expect(uploadAllBtn).toBeEnabled();
    await user.click(uploadAllBtn);
    expect(onUploadAllVisible).toHaveBeenCalledTimes(1);
  });
});
