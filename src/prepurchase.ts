// Pre-purchase check: what the car's computers say about a used car, turned
// into a traffic light (green, yellow, red) per item and for the whole car.
//
// Pure logic, no DOM. The screen (views/prepurchase.ts) gathers the reads in
// five steps and hands them over as one `CheckData`; `evaluate()` grades each
// item. Every grade is an indication with something to check or ask, never a
// verdict: OBD only sees part of the car (mostly the engine), and many cars
// do not answer every request, so an item the car did not answer is
// "not checked" instead of green.
//
// What gives away a car "prepared" for sale:
// - Codes cleared shortly before (PIDs 30, 31, 4E): few warm-ups, little
//   distance or little engine time since the last clearing. Disconnecting
//   the battery does the same, so it is a question for the seller, not proof.
// - Self-tests not finished (readiness, PID 01): they reset with the codes
//   and need days of normal driving to finish again.
// - Permanent codes (mode 0A): they survive clearing and disappear only when
//   the car itself sees the fault is gone. A permanent code with no stored
//   code is the classic sign of a fault erased but not repaired.
// - Distance with the check engine light on (PID 21).
// - VIN stored in the engine computer different from the document's, or
//   different between control units: a unit from another car.
// - Odometer (PID A6): only some recent cars report it; when they do, it is
//   compared with the dashboard.
//
// Thresholds: battery and charging come from the single table (limits.ts),
// through the battery test grades (battery.ts);
// fuel trims follow the live interpretation (±10 % attention, ±20 % problem).
import type { DtcReport, Finding, Readiness, Severity, TestResult } from "./api";
import { summarizeMode06 } from "./mode06";
import { normalizeVin } from "./vin";
export { normalizeVin } from "./vin";
import { gradeCharge, gradeCrank, gradeRest } from "./battery";
import { COOLANT } from "./limits";
import { mode06Hints } from "./mode06hints";
import { isFiniteNumber, isRecord, readList, updateList, writeJson } from "./storage";

export type Light = "ok" | "warn" | "bad" | "unknown";

export const SECTIONS = ["identity", "history", "codes", "electrical", "engine", "drive"] as const;
export type Section = (typeof SECTIONS)[number];

export interface CheckItem {
  id: string;
  section: Section;
  light: Light;
  /** Text key under `prepurchase.items.<id>` (defaults to the light). */
  text: string;
  values: Record<string, number | string>;
  /** Trouble codes, monitors or units that explain the item. */
  codes?: string[];
  /** Automatic interpretation findings behind the item (idle, test drive). */
  findings?: Finding[];
}

/** A control unit found by the ECU scan, with the VIN it stores. */
export interface UnitVin {
  address: string;
  role: string;
  vin: string | null;
  alternateVin?: string | null;
}

export interface CheckData {
  /** VIN typed from the document or the chassis. */
  docVin?: string;
  /** Distance shown on the dashboard, typed by the user (km). */
  dashKm?: number;
  /** VIN answered by the engine computer (mode 09). */
  ecuVin?: string | null;
  /** Control units and their VINs (CAN cars; undefined = scan not done). */
  units?: UnitVin[];
  /** Codes read with the engine off. */
  dtcs?: DtcReport;
  /** Codes read again after idling or after the test drive. */
  dtcsAfter?: DtcReport;
  readiness?: Readiness;
  /** Counters read once: distance_mil, time_with_mil, warmups_since_clear,
   *  distance_since_clear, time_since_clear, odometer. */
  counters?: Record<string, number>;
  /** Battery voltage with the engine off (V). */
  restV?: number;
  /** Coolant with the engine off, before the start (°C). */
  startCoolant?: number;
  /** The engine was running when the "engine off" reads were taken. */
  engineWasRunning?: boolean;
  /** Lowest voltage while cranking; null = start not seen. */
  crank?: { volts: number; samples: number } | null;
  /** Voltage at idle with the engine running (V). */
  idleV?: number;
  idle?: IdleData;
  mode06?: TestResult[];
  drive?: DriveData;
}

