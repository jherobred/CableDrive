import type { AuthStatus, DeviceInfo, UpdateInfo } from "../types/cabledrive";
import { CableDriveMark, RefreshIcon, SettingsIcon, UpdateIcon } from "./Icons";

export interface TopBarProps {
  devices: DeviceInfo[];
  activeDevice: DeviceInfo | null;
  refreshingDevices: boolean;
  authStatus: AuthStatus;
  updateInfo?: UpdateInfo | null;
  onOpenUpdate?: () => void;
  onSelectDevice: (deviceId: string) => void;
  onRefreshDevices: () => void;
  onOpenOAuth: () => void;
  onOpenSettings: () => void;
}

function getStatusColor(device: DeviceInfo | null): string {
  if (!device || device.state === "disconnected") {
    return "var(--text-secondary)";
  }
  if (device.state === "connected") {
    return "var(--status-ok)";
  }
  return "var(--status-warn)";
}

function getTransportLabel(device: DeviceInfo): string {
  return device.transport === "adb"
    ? "USB Fast Mode (ADB)"
    : "Standard USB (MTP)";
}

function getStateSuffix(device: DeviceInfo): string | null {
  if (device.state === "unauthorized") {
    return "Unauthorized";
  }
  if (device.state === "offline") {
    return "Offline";
  }
  if (device.state === "disconnected") {
    return "Disconnected";
  }
  return null;
}

export function TopBar({
  devices,
  activeDevice,
  refreshingDevices,
  authStatus,
  updateInfo = null,
  onOpenUpdate,
  onSelectDevice,
  onRefreshDevices,
  onOpenOAuth,
  onOpenSettings,
}: TopBarProps) {
  const statusColor = getStatusColor(activeDevice);
  const stateSuffix = activeDevice ? getStateSuffix(activeDevice) : null;
  const accountLabel = authStatus.signedIn
    ? authStatus.email || authStatus.name || "Google Drive Connected"
    : "Connect Google Drive";

  return (
    <header
      className="flex h-[52px] shrink-0 items-center justify-between gap-4 border-b px-4"
      style={{
        backgroundColor: "var(--bg-surface)",
        borderColor: "var(--border-subtle)",
      }}
    >
      <div className="flex min-w-0 items-center gap-4">
        <div className="flex shrink-0 items-center gap-2.5">
          <CableDriveMark className="h-5 w-5 text-[#F3F5F8]" />
          <span className="text-[15px] font-semibold tracking-tight text-[#F3F5F8]">
            CableDrive
          </span>
        </div>

        <div
          className="flex min-w-0 items-center gap-2.5 rounded-md border px-2.5 py-1"
          style={{
            backgroundColor: "var(--bg-elevated)",
            borderColor: "var(--border-subtle)",
          }}
        >
          <span
            aria-hidden="true"
            className="h-2 w-2 shrink-0 rounded-full"
            style={{ backgroundColor: statusColor }}
          />

          {devices.length > 1 && activeDevice ? (
            <div className="flex min-w-0 items-center gap-2">
              <label htmlFor="usb-device-select" className="sr-only">
                Active USB device
              </label>
              <select
                id="usb-device-select"
                value={activeDevice.id}
                onChange={(e) => onSelectDevice(e.target.value)}
                className="max-w-[180px] truncate rounded border border-[#262B36] bg-[#14171D] px-2 py-0.5 text-xs font-medium text-[#F3F5F8]"
              >
                {devices.map((device) => (
                  <option key={device.id} value={device.id}>
                    {device.model || device.serial}
                  </option>
                ))}
              </select>
              <span className="shrink-0 text-xs text-[#9AA3B2]">
                {getTransportLabel(activeDevice)}
              </span>
              {stateSuffix && (
                <span className="shrink-0 rounded border border-[#F59E0B] px-1.5 py-0.5 text-[11px] font-medium text-[#F59E0B]">
                  {stateSuffix}
                </span>
              )}
            </div>
          ) : activeDevice ? (
            <div className="flex min-w-0 items-center gap-2 text-xs">
              <span className="truncate font-medium text-[#F3F5F8]">
                {activeDevice.model || activeDevice.serial || "Android Device"}
              </span>
              <span className="shrink-0 text-[#9AA3B2]">
                {getTransportLabel(activeDevice)}
              </span>
              {stateSuffix && (
                <span className="shrink-0 rounded border border-[#F59E0B] px-1.5 py-0.5 text-[11px] font-medium text-[#F59E0B]">
                  {stateSuffix}
                </span>
              )}
            </div>
          ) : (
            <span className="text-xs text-[#9AA3B2]">No USB device</span>
          )}

          <button
            type="button"
            aria-label="Refresh USB devices"
            title="Refresh USB devices"
            disabled={refreshingDevices}
            onClick={onRefreshDevices}
            className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded border border-transparent text-[#9AA3B2] transition-colors hover:border-[#262B36] hover:bg-[#14171D] hover:text-[#F3F5F8] disabled:opacity-50"
          >
            <RefreshIcon className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-2">
        {updateInfo?.updateAvailable === true && (
          <button
            type="button"
            onClick={onOpenUpdate}
            className="bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white font-medium text-xs px-3 h-8 rounded-[var(--radius-sm)] inline-flex items-center gap-1.5 transition-colors shrink-0"
          >
            <UpdateIcon className="h-3.5 w-3.5 shrink-0" />
            <span>Update v{updateInfo.latestVersion}</span>
          </button>
        )}

        <button
          type="button"
          onClick={onOpenOAuth}
          title={authStatus.email ?? undefined}
          className={
            authStatus.signedIn
              ? "inline-flex h-8 max-w-[240px] items-center gap-2 rounded-md border border-[#262B36] bg-[#1C2028] px-3 text-xs font-medium text-[#F3F5F8] transition-colors hover:border-[#3B82F6]"
              : "inline-flex h-8 items-center gap-2 rounded-md border border-transparent bg-[#2563EB] px-3 text-xs font-medium text-[#F3F5F8] transition-colors hover:bg-[#1D4ED8]"
          }
        >
          {authStatus.signedIn && (
            <span
              aria-hidden="true"
              className="h-2 w-2 shrink-0 rounded-full bg-[#22C55E]"
            />
          )}
          <span className="truncate">{accountLabel}</span>
        </button>

        <button
          type="button"
          aria-label="Settings"
          title="Settings"
          onClick={onOpenSettings}
          className="inline-flex h-8 w-8 items-center justify-center rounded-md border border-[#262B36] bg-[#1C2028] text-[var(--text-primary)] transition-colors hover:border-[#3B82F6]"
        >
          <SettingsIcon className="h-4 w-4" />
        </button>
      </div>
    </header>
  );
}
