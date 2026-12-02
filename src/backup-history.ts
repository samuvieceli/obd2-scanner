// The result histories that go in the backup copy besides cars and trips:
// performance test results, pre-purchase checks and the drive history.
// Pure logic: reading and writing the window storage is done by the
// Settings screen (views/backup.ts).
//
// Everything read from a file is checked field by field and rebuilt with only
// the fields the screens use: a damaged entry (file edited by hand, another
// version) is left out alone, the others are kept. Restoring only adds what
// is missing, in both modes: a result already here is never changed or lost.
import type { Finding } from "./api";
import { MAX_DRIVES, type StoredDrive } from "./drives";
import { MAX_PERF_RESULTS, PERF_TESTS, type PerfResult } from "./perf";
import { FIRST_PROFILE } from "./prefs";
import { MAX_CHECKS, SECTIONS, type CheckItem, type Light, type SavedCheck } from "./prepurchase";
import { isFiniteNumber, isRecord, isStringArray } from "./storage";

export interface BackupHistory {
  perfResults: PerfResult[];
  prepurchaseChecks: SavedCheck[];
  drives: StoredDrive[];
}

export const emptyHistory = (): BackupHistory => ({ perfResults: [], prepurchaseChecks: [], drives: [] });

const isText = (v: unknown, max: number): v is string => typeof v === "string" && v.length <= max;
const isShortList = (v: unknown, max: number): v is string[] => isStringArray(v) && v.length <= max && v.every((x) => x.length <= 200);
const LIGHTS: readonly string[] = ["ok", "warn", "bad", "unknown"];
const SEVERITIES: readonly string[] = ["ok", "info", "warning", "critical"];
const isLight = (v: unknown): v is Light => typeof v === "string" && LIGHTS.includes(v);

/** Copies the optional fields of `from` that pass their check. */
function optional<T extends object>(from: Record<string, unknown>, checks: Partial<Record<keyof T, (v: unknown) => boolean>>): Partial<T> {
  const out: Record<string, unknown> = {};
  for (const [key, ok] of Object.entries(checks) as [string, (v: unknown) => boolean][]) {
    if (from[key] !== undefined && ok(from[key])) out[key] = from[key];
  }
  return out as Partial<T>;
}

export function cleanPerfResult(v: unknown): PerfResult | undefined {
  if (!isRecord(v) || !PERF_TESTS.some((d) => d.id === v.test) || !isFiniteNumber(v.timeS) || !isFiniteNumber(v.at)) return undefined;
  return {
    test: v.test as PerfResult["test"],
    timeS: v.timeS,
    // Older results may lack these: shown as 0 instead of breaking the table.
    distanceM: isFiniteNumber(v.distanceM) ? v.distanceM : 0,
    avgG: isFiniteNumber(v.avgG) ? v.avgG : 0,
    sampleHz: isFiniteNumber(v.sampleHz) ? v.sampleHz : 0,
    at: v.at,
    ...optional<PerfResult>(v, { profileId: (x) => isText(x, 200) }),
  };
}

const numberRecord = (v: unknown): v is Record<string, number> =>
  isRecord(v) && Object.keys(v).length <= 100 && Object.values(v).every(isFiniteNumber);

function cleanFinding(v: unknown): Finding | undefined {
  if (!isRecord(v) || !isText(v.id, 100) || typeof v.severity !== "string" || !SEVERITIES.includes(v.severity) || !numberRecord(v.values)) return undefined;
  return {
    id: v.id,
    severity: v.severity as Finding["severity"],
    values: v.values,
    ...optional<Finding>(v, { causes: (x) => isShortList(x, 50), clues: (x) => isShortList(x, 50), codes: (x) => isShortList(x, 200) }),
  };
}

