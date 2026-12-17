"use strict";

const query = new URLSearchParams(window.location.search);
const previewMode = query.get("mode");
const isNative = Boolean(window.ipc && typeof window.ipc.postMessage === "function");

const C = window.__CABLEDRIVE__ || {
  mode: previewMode === "uninstall" || previewMode === "removed" ? "uninstall" : "install",
  version: "0.1.0",
  dir: "C:\\Users\\User\\AppData\\Local\\Programs\\CableDrive",
  existing:
    previewMode === "upgrade"
      ? {
          dir: "C:\\Users\\User\\AppData\\Local\\Programs\\CableDrive",
          version: "0.0.9",
        }
      : null,
  sizeMb: 18.4,
  repo: "https://github.com/jherobred/CableDrive",
};

const $ = (id) => document.getElementById(id);

function post(cmd, data = {}) {
  if (isNative) {
    window.ipc.postMessage(JSON.stringify({ cmd, ...data }));
  }
}

const installing = C.mode === "install";
const updating = installing && Boolean(C.existing);

const state = {
  dir: C.dir || "",
  desktopShortcut: true,
  startWithWindows: false,
  removeData: false,
  busy: false,
  licenseOpen: false,
};

const SCREENS = [
  "screen-install",
  "screen-progress",
  "screen-complete",
  "screen-error",
  "screen-uninstall",
  "screen-removed",
];

let currentScreenId = null;

function showScreen(id) {
  for (const sid of SCREENS) {
    const el = $(sid);
    if (el) {
      el.hidden = sid !== id;
    }
  }
  currentScreenId = id;
  const active = $(id);
  const primary = active?.querySelector("[data-primary]");
  if (primary) {
    requestAnimationFrame(() => primary.focus({ preventScroll: true }));
  }
}

function setBusy(busy) {
  state.busy = busy;
  $("close-btn").disabled = busy;
  $("close-btn").setAttribute("aria-disabled", String(busy));
}

let lastFocusBeforeModal = null;

function openLicense() {
  if (state.licenseOpen) return;
  lastFocusBeforeModal =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;
  state.licenseOpen = true;
  $("license-backdrop").hidden = false;
  $("close-license-btn").focus({ preventScroll: true });
}

function closeLicense() {
  if (!state.licenseOpen) return;
  state.licenseOpen = false;
  $("license-backdrop").hidden = true;
  lastFocusBeforeModal?.focus({ preventScroll: true });
  lastFocusBeforeModal = null;
}

// Progress interpolation
let targetProgress = 0;
let shownProgress = 0;
let progressStart = 0;
let lastFrameTime = 0;
let outcome = undefined;
let resultNotes = [];
let rafId = 0;

function updateProgressDom(fraction) {
  const pct = Math.round(fraction * 100);
  $("progress-bar").style.transform = `scaleX(${fraction})`;
  $("progress-pct").textContent = `${pct}%`;
  $("progress-track").setAttribute("aria-valuenow", String(pct));
}

function startProgress() {
  targetProgress = 0;
  shownProgress = 0;
  outcome = undefined;
  resultNotes = [];
  progressStart = lastFrameTime = performance.now();

  if (installing) {
    const same = updating && C.existing?.version === C.version;
    $("progress-title").textContent = updating
      ? same
        ? "Reinstalling CableDrive"
        : "Upgrading CableDrive"
      : "Installing CableDrive";
  } else {
    $("progress-title").textContent = "Removing CableDrive";
  }
  $("progress-file").textContent = "Preparing...";
  updateProgressDom(0);
  setBusy(true);
  showScreen("screen-progress");
  cancelAnimationFrame(rafId);
  rafId = requestAnimationFrame(tickProgress);
}

function tickProgress(now) {
  const dt = Math.min(0.1, Math.max(0.001, (now - lastFrameTime) / 1000));
  lastFrameTime = now;
  const gap = targetProgress - shownProgress;
  if (gap > 0) {
    const step = Math.max(gap * (1 - Math.exp(-dt / 0.16)), Math.min(gap, 0.25 * dt));
    shownProgress = Math.min(1, shownProgress + step);
  }
  updateProgressDom(shownProgress);

  if (outcome !== undefined) {
    if (outcome) {
      finishWithError(outcome);
      return;
    }
    if (shownProgress > 0.995 && now - progressStart >= 650) {
      updateProgressDom(1);
      finishSuccess();
      return;
    }
  }
  rafId = requestAnimationFrame(tickProgress);
}

