import { ask } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api } from "../api";
import { pickExport } from "../file-dialog";
import {
  currentHistoryVehicle, exportHistoryRecordingBundle, generateRecordingReport, historyDate, historyDuration, historyFileName,
  historyVehicleKey, historyVehicleName, keepHistoryItem, openHistoryReport,
  type HistoryEntry, type HistoryKind,
} from "../history";
import { t } from "../i18n";
import { STANDARD_PROFILE, profile } from "../prefs";
import { emit, isDemo, on, state } from "../store";
import { busy, button, clear, errorText, h, section, toast } from "../ui";
import { normalizeVin } from "../vin";
import { replay, viewRecordingCharts } from "./sessions";
import { analysisSizes, copyAnalysis, promptSavedAnalysis } from "../analysis-export";

const kinds: HistoryKind[] = ["recording", "report", "debug", "analysis"];

export function historySection(offs: (() => void)[]) {
  const details = h("div", { class: "auto-list" });
  const select = h("select", {
    onchange: () => {
      selected = select.value;
      renderItems();
    },
  });
  const choose = h("label", { class: "field" }, h("span", null, t("archive.vehicle")), select);
  let entries: HistoryEntry[] = [];
  let selected: string | null = null;
  let previousActive: string | null = null;
  let refreshId = 0;

  const run = (label: string, task: () => Promise<unknown>) => {
    const btn = button(label, () => busy(btn, task), "secondary");
    return btn;
  };

  const row = (item: HistoryEntry) => {
    const name = historyFileName(item);
    const { timeZone } = item.vehicle;
    const exportFile = (format: "csv" | "csv_br" | "json" | "zip") => async () => {
      const path = await pickExport(`${name}.${format === "csv_br" ? "csv" : format}`);
      if (!path) return;
      await api.historyExport(item.id, format, path);
      emit("history");
      toast(t("common.saved", { path }), "ok");
    };
    const bundleBtn = button(t("sessions.bundle"), () => busy(bundleBtn, () => exportHistoryRecordingBundle(item)), "secondary", {
      disabled: isDemo() || item.vehicle.demo,
    });
    const actions = item.kind === "analysis"
      ? [run(t("analysis.copyCompact"), () => copyAnalysis(item, false)), run(t("analysis.copyComplete"), () => copyAnalysis(item, true))]
      : item.kind === "debug"
      ? [run(t("archive.exportZip"), exportFile("zip"))]
      : item.kind === "report"
        ? [run(t("archive.openReport"), async () => openHistoryReport(await api.historyReadReport(item.id), item))]
        : [
            run(t("sessions.replay"), async () => replay(name, await api.historyLoadRecording(item.id))),
            run(t("sessions.openCharts"), async () => viewRecordingCharts(name, await api.historyLoadRecording(item.id), item)),
            run(t("archive.makeReport"), () => generateRecordingReport(undefined, item.id.slice("recording:".length))),
            run(t("sessions.json"), exportFile("json")),
            run(t("sessions.csvBr"), exportFile("csv_br")),
            run(t("sessions.csv"), exportFile("csv")),
            bundleBtn,
          ];
    return h(
      "div", { class: "auto-item" },
      h("div", null,
        h("strong", null, t(`archive.${item.kind}`), " · ", historyVehicleName(item.vehicle)),
        item.saved ? h("span", { class: "badge" }, t("archive.saved")) : null,
        h("div", { class: "muted small" }, t("archive.timeRange", {
          start: historyDate(item.startedAtUnixMs, timeZone),
          end: historyDate(item.endedAtUnixMs, timeZone),
          duration: historyDuration(item.durationMs),
        })),
        item.kind === "analysis" ? h("div", { class: "muted small" }, analysisSizes(item)) : null,
      ),
      h("div", { class: "row wrap" }, ...actions,
        item.kind === "recording" || item.kind === "debug" ? run(t("analysis.generate"), () => promptSavedAnalysis(item)) : null,
        run(t("archive.openFolder"), async () => {
          try {
            await revealItemInDir(await api.historyRevealPath(item.id));
          } catch (e) {
            toast(errorText(e), "error");
          }
        }),
        item.saved ? null : run(t("archive.save"), () => keepHistoryItem(item.id)),
        run(t("archive.delete"), async () => {
          if (!await ask(t("archive.deleteQuestion"), { kind: "warning" })) return;
          await api.historyDelete(item.id);
          emit("history");
        }),
      ),
    );
  };

  const renderItems = () => {
    clear(details);
    const items = entries.filter((item) => historyVehicleKey(item.vehicle) === select.value);
    for (const kind of kinds) {
      const matching = items.filter((item) => item.kind === kind);
      if (!matching.length) continue;
      details.append(h("h3", null, t(`archive.${kind}List`)), ...matching.map(row));
    }
    if (!items.length) details.append(h("p", { class: "muted" }, t("archive.none")));
  };

  const refresh = async () => {
    const id = ++refreshId;
    try {
      const items = await api.historyList();
      if (refreshId !== id) return;
      entries = items;
      const vehicles = new Map<string, HistoryEntry["vehicle"]>();
      for (const item of entries) {
        const key = historyVehicleKey(item.vehicle);
        if (!vehicles.has(key)) vehicles.set(key, item.vehicle);
      }
      const current = currentHistoryVehicle();
      const activeProfile = profile();
      if (state.connection !== "connected" && activeProfile.id !== STANDARD_PROFILE) {
        current.vin = normalizeVin(activeProfile.vin);
      }
      const active = historyVehicleKey(current);
      if (!vehicles.has(active)) vehicles.set(active, current);
      if (previousActive !== active) selected = null;
      previousActive = active;
      clear(select);
      for (const [key, vehicle] of vehicles) {
        const suffix = vehicle.vin ? ` · ${vehicle.vin}` : "";
        select.append(h("option", { value: key }, historyVehicleName(vehicle) + suffix));
      }
      select.value = selected && vehicles.has(selected) ? selected : active;
      choose.hidden = false;
      renderItems();
    } catch (error) {
      if (refreshId !== id) return;
      choose.hidden = true;
      clear(details);
      details.append(h("p", { class: "muted" }, errorText(error)));
    }
  };
  offs.push(
    on("history", () => void refresh()), on("profile", () => void refresh()), on("connection", () => void refresh()),
    () => { refreshId++; },
  );
  choose.hidden = true;
  void refresh();
  return section(t("archive.title"), h("p", { class: "muted" }, t("archive.intro")), choose, details);
}
