import { api, type RecordingStatus } from "./api";
import { getLang, t } from "./i18n";
import { STANDARD_PROFILE, prefs, profile, type Profile } from "./prefs";
import { normalizeVin } from "./vin";
import { diagnosticsSaved } from "./recording-diagnostics";
import { emit, isDemo, notSaving, state } from "./store";
import { canExportHistoryItem, canImportVehicleData, recordingIsDemo } from "./recording-owner";
import { exportPrivacy, loadExportPrivacy, privacyRevision } from "./privacy";
import { historyReadGuard } from "./history-lifetime";
import { askAi } from "./analysis-export";
import { activeOpener, busy, button, errorText, h, restoreFocus, toast } from "./ui";
import { buildReportHtml } from "./views/report";
import { openReport } from "./views/sessions";

export interface HistoryVehicle {
  vin: string | null;
  profileId: string | null;
  profileName: string | null;
  previousProfileNames?: string[];
  timeZone: string | null;
  demo: boolean;
}

export type HistoryKind = "session" | "debug";

export type RecordingAnnotation =
  | { kind: "marker"; timeMs: number; name: string }
  | { kind: "excerpt"; startMs: number; endMs: number };

export interface HistoryBaseline {
  avgRpm?: number | null;
  avgCoolantC?: number | null;
  avgStftB1?: number | null;
  avgLtftB1?: number | null;
  avgBatteryV?: number | null;
  avgSpeedKmh?: number | null;
  fuelType?: string | null;
  ethanolPercent?: number | null;
  dtcCount: number;
  findingCount?: number;
}

export interface HistoryEventSummary {
  dtcCount: number;
  alertCount: number;
  markCount: number;
  findingCount: number;
  codes: string[];
}

export interface HistoryEntry {
  id: string;
  kind: HistoryKind;
  vehicle: HistoryVehicle;
  startedAtUnixMs: number;
  endedAtUnixMs: number;
  durationMs: number;
  saved: boolean;
  revision: number;
  annotations?: RecordingAnnotation[];
  derivedReady?: boolean;
  derivedFailure?: "report" | "markdown" | "metadata";
  derivedRevision?: number;
  sessionBytes?: number;
  markdownSizes?: { direct: number };
  baseline?: HistoryBaseline;
  eventSummary?: HistoryEventSummary;
}

export function currentHistoryVehicle(): HistoryVehicle {
  const demo = notSaving();
  const active = profile();
  const vin = demo ? null : normalizeVin(state.vehicle?.identity.vin);
  const chosen = !demo && state.connection !== "connecting";
  const selected = vin
    ? prefs().profiles.find((item) => item.id !== STANDARD_PROFILE && normalizeVin(item.vin) === vin)
    : active.id !== STANDARD_PROFILE && chosen ? active : undefined;
  return {
    vin,
    profileId: selected?.id ?? null,
    profileName: selected?.name ?? null,
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? null,
    demo,
  };
}

function ownerProfile(vehicle: HistoryVehicle): Profile | undefined {
  if (vehicle.demo) return undefined;
  const byId = vehicle.profileId && vehicle.profileId !== STANDARD_PROFILE
    ? prefs().profiles.find((item) => item.id === vehicle.profileId)
    : undefined;
  if (byId) return byId;
  const vin = normalizeVin(vehicle.vin);
  if (!vin) return undefined;
  const matches = prefs().profiles.filter((item) => item.id !== STANDARD_PROFILE && normalizeVin(item.vin) === vin);
  return matches.length === 1 ? matches[0] : undefined;
}

export function historyVehicleKey(vehicle: HistoryVehicle): string {
  const owner = ownerProfile(vehicle);
  if (owner) return `profile:${owner.id}`;
  if (vehicle.vin) return `vin:${vehicle.vin}`;
  if (vehicle.profileId && vehicle.profileId !== STANDARD_PROFILE) return `profile:${vehicle.profileId}`;
  return "unidentified";
}

export function historyVehicleName(vehicle: HistoryVehicle): string {
  const owner = ownerProfile(vehicle);
  if (owner) return owner.name;
  if (vehicle.profileName) return vehicle.profileName;
  return t(vehicle.vin ? "archive.noProfile" : "archive.unidentified");
}

const dateFormatters = new Map<string, Intl.DateTimeFormat>();