function setBanner(bannerId, textId, notes) {
  const banner = $(bannerId);
  const textEl = $(textId);
  if (notes.length > 0) {
    textEl.textContent = notes.join(" ");
    banner.hidden = false;
  } else {
    textEl.textContent = "";
    banner.hidden = true;
  }
}

function finishSuccess() {
  setBusy(false);
  if (installing) {
    const same = updating && C.existing?.version === C.version;
    $("complete-title").textContent = updating
      ? same
        ? "CableDrive is reinstalled"
        : "CableDrive is updated"
      : "CableDrive is ready";
    const hasDesktop =
      state.desktopShortcut && !resultNotes.some((n) => n.toLowerCase().includes("desktop"));
    $("complete-lead").textContent = hasDesktop
      ? "Launch CableDrive from your Desktop shortcut, Start Menu, or below."
      : "Launch CableDrive from the Start Menu or below.";
    $("complete-path").textContent = state.dir;
    setBanner("complete-note", "complete-note-text", resultNotes);
    showScreen("screen-complete");
  } else {
    $("removed-lead").textContent = state.removeData
      ? "Application files, shortcuts, and %LOCALAPPDATA%\\CableDrive data have been removed."
      : "Application files and shortcuts were removed. Saved bookmarks, settings, and Google sign-in were kept.";
    setBanner("removed-note", "removed-note-text", resultNotes);
    showScreen("screen-removed");
  }
}

function finishWithError(message) {
  setBusy(false);
  $("error-title").textContent = installing ? "Installation failed" : "Removal failed";
  $("error-text").textContent = message;
  showScreen("screen-error");
}

window.cabledrive = {
  progress(fraction, file) {
    targetProgress = Math.max(targetProgress, Math.min(1, Number(fraction) || 0));
    if (file) {
      $("progress-file").textContent = file;
    }
  },
  finished(error, notes) {
    outcome = error || null;
    resultNotes = Array.isArray(notes) ? notes : [];
    if (!error) {
      targetProgress = 1;
    }
  },
  folderPicked(path) {
    if (typeof path === "string" && path.trim()) {
      state.dir = path;
      $("install-dir").value = path;
      clearDirError();
    }
  },
};

function clearDirError() {
  $("dir-error").textContent = "";
  $("dir-error").hidden = true;
}

function showDirError(msg) {
  $("dir-error").textContent = msg;
  $("dir-error").hidden = false;
}

function runMockWork(isInstall) {
  const sampleFiles = isInstall
    ? ["CableDrive.exe", "Uninstall CableDrive.exe", "LICENSE.txt"]
    : ["CableDrive.exe", "Uninstall CableDrive.exe", "LICENSE.txt"];
  let idx = 0;
  const timer = setInterval(() => {
    idx += 1;
    if (idx <= sampleFiles.length) {
      window.cabledrive.progress(idx / sampleFiles.length, sampleFiles[idx - 1]);
    } else {
      clearInterval(timer);
      const mockNotes = query.get("notes") === "1"
        ? ["Windows blocked adding the Desktop shortcut. Allow CableDrive Setup under Ransomware protection."]
        : [];
      window.cabledrive.finished(null, mockNotes);
    }
  }, 260);
}

const actions = {
  minimize: () => post("minimize"),
  close: () => {
    if (!state.busy) {
      post("close");
    }
  },
  openLicense,
  closeLicense,
  launch: () => post("launch"),
  retry: () => showScreen(installing ? "screen-install" : "screen-uninstall"),
};

document.addEventListener("click", (e) => {
  const link = e.target.closest("a[href]");
  if (link) {
    if (isNative) {
      e.preventDefault();
      post("openUrl", { url: link.href });
    }
    return;
  }

  if (e.target === $("license-backdrop")) {
    closeLicense();
    return;
  }

  const btn = e.target.closest("[data-action]");
  if (!btn) return;
  const fn = actions[btn.dataset.action];
  if (fn) fn();
});

