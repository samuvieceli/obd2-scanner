// Settings → Backup copy: saves settings, cars, connection profiles, saved
// trips, performance results, pre-purchase checks and the drive history in one
// file, and brings them back (see backup.ts and backup-history.ts for the rules).
import { ask } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import type { BackupHistory } from "../backup-history";
import { BACKUP_MAX_BYTES, backupStorage, buildBackup, parseBackup, planRestore, type BackupFile, type RestoreMode } from "../backup";
import { loadDrives, saveDrives } from "../drives";
import { pickExport } from "../file-dialog";
import { getLang, t } from "../i18n";
import { listJourneys, loadLog, restoreMissingLog, saveJourney } from "../journey-store";
import { loadPerfResults, savePerfResults } from "../perf";
import { prefs, replacePrefs } from "../prefs";
import { loadChecks, writeChecks } from "../prepurchase";
import { notSaving, state } from "../store";
import { refreshRestoredTripEntry } from "../trip";
import { journeyTitle } from "./journey-report";
import { busy, button, clear, errorText, h, section, timestampForFile, toast } from "../ui";

/** Results and drive history as saved in this computer. */
const savedHistory = (): BackupHistory => ({ perfResults: loadPerfResults(), prepurchaseChecks: loadChecks(), drives: loadDrives() });

const backupSaveBlocked = () => state.connection === "connecting" || notSaving();

function checkbox(label: string, checked: boolean) {
  const input = h("input", { type: "checkbox", checked });
  return { input, el: h("label", { class: "row" }, input, h("span", null, label)) };
}

async function save(withTrips: boolean, anonymous: boolean) {
  if (backupSaveBlocked()) {
    toast(t("backup.saveWhileUnsaved"), "info");
    return;
  }
  const path = await pickExport(`obd2-copia-${timestampForFile()}.json`);
  if (!path) return;
  try {
    const journeys = [];
    // A trip whose samples are gone stays out of the copy (and is named in the
    // message) instead of blocking the whole copy.
    const missing: string[] = [];
    if (withTrips) {
      for (const meta of await listJourneys({ strict: true })) {
        if (meta.active) continue;
        const log = await loadLog(meta.id, { strict: true });
        if (log) journeys.push({ meta, log });
        else missing.push(journeyTitle(meta));
      }
    }
    if (backupSaveBlocked()) {
      toast(t("backup.saveWhileUnsaved"), "info");
      return;
    }
    const preferences = prefs();
    const analyses = anonymous ? [] : await api.historyAnalysisBackup(preferences.profiles.map((profile) => profile.id));
    if (backupSaveBlocked()) return;
    const backup = buildBackup({
      prefs: preferences,
      storage: backupStorage(localStorage),
      journeys,
      history: savedHistory(),
      analyses,
      appVersion: state.appVersion,
      anonymous,
      carName: (n) => t("profiles.newName", { n }),
    });
    const text = JSON.stringify(backup);
    if (new Blob([text]).size > BACKUP_MAX_BYTES) throw new Error(t("backup.refused", { reason: t("backup.error.size") }));
    await api.saveText(path, text);
    const saved = t("backup.saved", { path, trips: backup.journeys.length });
    if (missing.length) toast(`${saved} ${t("backup.missingSamples", { n: missing.length, names: missing.join("; ") })}`, "error");
    else toast(saved, "ok");
  } catch (error) {
    toast(errorText(error), "error");
  }
}

async function restore(backup: BackupFile, mode: RestoreMode) {
  const existing = await listJourneys({ strict: true });
  const history = savedHistory();
  const plan = planRestore(backup, mode, {
    prefs: prefs(),
    journeyOwners: new Map(existing.map((j) => [j.id, j.profileId])),
    storageKeys: new Set(Object.keys(backupStorage(localStorage))),
    history,
  });
  // Save the profile mapping before adding any trips that depend on it.
  replacePrefs(plan.prefs);
  let failed = 0;
  for (const { meta, log } of plan.journeys) {
    if (!(await saveJourney({ ...meta, active: false }, log ?? undefined, { insertOnly: true }))) failed++;
  }
  for (const { id, profileId, log } of plan.journeyRepairs) {
    if (!(await restoreMissingLog(id, profileId, log))) failed++;
  }
  if (!savePerfResults(plan.history.perfResults)) failed++;
  if (!writeChecks(plan.history.prepurchaseChecks)) failed++;
  if (!saveDrives(plan.history.drives)) failed++;
  for (const item of plan.analyses) {
    const owner = plan.prefs.profiles.find((profile) => profile.id === item.profileId)!;
    try {
      await api.historyRestoreAnalysis(item, {
        profileId: owner.id, profileName: owner.name, vin: owner.vin, timeZone: null, demo: false,
      });
    } catch {
      failed++;
    }
  }
  for (const [key, value] of Object.entries(plan.storage)) {
    try {
      localStorage.setItem(key, value);
      refreshRestoredTripEntry(key);
    } catch {
      failed++;
    }
  }
  toast(t(failed ? "backup.restoredWithFailures" : "backup.restored", { failed }), failed ? "error" : "ok");
  if (plan.orphans) toast(t("backup.orphans", { n: plan.orphans }), "info");
  // Every screen reads its settings at start: start again so none keeps old values.
  setTimeout(() => location.reload(), 1200);
}

