// Calibration of the calculated consumption at the pump ("ajuste pelo
// abastecimento"). Pure logic plus storage, no DOM.
//
// How it works: the driver fills the tank until the nozzle clicks and presses
// "Tanque cheio". From then on the trip computer adds up the litres it
// calculates. At the next full fill the driver types the litres the pump
// showed; the ratio between the two corrects the calculation:
//
// - car with only a MAP sensor (speed-density): the correction is the
//   volumetric efficiency itself, the one number the formula guesses;
// - car with a MAF sensor: a general correction factor, for a dirty or aged
//   MAF sensor (offered under "Avançado" in the vehicle profile).
//
// Cars that report the fuel rate (PID 5E) are not calibrated: that value
// comes from the engine computer itself.
//
// The tracker counts "base" litres: the litres the formula gives with a
// correction of 1 (100%). So changing the correction by hand in the middle
// of a tank does not spoil the comparison.

import { MAX_STEP_S } from "./trips";
import { fuelInputs, type FuelMethod } from "./fuel-calculation";
import { FUEL_IDS, isFuelRegion, type FuelRegion, type FuelType } from "./fuels";
import { maxEfficiency, MIN_EFFICIENCY, validDisplacement } from "./engine-settings";

export type { FuelMethod } from "./fuel-calculation";

export interface FuelMix {
  fuel: FuelType;
  region: FuelRegion;
  ethanol?: number;
}

export function validFuelMix(raw: unknown): raw is FuelMix {
  if (!raw || typeof raw !== "object") return false;
  const m = raw as FuelMix;
  return (m.fuel === "auto" || FUEL_IDS.includes(m.fuel)) && isFuelRegion(m.region)
    && (m.ethanol === undefined || typeof m.ethanol === "number" && m.ethanol >= 0 && m.ethanol <= 100);
}

// Ignore minor oscillations in the flex sensor while watching for a fuel change.
export function sameFuelMix(a: FuelMix, b: FuelMix): boolean {
  return a.fuel === b.fuel && a.region === b.region
    && (a.ethanol === undefined || b.ethanol === undefined || Math.abs(a.ethanol - b.ethanol) < 10);
}

/** The calculation a car with these parameters uses (same order as trip.ts). */
export function detectMethod(has: (key: string) => boolean): FuelMethod | null {
  return fuelInputs(has)?.method ?? null;
}

/** Litres added up since "Tanque cheio". */
export interface FillTracker {
  cycle?: string;
  /** When the tank was filled (ms since 1970). */
  since: number;
  /** The calculation being calibrated. */
  method: "maf" | "map";
  /** Seconds with live data. */
  timeS: number;
  distanceKm: number;
  /** Litres at a correction of 1 (see the file header). */
  baseL: number;
  /** Seconds with the engine read but no fuel flow from `method` (data gaps). */
  missingS: number;
  lastActiveAt?: number;
  longGap?: boolean;
  mix?: FuelMix;
  fuelChanged?: boolean;
  displacementL?: number;
  lastSampleAt?: number;
}

export function startFill(method: "maf" | "map", now = Date.now()): FillTracker {
  return { since: now, method, timeS: 0, distanceKm: 0, baseL: 0, missingS: 0 };
}


/**
 * Adds one step: `baseLph` is the fuel flow at a correction of 1, or
 * undefined when the calculation being calibrated had no data.
 */
export function advanceFill(f: FillTracker, dt: number, speed: number | undefined, baseLph: number | undefined) {
  if (f.method === "map" && dt > MAX_STEP_S) f.longGap = true;
  if (!(dt > 0 && dt <= MAX_STEP_S)) return;
  f.timeS += dt;
  if (speed !== undefined) f.distanceKm += (speed * dt) / 3600;
  if (baseLph !== undefined) f.baseL += (baseLph * dt) / 3600;
  if (baseLph === undefined || f.method === "map" && speed === undefined) f.missingS += dt;
}

export function observeMapFill(f: FillTracker, mix: FuelMix, now: number) {
  if (f.mix && !sameFuelMix(f.mix, mix)) f.fuelChanged = true;
  if (!f.mix || f.mix.ethanol === undefined && mix.ethanol !== undefined && !f.fuelChanged) f.mix = mix;
  if (now - (f.lastSampleAt ?? f.since) > MAX_STEP_S * 1000) f.longGap = true;
  f.lastSampleAt = now;
}

/** A long unobserved interval while the car was last seen active invalidates a tank. */
export const MAX_ACTIVE_GAP_MS = 10 * 60_000;

export function observeFill(f: FillTracker, now: number, rpm?: number, speed?: number) {
  if (f.lastActiveAt !== undefined && now - f.lastActiveAt >= MAX_ACTIVE_GAP_MS) f.longGap = true;
  if ((rpm ?? 0) >= 400 || (speed ?? 0) > 3) f.lastActiveAt = now;
  else if (rpm === 0 && speed === 0) delete f.lastActiveAt;
}

/** Below these, the comparison is too short to trust. */
export const MIN_KM = 50;
export const MIN_CALC_L = 3;
/** More than this share of time without fuel data: the result is discarded. */
export const MAX_MISSING = 0.05;
/** Accepted range of the correction, per method. */
/** Fills averaged into the correction. */
export const HISTORY = 5;

