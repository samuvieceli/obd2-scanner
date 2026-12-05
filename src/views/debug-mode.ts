// Settings → "Modo depuração": a diary of what the program does, to send
// to an AI (or a developer) when something fails.
//
// Off by default. Turning it on shows a warning, then every start of the
// program writes a session (adapter traffic, connection, errors, screens,
// settings, versions) until it is turned off or 7 days pass. The sessions
// leave the computer only when the user exports a .zip (or, when allowed,
// through the AI access). The privacy switch is the one of Settings → AI.
import { ask } from "@tauri-apps/plugin-dialog";
import { pickExport } from "../file-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, type DebugSession, type DebugStatus } from "../api";
import { debugOn, flushDebugEvents, onDebugChange, pauseDebugEvents, resumeDebugEvents, setDebugOn } from "../debuglog";
import { currentHistoryVehicle, historyFileName } from "../history";
import { offerAnalysis } from "../analysis-export";
import { emit, state } from "../store";
import { canImportVehicleData } from "../recording-owner";
import { fmtNum, getLang, t } from "../i18n";
import { busy, button, clear, errorText, h, infoTip, section, timestampForFile, toast } from "../ui";

const when = (ms: number) => new Date(ms).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });
const megabytes = (bytes: number) => fmtNum(bytes / (1024 * 1024), bytes < 10 * 1024 * 1024 ? 1 : 0);

async function saveZip(ids: string[]) {
  if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
  const item = ids.length === 1
    ? (await api.historyList().catch(() => [])).find((entry) => entry.id === `debug:${ids[0]}`)
    : undefined;
  const path = await pickExport(`${item ? historyFileName(item) : `depuracao-obd2-${timestampForFile()}`}.zip`);
  if (!path || !canImportVehicleData()) return;
  await flushDebugEvents();
  const bytes = await api.debugExport(ids, path);
  emit("history");
  toast(t("debug.exported", { size: megabytes(bytes) }), "ok");
}