export function backupSection() {
  const trips = checkbox(t("backup.withTrips"), true);
  const anonymous = checkbox(t("backup.anonymous"), false);
  const panel = h("div");
  let restoring = false;
  let selection = 0;
  const saveBtn = button(t("backup.save"), () => busy(saveBtn, () => save(trips.input.checked, anonymous.input.checked)), "secondary");

  const offer = (backup: BackupFile, skipped: number, skippedResults: number) => {
    clear(panel);
    const cars = parsePrefsCount(backup);
    const run = (mode: RestoreMode) => async () => {
      if (restoring || state.restoringBackup) return;
      restoring = true;
      let locked = false;
      try {
        if (mode === "replace" && !(await ask(t("backup.replaceConfirm"), { title: t("backup.title"), okLabel: t("backup.replace"), cancelLabel: t("common.cancel") }))) {
          restoring = false;
          return;
        }
        if (state.restoringBackup || state.deletingProfile || state.connection !== "disconnected" || state.recording.recording || state.journeyActive) {
          toast(t("backup.restoreWhileActive"), "info");
          restoring = false;
          return;
        }
        state.restoringBackup = true;
        locked = true;
        await restore(backup, mode);
        clear(panel);
      } catch (error) {
        if (locked) state.restoringBackup = false;
        restoring = false;
        toast(t("backup.restoreFailed", { reason: errorText(error) }), "error");
      }
    };
    panel.append(
      h("div", { class: "alert" },
        h("p", null, t("backup.found", { date: new Date(backup.createdAt).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" }), cars, trips: backup.journeys.length })),
        h("p", { class: "small" }, t("backup.foundResults", { perf: backup.perfResults.length, checks: backup.prepurchaseChecks.length, drives: backup.drives.length })),
        backup.anonymous ? h("p", { class: "small" }, t("backup.foundAnonymous")) : null,
        skipped ? h("p", { class: "small" }, t("backup.skipped", { n: skipped })) : null,
        skippedResults ? h("p", { class: "small" }, t("backup.skippedResults", { n: skippedResults })) : null,
        h("p", { class: "small" }, t("backup.mergeHelp")),
        h("p", { class: "small" }, t("backup.replaceHelp")),
        h("div", { class: "row wrap" },
          button(t("backup.merge"), run("merge"), "primary"),
          button(t("backup.replace"), run("replace"), "danger"),
          button(t("common.cancel"), () => clear(panel), "ghost"),
        ),
      ),
    );
  };

  const restoreBtn = button(t("backup.restore"), () => {
    if (restoring) return;
    const input = h("input", { type: "file", accept: ".json,application/json", hidden: true });
    input.addEventListener("cancel", () => input.remove(), { once: true });
    input.addEventListener("change", async () => {
      const file = input.files?.[0];
      input.remove();
      if (!file) return;
      const selected = ++selection;
      clear(panel);
      try {
        const parsed = file.size > BACKUP_MAX_BYTES ? ({ error: "size" } as const) : parseBackup(await file.text());
        if (selected !== selection || !panel.isConnected) return;
        if ("error" in parsed) {
          toast(t("backup.refused", { reason: t(`backup.error.${parsed.error}`) }), "error");
          return;
        }
        offer(parsed.backup, parsed.skipped, parsed.skippedResults);
      } catch (error) {
        if (selected === selection && panel.isConnected) toast(t("backup.refused", { reason: errorText(error) }), "error");
      }
    }, { once: true });
    document.body.append(input);
    input.click();
  }, "secondary");

  return section(
    t("backup.title"),
    h("p", { class: "muted small" }, t("backup.intro")),
    h("div", { class: "field" }, trips.el, anonymous.el),
    h("p", { class: "muted small" }, t("backup.privacy")),
    h("div", { class: "row wrap" }, saveBtn, restoreBtn),
    panel,
  );
}

/** Number of cars in the file, for the summary. */
function parsePrefsCount(backup: BackupFile): number {
  const profiles = (backup.prefs as { profiles?: unknown }).profiles;
  return Array.isArray(profiles) ? profiles.length : 1;
}
