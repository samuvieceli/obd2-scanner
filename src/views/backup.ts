// Settings → Backup copy: saves settings, cars, connection profiles and saved
// trips in one file, and brings them back (see backup.ts for the rules).
import { ask } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import { BACKUP_MAX_BYTES, backupStorage, buildBackup, parseBackup, planRestore, type BackupFile, type RestoreMode } from "../backup";
import { pickExport } from "../file-dialog";
import { t } from "../i18n";
import { listJourneys, loadLog, saveJourney } from "../journey-store";
import { prefs, replacePrefs } from "../prefs";
import { state } from "../store";
import { busy, button, clear, errorText, h, section, timestampForFile, toast } from "../ui";

function checkbox(label: string, checked: boolean) {
  const input = h("input", { type: "checkbox", checked });
  return { input, el: h("label", { class: "row" }, input, h("span", null, label)) };
}

async function save(withTrips: boolean, anonymous: boolean) {
  const path = await pickExport(`obd2-copia-${timestampForFile()}.json`);
  if (!path) return;
  const journeys = [];
  if (withTrips) {
    for (const meta of await listJourneys()) {
      if (meta.active) continue;
      journeys.push({ meta, log: await loadLog(meta.id) });
    }
  }
  const backup = buildBackup({
    prefs: prefs(),
    storage: backupStorage(localStorage),
    journeys,
    appVersion: state.appVersion,
    anonymous,
    carName: (n) => t("profiles.newName", { n }),
  });
  try {
    await api.saveText(path, JSON.stringify(backup));
    toast(t("backup.saved", { path, trips: backup.journeys.length }), "ok");
  } catch (error) {
    toast(errorText(error), "error");
  }
}

async function restore(backup: BackupFile, mode: RestoreMode) {
  const existing = new Set((await listJourneys()).map((j) => j.id));
  const plan = planRestore(backup, mode, {
    prefs: prefs(),
    journeyIds: existing,
    storageKeys: new Set(Object.keys(backupStorage(localStorage))),
  });
  let failed = 0;
  for (const { meta, log } of plan.journeys) {
    if (!(await saveJourney({ ...meta, active: false }, log ?? undefined))) failed++;
  }
  try {
    for (const [key, value] of Object.entries(plan.storage)) localStorage.setItem(key, value);
  } catch {
    failed++;
  }
  replacePrefs(plan.prefs);
  toast(t(failed ? "backup.restoredWithFailures" : "backup.restored", { failed }), failed ? "error" : "ok");
  // Every screen reads its settings at start: start again so none keeps old values.
  setTimeout(() => location.reload(), 1200);
}

export function backupSection() {
  const trips = checkbox(t("backup.withTrips"), true);
  const anonymous = checkbox(t("backup.anonymous"), false);
  const panel = h("div");
  const saveBtn = button(t("backup.save"), () => busy(saveBtn, () => save(trips.input.checked, anonymous.input.checked)), "secondary");

  const offer = (backup: BackupFile, skipped: number) => {
    clear(panel);
    const cars = parsePrefsCount(backup);
    const run = (mode: RestoreMode) => async () => {
      if (mode === "replace" && !(await ask(t("backup.replaceConfirm"), { title: t("backup.title"), okLabel: t("backup.replace"), cancelLabel: t("common.cancel") }))) return;
      clear(panel);
      await restore(backup, mode);
    };
    panel.append(
      h("div", { class: "alert" },
        h("p", null, t("backup.found", { date: new Date(backup.createdAt).toLocaleString(), cars, trips: backup.journeys.length })),
        backup.anonymous ? h("p", { class: "small" }, t("backup.foundAnonymous")) : null,
        skipped ? h("p", { class: "small" }, t("backup.skipped", { n: skipped })) : null,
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
    const input = h("input", { type: "file", accept: ".json,application/json", hidden: true });
    input.addEventListener("change", async () => {
      const file = input.files?.[0];
      input.remove();
      if (!file) return;
      const parsed = file.size > BACKUP_MAX_BYTES ? ({ error: "size" } as const) : parseBackup(await file.text());
      if ("error" in parsed) {
        toast(t("backup.refused", { reason: t(`backup.error.${parsed.error}`) }), "error");
        return;
      }
      offer(parsed.backup, parsed.skipped);
    });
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
