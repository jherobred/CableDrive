import {
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type DragEvent,
  type FormEvent,
} from "react";
import { openExternalUrl } from "../api/tauri";
import type { AuthStatus } from "../types/cabledrive";
import { AlertIcon, CloseIcon, ExternalLinkIcon, UploadIcon } from "./Icons";

const DRIVE_API_CONSOLE_URL =
  "https://console.cloud.google.com/apis/library/drive.googleapis.com";
const CREDENTIALS_CONSOLE_URL =
  "https://console.cloud.google.com/apis/credentials";

export interface OAuthSetupModalProps {
  open: boolean;
  authStatus: AuthStatus;
  onClose: () => void;
  onImportClientJson: (jsonContent: string) => Promise<AuthStatus | void>;
  onSaveClientManual: (
    clientId: string,
    clientSecret: string
  ) => Promise<AuthStatus | void>;
  onStartSignIn: () => Promise<AuthStatus | void>;
  onSignOut: () => Promise<AuthStatus | void>;
  onResetConfig: () => Promise<AuthStatus | void>;
}

function validateClientSecretJson(rawText: string): string | null {
  const trimmed = rawText.trim();
  if (!trimmed) {
    return "Selected file is empty. Choose a downloaded client_secret.json file.";
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return "Invalid JSON in Google OAuth client file. Select the client_secret.json downloaded from Google Cloud Console.";
  }

  if (typeof parsed !== "object" || parsed === null) {
    return "Unrecognized Google OAuth client JSON. Expected a Desktop app configuration object.";
  }

  const record = parsed as Record<string, unknown>;
  if ("installed" in record && record.installed !== undefined) {
    if (typeof record.installed !== "object" || record.installed === null) {
      return 'Invalid Google OAuth client JSON: "installed" must be an object.';
    }
    const installed = record.installed as Record<string, unknown>;
    const clientId =
      typeof installed.client_id === "string" ? installed.client_id.trim() : "";
    const clientSecret =
      typeof installed.client_secret === "string"
        ? installed.client_secret.trim()
        : "";
    if (!clientId || !clientSecret) {
      return 'Missing client_id or client_secret in the "installed" OAuth JSON.';
    }
    return null;
  }

  if ("web" in record && record.web !== undefined) {
    return 'This JSON is for a Web application OAuth client. CableDrive requires a Desktop app OAuth client ID ("installed"). In Google Cloud Console, create an OAuth 2.0 Client ID with Application type set to Desktop app.';
  }

  return 'Unrecognized Google OAuth client JSON. Expected an "installed" Desktop app configuration.';
}

async function readFileAsText(file: File): Promise<string> {
  if (typeof file.text === "function") {
    return file.text();
  }
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () =>
      resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () =>
      reject(new Error("Failed to read the selected JSON file."));
    reader.readAsText(file);
  });
}