export type FillReason = "short" | "gaps" | "outOfRange" | "fuelChanged" | "outlier";

/** One fill compared with the calculation, kept in the vehicle profile. */
export interface FillResult {
  at: number;
  method: "maf" | "map";
  distanceKm: number;
  pumpL: number;
  /** What the program had calculated, with the correction in use then. */
  calcL: number;
  /** Correction this fill alone suggests. */
  estimate: number;
  /** False when discarded; `reason` says why. */
  used: boolean;
  reason?: FillReason;
  mix?: FuelMix;
}

export interface MapCalibration {
  turbo: boolean | null;
  previousMix?: FuelMix;
  confirmOutlier?: boolean;
}

/**
 * Closes a tank: compares the pump litres with the calculation and returns
 * the result plus the new correction (undefined when the fill is discarded).
 * MAP uses the last five accepted fills for the same fuel. The MAF factor
 * keeps its distance-weighted average and its existing limits.
 */
export function closeFill(
  f: FillTracker,
  pumpL: number,
  current: number | null,
  history: FillResult[],
  now = Date.now(),
  map?: MapCalibration,
): { result: FillResult; correction: number | undefined } {
  const isMap = f.method === "map";
  if (!isMap) observeFill(f, now);
  const calcL = current === null ? 0 : f.baseL * current;
  const lo = isMap ? MIN_EFFICIENCY : 0.7;
  const hi = isMap ? maxEfficiency(map?.turbo ?? null) : 1.3;
  const rawEstimate = f.baseL > 0 ? pumpL / f.baseL : 0;
  const estimate = rawEstimate >= lo - 1e-9 && rawEstimate <= hi + 1e-9 ? Math.min(hi, Math.max(lo, rawEstimate)) : rawEstimate;
  const mix = f.mix;
  const previousMix = map?.previousMix;
  const historyForFuel = history.filter((r) => r.used && r.method === f.method && r.estimate >= lo && r.estimate <= hi
    && (!mix || r.mix && sameFuelMix(r.mix, mix))).slice(-HISTORY);
  const mean = historyForFuel.length ? historyForFuel.reduce((sum, r) => sum + r.estimate, 0) / historyForFuel.length : undefined;
  let reason: FillReason | undefined;
  if (f.longGap || f.timeS > 0 && f.missingS / f.timeS > MAX_MISSING) reason = "gaps";
  else if (f.distanceKm + 1e-9 < MIN_KM || (isMap ? f.baseL <= 0 : calcL < MIN_CALC_L)) reason = "short";
  else if (isMap && (f.fuelChanged || mix && previousMix && !sameFuelMix(previousMix, mix))) reason = "fuelChanged";
  else if (!Number.isFinite(estimate) || estimate < lo || estimate > hi) reason = "outOfRange";
  else if (isMap && mean !== undefined && Math.abs(estimate / mean - 1) > 0.25 + 1e-9 && !map?.confirmOutlier) reason = "outlier";
  const result: FillResult = { at: now, method: f.method, distanceKm: f.distanceKm, pumpL, calcL, estimate, used: !reason, mix, ...(reason ? { reason } : {}) };
  if (reason) return { result, correction: undefined };
  const used = [...historyForFuel, result].slice(-HISTORY);
  if (isMap) return { result, correction: used.reduce((sum, r) => sum + r.estimate, 0) / used.length };
  const km = used.reduce((s, r) => s + r.distanceKm, 0);
  const correction = used.reduce((s, r) => s + r.estimate * r.distanceKm, 0) / km;
  return { result, correction: Math.min(hi, Math.max(lo, correction)) };
}

// --- storage (one tracker per vehicle profile) --------------------------------

const key = (profileId: string) => `fill:${profileId}`;

export function validFill(x: unknown): x is FillTracker {
  const f = x as FillTracker;
  return (
    !!f &&
    (f.method === "maf" || f.method === "map") &&
    (f.lastActiveAt === undefined || Number.isFinite(f.lastActiveAt)) &&
    (f.longGap === undefined || typeof f.longGap === "boolean") &&
    (f.mix === undefined || validFuelMix(f.mix)) &&
    (f.fuelChanged === undefined || typeof f.fuelChanged === "boolean") &&
    (f.displacementL === undefined || validDisplacement(f.displacementL) !== null) &&
    (f.lastSampleAt === undefined || Number.isFinite(f.lastSampleAt)) &&
    [f.since, f.timeS, f.distanceKm, f.baseL, f.missingS].every((n) => typeof n === "number" && Number.isFinite(n) && n >= 0)
  );
}

export function loadFill(profileId: string, store?: Pick<Storage, "getItem">): FillTracker | null {
  try {
    const raw: unknown = JSON.parse((store ?? localStorage).getItem(key(profileId)) ?? "null");
    return validFill(raw) ? raw : null;
  } catch {
    return null;
  }
}

export function saveFill(profileId: string, f: FillTracker | null, store?: Pick<Storage, "setItem" | "removeItem">) {
  try {
    if (f) (store ?? localStorage).setItem(key(profileId), JSON.stringify(f));
    else (store ?? localStorage).removeItem(key(profileId));
  } catch {
    /* kept for this session only */
  }
}