function cleanItem(v: unknown): CheckItem | undefined {
  if (
    !isRecord(v) || !isText(v.id, 100) || !(SECTIONS as readonly unknown[]).includes(v.section) || !isLight(v.light) || !isText(v.text, 100) ||
    !isRecord(v.values) || Object.keys(v.values).length > 100 ||
    !Object.values(v.values).every((x) => isFiniteNumber(x) || isText(x, 500))
  ) return undefined;
  if (v.codes !== undefined && !isShortList(v.codes, 500)) return undefined;
  let findings: Finding[] | undefined;
  if (v.findings !== undefined) {
    if (!Array.isArray(v.findings) || v.findings.length > 100) return undefined;
    findings = v.findings.map(cleanFinding).filter((f): f is Finding => f !== undefined);
    if (findings.length !== v.findings.length) return undefined;
  }
  return {
    id: v.id, section: v.section as CheckItem["section"], light: v.light, text: v.text, values: v.values as CheckItem["values"],
    ...(v.codes === undefined ? {} : { codes: v.codes as string[] }),
    ...(findings === undefined ? {} : { findings }),
  };
}

const textRecord = (v: unknown): v is Record<string, string> =>
  isRecord(v) && Object.keys(v).length <= 500 && Object.values(v).every((x) => isText(x, 1000));

export function cleanCheck(v: unknown): SavedCheck | undefined {
  if (!isRecord(v) || !isText(v.id, 100) || v.id.length === 0 || !isFiniteNumber(v.at) || !isText(v.name, 200) || !isLight(v.light)) return undefined;
  if (!Array.isArray(v.items) || v.items.length > 200) return undefined;
  const items = v.items.map(cleanItem).filter((i): i is CheckItem => i !== undefined);
  if (items.length !== v.items.length) return undefined;
  return {
    id: v.id, at: v.at, name: v.name, light: v.light, items,
    ...optional<SavedCheck>(v, { vin: (x) => isText(x, 40), dashKm: isFiniteNumber, dtcText: textRecord }),
  };
}

export function cleanDrive(v: unknown): StoredDrive | undefined {
  if (
    !isRecord(v) || !isText(v.profileId, 200) || !isText(v.fuel, 40) || !isShortList(v.alerts, 500) ||
    ![v.endedAt, v.runningS, v.distanceKm, v.fuelL].every(isFiniteNumber)
  ) return undefined;
  const finite = isFiniteNumber;
  return {
    profileId: v.profileId,
    fuel: v.fuel as StoredDrive["fuel"],
    endedAt: v.endedAt as number,
    runningS: v.runningS as number,
    movingS: finite(v.movingS) ? v.movingS : 0,
    idleS: finite(v.idleS) ? v.idleS : 0,
    distanceKm: v.distanceKm as number,
    fuelL: v.fuelL as number,
    alerts: v.alerts,
    reason: v.reason === "engine_off" ? "engine_off" : "disconnected",
    ...optional<StoredDrive>(v, {
      fuelKm: finite, economyFuelL: finite, fuelTimeS: finite, avgMovingKmh: finite, maxSpeed: finite, maxRpm: finite,
      maxCoolant: finite, minBatteryRunning: finite, ethanolPercent: finite, cost: finite,
    }),
  };
}

/** Checks a list read from a file: the good entries and how many were left out. */
function cleanList<T>(v: unknown, clean: (x: unknown) => T | undefined, max: number): { list: T[]; skipped: number } {
  // Missing in copies made before these lists were included.
  if (v === undefined) return { list: [], skipped: 0 };
  if (!Array.isArray(v)) return { list: [], skipped: 1 };
  const list: T[] = [];
  let skipped = 0;
  for (const item of v.slice(-max * 2)) {
    const c = clean(item);
    if (c) list.push(c); else skipped++;
  }
  return { list, skipped: skipped + Math.max(0, v.length - max * 2) };
}