export function OAuthSetupModal({
  open,
  authStatus,
  onClose,
  onImportClientJson,
  onSaveClientManual,
  onStartSignIn,
  onSignOut,
  onResetConfig,
}: OAuthSetupModalProps) {
  const [reconfiguring, setReconfiguring] = useState(false);
  const [manualOpen, setManualOpen] = useState(false);
  const [clientIdInput, setClientIdInput] = useState("");
  const [clientSecretInput, setClientSecretInput] = useState("");
  const [dragActive, setDragActive] = useState(false);
  const [busyAction, setBusyAction] = useState<
    "import" | "manual" | "signin" | "signout" | "reset" | null
  >(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const dialogRef = useRef<HTMLDivElement | null>(null);
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    if (!open) {
      return;
    }

    setReconfiguring(false);
    setManualOpen(false);
    setDragActive(false);
    setErrorMessage(null);
    setBusyAction(null);

    previousFocusRef.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    closeButtonRef.current?.focus();

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onCloseRef.current();
        return;
      }
      if (e.key === "Tab" && dialogRef.current) {
        const focusable = Array.from(
          dialogRef.current.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])'
          )
        );
        if (focusable.length === 0) {
          return;
        }
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      if (!document.querySelector('[role="dialog"]')) {
        previousFocusRef.current?.focus();
      }
      previousFocusRef.current = null;
    };
  }, [open]);

  if (!open) {
    return null;
  }

  const showWizard = !authStatus.configured || reconfiguring;
  const isBusy = busyAction !== null;

  async function processJsonFile(file: File) {
    setErrorMessage(null);
    setBusyAction("import");
    try {
      const content = await readFileAsText(file);
      const validationError = validateClientSecretJson(content);
      if (validationError) {
        setErrorMessage(validationError);
        return;
      }
      await onImportClientJson(content);
      setReconfiguring(false);
      setManualOpen(false);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function handleFileInputChange(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (file) {
      void processJsonFile(file);
    }
  }

  function handleDrop(e: DragEvent<HTMLDivElement>) {
    e.preventDefault();
    setDragActive(false);
    const file = e.dataTransfer.files?.[0];
    if (file) {
      void processJsonFile(file);
    }
  }

  async function handleManualSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const cleanId = clientIdInput.trim();
    const cleanSecret = clientSecretInput.trim();
    if (!cleanId || !cleanSecret) {
      setErrorMessage("Enter both a Client ID and Client Secret.");
      return;
    }

    setErrorMessage(null);
    setBusyAction("manual");
    try {
      await onSaveClientManual(cleanId, cleanSecret);
      setClientIdInput("");
      setClientSecretInput("");
      setManualOpen(false);
      setReconfiguring(false);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleStartSignIn() {
    setErrorMessage(null);
    setBusyAction("signin");
    try {
      await onStartSignIn();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleSignOut() {
    setErrorMessage(null);
    setBusyAction("signout");
    try {
      await onSignOut();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleResetConfig() {
    setErrorMessage(null);
    setBusyAction("reset");
    try {
      await onResetConfig();
      setReconfiguring(false);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  return (
    <div
      role="presentation"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--bg-canvas)]/85 p-6"
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="oauth-setup-title"
        className="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface)] text-[var(--text-primary)]"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-5 py-4">
          <div>
            <h2
              id="oauth-setup-title"
              className="text-base font-semibold text-[var(--text-primary)]"
            >
              Google Drive Connection
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              Connect your own Google Cloud Desktop OAuth client for direct Drive uploads.
            </p>
          </div>
          <button
            ref={closeButtonRef}
            type="button"
            aria-label="Close Google Drive connection dialog"
            onClick={onClose}
            className="rounded border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-1.5 text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
          >
            <CloseIcon className="h-4 w-4" />
          </button>
        </div>

        <div className="overflow-y-auto px-5 py-4">
          {errorMessage && (
            <div
              role="alert"
              className="mb-4 flex items-start gap-2.5 rounded-md border border-[var(--status-error)] bg-[var(--bg-elevated)] p-3 text-xs text-[var(--text-primary)]"
            >
              <AlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-error)]" />
              <p className="m-0 leading-relaxed">{errorMessage}</p>
            </div>
          )}

          {showWizard ? (
            <div className="space-y-3.5">
              {reconfiguring && authStatus.configured && (
                <div className="flex items-center justify-between rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2 text-xs">
                  <span className="text-[var(--text-secondary)]">
                    Replacing existing OAuth client ({authStatus.clientIdHint || "configured"}).
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      setReconfiguring(false);
                      setErrorMessage(null);
                    }}
                    className="font-medium text-[color-mix(in_srgb,var(--accent)_65%,var(--text-primary))] hover:underline"
                  >
                    Back to Sign In
                  </button>
                </div>
              )}

              <section className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3.5">
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                      Step <span className="tabular-nums">1</span>: Enable Google Drive API
                    </h3>
                    <p className="mt-1 text-xs leading-relaxed text-[var(--text-secondary)]">
                      Open Google Cloud Console, create or select a project, and enable the Google Drive API.
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void openExternalUrl(DRIVE_API_CONSOLE_URL)}
                    className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                  >
                    <span>Enable Drive API</span>
                    <ExternalLinkIcon className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                  </button>
                </div>
              </section>

              <section className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3.5">
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                      Step <span className="tabular-nums">2</span>: Create Desktop OAuth Client ID
                    </h3>
                    <p className="mt-1 text-xs leading-relaxed text-[var(--text-secondary)]">
                      Configure OAuth Consent Screen (External, add your Gmail under Test Users), then go to Credentials, click Create Credentials, choose OAuth client ID with Application type set to Desktop app, and download the JSON file.
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void openExternalUrl(CREDENTIALS_CONSOLE_URL)}
                    className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)]"
                  >
                    <span>Open Credentials</span>
                    <ExternalLinkIcon className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                  </button>
                </div>
              </section>

              <section className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3.5">
                <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                  Step <span className="tabular-nums">3</span>: Import client_secret.json
                </h3>
                <p className="mt-1 text-xs text-[var(--text-secondary)]">
                  Credentials are encrypted locally using Windows DPAPI and never leave your machine.
                </p>

                <div
                  onDragOver={(e) => {
                    e.preventDefault();
                    setDragActive(true);
                  }}
                  onDragLeave={() => setDragActive(false)}
                  onDrop={handleDrop}
                  className={`mt-3 flex flex-col items-center justify-center rounded-md border border-dashed px-4 py-5 text-center transition-colors ${
                    dragActive
                      ? "border-[var(--accent)] bg-[var(--bg-surface)]"
                      : "border-[var(--border-subtle)] bg-[var(--bg-canvas)]"
                  }`}
                >
                  <UploadIcon className="h-5 w-5 text-[var(--text-secondary)]" />
                  <p className="mt-2 text-xs text-[var(--text-secondary)]">
                    Drop your downloaded JSON file here, or choose it from disk.
                  </p>
                  <input
                    id="oauth-client-json-input"
                    type="file"
                    accept=".json,application/json"
                    disabled={isBusy}
                    onChange={handleFileInputChange}
                    className="peer sr-only"
                  />
                  <label
                    htmlFor="oauth-client-json-input"
                    className="mt-3 inline-flex cursor-pointer items-center rounded-md bg-[var(--accent-hover)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-[var(--accent)]"
                  >
                    {busyAction === "import"
                      ? "Importing..."
                      : "Browse client_secret.json"}
                  </label>
                </div>

                <div className="mt-3 border-t border-[var(--border-subtle)] pt-3">
                  <button
                    type="button"
                    aria-expanded={manualOpen}
                    onClick={() => setManualOpen((prev) => !prev)}
                    className="text-xs font-medium text-[color-mix(in_srgb,var(--accent)_65%,var(--text-primary))] hover:underline"
                  >
                    Or enter Client ID and Secret manually
                  </button>

                  {manualOpen && (
                    <form
                      onSubmit={handleManualSubmit}
                      className="mt-3 space-y-3 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] p-3"
                    >
                      <div>
                        <label
                          htmlFor="oauth-manual-client-id"
                          className="block text-xs font-medium text-[var(--text-primary)]"
                        >
                          Client ID
                        </label>
                        <input
                          id="oauth-manual-client-id"
                          type="text"
                          value={clientIdInput}
                          onChange={(e) => setClientIdInput(e.target.value)}
                          placeholder="1234567890-abc.apps.googleusercontent.com"
                          className="mt-1 w-full rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-secondary)]"
                        />
                      </div>

                      <div>
                        <label
                          htmlFor="oauth-manual-client-secret"
                          className="block text-xs font-medium text-[var(--text-primary)]"
                        >
                          Client Secret
                        </label>
                        <input
                          id="oauth-manual-client-secret"
                          type="password"
                          value={clientSecretInput}
                          onChange={(e) => setClientSecretInput(e.target.value)}
                          placeholder="GOCSPX-..."
                          className="mt-1 w-full rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-secondary)]"
                        />
                      </div>

                      <div className="flex justify-end">
                        <button
                          type="submit"
                          disabled={isBusy}
                          className="rounded-md bg-[var(--accent-hover)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:opacity-50"
                        >
                          {busyAction === "manual"
                            ? "Saving..."
                            : "Save OAuth Client"}
                        </button>
                      </div>
                    </form>
                  )}
                </div>
              </section>
            </div>
          ) : !authStatus.signedIn ? (
            <div className="space-y-4">
              <div className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  Desktop OAuth client ready
                </div>
                <p className="mt-1 text-xs text-[var(--text-secondary)]">
                  Configured client:{" "}
                  <span className="text-[var(--text-primary)]">
                    {authStatus.clientIdHint || "Desktop OAuth client"}
                  </span>
                </p>
                <p className="mt-2 text-xs leading-relaxed text-[var(--text-secondary)]">
                  Clicking Sign in with Google opens your default browser and listens on a temporary localhost callback port.
                </p>

                <div className="mt-4 flex flex-wrap items-center gap-2.5">
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => void handleStartSignIn()}
                    className="rounded-md bg-[var(--accent-hover)] px-4 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[color-mix(in_srgb,var(--accent-hover)_85%,var(--bg-canvas))] disabled:opacity-60"
                  >
                    {busyAction === "signin"
                      ? "Waiting for browser sign-in..."
                      : "Sign in with Google"}
                  </button>
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => {
                      setErrorMessage(null);
                      setReconfiguring(true);
                    }}
                    className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
                  >
                    Change OAuth client
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div className="space-y-4">
              <div className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-4">
                <div className="flex items-center gap-2">
                  <span
                    aria-hidden="true"
                    className="h-2.5 w-2.5 shrink-0 rounded-full bg-[var(--status-ok)]"
                  />
                  <span className="text-xs font-semibold text-[var(--text-primary)]">
                    Signed in to Google Drive
                  </span>
                </div>

                <dl className="mt-3 space-y-2 text-xs">
                  {authStatus.name && (
                    <div className="flex items-baseline justify-between gap-4">
                      <dt className="text-[var(--text-secondary)]">Account</dt>
                      <dd className="font-medium text-[var(--text-primary)]">
                        {authStatus.name}
                      </dd>
                    </div>
                  )}
                  {authStatus.email && (
                    <div className="flex items-baseline justify-between gap-4">
                      <dt className="text-[var(--text-secondary)]">Email</dt>
                      <dd className="font-medium text-[var(--text-primary)]">
                        {authStatus.email}
                      </dd>
                    </div>
                  )}
                  {authStatus.clientIdHint && (
                    <div className="flex items-baseline justify-between gap-4">
                      <dt className="text-[var(--text-secondary)]">OAuth Client</dt>
                      <dd className="text-[var(--text-secondary)]">
                        {authStatus.clientIdHint}
                      </dd>
                    </div>
                  )}
                </dl>

                <div className="mt-4 flex flex-wrap items-center gap-2.5 border-t border-[var(--border-subtle)] pt-4">
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => void handleSignOut()}
                    className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
                  >
                    {busyAction === "signout" ? "Signing out..." : "Sign Out"}
                  </button>
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => {
                      setErrorMessage(null);
                      setReconfiguring(true);
                    }}
                    className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] disabled:opacity-50"
                  >
                    Reconfigure OAuth Client
                  </button>
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => void handleResetConfig()}
                    className="rounded-md border border-[var(--status-error)] bg-[var(--bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--status-error)] transition-colors hover:bg-[var(--bg-canvas)] disabled:opacity-50"
                  >
                    {busyAction === "reset"
                      ? "Resetting..."
                      : "Reset OAuth Client"}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