export interface IdleData {
  seconds: number;
  /** Mean of short + long term fuel trim per bank, closed loop only (%). */
  trimB1?: number;
  trimB2?: number;
  /** Closed-loop samples behind the trim means. */
  trimSamples: number;
  bankSamples?: [number, number];
  bankSeconds?: [number, number];
  maxCoolant?: number;
  /** Strongest live findings seen during the idle. */
  findings: Finding[];
}

export interface DriveData {
  seconds: number;
  findings: Finding[];
  maxCoolant?: number;
}

// ---------------------------------------------------------------------------
// Thresholds

/** Less than this since the last clearing counts as "recent". */
export const RECENT_KM = 300;
export const RECENT_WARMUPS = 10;
export const RECENT_MINUTES = 480;
/** Unfinished self-tests that start to matter (one is common). */
export const INCOMPLETE_WARN = 2;
/** Fuel trim (short + long term) limits at idle, %. */
export const TRIM_WARN = 10;
export const TRIM_BAD = 20;
/** Closed-loop samples needed before judging the trims. */
export const TRIM_MIN_SAMPLES = 20;
/** Odometer vs dashboard: allowed difference (km, or share of the distance). */
export const ODO_TOLERANCE_KM = 50;
export const ODO_TOLERANCE_SHARE = 0.02;


/** Both code lists joined (a code seen in either read). */
export function mergeDtcReports(a: DtcReport, b: DtcReport): DtcReport {
  const join = (x: DtcReport["stored"], y: DtcReport["stored"]) => [...x, ...y.filter((c) => !x.some((d) => d.code === c.code))];
  return {
    stored: join(a.stored, b.stored),
    pending: join(a.pending, b.pending),
    permanent: join(a.permanent, b.permanent),
    permanentSupported: a.permanentSupported !== false && b.permanentSupported !== false,
    storedAvailable: a.storedAvailable !== false && b.storedAvailable !== false,
    pendingAvailable: a.pendingAvailable !== false && b.pendingAvailable !== false,
    quality: [0, 1, 2].map(i => {
      const status = (r: DtcReport) => r.quality?.[i] ??
        ([r.storedAvailable, r.pendingAvailable, r.permanentSupported][i] === false ? "unavailable" : "complete");
      return status(a) === status(b) ? status(a) : "partial";
    }),
  };
}

// ---------------------------------------------------------------------------
// Items

const item = (id: string, section: Section, light: Light, values: CheckItem["values"] = {}, text: string = light, codes?: string[]): CheckItem => ({
  id,
  section,
  light,
  text,
  values,
  ...(codes?.length ? { codes } : {}),
});

function vinMatch(d: CheckData): CheckItem {
  const doc = d.docVin ? normalizeVin(d.docVin) : null;
  const ecu = d.ecuVin ? normalizeVin(d.ecuVin) : null;
  if (!doc) return item("vin_match", "identity", "unknown", ecu ? { ecu } : {}, "noDoc");
  if (!ecu) return item("vin_match", "identity", "unknown", { doc }, "noEcu");
  return doc === ecu ? item("vin_match", "identity", "ok", { vin: ecu }) : item("vin_match", "identity", "bad", { doc, ecu });
}

function unitVins(d: CheckData): CheckItem {
  if (!d.units) return item("unit_vins", "identity", "unknown", {}, "notScanned");
  const withVin = d.units.map(u => ({...u, vin: normalizeVin(u.vin) ?? normalizeVin(u.alternateVin)})).filter(u => u.vin);
  const conflicts = withVin.filter(u => normalizeVin(u.alternateVin) && normalizeVin(u.alternateVin) !== u.vin);
  if (conflicts.length) return item("unit_vins", "identity", "warn", { n: conflicts.length }, "conflict",
    conflicts.map(u => u.address + ": " + u.vin + " / " + u.alternateVin));
  if (withVin.length < 2) return item("unit_vins", "identity", "unknown", { units: d.units.length }, "few");
  // Compared the same way as typed VINs (case, spaces): only a different VIN counts.
  const norm = normalizeVin;
  const reference = (d.ecuVin ? normalizeVin(d.ecuVin) : undefined) ?? norm((withVin.find((u) => u.role === "engine") ?? withVin[0]).vin);
  const odd = withVin.filter((u) => norm(u.vin) !== reference);
  return odd.length
    ? item("unit_vins", "identity", "warn", { n: odd.length, total: withVin.length }, "warn", odd.map((u) => `${u.address}: ${u.vin}`))
    : item("unit_vins", "identity", "ok", { total: withVin.length });
}