/** Reads the three lists of a backup file. `skipped`: damaged entries left out. */
export function parseHistory(file: Record<string, unknown>): { history: BackupHistory; skipped: number } {
  const perf = cleanList(file.perfResults, cleanPerfResult, MAX_PERF_RESULTS);
  const checks = cleanList(file.prepurchaseChecks, cleanCheck, MAX_CHECKS);
  const drives = cleanList(file.drives, cleanDrive, MAX_DRIVES);
  return {
    history: { perfResults: perf.list, prepurchaseChecks: checks.list, drives: drives.list },
    skipped: perf.skipped + checks.skipped + drives.skipped,
  };
}

// A chassis number inside a text (pre-purchase items show the VINs read).
const VIN_IN_TEXT = /[A-HJ-NPR-Z0-9]{17}/gi;
const hideVins = (s: string) => s.replace(VIN_IN_TEXT, "•".repeat(17));

/** The lists without chassis numbers or names, to share the file. */
export function anonymousHistory(h: BackupHistory): BackupHistory {
  return {
    perfResults: h.perfResults,
    drives: h.drives,
    prepurchaseChecks: h.prepurchaseChecks.map(({ vin: _vin, ...c }) => ({
      ...c,
      name: "",
      items: c.items.map((i) => ({
        ...i,
        values: Object.fromEntries(Object.entries(i.values).map(([k, x]) => [k, typeof x === "string" ? hideVins(x) : x])),
        ...(i.codes ? { codes: i.codes.map(hideVins) } : {}),
      })),
    })),
  };
}

export interface HistoryPlan {
  /** The full lists to save (what is here plus what was missing). */
  history: BackupHistory;
  /** How many entries of the file were added. */
  added: number;
}

/** `current` plus the entries of `incoming` it lacks, oldest first, newest `max` kept. */
function addMissing<T>(current: T[], incoming: T[], id: (x: T) => string, at: (x: T) => number, max: number) {
  const have = new Set(current.map(id));
  const fresh = incoming.filter((x) => {
    const key = id(x);
    if (have.has(key)) return false;
    have.add(key);
    return true;
  });
  // A stable sort keeps the order of entries saved at the same moment.
  const list = [...current, ...fresh].sort((a, b) => at(a) - at(b)).slice(-max);
  const kept = new Set(list);
  return { list, added: fresh.filter((x) => kept.has(x)).length };
}

/**
 * What to save after restoring: the results here plus those of the file that
 * are missing. `car` gives the local id of a car of the file (profiles may be
 * renumbered while restoring), or undefined for a car the file does not have:
 * its results are left out, since that id could name another car here. Same
 * for "merge" and "replace": results are never overwritten or deleted.
 */
export function planHistory(current: BackupHistory, incoming: BackupHistory, car: (id: string) => string | undefined): HistoryPlan {
  const withCar = <T extends { profileId?: string }>(list: T[]) => list.flatMap((x) => {
    const id = car(x.profileId ?? FIRST_PROFILE);
    return id === undefined ? [] : [{ ...x, profileId: id }];
  });
  const perfIn = withCar(incoming.perfResults);
  const perfId = (r: PerfResult) => `${r.profileId ?? FIRST_PROFILE}|${r.test}|${r.at}|${r.timeS}`;
  const perf = addMissing(current.perfResults, perfIn, perfId, (r) => r.at, MAX_PERF_RESULTS);
  const checks = addMissing(current.prepurchaseChecks, incoming.prepurchaseChecks, (c) => c.id, (c) => c.at, MAX_CHECKS);
  const drivesIn = withCar(incoming.drives);
  const drives = addMissing(current.drives, drivesIn, (d) => `${d.profileId}|${d.endedAt}`, (d) => d.endedAt, MAX_DRIVES);
  return {
    history: { perfResults: perf.list, prepurchaseChecks: checks.list, drives: drives.list },
    added: perf.added + checks.added + drives.added,
  };
}

/** Cars (profile ids) that results already here belong to. */
export function historyProfileIds(h: BackupHistory): string[] {
  return [...h.perfResults.map((r) => r.profileId ?? FIRST_PROFILE), ...h.drives.map((d) => d.profileId)];
}