async function changeDebugMode(on: boolean) {
  if (on && !canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
  if (on) {
    const ok = await ask(t("debug.warning"), {
      title: t("debug.title"),
      kind: "warning",
      okLabel: t("debug.warningAccept"),
      cancelLabel: t("common.cancel"),
    });
    if (!ok) return;
    const started = await api.debugSet(true, currentHistoryVehicle());
    setDebugOn(started.enabled, started.writer.session);
    return;
  }

  const current = (await api.debugStatus()).writer.session;
  const recording = state.recording.activeId;
  try {
    await pauseDebugEvents();
    const stopped = await api.debugSet(false);
    setDebugOn(false);
    emit("history");
    if (stopped.historyError) toast(errorText(stopped.historyError), "error");
  } catch (error) {
    resumeDebugEvents();
    throw error;
  }
  if (current) await offerAnalysis("debug", current, recording ?? undefined);
  if (current && await ask(t("debug.saveStopped"), {
    title: t("debug.title"),
    okLabel: t("debug.saveZip"),
    cancelLabel: t("debug.notNow"),
  })) {
    await saveZip([current]);
  }
}

let operation: Promise<void> | undefined;
let opSeq = 0;

/** Shared action for the top bar and Settings. */
export function toggleDebugMode(on = !debugOn()): Promise<void> {
  if (operation) return operation;
  const seq = ++opSeq;
  operation = changeDebugMode(on)
    .catch((error) => {
      if (seq === opSeq) toast(errorText(error), "error");
    })
    .finally(() => {
      if (seq === opSeq) operation = undefined;
    });
  return operation;
}

export function debugSection(offs: (() => void)[]): HTMLElement {
  const body = h("div", { class: "debug-mode" });
  let st: DebugStatus | null = null;
  /** Sessions chosen for the export (the newest by default). */
  let chosen = new Set<string>();

  let applySeq = 0;
  let toggleSeq = 0;

  const apply = async (p: Promise<DebugStatus>) => {
    const seq = ++applySeq;
    try {
      const next = await p;
      if (seq !== applySeq || !body.isConnected) return;
      st = next;
      if (st.autoTurnedOff) toast(t("debug.autoTurnedOff"), "info");
      if (st.historyError) toast(errorText(st.historyError), "error");
      emit("history");
      chosen = new Set([...chosen].filter((id) => st!.sessions.some((s) => s.id === id)));
      if (!chosen.size && st.sessions.length) chosen.add(st.sessions[0].id);
    } catch (e) {
      if (seq !== applySeq || !body.isConnected) return;
      toast(errorText(e), "error");
    }
    render();
  };

  async function toggle(on: boolean) {
    const seq = ++toggleSeq;
    await toggleDebugMode(on);
    if (seq !== toggleSeq || !body.isConnected) return;
    await apply(api.debugStatus());
  }

  async function exportZip(btn: HTMLButtonElement) {
    if (!st || !chosen.size) return;
    await busy(btn, () => saveZip([...chosen]));
  }

  function sessionRow(s: DebugSession, current: boolean): HTMLElement {
    return h(
      "li",
      { class: "row" },
      h(
        "label",
        { class: "check grow" },
        h("input", {
          type: "checkbox",
          checked: chosen.has(s.id),
          onchange: (e: Event) => {
            if ((e.target as HTMLInputElement).checked) chosen.add(s.id);
            else chosen.delete(s.id);
            render();
          },
        }),
        h(
          "span",
          null,
          s.started_at_unix_ms ? when(s.started_at_unix_ms) : s.id,
          " · ",
          t("debug.size", { size: megabytes(s.bytes) }),
          s.app_version ? ` · v${s.app_version}` : "",
          current ? h("strong", null, ` · ${t("debug.current")}`) : "",
        ),
      ),
      current
        ? ""
        : button(t("debug.delete"), async (e) => {
            const btn = e.currentTarget as HTMLButtonElement;
            const ok = await ask(t("debug.deleteSessionConfirm"), {
              title: t("debug.title"), kind: "warning",
              okLabel: t("debug.delete"), cancelLabel: t("common.cancel"),
            });
            if (!ok) return;
            btn.disabled = true;
            await apply(api.debugDelete(s.id));
          }, "ghost"),
    );
  }

  function render() {
    clear(body);
    if (!st) {
      body.append(h("p", { class: "muted small" }, t("debug.loading")));
      return;
    }
    const s = st;
    const toggleCheck = h("input", {
      type: "checkbox",
      checked: s.enabled,
      disabled: !!operation,
      onchange: (e: Event) => {
        toggleCheck.disabled = true;
        void toggle((e.target as HTMLInputElement).checked);
      },
    });
    body.append(
      h(
        "label",
        { class: "check" },
        toggleCheck,
        h("strong", null, t("debug.enable")),
        infoTip(t("debug.enableHelp")),
      ),
    );
    if (s.enabled) {
      body.append(
        h("p", { class: "small" }, t("debug.onSince", { since: when(s.sinceUnixMs), until: when(s.autoOffUnixMs) })),
      );
    }
    if (s.writer.failed) body.append(h("p", { class: "warn-text" }, t("debug.failed")));
    body.append(
      h("p", { class: "muted small" }, s.privacy === "full" ? t("debug.privacyFull") : t("debug.privacyPrivate")),
    );

    // The AI access reads the sessions too, when the owner allows it.
    if (s.aiEnabled) {
      body.append(
        h(
          "label",
          { class: "check" },
          h("input", {
            type: "checkbox",
            checked: s.aiDebugSessions,
            onchange: (e: Event) => {
              const on = (e.target as HTMLInputElement).checked;
              void api
                .aiSetDebugSessions(on)
                .catch((err) => toast(errorText(err), "error"))
                .then(() => apply(api.debugStatus()));
            },
          }),
          h("span", null, t("debug.shareAi")),
          infoTip(t("debug.shareAiHelp")),
        ),
      );
    } else {
      body.append(h("p", { class: "muted small" }, t("debug.shareAiOff")));
    }

    const exportBtn = button(t("debug.export"), () => void exportZip(exportBtn), "primary");
    exportBtn.disabled = !chosen.size;
    const sep = s.folder.includes("\\") ? "\\" : "/";
    const folderTarget = s.sessions.length ? `${s.folder.replace(/[\\/]+$/, "")}${sep}${s.sessions[0].id}` : s.folder;
    const folderBtn = button(t("debug.openFolder"), () =>
      void revealItemInDir(folderTarget).catch((e) => toast(errorText(e), "error")),
    );
    const deleteAll = button(t("debug.deleteAll"), async () => {
      const ok = await ask(t("debug.deleteAllConfirm"), {
        title: t("debug.title"),
        kind: "warning",
        okLabel: t("debug.deleteAll"),
        cancelLabel: t("common.cancel"),
      });
      if (ok) await apply(api.debugDelete());
    }, "danger");

    body.append(
      h("h3", null, t("debug.sessionsTitle")),
      h("p", { class: "muted small" }, t("debug.sessionsHelp", { total: megabytes(s.totalBytes) })),
    );
    if (s.sessions.length) {
      body.append(
        h("ul", { class: "plain-list" }, s.sessions.map((x) => sessionRow(x, x.id === s.writer.session))),
        h("div", { class: "row" }, exportBtn, folderBtn, deleteAll),
      );
    } else {
      body.append(h("p", { class: "muted small" }, t("debug.noSessions")));
    }
    body.append(h("p", { class: "muted small" }, t("debug.limits")));
  }

  render();
  offs.push(onDebugChange(() => { void apply(api.debugStatus()); }));
  void apply(api.debugStatus());
  return section(t("debug.title"), h("p", { class: "muted small" }, t("debug.intro")), body);
}