function odometer(d: CheckData): CheckItem {
  const odo = d.counters?.odometer;
  // 0 is what a unit that does not keep the odometer answers.
  if (odo === undefined || !Number.isFinite(odo) || odo <= 0) return item("odometer", "identity", "unknown", {}, "notSupported");
  if (d.dashKm === undefined || !Number.isFinite(d.dashKm)) return item("odometer", "identity", "unknown", { odo: Math.round(odo) }, "noDash");
  const diff = Math.abs(odo - d.dashKm);
  const allowed = Math.max(ODO_TOLERANCE_KM, d.dashKm * ODO_TOLERANCE_SHARE);
  const values = { odo: Math.round(odo), dash: Math.round(d.dashKm), diff: Math.round(diff) };
  return diff <= allowed ? item("odometer", "identity", "ok", values) : item("odometer", "identity", "bad", values);
}

function recentClear(d: CheckData): CheckItem {
  const c = d.counters ?? {};
  const km = c.distance_since_clear;
  const warmups = c.warmups_since_clear;
  const minutes = c.time_since_clear;
  if (km === undefined && warmups === undefined && minutes === undefined) return item("recent_clear", "history", "unknown", {}, "notSupported");
  // A counter the car does not report shows as "—" in the text.
  const values: CheckItem["values"] = {
    km: km === undefined ? "—" : Math.round(km),
    warmups: warmups === undefined ? "—" : Math.round(warmups),
    hours: minutes === undefined ? "—" : Math.round(minutes / 6) / 10,
  };
  const recent = (km !== undefined && km < RECENT_KM) || (warmups !== undefined && warmups < RECENT_WARMUPS) || (minutes !== undefined && minutes < RECENT_MINUTES);
  // Cleared recently AND monitors still not done: the classic "prepared"
  // car (codes erased just before the sale). Still a hint, but a strong one.
  const incomplete = d.readiness?.monitors.filter((m) => m.state === "incomplete").length ?? 0;
  if (recent && incomplete >= INCOMPLETE_WARN) return item("recent_clear", "history", "bad", values, "prepared");
  if (recent) return item("recent_clear", "history", "warn", values);
  // Only one counter answered: say what was seen, not "not cleared recently".
  const known = [km, warmups, minutes].filter((x) => x !== undefined).length;
  return item("recent_clear", "history", "ok", values, known < 2 ? "okPartial" : "ok");
}

function readiness(d: CheckData): CheckItem {
  const r = d.readiness;
  if (!r) return item("readiness", "history", "unknown", {}, "notRead");
  const supported = r.monitors.filter((m) => m.state !== "not_supported");
  if (!supported.length) return item("readiness", "history", "unknown", {}, "notRead");
  const incomplete = supported.filter((m) => m.state === "incomplete").map((m) => m.key);
  const values = { n: incomplete.length, total: supported.length };
  if (!incomplete.length) return item("readiness", "history", "ok", values);
  if (incomplete.length < INCOMPLETE_WARN) return item("readiness", "history", "ok", values, "one", incomplete);
  return item("readiness", "history", "warn", values, "warn", incomplete);
}

function milDistance(d: CheckData): CheckItem {
  const km = d.counters?.distance_mil;
  const minutes = d.counters?.time_with_mil;
  if (km === undefined && minutes === undefined) return item("mil_distance", "history", "unknown", {}, "notSupported");
  const values: CheckItem["values"] = {
    km: km === undefined ? "—" : Math.round(km),
    hours: minutes === undefined ? "—" : Math.round(minutes / 6) / 10,
  };
  if (!((km ?? 0) > 0 || (minutes ?? 0) > 0)) return item("mil_distance", "history", "ok", values);
  // Name only what the car counts: "128 km", not "128 km (— h)".
  return item("mil_distance", "history", "warn", values, km === undefined ? "warnTime" : minutes === undefined ? "warnKm" : "warn");
}