// Drag frameless window from titlebar or non-interactive whitespace.
document.addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  if (
    e.target.closest(
      "button, a, input, label, .modal-backdrop, .error-box, .readout-value, .warn-banner"
    )
  ) {
    return;
  }
  post("drag");
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (state.licenseOpen) {
      e.preventDefault();
      closeLicense();
    } else if (!state.busy && currentScreenId !== "screen-progress") {
      actions.close();
    }
    return;
  }

  if (e.key === "Tab" && state.licenseOpen) {
    const focusable = Array.from(
      $("license-modal").querySelectorAll('button:not(:disabled), a[href]')
    );
    if (focusable.length === 0) return;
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
});

$("install-dir").addEventListener("input", (e) => {
  state.dir = e.target.value;
  if (state.dir.trim()) {
    clearDirError();
  }
});

$("opt-desktop").addEventListener("change", (e) => {
  state.desktopShortcut = e.target.checked;
});

$("opt-autostart").addEventListener("change", (e) => {
  state.startWithWindows = e.target.checked;
});

$("opt-remove-data").addEventListener("change", (e) => {
  state.removeData = e.target.checked;
});

$("browse-btn").addEventListener("click", () => {
  if (isNative) {
    post("pickFolder", { dir: state.dir.trim() || C.dir });
  } else {
    showDirError("Folder browser opens the native Windows picker in the desktop installer.");
  }
});

$("install-btn").addEventListener("click", () => {
  const targetDir = $("install-dir").value.trim();
  if (!targetDir) {
    showDirError("Enter or browse for a valid installation folder.");
    $("install-dir").focus();
    return;
  }
  clearDirError();
  state.dir = targetDir;
  startProgress();
  if (isNative) {
    post("install", {
      dir: state.dir,
      desktopShortcut: state.desktopShortcut,
      startWithWindows: state.startWithWindows,
    });
  } else {
    runMockWork(true);
  }
});

$("uninstall-btn").addEventListener("click", () => {
  startProgress();
  if (isNative) {
    post("uninstall", { removeData: state.removeData });
  } else {
    runMockWork(false);
  }
});

function init() {
  if (C.repo) {
    $("github-link").href = C.repo;
    $("license-repo-link").href = C.repo;
  }

  if (installing) {
    $("titlebar-mode").textContent = `Setup v${C.version}`;
    $("install-dir").value = state.dir;
    const sizeText =
      C.sizeMb > 0 ? `${Number(C.sizeMb).toFixed(1)} MB required` : "Disk size calculated at build";
    $("disk-size").textContent = sizeText;

    if (updating) {
      const same = C.existing.version === C.version;
      $("install-heading").textContent = same ? "Reinstall CableDrive" : "Upgrade CableDrive";
      $("install-btn").textContent = same ? "Reinstall" : "Upgrade";
      $("install-lead").textContent =
        "Updates CableDrive in place while keeping your saved bookmarks, settings, and Google sign-in.";
      const pill = $("version-pill");
      pill.textContent = same
        ? `v${C.version} installed`
        : `v${C.existing.version} -> v${C.version}`;
      if (!same) {
        pill.classList.add("is-upgrade");
      }
    } else {
      $("version-pill").textContent = `v${C.version}`;
    }
  } else {
    $("titlebar-mode").textContent = "Uninstall";
    $("uninstall-version").textContent = `v${C.version}`;
    $("uninstall-path").textContent = state.dir;
  }

  // Browser preview shortcuts for visual verification (?mode=progress|complete|error|removed)
  if (!isNative && previewMode === "progress") {
    startProgress();
    window.cabledrive.progress(0.64, "CableDrive.exe");
    targetProgress = shownProgress = 0.64;
    updateProgressDom(0.64);
    outcome = undefined;
  } else if (!isNative && previewMode === "complete") {
    resultNotes =
      query.get("notes") === "1"
        ? ["Windows blocked adding the Desktop shortcut. Allow CableDrive Setup under Ransomware protection."]
        : [];
    finishSuccess();
  } else if (!isNative && previewMode === "error") {
    finishWithError(
      "replace C:\\Users\\User\\AppData\\Local\\Programs\\CableDrive\\CableDrive.exe. Close any program using it and try again"
    );
  } else if (!isNative && previewMode === "removed") {
    state.removeData = query.get("removeData") === "1";
    finishSuccess();
  } else {
    showScreen(installing ? "screen-install" : "screen-uninstall");
  }

  Promise.race([document.fonts.ready, new Promise((r) => setTimeout(r, 1500))]).then(() =>
    requestAnimationFrame(() => requestAnimationFrame(() => post("ready")))
  );
}

init();