function dateFormat(timeZone: string | null, mode: "display" | "file", locale: string) {
  const tz = timeZone ?? "UTC";
  const key = `${locale}|${mode}|${tz}`;
  let fmt = dateFormatters.get(key);
  if (fmt) return fmt;
  const opts: Intl.DateTimeFormatOptions = mode === "display"
    ? { ...dateFields, timeZoneName: "shortOffset" }
    : { ...dateFields, hourCycle: "h23" };
  try {
    fmt = new Intl.DateTimeFormat(locale, { ...opts, timeZone: tz });
  } catch {
    fmt = new Intl.DateTimeFormat(locale, { ...opts, timeZone: "UTC" });
  }
  dateFormatters.set(key, fmt);
  return fmt;
}

const dateFields = { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" } as const;

export function historyDate(value: number, timeZone: string | null): string {
  const format = dateFormat(timeZone, "display", getLang());
  return value > 0 && value <= 8.64e15 ? format.format(value) : t("archive.unknownDate");
}

function fileTime(value: number, timeZone: string | null): string {
  if (value <= 0 || value > 8.64e15) return filenamePart(t("archive.unknownDate"));
  const format = dateFormat(timeZone, "file", "en-CA");
  const parts = Object.fromEntries(format.formatToParts(value).map(({ type, value }) => [type, value]));
  return `${parts.year}-${parts.month}-${parts.day}_${parts.hour}-${parts.minute}-${parts.second}`;
}

function filenamePart(value: string): string {
  return value.replace(/[<>:"/\\|?*\u0000-\u001f]/g, "-").trim().replace(/[\s.]+/g, "-").slice(0, 40);
}

export function historyDuration(duration: number): string {
  if (!Number.isFinite(duration) || duration < 0) return "—";
  const seconds = Math.floor(duration / 1000);
  const h = Math.floor(seconds / 3600);
  const m = Math.floor(seconds / 60) % 60;
  return [h ? `${h} h` : "", m || h ? `${m} min` : "", `${seconds % 60} s`].filter(Boolean).join(" ");
}

/**
 * Suggested name of a saved file: `OBD2_<type>_<date>_<time>` (local start
 * time of the recording). The profile name, which may hold the owner's name
 * or the plate, only goes in when the privacy switch is on "full" (P19).
 */
export function historyFileName(item: Pick<HistoryEntry, "kind" | "vehicle" | "startedAtUnixMs">): string {
  return [
    "OBD2",
    filenamePart(t(`archive.${item.kind}`)),
    exportPrivacy() === "full" ? filenamePart(historyVehicleName(item.vehicle)) : "",
    fileTime(item.startedAtUnixMs, item.vehicle.timeZone),
  ].filter(Boolean).join("_");
}

export async function keepHistoryItem(id: string) {
  if (!canImportVehicleData()) return;
  await api.historySave(id);
  emit("history");
}

export async function unpinHistoryItem(id: string) {
  if (!canImportVehicleData()) return;
  await api.historyUnsave(id);
  emit("history");
}

/** "Ask an AI" in a recording's report: copies the ready question. */
function askAiButton(item: HistoryEntry): HTMLElement {
  const btn: HTMLButtonElement = button(t("analysis.askAi"), () => busy(btn, () => askAi(item)), "secondary", { title: t("analysis.askAiHelp") });
  return btn;
}

/**
 * Resolves the fuel context for a recording report without ever borrowing the
 * active profile of a different vehicle (M13): uses the recording's own fuel or
 * detected ethanol blend first, falling back only to the recording's identified
 * owner profile (never to another active car or removed profile).
 */
export function reportFuelContext(item: HistoryEntry | null): string | null {
  if (!item) return null;
  if (item.baseline?.fuelType) return item.baseline.fuelType;
  if (item.baseline?.ethanolPercent != null && Number.isFinite(item.baseline.ethanolPercent)) {
    return item.baseline.ethanolPercent >= 50 ? "flex_ethanol" : "flex_gasoline";
  }
  return ownerProfile(item.vehicle)?.fuel ?? null;
}

export async function openHistoryReport(
  report: Parameters<typeof buildReportHtml>[0],
  item: HistoryEntry | null,
  name?: string,
  previewOnly = false,
) {
  if (isDemo() || item?.vehicle.demo) return;
  const current = historyReadGuard(item?.id);
  const revision = privacyRevision();
  const allowed = () => current() && privacyRevision() === revision && !isDemo();
  const keep = item ? () => keepHistoryItem(item.id) : undefined;
  let privacy: "private" | "full" = "private";
  let baselines: HistoryBaseline[] = [];
  if (!isDemo()) {
    try {
      const [, list] = await Promise.all([
        loadExportPrivacy(),
        item ? api.historyList().catch(() => []) : Promise.resolve([]),
      ]);
      if (isDemo()) return;
      privacy = exportPrivacy();
      if (item) {
        const key = historyVehicleKey(item.vehicle);
        baselines = list
          .filter((other) => other.id !== item.id && historyVehicleKey(other.vehicle) === key && other.baseline)
          .map((other) => other.baseline!);
      }
    } catch {
      /* fallback defaults */
    }
  }
  if (!allowed()) return;
  const canExportItem = item ? canExportHistoryItem(item.vehicle.demo) : false;
  const currentFuel = reportFuelContext(item);
  openReport(
    buildReportHtml(report, name, {
      privacy, baselines, currentFuel,
      privateNames: item
        ? [item.vehicle.profileName, ...(item.vehicle.previousProfileNames ?? []), ownerProfile(item.vehicle)?.name]
        : [],
    }),
    item ? historyFileName(item) : undefined,
    keep,
    item?.saved,
    previewOnly || (item ? !canExportItem : false),
    item && canExportItem ? () => askAiButton(item) : undefined,
    allowed,
  );
}

export async function openExternalRecordingReport(path: string, name?: string) {
  if (isDemo()) return;
  const identity = await api.recordingFileIdentity(path);
  if (recordingIsDemo(identity)) return toast(t("demoMode.note"), "info");
  const previewOnly = !canImportVehicleData();
  if (previewOnly) toast(t("carSave.reportPreview"), "info");
  if (isDemo()) return;
  const report = await api.recordingReport(path);
  if (isDemo()) return;
  await openHistoryReport(report, null, name, previewOnly || !canImportVehicleData());
}

export async function openSavedSessionReport(recordingId: string) {
  if (isDemo()) return;
  const entryId = `session:${recordingId}`;
  const current = historyReadGuard(entryId);
  await diagnosticsSaved();
  if (!current() || isDemo()) return;
  const [report, items] = await Promise.all([
    api.historyReadReport(entryId),
    api.historyList().catch(() => [] as HistoryEntry[]),
  ]);
  if (!current() || isDemo()) return;
  const item = items.find((entry) => entry.id === entryId) ?? null;
  const previewOnly = !item || !canExportHistoryItem(item.vehicle.demo);
  if (previewOnly) toast(t("carSave.reportPreview"), "info");
  await openHistoryReport(report, item, undefined, previewOnly);
}

/** Single post-recording `<dialog>` replacing multi-prompt dialogs. */
export function promptAfterRecording(status: RecordingStatus): Promise<void> {
  const id = status.lastId;
  if (!id || !status.lastFrames) return Promise.resolve();
  const demo = status.lastHistoryVehicle?.demo === true;
  if (status.historyError) toast(errorText(status.historyError), "error");

  return new Promise((resolve) => {
    const opener = activeOpener();
    const durationMs = status.lastCaptureDurationMs ?? Math.round(status.lastDurationS * 1000);
    const pinInput = h("input", { type: "checkbox", checked: false });
    const titleId = `post-recording-title-${Math.random().toString(36).slice(2, 8)}`;
    const dlg = h("dialog", { class: "card sheet post-recording-dialog", "aria-labelledby": titleId });

    let resolved = false;
    const finish = (pin: boolean, action?: () => Promise<unknown>) => {
      if (resolved) return;
      resolved = true;
      try {
        dlg.close();
      } catch {
        /* ignore if not open */
      }
      dlg.remove();
      restoreFocus(opener);
      void (async () => {
        try {
          if (pin && !demo && !status.historyError && canImportVehicleData()) {
            await keepHistoryItem(`session:${id}`);
          }
          if (action) await action();
        } catch (err) {
          toast(errorText(err), "error");
        } finally {
          resolve();
        }
      })();
    };

    const actions: HTMLElement[] = [];
    if (!demo && !status.historyError) {
      actions.push(button(t("archive.openReport"), () => finish(pinInput.checked, () => openSavedSessionReport(id)), "primary"));
    }
    actions.push(button(t("archive.postDone"), () => finish(pinInput.checked), actions.length ? "ghost" : "primary"));

    dlg.append(
      h("h2", { id: titleId }, t("archive.postTitle")),
      h("p", null, t("archive.postSummary", { frames: status.lastFrames, duration: historyDuration(durationMs) })),
      ...(!demo && !status.historyError ? [h("p", { class: "muted small" }, t("archive.postRetention"))] : []),
      ...(!demo && !status.historyError && canImportVehicleData()
        ? [h("label", { class: "check" }, pinInput, h("span", null, t("archive.postPin")))]
        : []),
      h("div", { class: "row wrap" }, ...actions),
    );
    dlg.addEventListener("cancel", (e) => {
      e.preventDefault();
      finish(false);
    });
    document.body.append(dlg);
    if (typeof dlg.showModal === "function") dlg.showModal();
    else finish(false);
  });
}