const codesOf = (list: { code: string }[]) => [...new Set(list.map((c) => c.code))];

/** Preserve positives from either stage. Novelty requires a separate baseline. */
const observedCodes = (d: CheckData) => d.dtcs && d.dtcsAfter ? mergeDtcReports(d.dtcs, d.dtcsAfter) : d.dtcs ?? d.dtcsAfter;
function promotedCodes(d: CheckData): string[] {
  if (!d.dtcs || !d.dtcsAfter || d.dtcs.storedAvailable === false) return [];
  const pending = new Set(codesOf(d.dtcs.pending));
  const stored = new Set(codesOf(d.dtcs.stored));
  return codesOf(d.dtcsAfter.stored).filter(c => pending.has(c) && !stored.has(c));
}

function permanent(d: CheckData): CheckItem {
  const dtcs = observedCodes(d);
  if (!dtcs) return item("permanent", "history", "unknown", {}, "notRead");
  // "None" from a car that does not report them is "not checked", not "ok".
  if (dtcs.permanentSupported === false && !dtcs.permanent.length) return item("permanent", "history", "unknown", {}, dtcs.quality?.[2] === "unsupported" || !dtcs.quality ? "notSupported" : "notRead");
  const perm = codesOf(dtcs.permanent);
  if (!perm.length) return item("permanent", "history", "ok");
  if (dtcs.storedAvailable === false) return item("permanent", "history", "warn", { n: perm.length }, "unverified", perm);
  const stored = new Set(codesOf(dtcs.stored));
  // Permanent codes not among the stored ones: erased but not repaired.
  const erased = perm.filter((c) => !stored.has(c));
  return erased.length
    ? item("permanent", "history", "bad", { n: erased.length }, "erased", erased)
    : item("permanent", "history", "warn", { n: perm.length }, "warn", perm);
}

function storedCodes(d: CheckData): CheckItem {
  const dtcs = observedCodes(d);
  if (!dtcs) {
    // The list could not be read, but the light or the count still tell something.
    if ((d.readiness?.dtc_count ?? 0) > 0) return item("stored", "codes", "warn", { n: d.readiness!.dtc_count }, "countOnly");
    if (d.readiness?.mil_on) return item("stored", "codes", "warn", {}, "milOnly");
    return item("stored", "codes", "unknown", {}, "notRead");
  }
  const promoted = promotedCodes(d);
  const stored = codesOf(dtcs.stored);
  // "Promoted" only when it explains every listed code; older confirmed codes keep the plain text.
  if (promoted.length && promoted.length === stored.length) return item("stored", "codes", "bad", { n: promoted.length }, "promoted", stored);
  if (stored.length) return item("stored", "codes", "bad", { n: stored.length }, "bad", stored);
  // Light on without a generic code: usually a carmaker's own code.
  if (d.readiness?.mil_on) return item("stored", "codes", "warn", {}, "milOnly");
  // The unit says it holds codes, but none could be listed.
  if ((d.readiness?.dtc_count ?? 0) > 0) return item("stored", "codes", "warn", { n: d.readiness!.dtc_count }, "countOnly");
  if (dtcs.storedAvailable === false) return item("stored", "codes", "unknown", {}, "notRead");
  return item("stored", "codes", "ok");
}

function pendingCodes(d: CheckData): CheckItem {
  const dtcs = observedCodes(d);
  if (!dtcs || (dtcs.pendingAvailable === false && !dtcs.pending.length)) return item("pending", "codes", "unknown", {}, "notRead");
  const pending = codesOf(dtcs.pending);
  return pending.length ? item("pending", "codes", "warn", { n: pending.length }, "warn", pending) : item("pending", "codes", "ok");
}

