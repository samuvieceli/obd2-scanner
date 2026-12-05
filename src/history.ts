import { ask } from "@tauri-apps/plugin-dialog";
import { api, type RecordingStatus } from "./api";
import { pickExport } from "./file-dialog";
import { getLang, t } from "./i18n";
import { STANDARD_PROFILE, prefs, profile, type Profile } from "./prefs";
import { normalizeVin } from "./vin";
import { diagnosticsSaved } from "./recording-diagnostics";
import { emit, isDemo, notSaving, state } from "./store";
import { canImportVehicleData, profileForRecordingVin, recordingIsDemo } from "./recording-owner";
import { errorText, toast } from "./ui";
import { buildReportHtml } from "./views/report";
import { openReport } from "./views/sessions";
import { debugOn } from "./debuglog";
import { offerAnalysis } from "./analysis-export";

export interface HistoryVehicle {
  vin: string | null;
  profileId: string | null;
  profileName: string | null;
  timeZone: string | null;
  demo: boolean;
}

export type HistoryKind = "recording" | "report" | "debug" | "analysis";

export type RecordingAnnotation =
  | { kind: "marker"; timeMs: number; name: string }
  | { kind: "excerpt"; startMs: number; endMs: number };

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
  analysisSizes?: { compact: number; complete: number };
}

export function currentHistoryVehicle(): HistoryVehicle {
  const demo = notSaving();
  const active = profile();
  const vin = demo ? null : normalizeVin(state.vehicle?.identity.vin);
  // Without a VIN, the active profile is this car's only once the person
  // chose it for this connection (or nothing is connected: the screens show
  // the active car).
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

/**
 * The profile an archived item belongs to now: by its profile id, else by its
 * VIN when exactly one profile has it. Renaming a car or reading its VIN later
 * then shows every item under the car's current name, in one group.
 */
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

export function openHistoryReport(report: Parameters<typeof buildReportHtml>[0], item: HistoryEntry | null, name?: string, previewOnly = false) {
  const keep = item ? () => keepHistoryItem(item.id) : undefined;
  openReport(buildReportHtml(report, name), item ? historyFileName(item) : undefined, keep, item?.saved, previewOnly);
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
    else previewOnly = true;
  }
  if (previewOnly) toast(t("carSave.reportPreview"), "info");
  if (!path) await diagnosticsSaved();
  if (isDemo()) return;
  previewOnly ||= !canImportVehicleData();
  const result = await api.createRecordingReport(path, recordingId, previewOnly ? undefined : vehicle, previewOnly);
  if (result.historyError) toast(errorText(result.historyError), "error");
  if (result.historyItem) emit("history");
  openHistoryReport(result.report, result.historyItem, name, previewOnly || !result.historyItem);
}

export async function exportLastRecording(status: RecordingStatus, format: "csv" | "csv_br" | "json") {
  if (!canImportVehicleData() || status.lastHistoryVehicle?.demo) return;
  await diagnosticsSaved();
  const end = status.lastEndedAtUnixMs ?? Date.now();
  const filename = historyFileName({
    kind: "recording",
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

async function bundleOptions(): Promise<{ csvStyle: "csv" | "csv_br"; privacy: "private" | "full"; portuguese: boolean }> {
  const portuguese = getLang() === "pt-BR";
  const csvStyle = portuguese ? "csv_br" : "csv";
  const ai = await api.aiStatus().catch(() => null);
  const privacy: "private" | "full" = ai?.config.privacy === "full" ? "full" : "private";
  return { csvStyle, privacy, portuguese };
}

export async function exportLastRecordingBundle(status: RecordingStatus) {
  if (isDemo() || !canImportVehicleData() || status.lastHistoryVehicle?.demo) return;
  await diagnosticsSaved();
  if (isDemo() || !canImportVehicleData() || status.lastHistoryVehicle?.demo) return;
  const end = status.lastEndedAtUnixMs ?? Date.now();
  const filename = historyFileName({
    kind: "recording",
    vehicle: status.lastHistoryVehicle ?? currentHistoryVehicle(),
    startedAtUnixMs: status.lastStartedAtUnixMs ?? end - status.lastDurationS * 1000,
    endedAtUnixMs: end,
    durationMs: status.lastCaptureDurationMs ?? Math.round(status.lastDurationS * 1000),
  });
  const path = await pickExport(`${filename}.zip`);
  if (!path || isDemo() || !canImportVehicleData()) return;
  const [{ csvStyle, privacy, portuguese }, report] = await Promise.all([
    bundleOptions(),
    api.recordingReport(undefined, status.lastId ?? undefined).catch(() => null),
  ]);
  if (isDemo() || !canImportVehicleData()) return;
  const reportHtml = report ? buildReportHtml(report, filename) : null;
  const error = await api.exportLastBundle(path, csvStyle, privacy, portuguese, reportHtml);
  emit("history");
  toast(t("common.saved", { path }), "ok");
  if (error) toast(errorText(error), "error");
}

export async function exportHistoryRecordingBundle(item: HistoryEntry) {
  if (isDemo() || item.vehicle.demo || !canImportVehicleData()) return;
  const name = historyFileName(item);
  const path = await pickExport(`${name}.zip`);
  if (!path || isDemo() || !canImportVehicleData()) return;
  const [{ csvStyle, privacy, portuguese }, report] = await Promise.all([
    bundleOptions(),
    api.historyReadReport(item.id).catch(() => null),
  ]);
  if (isDemo() || !canImportVehicleData()) return;
  const reportHtml = report ? buildReportHtml(report, name) : null;
  await api.historyExportBundle(item.id, path, csvStyle, privacy, portuguese, reportHtml);
  emit("history");
  toast(t("common.saved", { path }), "ok");
}

/** The report is a separate decision, even after declining to save the recording. */
export async function promptAfterRecording(status: RecordingStatus) {
  const id = status.lastId;
  if (!id || !status.lastFrames) return;
  const demo = status.lastHistoryVehicle?.demo;
  const other = !demo && debugOn() ? (await api.debugStatus().catch(() => null))?.writer.session : null;
  if (status.historyError) toast(errorText(status.historyError), "error");
  try {
    if (!demo && canImportVehicleData() && await ask(t(status.historyError ? "archive.saveFileQuestion" : "archive.saveRecordingQuestion"), {
      title: t("archive.recording"),
      okLabel: t("archive.save"),
      cancelLabel: t("archive.notNow"),
    })) {
      if (status.historyError) await exportLastRecording(status, "json");
      else {
        await keepHistoryItem(`recording:${id}`);
        // Also a copy wherever the person wants it (the file has the full VIN).
        if (await ask(t("archive.copyQuestion"), {
          title: t("archive.recording"),
          okLabel: t("archive.copySave"),
          cancelLabel: t("archive.notNow"),
        })) await exportLastRecording(status, "json");
      }
    }
  } catch (error) {
    toast(errorText(error), "error");
  }
  try {
    if (await ask(t("archive.reportQuestion"), {
      title: t("archive.report"),
      okLabel: t("archive.makeReport"),
      cancelLabel: t("archive.notNow"),
    })) await generateRecordingReport(undefined, id);
  } catch (error) {
    toast(errorText(error), "error");
  }
  if (!demo) await offerAnalysis("recording", id, other ?? undefined);
}
