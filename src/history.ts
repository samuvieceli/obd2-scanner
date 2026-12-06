import { api, type RecordingStatus } from "./api";
import { pickExport } from "./file-dialog";
import { getLang, t } from "./i18n";
import { STANDARD_PROFILE, prefs, profile, type Profile } from "./prefs";
import { normalizeVin } from "./vin";
import { diagnosticsSaved } from "./recording-diagnostics";
import { emit, isDemo, notSaving, state } from "./store";
import { canImportVehicleData, profileForRecordingVin, recordingIsDemo } from "./recording-owner";
import { button, errorText, h, toast } from "./ui";
import { buildReportHtml } from "./views/report";
import { openReport } from "./views/sessions";

export interface HistoryVehicle {
  vin: string | null;
  profileId: string | null;
  profileName: string | null;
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
  findingCount: number;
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
  derivedRevision?: number;
  sessionBytes?: number;
  markdownSizes?: { direct: number; code: number };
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

function dateFormat(timeZone: string | null, opts: Intl.DateTimeFormatOptions, locale: string) {
  try {
    return new Intl.DateTimeFormat(locale, { ...opts, timeZone: timeZone ?? "UTC" });
  } catch {
    return new Intl.DateTimeFormat(locale, { ...opts, timeZone: "UTC" });
  }
}

const dateFields = { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" } as const;

export function historyDate(value: number, timeZone: string | null): string {
  const format = dateFormat(timeZone, { ...dateFields, timeZoneName: "shortOffset" }, getLang());
  return value > 0 && value <= 8.64e15 ? format.format(value) : t("archive.unknownDate");
}

function fileTime(value: number, timeZone: string | null): string {
  if (value <= 0 || value > 8.64e15) return t("archive.unknownDate");
  const format = dateFormat(timeZone, { ...dateFields, hourCycle: "h23", timeZoneName: "longOffset" }, "en-CA");
  const parts = Object.fromEntries(format.formatToParts(value).map(({ type, value }) => [type, value]));
  const offset = parts.timeZoneName.replace("GMT", "UTC").replace(":", "-");
  return `${parts.year}-${parts.month}-${parts.day}_${parts.hour}-${parts.minute}-${parts.second}_${offset}`;
}

function filenamePart(value: string): string {
  return value.replace(/[<>:"/\\|?*\u0000-\u001f]/g, "-").trim().replace(/[\s.]+/g, "-").slice(0, 40);
}

export function historyDuration(duration: number): string {
  const seconds = Math.floor(duration / 1000);
  const h = Math.floor(seconds / 3600);
  const m = Math.floor(seconds / 60) % 60;
  return [h ? `${h} h` : "", m || h ? `${m} min` : "", `${seconds % 60} s`].filter(Boolean).join(" ");
}

export function historyFileName(item: Pick<HistoryEntry, "kind" | "vehicle" | "startedAtUnixMs" | "endedAtUnixMs" | "durationMs">): string {
  const zone = item.vehicle.timeZone;
  return [
    "OBD2",
    filenamePart(t(`archive.${item.kind}`)),
    filenamePart(historyVehicleName(item.vehicle)),
    fileTime(item.startedAtUnixMs, zone),
    fileTime(item.endedAtUnixMs, zone),
    filenamePart(historyDuration(item.durationMs)),
  ].join("_");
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

export async function openHistoryReport(
  report: Parameters<typeof buildReportHtml>[0],
  item: HistoryEntry | null,
  name?: string,
  previewOnly = false,
) {
  const keep = item ? () => keepHistoryItem(item.id) : undefined;
  let privacy: "private" | "full" = "private";
  let baselines: HistoryBaseline[] = [];
  if (!isDemo()) {
    try {
      const [priv, list] = await Promise.all([
        api.getPrivacy().catch(() => "private" as const),
        item ? api.historyList().catch(() => []) : Promise.resolve([]),
      ]);
      privacy = priv;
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
  const currentFuel = profile()?.fuel ?? null;
  openReport(
    buildReportHtml(report, name, { privacy, baselines, currentFuel }),
    item ? historyFileName(item) : undefined,
    keep,
    item?.saved,
    previewOnly,
  );
}

export async function generateRecordingReport(path?: string, recordingId?: string, name?: string) {
  if (isDemo()) return;
  let vehicle: HistoryVehicle | undefined;
  let previewOnly = !canImportVehicleData() || (!path && !recordingId && state.recording.lastHistoryVehicle?.demo === true);
  if (path && !previewOnly) {
    const identity = await api.recordingFileIdentity(path);
    if (recordingIsDemo(identity)) return toast(t("demoMode.note"), "info");
    const owner = canImportVehicleData() ? profileForRecordingVin(identity) : undefined;
    if (owner) vehicle = { vin: owner.vin, profileId: owner.id, profileName: owner.name, timeZone: null, demo: false };
    previewOnly = true;
  }
  if (previewOnly) toast(t("carSave.reportPreview"), "info");
  if (!path) await diagnosticsSaved();
  if (isDemo()) return;
  previewOnly ||= !canImportVehicleData();
  const result = await api.createRecordingReport(path, recordingId, previewOnly ? undefined : vehicle, previewOnly);
  if (result.historyError) toast(errorText(result.historyError), "error");
  if (result.historyItem) emit("history");
  await openHistoryReport(result.report, result.historyItem, name, previewOnly || !result.historyItem);
}

export async function exportLastRecording(status: RecordingStatus, format: "csv" | "csv_br" | "json") {
  if (!canImportVehicleData() || status.lastHistoryVehicle?.demo) return;
  await diagnosticsSaved();
  const end = status.lastEndedAtUnixMs ?? Date.now();
  const filename = historyFileName({
    kind: "session",
    vehicle: status.lastHistoryVehicle ?? currentHistoryVehicle(),
    startedAtUnixMs: status.lastStartedAtUnixMs ?? end - status.lastDurationS * 1000,
    endedAtUnixMs: end,
    durationMs: status.lastCaptureDurationMs ?? Math.round(status.lastDurationS * 1000),
  });
  const path = await pickExport(`${filename}.${format === "json" ? "json" : "csv"}`);
  if (path && canImportVehicleData()) {
    const error = await api.exportSession(format, path, status.lastId);
    emit("history");
    toast(t("common.saved", { path }), "ok");
    if (error) toast(errorText(error), "error");
  }
}

/** Single post-recording `<dialog>` replacing multi-prompt dialogs. */
export function promptAfterRecording(status: RecordingStatus): Promise<void> {
  const id = status.lastId;
  if (!id || !status.lastFrames) return Promise.resolve();
  const demo = status.lastHistoryVehicle?.demo === true;
  if (status.historyError) toast(errorText(status.historyError), "error");

  return new Promise((resolve) => {
    const durationMs = status.lastCaptureDurationMs ?? Math.round(status.lastDurationS * 1000);
    const pinInput = h("input", { type: "checkbox", checked: Boolean(status.historyError) ? false : false });
    const dlg = h("dialog", { class: "post-recording-dialog" });

    let resolved = false;
    const finish = (pin: boolean, action?: () => Promise<unknown>) => {
      if (resolved) return;
      resolved = true;
      dlg.close();
      dlg.remove();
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

    const actions: HTMLElement[] = [
      button(t("archive.openReport"), () => finish(pinInput.checked, () => generateRecordingReport(undefined, id)), "primary"),
    ];
    if (!demo && canImportVehicleData()) {
      actions.push(button(t("archive.postExportJson"), () => finish(pinInput.checked, () => exportLastRecording(status, "json")), "secondary"));
    }
    actions.push(button(t("archive.postDone"), () => finish(pinInput.checked), "ghost"));

    dlg.append(
      h("h2", null, t("archive.postTitle")),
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