function newCodes(d: CheckData): CheckItem {
  if (!d.dtcs || !d.dtcsAfter) return item("new_codes", "codes", "unknown", {}, "notRead");
  if (d.dtcs.storedAvailable === false || d.dtcs.pendingAvailable === false)
    return item("new_codes", "codes", "unknown", {}, "notRead");
  const before = new Set([...d.dtcs.stored, ...d.dtcs.pending, ...d.dtcs.permanent].map((c) => c.code));
  const stored = codesOf(d.dtcsAfter.stored).filter((c) => !before.has(c));
  const other = codesOf([...d.dtcsAfter.pending, ...d.dtcsAfter.permanent]).filter((c) => !before.has(c) && !stored.includes(c));
  if (stored.length) return item("new_codes", "codes", "bad", { n: stored.length + other.length }, "bad", [...stored, ...other]);
  const promoted = promotedCodes(d);
  if (promoted.length) return item("new_codes", "codes", "bad", { n: promoted.length }, "promoted", [...promoted, ...other]);
  if (other.length) return item("new_codes", "codes", "warn", { n: other.length }, "warn", other);
  if (d.dtcsAfter.storedAvailable === false || d.dtcsAfter.pendingAvailable === false) return item("new_codes", "codes", "unknown", {}, "notRead");
  return item("new_codes", "codes", "ok");
}

const fromGrade = (g: "ok" | "warn" | "bad"): Light => g;
const volts = (v: number) => Math.round(v * 100) / 100;

function batteryRest(d: CheckData): CheckItem {
  if (d.restV === undefined || !Number.isFinite(d.restV)) return item("battery_rest", "electrical", "unknown", {}, "notRead");
  if (d.engineWasRunning) return item("battery_rest", "electrical", "unknown", { v: volts(d.restV) }, "engineRunning");
  // Read with the ignition on (step 2 needs it): lower limits.
  const r = gradeRest(d.restV, true);
  return item("battery_rest", "electrical", fromGrade(r.grade), { v: volts(d.restV) }, r.note === "surface" ? "surface" : r.grade);
}

function crank(d: CheckData): CheckItem {
  if (d.crank === undefined) return item("crank", "electrical", "unknown", {}, "notRead");
  if (d.crank === null || !Number.isFinite(d.crank.volts) || !Number.isFinite(d.crank.samples)) return item("crank", "electrical", "unknown", {}, "missed");
  const r = gradeCrank(d.crank.volts, d.crank.samples);
  // Two or three readings during the start may miss the real lowest point:
  // a good-looking value proves little, a bad one still counts.
  if (r.note === "few_samples" && r.grade === "ok") return item("crank", "electrical", "unknown", { v: volts(d.crank.volts) }, "fewSamples");
  return item("crank", "electrical", fromGrade(r.grade), { v: volts(d.crank.volts) });
}

function charging(d: CheckData): CheckItem {
  if (d.idleV === undefined || !Number.isFinite(d.idleV)) return item("charging", "electrical", "unknown", {}, "notRead");
  // Smart charging (12.6–13.2 V) is green with a note, as on every screen (limits.ts).
  const r = gradeCharge(d.idleV);
  return item("charging", "electrical", fromGrade(r.grade), { v: volts(d.idleV) }, r.note ?? r.grade);
}

/** A seller who warms the engine before the visit hides a hard start, a rough
 * cold idle and smoke: only a cold engine shows them. */
function coldStart(d: CheckData): CheckItem {
  if (d.startCoolant === undefined || !Number.isFinite(d.startCoolant)) return item("cold_start", "engine", "unknown", {}, "notRead");
  const values = { temp: Math.round(d.startCoolant) };
  return d.startCoolant > COOLANT.warmStart ? item("cold_start", "engine", "warn", values) : item("cold_start", "engine", "ok", values);
}

