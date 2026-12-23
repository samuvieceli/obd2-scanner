import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { privacyRevision } from "../privacy";
import { historyReadGuard, historyRemoved } from "../history-lifetime";
import { api } from "../api";
import { pickExport } from "../file-dialog";
import {
  currentHistoryVehicle, historyDate, historyDuration, historyFileName,
  historyVehicleKey, historyVehicleName, keepHistoryItem, openHistoryReport,
  unpinHistoryItem, type HistoryEntry, type HistoryKind,
} from "../history";
import { t } from "../i18n";
import { STANDARD_PROFILE, profile } from "../prefs";
import { emit, isDemo, on, state } from "../store";
import { busy, button, clear, confirmSheet, errorText, h, section, toast } from "../ui";
import { normalizeVin } from "../vin";
import { replay, viewRecordingCharts } from "./sessions";
import { analysisSizes, askAi, copyAnalysisText, displayedSize, saveAnalysisFile } from "../analysis-export";
import { historyExportBlockReason, historyMutateBlockReason } from "../recording-owner";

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
    const current = historyReadGuard(item.id);
    const readBlockedReason = () => (isDemo() || item.vehicle.demo ? t("demoMode.note") : null);
    const readReason = readBlockedReason();
    const exportReason = historyExportBlockReason(item.vehicle.demo);
    const mutateReason = historyMutateBlockReason(item.vehicle.demo);
    const attrsFor = (reason: string | null) => (reason ? { disabled: true, title: reason } : undefined);
    const readAttrs = attrsFor(readReason);
    const exportAttrs = attrsFor(exportReason);
    const mutateAttrs = attrsFor(mutateReason);
    const name = historyFileName(item);
    const exportFile = (format: "csv" | "csv_br" | "json" | "md") => async () => {
      const blocked = historyExportBlockReason(item.vehicle.demo);
      if (blocked) {
        toast(blocked, "info");
        return;
      }
      const revision = privacyRevision();
      const path = await pickExport(`${historyFileName(item)}.${format === "csv_br" ? "csv" : format}`);
      if (!path || !current() || revision !== privacyRevision()) return;
      const blockedAfter = historyExportBlockReason(item.vehicle.demo);
      if (blockedAfter) {
        toast(blockedAfter, "info");
        return;
      }
      await api.historyExport(item.id, format, path);
      emit("history");
      toast(t("common.saved", { path }), "ok");
    };

    // The usual ones stay in sight; the others wait in the Actions menu.
    const main: HTMLElement[] = item.kind === "debug"
      ? [run(t("debug.export"), exportFile("md"), exportAttrs)]
      : [
          run(t("archive.openReport"), async () => {
            const blocked = readBlockedReason();
            if (blocked) return toast(blocked, "info");
            const report = await api.historyReadReport(item.id);
            if (!current()) return;
            const blockedAfter = readBlockedReason();
            if (blockedAfter) return toast(blockedAfter, "info");
            await openHistoryReport(report, item, undefined, Boolean(historyExportBlockReason(item.vehicle.demo)));
          }, readAttrs),
          run(t("sessions.openCharts"), async () => {
            const blocked = readBlockedReason();
            if (blocked) return toast(blocked, "info");
            const loaded = await api.historyLoadRecording(item.id);
            if (!current()) return;
            const blockedAfter = readBlockedReason();
            if (blockedAfter) return toast(blockedAfter, "info");
            await viewRecordingCharts(name, loaded, item);
          }, readAttrs),
        ];
    const more = (): HTMLElement[] => [
      ...(item.kind === "debug" ? [] : [
          run(t("sessions.replay"), async () => {
            const blocked = readBlockedReason();
            if (blocked) return toast(blocked, "info");
            const loaded = await api.historyLoadRecording(item.id);
            if (!current()) return;
            const blockedAfter = readBlockedReason();
            if (blockedAfter) return toast(blockedAfter, "info");
            replay(name, loaded, item);
          }, readAttrs),
          run(t("sessions.csvBr"), exportFile("csv_br"), exportAttrs),
          run(t("sessions.csv"), exportFile("csv"), exportAttrs),
          run(t("sessions.json"), exportFile("json"), exportAttrs),
          run(t("analysis.askAi"), () => askAi(item), exportAttrs),
          run(t("analysis.copyDirect"), () => copyAnalysisText(item), exportAttrs),
          run(t("analysis.saveDirect"), () => saveAnalysisFile(item), exportAttrs),
      ]),
      run(t("archive.openFolder"), async () => {
        const blocked = readBlockedReason();
        if (blocked) return toast(blocked, "info");
        try {
          const target = await api.historyRevealPath(item.id);
          if (!current()) return;
          const blockedAfter = readBlockedReason();
          if (blockedAfter) return toast(blockedAfter, "info");
          await revealItemInDir(target);
        } catch (e) {
          toast(errorText(e), "error");
        }
      }, readAttrs),
      item.saved
        ? run(t("archive.unsave"), async () => {
            const blocked = historyMutateBlockReason(item.vehicle.demo);
            if (blocked) return toast(blocked, "info");
            await unpinHistoryItem(item.id);
          }, mutateAttrs)
        : run(t("archive.save"), async () => {
            const blocked = historyMutateBlockReason(item.vehicle.demo);
            if (blocked) return toast(blocked, "info");
            await keepHistoryItem(item.id);
          }, mutateAttrs),
      run(t("archive.delete"), async () => {
        const blocked = historyMutateBlockReason(item.vehicle.demo);
        if (blocked) return toast(blocked, "info");
        if (!await confirmSheet(t("archive.deleteQuestion"), { kind: "warning" })) return;
        const blockedAfter = historyMutateBlockReason(item.vehicle.demo);
        if (blockedAfter) return toast(blockedAfter, "info");
        await api.historyDelete(item.id);
        historyRemoved([item.id]);
      }, mutateAttrs),
    ];
    if (item.derivedFailure) {
      main.unshift(run(t("archive.retryProcessing"), async () => {
        const blocked = historyMutateBlockReason(item.vehicle.demo);
        if (blocked) {
          toast(blocked, "info");
          return;
        }
        await api.historyRetryProcessing(item.id);
        emit("history");
      }, mutateAttrs));
    }

    const menu = h("details", null, h("summary", null, t("archive.actions")));
    const sizes = [
      item.sessionBytes ? displayedSize(item.sessionBytes) : "",
      item.derivedReady ? analysisSizes(item) : "",
    ].filter(Boolean).join(" · ");
    // Built on opening: a long history would hold thousands of hidden buttons.
    menu.addEventListener("toggle", () => {
      if (menu.open && menu.childElementCount === 1) menu.append(h("div", { class: "row wrap" }, ...more()), sizes ? h("p", { class: "muted small" }, t("archive.sizes", { sizes })) : "");
    });
    return h("div", { class: "auto-actions" }, ...main, menu);
  };

  const row = (item: HistoryEntry) => {
    const { timeZone } = item.vehicle;
    const summary = item.eventSummary;
    const eventBadges = summary
      ? [
          summary.dtcCount ? t("archive.eventCounts.dtc", { n: summary.dtcCount }) : "",
          summary.alertCount ? t("archive.eventCounts.alert", { n: summary.alertCount }) : "",
          summary.markCount ? t("archive.eventCounts.mark", { n: summary.markCount }) : "",
          summary.findingCount ? t("archive.eventCounts.finding", { n: summary.findingCount }) : "",
        ].filter(Boolean).join(" · ")
      : "";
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
        eventBadges ? h("div", { class: "muted small" }, eventBadges) : null,
      ),
      rowActions(item),
    );
  };

  const renderItems = () => {
    clear(details);
    const items = entries.filter((item) => historyVehicleKey(item.vehicle) === select.value);
    for (const kind of kinds) {
      const matching = items.filter((item) => item.kind === kind);
      if (!matching.length) continue;
      details.append(h("h3", null, t(`archive.${kind}List`)), ...matching.map((item) => row(item)));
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
      // While the link comes back the car is not confirmed yet, but the list
      // must not look empty: it stays on the profile in use.
      if (state.link && !isDemo() && activeProfile.id !== STANDARD_PROFILE) {
        Object.assign(current, { vin: normalizeVin(activeProfile.vin), profileId: activeProfile.id, profileName: activeProfile.name, demo: false });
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
