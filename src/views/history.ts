import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api } from "../api";
import { pickExport } from "../file-dialog";
import {
  currentHistoryVehicle, historyDate, historyDuration, historyFileName,
  historyVehicleKey, historyVehicleName, keepHistoryItem, openHistoryReport,
  unpinHistoryItem, type HistoryEntry, type HistoryKind,
} from "../history";
import { t } from "../i18n";
import { STANDARD_PROFILE, profile } from "../prefs";
import { emit, on, state } from "../store";
import { busy, button, clear, confirmSheet, errorText, h, section, toast } from "../ui";
import { normalizeVin } from "../vin";
import { replay, viewRecordingCharts } from "./sessions";
import { analysisSizes, askAi, copyAnalysisText, displayedSize, saveAnalysisFile } from "../analysis-export";
import { canImportVehicleData } from "../recording-owner";

const kinds: HistoryKind[] = ["session", "debug"];

export function historySection(offs: (() => void)[]) {
  const details = h("div", { class: "auto-list" });
  const quotaBanner = h("div", { class: "alert", hidden: true });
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

  const run = (label: string, task: () => Promise<unknown>, extra?: Record<string, unknown>) => {
    const btn = button(label, () => busy(btn, task), "secondary", extra);
    return btn;
  };

  const rowActions = (item: HistoryEntry) => {
    const canMutate = canImportVehicleData();
    const blockedAttrs = canMutate ? undefined : { disabled: true, title: t("carSave.importBlocked") };
    const name = historyFileName(item);
    const exportFile = (format: "csv" | "csv_br" | "json" | "md") => async () => {
      const path = await pickExport(`${name}.${format === "csv_br" ? "csv" : format}`);
      if (!path) return;
      await api.historyExport(item.id, format, path);
      emit("history");
      toast(t("common.saved", { path }), "ok");
    };

    const actions: HTMLElement[] = item.kind === "debug"
      ? [run(t("debug.export"), exportFile("md"))]
      : [
          run(t("archive.openReport"), async () => openHistoryReport(await api.historyReadReport(item.id), item, undefined, !canImportVehicleData())),
          run(t("sessions.openCharts"), async () => viewRecordingCharts(name, await api.historyLoadRecording(item.id), item)),
          run(t("sessions.replay"), async () => replay(name, await api.historyLoadRecording(item.id))),
          run(t("sessions.csvBr"), exportFile("csv_br")),
          run(t("sessions.csv"), exportFile("csv")),
          run(t("sessions.json"), exportFile("json")),
          run(t("analysis.askAi"), () => askAi(item)),
          run(t("analysis.copyDirect"), () => copyAnalysisText(item)),
          run(t("analysis.saveDirect"), () => saveAnalysisFile(item)),
        ];
    if (item.derivedFailure) {
      actions.unshift(run(t("archive.retryProcessing"), async () => {
        if (!canImportVehicleData()) {
          toast(t("carSave.importBlocked"), "info");
          return;
        }
        await api.historyRetryProcessing(item.id);
        emit("history");
      }, blockedAttrs));
    }

    return h(
        "div",
        { class: "row wrap" },
        ...actions,
        run(t("archive.openFolder"), async () => {
          try {
            await revealItemInDir(await api.historyRevealPath(item.id));
          } catch (e) {
            toast(errorText(e), "error");
          }
        }),
        item.saved
          ? run(t("archive.unsave"), async () => {
              if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
              await unpinHistoryItem(item.id);
            }, blockedAttrs)
          : run(t("archive.save"), async () => {
              if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
              await keepHistoryItem(item.id);
            }, blockedAttrs),
        run(t("archive.delete"), async () => {
          if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
          if (!await confirmSheet(t("archive.deleteQuestion"), { kind: "warning" })) return;
          if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
          await api.historyDelete(item.id);
          emit("history");
        }, blockedAttrs),
    );
  };

  const row = (item: HistoryEntry, compact: boolean) => {
    const { timeZone } = item.vehicle;
    let controls: HTMLElement;
    if (compact) {
      const menu = h("details", null, h("summary", null, t("archive.actions")));
      menu.addEventListener("toggle", () => {
        if (menu.open && menu.childElementCount === 1) menu.append(rowActions(item));
      });
      controls = menu;
    } else {
      controls = rowActions(item);
    }
    const summary = item.eventSummary;
    const eventBadges = summary
      ? [
          summary.dtcCount ? t("archive.eventCounts.dtc", { n: summary.dtcCount }) : "",
          summary.alertCount ? t("archive.eventCounts.alert", { n: summary.alertCount }) : "",
          summary.markCount ? t("archive.eventCounts.mark", { n: summary.markCount }) : "",
          summary.findingCount ? t("archive.eventCounts.finding", { n: summary.findingCount }) : "",
        ].filter(Boolean).join(" · ")
      : "";
    const metaInfo = [
      item.sessionBytes ? displayedSize(item.sessionBytes) : "",
      item.derivedReady ? analysisSizes(item) : "",
      eventBadges,
    ].filter(Boolean).join(" · ");

    return h(
      "div",
      { class: "auto-item" },
      h(
        "div",
        null,
        h("strong", null, t(`archive.${item.kind}`), " · ", historyVehicleName(item.vehicle)),
        item.saved ? h("span", { class: "badge" }, t("archive.saved")) : null,
        item.kind === "session" && !item.derivedReady
          ? h("span", { class: "badge" }, t(item.derivedFailure ? `archive.processingFailure.${item.derivedFailure}` : "archive.processing"))
          : null,
        h("div", { class: "muted small" }, t("archive.timeRange", {
          start: historyDate(item.startedAtUnixMs, timeZone),
          end: historyDate(item.endedAtUnixMs, timeZone),
          duration: historyDuration(item.durationMs),
        })),
        metaInfo ? h("div", { class: "muted small" }, metaInfo) : null,
      ),
      controls,
    );
  };

  const renderItems = () => {
    clear(details);
    const items = entries.filter((item) => historyVehicleKey(item.vehicle) === select.value);
    for (const kind of kinds) {
      const matching = items.filter((item) => item.kind === kind);
      if (!matching.length) continue;
      details.append(h("h3", null, t(`archive.${kind}List`)), ...matching.map((item) => row(item, items.length > 30)));
    }
    if (!items.length) details.append(h("p", { class: "muted" }, t("archive.none")));
  };

  const refresh = async () => {
    const id = ++refreshId;
    try {
      const { items, quota } = await api.historyOverview().catch(async () => ({
        items: await api.historyList(), quota: null,
      }));
      if (refreshId !== id) return;
      entries = items;
      if (quota && quota.quotaBytes > 0) {
        const pinnedRatio = quota.pinnedBytes / quota.quotaBytes;
        const totalRatio = quota.totalBytes / quota.quotaBytes;
        if (pinnedRatio >= 0.8 || totalRatio >= 0.9) {
          const critical = pinnedRatio >= 1 || totalRatio >= 1;
          const ratio = Math.max(pinnedRatio, totalRatio);
          quotaBanner.className = `alert ${critical ? "alert-danger" : "alert-warning"}`;
          quotaBanner.textContent = t(critical ? "archive.quotaFull" : "archive.quotaWarning", {
            pct: Math.round(ratio * 100),
            used: displayedSize(Math.max(quota.pinnedBytes, quota.totalBytes)),
          });
          quotaBanner.hidden = false;
        } else {
          quotaBanner.hidden = true;
        }
      } else {
        quotaBanner.hidden = true;
      }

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
      quotaBanner.hidden = true;
      clear(details);
      details.append(h("p", { class: "muted" }, errorText(error)));
    }
  };
  offs.push(
    on("history", () => void refresh()), on("profile", () => void refresh()), on("connection", () => void refresh()), on("car-save", () => void refresh()),
    () => { refreshId++; },
  );
  choose.hidden = true;
  void refresh();
  return section(t("archive.title"), h("p", { class: "muted" }, t("archive.intro")), quotaBanner, choose, details);
}