function trims(d: CheckData): CheckItem {
  const idle = d.idle;
  if (!idle) return item("trims", "engine", "unknown", {}, "notRead");
  const counts = idle.bankSamples ?? [idle.trimSamples, idle.trimSamples];
  const qualified = counts.map((n, i) => n >= TRIM_MIN_SAMPLES && (idle.bankSeconds?.[i] ?? idle.seconds) >= 8);
  const banks = [idle.trimB1, idle.trimB2].filter((v, i): v is number => v !== undefined && qualified[i]);
  if (!banks.length || idle.trimSamples < TRIM_MIN_SAMPLES) return item("trims", "engine", "unknown", {}, "notWarm");
  // The bank furthest from zero decides.
  const worst = banks.reduce((a, b) => (Math.abs(b) > Math.abs(a) ? b : a));
  const values = { pct: Math.round(worst * 10) / 10 };
  const size = Math.abs(worst);
  if (size <= TRIM_WARN && counts.some((n, i) => n > 0 && !qualified[i])) return item("trims", "engine", "unknown", {}, "notWarm");
  if (size <= TRIM_WARN) return item("trims", "engine", "ok", values);
  const side = worst > 0 ? "lean" : "rich";
  return item("trims", "engine", size > TRIM_BAD ? "bad" : "warn", values, side);
}

/** Mode 06 hints for one subject: misfire, catalyst or O2 sensors. */
function mode06Item(d: CheckData, id: "misfire" | "catalyst" | "o2", groups: string[], prefix: string): CheckItem {
  // The step was skipped or the read failed: nobody asked the car yet.
  if (!d.mode06) return item(id, "engine", "unknown", {}, "notRead");
  // Results the program cannot scale (unknown unit) cannot pass either.
  const list = d.mode06;
  const relevant = list.filter(r => groups.includes(r.group));
  const mine = relevant.filter(r => r.scaled);
  if (!mine.length) return item(id, "engine", "unknown", {}, "notSupported");
  // After the codes are cleared the ECU zeroes its tests until it runs them
  // again: a car "prepared" for the sale must not come out green here.
  const { notRun, failed } = summarizeMode06(mine);
  if (notRun === mine.length) return item(id, "engine", "unknown", {}, "notCompleted");
  const hints = mode06Hints(list).filter((f) => f.id.startsWith(prefix));
  hints.sort((a,b) => Number(b.severity === "warning" || b.severity === "critical") - Number(a.severity === "warning" || a.severity === "critical"));
  const light: Light = failed || hints.some((f) => f.severity === "warning" || f.severity === "critical") ? "warn" : "ok";
  if (relevant.length > mine.length && light === "ok") return item(id, "engine", "unknown", {}, "notSupported");
  if (failed && !hints.length) return item(id, "engine", "warn", { n: failed }, "failed");
  if (notRun && light === "ok") return item(id, "engine", "unknown", { n: notRun }, "partiallyCompleted");
  if (!hints.length) return item(id, "engine", "ok");
  const first = hints[0];
  const bank = /_b([1-4])$/.exec(first.id);
  return item(id, "engine", light, { ...first.values, ...(bank ? {bank: Number(bank[1])} : {}) }, first.id.replace(/_b[1-4]$/, ""), hints.map((f) => f.id));
}

export const severityLight = (s: Severity): Light => (s === "critical" ? "bad" : s === "warning" ? "warn" : "ok");

function findingsItem(id: "idle_findings" | "drive_findings", section: Section, run: { findings: Finding[] } | undefined, skipped: string): CheckItem {
  if (!run) return item(id, section, "unknown", {}, skipped);
  const relevant = run.findings.filter((f) => f.severity !== "ok");
  if (!relevant.length) return item(id, section, "ok");
  const light = worst(relevant.map((f) => severityLight(f.severity)));
  return { ...item(id, section, light, { n: relevant.length }, light === "ok" ? "info" : light), findings: relevant };
}

/** Coolant (°C) the live mixture and idle rules need before they judge anything. */
const IDLE_RULES_WARM_C = 70;

/** Idle alerts: "none" only counts when the engine got warm enough for the rules to run. */
function idleFindings(d: CheckData): CheckItem {
  const it = findingsItem("idle_findings", "engine", d.idle, "notRead");
  const warm = (d.idle?.maxCoolant ?? -Infinity) >= IDLE_RULES_WARM_C;
  if (!d.idle || it.light !== "ok" || warm) return it;
  return { ...item("idle_findings", "engine", "unknown", {}, "notWarm"), ...(it.findings ? { findings: it.findings } : {}) };
}

