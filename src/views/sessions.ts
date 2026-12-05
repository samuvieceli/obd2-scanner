// Recording, export (CSV/JSON), opening recordings and the diagnostic report.
import { ask } from "@tauri-apps/plugin-dialog";
import { pickExport, pickRecording } from "../file-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, type AutoRecording, type Session } from "../api";
import { fmtNum, getLang, t } from "../i18n";
import { isDemo, on, state } from "../store";
import { busy, button, clear, errorText, h, lockBackground, section, timestampForFile, toast } from "../ui";
import { startPlayback, stopPlayback } from "../playback";
import { savingDiagnostics } from "../recording-diagnostics";
import { exportLastRecording, exportLastRecordingBundle, generateRecordingReport, type HistoryEntry } from "../history";
import { toggleRecording } from "./dashboard";
import { historySection } from "./history";
import { canSaveLastMinutes, eventsText, saveLastMinutes } from "../blackbox";
import { belongsTo } from "../profile-data";
import { profile } from "../prefs";
import { canImportVehicleData } from "../recording-owner";

function duration(s: number): string {
  const m = Math.floor(s / 60);
  const sec = Math.round(s % 60);
  return m ? `${m} min ${sec} s` : `${fmtNum(s, 1)} s`;
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("sessions.title")));

  const statusBox = h("div");
  const recBtn = button("", async () => {
    // Starting also turns reading on, or the recording would stay empty.
    if (await busy(recBtn, async () => (await toggleRecording(), true))) state.recoveredFrames = null;
    renderStatus();
  }, "primary", { "data-rec": "" });

  const renderStatus = () => {
    clear(statusBox);
    const r = state.recording;
    recBtn.textContent = r.recording ? t("sessions.stop") : t("sessions.start");
    recBtn.className = `btn ${r.recording ? "btn-danger" : "btn-primary"}`;
    recBtn.disabled = !r.recording && (isDemo() || state.connection !== "connected");
    if (r.recording) statusBox.append(h("p", { class: "rec-text" }, t("sessions.recording", { frames: r.frames })));
    if (r.recording && r.full) statusBox.append(h("div", { class: "alert alert-warning" }, t("sessions.full")));
    if (r.recording && r.backupFailed) statusBox.append(h("div", { class: "alert alert-warning" }, t("sessions.backupFailed")));
    if (r.recording && !state.polling) statusBox.append(h("p", { class: "muted small" }, t("sessions.needLive")));
    if (savingDiagnostics()) statusBox.append(h("p", { class: "muted small" }, t("sessions.savingDiagnostics")));
    if (state.recoveredFrames && !r.recording) statusBox.append(h("div", { class: "alert alert-warning" }, t("sessions.recoveredHint", { frames: state.recoveredFrames })));
    statusBox.append(
      h("p", { class: "muted" }, r.lastFrames ? t("sessions.last", { frames: r.lastFrames, duration: duration(r.lastDurationS) }) : t("sessions.none")),
    );
    exportBtns.forEach((b) => (b.disabled = !r.lastFrames || r.lastHistoryVehicle?.demo === true || !canImportVehicleData()));
    lastReportBtn.disabled = !r.lastFrames || isDemo() || r.lastHistoryVehicle?.demo === true;
  };

  const doExport = async (format: "csv" | "csv_br" | "json") => {
    try {
      await exportLastRecording(state.recording, format);
    } catch (e) {
      toast(errorText(e), "error");
    }
  };
  const doExportBundle = async () => {
    try {
      await exportLastRecordingBundle(state.recording);
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  const exportOption = (title: string, desc: string, runExport: () => Promise<void>) => {
    const b = button(title, () => busy(b, runExport), "secondary");
    return { b, el: h("div", { class: "option" }, b, h("p", { class: "muted small" }, desc)) };
  };
  const opts = [
    exportOption(t("sessions.csvBr"), t("sessions.csvBrDesc"), () => doExport("csv_br")),
    exportOption(t("sessions.csv"), t("sessions.csvDesc"), () => doExport("csv")),
    exportOption(t("sessions.json"), t("sessions.jsonDesc"), () => doExport("json")),
    exportOption(t("sessions.bundle"), t("sessions.bundleDesc"), doExportBundle),
  ];
  const exportBtns = opts.map((o) => o.b);

  const pick = async () => {
    const path = await pickRecording();
    if (!path) return null;
    try {
      return { name: path.split(/[\\/]/).pop() ?? path, session: await api.loadSession(path) };
    } catch (e) {
      toast(errorText(e), "error");
      return null;
    }
  };
  const openBtn = button(t("sessions.openCharts"), async () => {
    const r = await pick();
    if (r) viewRecordingCharts(r.name, r.session);
  }, "secondary");
  const replayBtn = button(t("sessions.replay"), async () => {
    const r = await pick();
    if (r) replay(r.name, r.session);
  }, "primary");

  // Report: made only when asked, from the last recording or a saved one.
  const showReport = (path?: string, name?: string) => generateRecordingReport(path, undefined, name);
  const lastReportBtn = button(t("sessions.reportLast"), () => busy(lastReportBtn, () => showReport()), "primary", { "data-debug-action": "open-last-report" });
  const fileReportBtn = button(t("sessions.reportFile"), async () => {
    const path = await pickRecording();
    if (!path) return;
    await busy(fileReportBtn, () => showReport(path, path.split(/[\\/]/).pop()));
  }, "secondary");

  // Black box: recordings saved by themselves around a fault.
  const autoList = h("div", { class: "auto-list" });
  const autoState = h("p", { class: "muted small" });
  const lastBtn = button(t("blackbox.saveLast"), async () => {
    await busy(lastBtn, saveLastMinutes);
    renderAutoStatus();
  }, "secondary", { title: t("blackbox.saveLastHelp") });
  const renderAutoStatus = () => {
    autoState.textContent = t(isDemo() ? "demoMode.blackbox" : state.blackbox ? "blackbox.on" : "blackbox.off");
    lastBtn.disabled = lastBtn.classList.contains("busy") || !canSaveLastMinutes();
  };
  const folderBtn = button(t("blackbox.openFolder"), async () => {
    try {
      await revealItemInDir(await api.autoRecordingsDir());
    } catch (e) {
      toast(errorText(e), "error");
    }
  }, "ghost");
  const autoItem = (r: AutoRecording) => {
    const when = new Date(r.startedAtUnixMs).toLocaleString(getLang());
    const load = async () => {
      try {
        return await api.loadSession(r.path);
      } catch (e) {
        toast(errorText(e), "error");
        return null;
      }
    };
    const pinBtn = button(t(r.pinned ? "blackbox.unpin" : "blackbox.pin"), async () => {
      await busy(pinBtn, () => api.pinAutoRecording(r.name, !r.pinned));
      void renderAuto();
    }, "ghost", { title: t("blackbox.pinHelp") });
    return h(
      "div",
      { class: "auto-item" },
      h(
        "div",
        null,
        h("strong", null, when),
        r.pinned ? h("span", { class: "badge" }, t("blackbox.pinned")) : null,
        h("div", null, eventsText(r.events)),
        h("div", { class: "muted small" }, t("blackbox.itemInfo", { duration: duration(r.durationS), size: fmtNum(r.bytes / 1_048_576, 1) })),
      ),
      h(
        "div",
        { class: "row wrap" },
        button(t("sessions.replay"), async () => {
          const s = await load();
          if (s) replay(r.name, s);
        }, "primary"),
        button(t("sessions.openCharts"), async () => {
          const s = await load();
          if (s) viewRecordingCharts(r.name, s);
        }, "secondary"),
        button(t("blackbox.report"), () => showReport(r.path, r.name).catch((e) => toast(errorText(e), "error")), "secondary"),
        pinBtn,
        button(t("blackbox.delete"), async () => {
          if (!(await ask(t("blackbox.deleteConfirm", { when }), { kind: "warning" }))) return;
          try {
            await api.deleteAutoRecording(r.name);
          } catch (e) {
            toast(errorText(e), "error");
          }
          void renderAuto();
        }, "ghost"),
      ),
    );
  };
  let autoSeq = 0;
  const renderAuto = async () => {
    renderAutoStatus();
    const seq = ++autoSeq;
    let list: AutoRecording[] = [];
    try {
      // Only the active car's clips: another car's faults never show here.
      const car = profile();
      list = (await api.listAutoRecordings()).filter((r) => belongsTo(car, r.owner, r.vin));
    } catch {
      /* no data folder: the list stays empty */
    }
    if (seq !== autoSeq) return;
    clear(autoList);
    autoList.append(...(list.length ? list.map(autoItem) : [h("p", { class: "muted" }, t("blackbox.none"))]));
  };

  const historyOffs: (() => void)[] = [];
  page.append(
    section(t("sessions.recordingTitle"), h("p", { class: "muted" }, t("sessions.recordingIntro")), recBtn, statusBox),
    section(
      t("sessions.reportTitle"),
      h("p", { class: "muted" }, t("sessions.reportIntro")),
      h(
        "div",
        { class: "options" },
        h("div", { class: "option" }, lastReportBtn, h("p", { class: "muted small" }, t("sessions.reportLastDesc"))),
        h("div", { class: "option" }, fileReportBtn, h("p", { class: "muted small" }, t("sessions.reportFileDesc"))),
      ),
    ),
    section(
      t("blackbox.title"),
      h("p", { class: "muted" }, t("blackbox.intro")),
      autoState,
      h("div", { class: "row wrap" }, lastBtn, folderBtn, h("a", { class: "btn btn-ghost", href: "#/settings" }, t("blackbox.settingsLink"))),
      autoList,
    ),
    section(t("sessions.export"), h("div", { class: "options" }, opts.map((o) => o.el))),
    section(
      t("sessions.open"),
      h(
        "div",
        { class: "options" },
        h("div", { class: "option" }, replayBtn, h("p", { class: "muted small" }, t("sessions.replayDesc"))),
        h("div", { class: "option" }, openBtn, h("p", { class: "muted small" }, t("sessions.openDesc"))),
      ),
    ),
    historySection(historyOffs),
    h("p", { class: "muted" }, t("sessions.historyMoved"), " ", h("a", { href: "#/journey" }, t("nav.journey"))),
  );

  renderStatus();
  void renderAuto();
  let disposed = false;
  const tick = setInterval(async () => {
    if (disposed || state.connection !== "connected") return;
    const connectionId = state.connectionId;
    try {
      const status = await api.recordingStatus();
      if (disposed || state.connectionId !== connectionId) return;
      state.recording = status;
      renderStatus();
    } catch {
      /* ignore */
    }
  }, 1000);
  const offs = [
    on("recording", renderStatus),
    on("connection", () => {
      renderStatus();
      renderAutoStatus();
    }),
    on("blackbox", () => void renderAuto()),
    on("profile", () => {
      renderStatus();
      void renderAuto();
    }),
  ];
  return () => {
    disposed = true;
    clearInterval(tick);
    offs.forEach((f) => f());
    historyOffs.forEach((f) => f());
  };
}

/** Opens a recording for inspection in Charts. */
export function viewRecordingCharts(name: string, session: Session, archive?: HistoryEntry) {
  if (!session.frames.length) {
    toast(t("sessions.replayEmpty"), "info");
    return;
  }
  stopPlayback();
  state.viewSession = { name, session, archive };
  location.hash = "#/charts";
}

/** Replays a recording independently of the live acquisition. */
export function replay(name: string, session: Session) {
  if (!session.frames.length) {
    toast(t("sessions.replayEmpty"), "info");
    return;
  }
  state.viewSession = null;
  startPlayback(name, session);
  location.hash = "#/dashboard";
}

/** Shows a report over the screen, with save as PDF, print and save (HTML). */
export function openReport(html: string, fileName?: string, keep?: () => Promise<void>, saved = false, previewOnly = false) {
  const frame = h("iframe", { class: "report-frame", title: t("sessions.reportTitle"), sandbox: "allow-same-origin allow-modals" });
  const close = () => {
    overlay.remove();
    document.removeEventListener("keydown", onKey);
    unlock();
  };
  const onKey = (ev: KeyboardEvent) => {
    if (ev.key === "Escape") close();
  };
  const print = () => {
    if (!canImportVehicleData()) return;
    frame.contentWindow?.focus();
    frame.contentWindow?.print();
  };
  /** Asks where to save, writes the file and, for a saved report, archives it. */
  const saveAs = async (extension: "html" | "pdf", write: (path: string) => Promise<void>) => {
    if (!canImportVehicleData()) return;
    const name = fileName && keep ? fileName : `${fileName ?? "obd2-relatorio"}-${timestampForFile()}`;
    const path = await pickExport(`${name}.${extension}`);
    if (!path || !canImportVehicleData()) return;
    try {
      await write(path);
      toast(t("common.saved", { path }), "ok");
      lastSavedPath = path;
      folderBtn.hidden = false;
      if (keep) {
        await keep();
        keepBtn.disabled = true;
        keepBtn.textContent = t("archive.saved");
      }
    } catch (e) {
      if (typeof e === "object" && e && "code" in e && e.code === "pdf_unsupported") {
        // Without WebView2 printing (not Windows), fall back to the print window.
        toast(t("sessions.reportPdfFallback"), "info");
        print();
      } else {
        toast(errorText(e), "error");
      }
    }
  };
  let lastSavedPath = "";
  // Appears once a file was saved, so the person can find it.
  const folderBtn = button(t("sessions.reportOpenFolder"), () => {
    revealItemInDir(lastSavedPath).catch((e) => toast(errorText(e), "error"));
  }, "secondary");
  folderBtn.hidden = true;
  const saveHtml = () => saveAs("html", (path) => api.saveText(path, html));
  const pdfBtn = button(t("sessions.reportPdf"), () => busy(pdfBtn, () => saveAs("pdf", (path) => api.saveReportPdf(path, html, getLang() === "en-US"))), "primary", {
    title: t("sessions.reportPdfDesc"),
    "data-debug-action": "save-report-pdf",
  });
  const keepBtn = button(t("archive.save"), async () => {
    if (!canImportVehicleData()) return;
    if (keep && await busy(keepBtn, async () => { await keep(); return true; })) {
      keepBtn.disabled = true;
      keepBtn.textContent = t("archive.saved");
    }
  }, "secondary");
  const overlay = h(
    "div",
    { class: "report-overlay", role: "dialog", "aria-modal": "true", "aria-label": t("sessions.reportTitle") },
    h(
      "div",
      { class: "report-bar" },
      previewOnly ? null : pdfBtn,
      previewOnly ? null : button(t("sessions.reportPrint"), print, "secondary", { title: t("sessions.reportPrintDesc"), "data-debug-action": "print-report" }),
      previewOnly ? null : button(t("sessions.reportHtml"), saveHtml, "secondary", { "data-debug-action": "save-report-html" }),
      folderBtn,
      keep && !saved && !previewOnly ? keepBtn : null,
      button(t("common.close"), close, "ghost"),
    ),
    frame,
  );
  const unlock = lockBackground();
  document.body.append(overlay);
  document.addEventListener("keydown", onKey);
  frame.addEventListener("load", () => frame.contentDocument?.addEventListener("keydown", onKey));
  frame.srcdoc = html;
  if (previewOnly) frame.focus();
  else pdfBtn.focus();
}
