// Recording, unified history, and opening external JSON recordings.
import { exportPolicy, privacyRevision } from "../privacy";
import { pickExport, pickRecording } from "../file-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, type Session } from "../api";
import { getLang, t } from "../i18n";
import { emit, isDemo, notSaving, on, state } from "../store";
import { busy, button, clear, errorText, h, openModal, section, timestampForFile, toast } from "../ui";
import { trackPlayback } from "../history-lifetime";
import { startPlayback, stopPlayback } from "../playback";
import { savingDiagnostics } from "../recording-diagnostics";
import { historyDuration, openExternalRecordingReport, type HistoryEntry } from "../history";
import { exampleButton } from "./example";
import { toggleRecording } from "./dashboard";
import { historySection } from "./history";
import { canExportHistoryItem, canImportVehicleData, historyExportBlockReason, historyMutateBlockReason } from "../recording-owner";

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("sessions.title")));

  const statusBox = h("div");
  const recBtn = button("", async () => {
    // Starting also turns reading on, or the recording would stay empty.
    await busy(recBtn, async () => (await toggleRecording(), true));
    renderStatus();
  }, "primary", { "data-rec": "" });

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
  const openBtn: HTMLButtonElement = button(t("sessions.openCharts"), () => busy(openBtn, async () => {
    const r = await pick();
    if (r) viewRecordingCharts(r.name, r.session);
  }), "secondary");
  const replayBtn: HTMLButtonElement = button(t("sessions.replay"), () => busy(replayBtn, async () => {
    const r = await pick();
    if (r) replay(r.name, r.session);
  }), "primary");
  const fileReportBtn = button(t("sessions.reportFile"), () => busy(fileReportBtn, async () => {
    const path = await pickRecording();
    if (!path) return;
    await openExternalRecordingReport(path, path.split(/[\\/]/).pop());
  }), "secondary");

  const renderStatus = () => {
    clear(statusBox);
    const r = state.recording;
    recBtn.textContent = r.recording ? t("sessions.stop") : t("sessions.start");
    recBtn.className = `btn ${r.recording ? "btn-danger" : "btn-primary"}`;
    recBtn.disabled = !r.recording && (state.connection !== "connected" || notSaving());
    fileReportBtn.disabled = isDemo();
    if (r.recording) statusBox.append(h("p", { class: "rec-text" }, t("sessions.recording", { duration: historyDuration(r.startedAtUnixMs ? Math.max(0, Date.now() - r.startedAtUnixMs) : 0) })));
    if (r.recording && r.full) statusBox.append(h("div", { class: "alert alert-warning" }, t("sessions.full")));
    if (r.recording && !state.polling) statusBox.append(h("p", { class: "muted small" }, t("sessions.needLive")));
    if (savingDiagnostics()) statusBox.append(h("p", { class: "muted small" }, t("sessions.savingDiagnostics")));
    if (!r.recording) {
      if (isDemo()) {
        statusBox.append(h("p", { class: "muted small" }, t("demoMode.note")));
      } else if (state.connection === "connected" && notSaving()) {
        statusBox.append(h("p", { class: "muted small" }, t(state.carSave === "off" ? "carSave.unsaved" : "carSave.pending")));
      }
    }
  };

  const historyOffs: (() => void)[] = [];
  page.append(
    section(t("sessions.recordingTitle"), h("p", null, t("sessions.when")), h("p", { class: "muted" }, t("sessions.recordingIntro")), recBtn, statusBox),
    historySection(historyOffs),
    section(
      t("sessions.open"),
      h(
        "div",
        { class: "options" },
        h("div", { class: "option" }, replayBtn, h("p", { class: "muted small" }, t("sessions.replayDesc"))),
        h("div", { class: "option" }, openBtn, h("p", { class: "muted small" }, t("sessions.openDesc"))),
        h("div", { class: "option" }, fileReportBtn, h("p", { class: "muted small" }, t("sessions.reportFileDesc"))),
        h("div", { class: "option" }, exampleButton(), h("p", { class: "muted small" }, t("example.desc"))),
      ),
    ),
    h("p", { class: "muted" }, t("sessions.historyMoved"), " ", h("a", { href: "#/journey" }, t("nav.journey"))),
  );

  renderStatus();
  let disposed = false;
  const tick = setInterval(async () => {
    if (disposed || state.connection !== "connected") return;
    const connectionId = state.connectionId;
    try {
      const status = await api.recordingStatus();
      if (disposed || state.connectionId !== connectionId) return;
      const prev = state.recording;
      const changed = prev.recording !== status.recording || prev.frames !== status.frames
        || prev.marks !== status.marks || prev.full !== status.full
        || prev.activeId !== status.activeId || prev.lastId !== status.lastId;
      state.recording = status;
      if (changed) emit("recording");
      else renderStatus();
    } catch {
      /* ignore */
    }
  }, 1000);
  const offs = [
    on("recording", renderStatus),
    on("connection", renderStatus),
    on("car-save", renderStatus),
    on("profile", renderStatus),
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
export function replay(name: string, session: Session, archive?: HistoryEntry) {
  if (!session.frames.length) {
    toast(t("sessions.replayEmpty"), "info");
    return;
  }
  state.viewSession = null;
  if (archive) trackPlayback(session, archive.id);
  startPlayback(name, session);
  location.hash = "#/dashboard";
}

/** Shows a report over the screen, with save as PDF, print and save (HTML);
 * `extra` adds a button of the caller (for a recording: ask an AI). */
export function openReport(html: string, fileName?: string, keep?: () => Promise<void>, saved = false, previewOnly = false, extra?: () => HTMLElement, allowed?: () => boolean) {
  if (allowed && !allowed()) return;
  const policy = exportPolicy();
  const revision = privacyRevision();
  const canExport = () => revision === privacyRevision() && canExportHistoryItem()
    && (!allowed || allowed()) && (!!keep || canImportVehicleData());
  const exportBlockReason = () => (keep ? historyExportBlockReason() : historyMutateBlockReason()) ?? t("carSave.importBlocked");
  const readOnly = previewOnly || !canExport();
  const frame = h("iframe", { class: "report-frame", title: t("sessions.reportTitle"), sandbox: "allow-same-origin allow-modals" });
  const close = () => modal.close();
  const onKey = (ev: KeyboardEvent) => {
    if (ev.key === "Escape") close();
  };
  const print = () => {
    if (!canExport()) {
      toast(exportBlockReason(), "info");
      return;
    }
    frame.contentWindow?.focus();
    frame.contentWindow?.print();
  };
  /** Asks where to save, writes the file and, for a saved report, archives it. */
  const saveAs = async (extension: "html" | "pdf", write: (path: string) => Promise<void>) => {
    if (!canExport()) {
      toast(exportBlockReason(), "info");
      return;
    }
    const name = fileName && keep ? fileName : `${fileName ?? "obd2-relatorio"}-${timestampForFile()}`;
    const path = await pickExport(`${name}.${extension}`);
    if (!path) return;
    if (!canExport()) {
      toast(exportBlockReason(), "info");
      return;
    }
    try {
      await write(path);
      if (!canExport()) return;
      toast(t("common.saved", { path }), "ok");
      lastSavedPath = path;
      folderBtn.hidden = false;
      if (keep && canImportVehicleData() && !historyMutateBlockReason()) {
        try {
          await keep();
          keepBtn.disabled = true;
          keepBtn.textContent = t("archive.saved");
        } catch (error) {
          toast(errorText(error), "error");
        }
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
  const saveHtml = () => saveAs("html", (path) => api.saveText(path, html, policy));
  const htmlBtn: HTMLButtonElement = button(t("sessions.reportHtml"), () => busy(htmlBtn, saveHtml), "secondary", { "data-debug-action": "save-report-html" });
  const pdfBtn = button(t("sessions.reportPdf"), () => busy(pdfBtn, () => saveAs("pdf", (path) => api.saveReportPdf(path, html, getLang() === "en-US", policy))), "primary", {
    title: t("sessions.reportPdfDesc"),
    "data-debug-action": "save-report-pdf",
  });
  const keepBtn = button(t("archive.save"), async () => {
    const blocked = historyMutateBlockReason();
    if (blocked) {
      toast(blocked, "info");
      return;
    }
    if (keep && await busy(keepBtn, async () => { await keep(); return true; })) {
      keepBtn.disabled = true;
      keepBtn.textContent = t("archive.saved");
    }
  }, "secondary");
  const guard = () => { if (allowed && !allowed()) close(); };
  const offs = allowed ? [on("history", guard), on("profile", guard), on("car-save", guard)] : [];
  const modal = openModal([
    h(
      "div",
      { class: "report-bar" },
      readOnly ? null : pdfBtn,
      readOnly ? null : button(t("sessions.reportPrint"), print, "secondary", { title: t("sessions.reportPrintDesc"), "data-debug-action": "print-report" }),
      readOnly ? null : htmlBtn,
      readOnly || !extra ? null : extra(),
      folderBtn,
      keep && !saved && !readOnly && canImportVehicleData() ? keepBtn : null,
      button(t("common.close"), close, "ghost"),
    ),
    frame,
  ], { label: t("sessions.reportTitle"), className: "report-overlay", onClose: () => offs.forEach(off => off()) });
  // Esc pressed inside the report itself also closes it.
  frame.addEventListener("load", () => frame.contentDocument?.addEventListener("keydown", onKey));
  frame.srcdoc = html;
  if (readOnly) frame.focus();
  else pdfBtn.focus();
}
