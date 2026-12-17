export default function App() {
  return (
    <div
      className="flex h-full min-h-screen flex-col"
      style={{
        backgroundColor: "var(--bg-canvas)",
        color: "var(--text-primary)",
      }}
    >
      <header
        className="flex h-12 shrink-0 items-center justify-between border-b px-4"
        style={{
          backgroundColor: "var(--bg-surface)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div className="flex items-center gap-3">
          <span className="text-sm font-semibold tracking-tight">CableDrive</span>
          <span
            className="rounded px-2 py-0.5 text-xs"
            style={{
              backgroundColor: "var(--bg-elevated)",
              color: "var(--text-secondary)",
            }}
          >
            Waiting for USB device
          </span>
        </div>
        <div className="text-xs" style={{ color: "var(--text-secondary)" }}>
          Read-only phone bridge
        </div>
      </header>

      <main className="flex flex-1 items-center justify-center p-6">
        <section
          className="w-full max-w-md rounded-lg border p-6"
          style={{
            backgroundColor: "var(--bg-surface)",
            borderColor: "var(--border-subtle)",
          }}
        >
          <h1 className="text-base font-semibold">CableDrive Studio</h1>
          <p className="mt-2 text-sm" style={{ color: "var(--text-secondary)" }}>
            Connect an Android phone over USB to browse photos and videos and queue resumable
            uploads to Google Drive.
          </p>
        </section>
      </main>
    </div>
  );
}