/** Every item, in the order shown and printed. */
export function evaluate(d: CheckData): CheckItem[] {
  return [
    vinMatch(d),
    unitVins(d),
    odometer(d),
    recentClear(d),
    readiness(d),
    milDistance(d),
    permanent(d),
    storedCodes(d),
    pendingCodes(d),
    newCodes(d),
    batteryRest(d),
    crank(d),
    charging(d),
    coldStart(d),
    trims(d),
    mode06Item(d, "misfire", ["misfire_cyl", "misfire_general"], "misfire"),
    mode06Item(d, "catalyst", ["catalyst"], "catalyst"),
    mode06Item(d, "o2", ["o2_sensor", "o2_heater"], "o2"),
    idleFindings(d),
    findingsItem("drive_findings", "drive", d.drive, "skipped"),
  ];
}

const RANK: Record<Light, number> = { unknown: 0, ok: 1, warn: 2, bad: 3 };

export function worst(lights: Light[]): Light {
  return lights.reduce<Light>((a, b) => (RANK[b] > RANK[a] ? b : a), "unknown");
}

/** The car's light: the worst item; "unknown" when nothing could be checked. */
export function overall(items: CheckItem[]): Light {
  return worst(items.map((i) => i.light));
}

/**
 * Items that matter most and could not be checked (said in the summary). The
 * odometer is left out: most cars do not report it, so it would always show.
 */
export const KEY_ITEMS = ["vin_match", "recent_clear", "readiness", "stored", "pending", "permanent", "idle_findings"];
/** Fewer items checked than this: a green result says too little. */
const MIN_KNOWN = 10;

/**
 * Text of the summary: the light, or "partial" when it is green but much
 * was not checked (an old car that reports little, steps skipped). Green
 * must never read "nothing wrong" when most was not looked at.
 */
export function summaryKey(items: CheckItem[]): Light | "partial" {
  const l = overall(items);
  if (l !== "ok") return l;
  const known = items.filter((i) => i.light !== "unknown").length;
  return missingKeyItems(items).length || known < MIN_KNOWN ? "partial" : "ok";
}

export function missingKeyItems(items: CheckItem[]): string[] {
  return items.filter((i) => KEY_ITEMS.includes(i.id) && i.light === "unknown").map((i) => i.id);
}

/** Strongest finding per id (newest values), to collect them over a run. */
export function mergeFindings(into: Finding[], more: Finding[]): Finding[] {
  const out = [...into];
  for (const f of more) {
    const i = out.findIndex((x) => x.id === f.id);
    if (i < 0) out.push(f);
    else if (RANK[severityLight(f.severity)] >= RANK[severityLight(out[i].severity)]) out[i] = f;
  }
  return out;
}

// ---------------------------------------------------------------------------
// Idle: fuel trims averaged over the closed-loop samples

/** Fuel trims read without interruption (short + long term, in %). */
interface Stretch { first: number; last: number; sum: number; n: number }
const emptyStretch = (): Stretch => ({ first: 0, last: -Infinity, sum: 0, n: 0 });
const stretchSeconds = (s: Stretch) => Math.max(0, s.last - s.first);
/** The longer of two stretches; the newer one when they last the same. */
const longest = (old: Stretch, now: Stretch) => (now.n && stretchSeconds(now) >= stretchSeconds(old) ? now : old);

export class IdleCollector {
  private start: number | undefined;
  private banks = [0, 1].map(() => ({ stretch: emptyStretch(), best: emptyStretch(), broken: false }));

  private add(i: number, t: number, short?: number, long?: number) {
    if (short === undefined || long === undefined || !Number.isFinite(short + long)) return;
    const b = this.banks[i];
    if (t <= b.stretch.last) return;
    if (b.broken || t - b.stretch.last > 3) {
      b.best = longest(b.best, b.stretch);
      b.stretch = { ...emptyStretch(), first: t };
      b.broken = false;
    }
    b.stretch.last = t;
    b.stretch.sum += short + long;
    b.stretch.n++;
  }
  maxCoolant: number | undefined;
  findings: Finding[] = [];

  /** One live frame (t in seconds). `closedLoop` undefined = car does not say. */
  push(t: number, v: { rpm?: number; speed?: number; coolant?: number; stft1?: number; ltft1?: number; stft2?: number; ltft2?: number; closedLoop?: number }) {
    if (!Number.isFinite(t)) return;
    const running = v.rpm !== undefined && v.rpm >= 400;
    const warm = v.closedLoop === undefined ? v.coolant !== undefined && v.coolant >= 70 : v.closedLoop >= 0.5;
    if (!running || !warm || (v.speed !== undefined && v.speed > 3)) {
      for (const b of this.banks) b.broken = true;
    }
    if (!running) return;
    this.start ??= t;
    if (v.coolant !== undefined && Number.isFinite(v.coolant)) this.maxCoolant = Math.max(this.maxCoolant ?? -Infinity, v.coolant);
    if (!warm || (v.speed !== undefined && v.speed > 3)) return;
    this.add(0, t, v.stft1, v.ltft1);
    this.add(1, t, v.stft2, v.ltft2);
  }

  addFindings(list: Finding[]) {
    this.findings = mergeFindings(this.findings, list);
  }

  /** Seconds of running engine seen so far. */
  elapsed(t: number | undefined): number {
    return this.start === undefined || t === undefined || !Number.isFinite(t) ? 0 : Math.max(0, t - this.start);
  }

  get running(): boolean {
    return this.start !== undefined;
  }

  result(t: number | undefined): IdleData {
    // The longest steady stretch: one touch on the throttle at the end must
    // not throw away the minutes measured before it.
    const [a, b] = this.banks.map((x) => longest(x.best, x.stretch));
    return {
      seconds: Math.round(this.elapsed(t)),
      trimB1: a.n ? a.sum / a.n : undefined,
      trimB2: b.n ? b.sum / b.n : undefined,
      bankSamples: [a.n, b.n],
      bankSeconds: [stretchSeconds(a), stretchSeconds(b)],
      trimSamples: Math.max(a.n, b.n),
      maxCoolant: this.maxCoolant,
      findings: this.findings,
    };
  }
}

// ---------------------------------------------------------------------------
// History of checks, so several cars can be compared

export interface SavedCheck {
  id: string;
  /** When the check was finished (ms since 1970). */
  at: number;
  /** Name the user gave the car ("Onix prata do anúncio"). */
  name: string;
  vin?: string;
  dashKm?: number;
  light: Light;
  items: CheckItem[];
  /** Trouble code descriptions as read, by code (for the report). */
  dtcText?: Record<string, string>;
  engine?: import("./engine-settings").EngineFacts;
}

export const MAX_CHECKS = 30;
const KEY = "prepurchaseChecks";

function isCheck(v: unknown): v is SavedCheck {
  return isRecord(v) && typeof v.id === "string" && isFiniteNumber(v.at) && Array.isArray(v.items);
}

export function loadChecks(store?: Pick<Storage, "getItem">): SavedCheck[] {
  return readList(KEY, isCheck, store);
}

/** Saves the list, keeping the newest MAX_CHECKS. False when storage is full or blocked (kept for this session only). */
export function writeChecks(list: SavedCheck[], store?: Pick<Storage, "setItem">): boolean {
  return writeJson(KEY, list.slice(-MAX_CHECKS), store);
}

/** Adds or replaces (same id) a check; the newest MAX_CHECKS are kept. */
export function saveCheck(c: SavedCheck, store?: Pick<Storage, "getItem" | "setItem">) {
  return updateList(KEY, rows => [...rows.filter(x => !isCheck(x) || x.id !== c.id), c].slice(-MAX_CHECKS), store);
}

export function deleteCheck(id: string, store?: Pick<Storage, "getItem" | "setItem">) {
  return updateList(KEY, rows => rows.filter(x => !isCheck(x) || x.id !== id), store);
}

/** Rows of the side-by-side comparison: each item id with its light per check. */
export function compareChecks(checks: SavedCheck[]): { id: string; lights: Light[] }[] {
  const ids: string[] = [];
  for (const c of checks) for (const i of c.items) if (!ids.includes(i.id)) ids.push(i.id);
  return ids.map((id) => ({ id, lights: checks.map((c) => c.items.find((i) => i.id === id)?.light ?? "unknown") }));
}
