// Trip analysis ("Viagem" screen): what one stretch of driving cost and why.
//
// Pure logic, no DOM and no storage. A trip log is a table: one row per
// second with the time, the fuel flow the trip computer calculated (L/h) and
// the car values needed for the analysis. `analyze` turns it into plain
// numbers (distance, fuel, economy), where the fuel went (stopped, city,
// road), economy per speed band, driving habits, warm-up and mixture, plus
// tips in plain language. The same log can come from a live trip or from a
// saved recording, so both are analysed the same way.

import { COOLANT } from "./limits";
import { SpeedFilter, speedSpikes } from "./speedcheck";
import { COMPLETE_SHARE, fuelCoverage, fuelCoverageShare } from "./fuel-coverage";
import { fuelInputs, fuelInterval, movingAverage, MOVING_KMH, recordingValues, validFlow } from "./fuel-calculation";

/** Car values a trip keeps, besides what the fuel calculation needs. */
// The battery (adapter's ATRV) lets every trip's summary judge the alternator
// even when the battery is not on the dashboard (owner, 16/12/2026).
export const JOURNEY_KEYS = ["speed", "rpm", "engine_load", "throttle", "coolant_temp", "stft_b1", "ltft_b1", "closed_loop_b1", "ethanol_percent", "battery_voltage"];

/** Everything the adapter must read during a trip, among what the car has. */
export function journeyInputs(has: (key: string) => boolean, estimates = true, measureEthanol = true): string[] {
  const out = JOURNEY_KEYS.filter((key) => (measureEthanol || key !== "ethanol_percent") && has(key));
  const flow = fuelInputs(has, estimates)?.keys ?? [];
  for (const k of flow) if (!out.includes(k)) out.push(k);
  return out;
}

/** One trip: `rows[i] = [seconds since start, L/h, ...values in `keys` order]`. */
export interface JourneyLog {
  keys: string[];
  rows: (number | null)[][];
  /** Row indices that start a new segment after an explicit pause. */
  breaks?: number[];
  /** Parts the person cut out (see applyCuts): left out, but not missing data. */
  cuts?: Cut[];
  fuelSources?: (import("./fuel-calculation").FuelMethod | null)[];
}

/** Seconds between samples kept while recording a trip. */
export const SAMPLE_EVERY_S = 1;
/**
 * A longer gap between two samples means no data (program closed, link lost).
 * Generous on purpose: a slow clone adapter reading many values can take
 * several seconds per round.
 */
export const MAX_STEP_S = 10;
/** Engine counts as running from this RPM (same as the post-trip summary). */
export const RUNNING_RPM = 400;
/** At or below this speed the car is stopped. */
export const STOPPED_KMH = MOVING_KMH;
/** Up to this speed counts as city driving; above it, road. */
export const CITY_MAX_KMH = 60;
/** Width of the speed bands of the economy chart. */
export const BAND_KMH = 10;
/** The last band is open: this speed and above. */
export const TOP_BAND_KMH = 130;
/** Coolant below this: engine still cold, the computer adds fuel. */
export const WARM_C = 70;
/** Strong acceleration and braking, in m/s² (about 0.25 g and 0.35 g). */
export const HARD_ACCEL = 2.5;
export const HARD_BRAKE = -3.5;
/** Engine speed counted as "high" (diesel engines rev lower). */
export const HIGH_RPM = 3500;
export const HIGH_RPM_DIESEL = 3000;
/** Foot off the pedal with a gear engaged: the computer cuts the fuel. */
const COAST_MIN_KMH = 15;
const COAST_MIN_RPM = 1200;
const COAST_MAX_LOAD = 12;

export interface Bucket {
  timeS: number;
  distanceKm: number;
  fuelL: number;
  /** Distance driven while the fuel flow was known (the economy uses it). */
  fuelKm: number;
  /** Fuel used while the speed was also known (including idling). */
  economyFuelL: number;
  fuelTimeS: number;
  /** Only with enough distance and fuel for a meaningful number. */
  kmPerL?: number;
}

export interface SpeedBand extends Bucket {
  /** Lower limit of the band in km/h (the top band is open). */
  from: number;
  to: number | null;
}

export type TipLevel = "good" | "info" | "warn";

export interface Tip {
  id: string;
  level: TipLevel;
  params: Record<string, number>;
}

export interface JourneyAnalysis {
  /** Seconds with the engine running and data coming. */
  runningS: number;
  movingS: number;
  idleS: number;
  distanceKm: number;
  /** Distance driven while the fuel flow was known (the economy uses it). */
  fuelKm: number;
  economyFuelL: number;
  /** Undefined when the car gives nothing to calculate fuel from. */
  fuelL?: number;
  /**
   * Coverage of the fuel reading, in time (see fuel-coverage.ts): seconds with
   * a flow reading, out of the seconds when the engine may have been running.
   * A gap while stopped with the engine idling shows here, not in the distance.
   */
  fuelReadS: number;
  fuelDueS: number;
  /** Seconds with both speed and fuel flow during the analyzed engine-on time. */
  economyReadS: number;
  kmPerL?: number;
  /** Seconds without data (reading paused, link lost, program closed) left out
   * of every total. A part the person cut out is not counted here. */
  gapS: number;
  avgMovingKmh?: number;
  maxSpeed?: number;
  maxRpm?: number;
  /** Where the fuel went. */
  idle: Bucket;
  city: Bucket;
  road: Bucket;
  /** Economy per speed band while moving, slowest first, only bands driven in. */
  bands: SpeedBand[];
  /** Band with the best economy among those with enough distance. */
  bestBand?: SpeedBand;
  hardAccels: number;
  hardBrakes: number;
  /** Share of running time at high engine speed (0–1). */
  highRpmShare?: number;
  /** Share of moving time slowing down in gear with the foot off (0–1). */
  coastShare?: number;
  /** Seconds the engine took to warm up (only when the trip started cold). */
  warmupS?: number;
  /** Driving with a cold engine. */
  cold: Bucket;
  coolantStart?: number;
  maxCoolant?: number;
  /** Longest stretch, in seconds, with the coolant at or above HOT_C. */
  hotS?: number;
  /** Average total fuel trim (short + long term) with a warm engine in closed loop. */
  trimAvg?: number;
  ltftAvg?: number;
  trimSamples: number;
  /** Economy compared with this car's usual average, in % (+ = better). */
  vsAverage?: number;
  tips: Tip[];
}

export interface AnalyzeOptions {
  /** This car's usual km/L with the same fuel (trip history), if known. */
  avgKmPerL?: number;
  diesel?: boolean;
}

const emptyBucket = (): Bucket => ({ timeS: 0, distanceKm: 0, fuelL: 0, fuelKm: 0, economyFuelL: 0, fuelTimeS: 0 });

/**
 * km/L of a bucket, only with at least 0.5 km and 0.02 L behind it. Counts
 * only the distance driven while the fuel flow was known, so a stretch
 * without fuel data does not inflate the economy.
 */
function economyOf(b: Bucket, minKm = 0.5) {
  b.kmPerL = b.fuelKm >= minKm && b.economyFuelL >= 0.02 ? b.fuelKm / b.economyFuelL : undefined;
}

/** The row already contains the freshest fuel reading known at sample time. */
export function fuelPerRow(log: JourneyLog): (number | undefined)[] {
  const rpm = log.keys.indexOf("rpm") + 2;
  return log.rows.map((row) => journeyFuel(row[1], rpm >= 2 ? row[rpm] : undefined));
}

export function journeyFuel(flow?: number | null, rpm?: number | null): number | undefined {
  return validFlow(flow) ? flow : rpm === 0 ? 0 : undefined;
}

/** A fuel reading is due unless the engine is known to be off (RPM read and below running). */
export function fuelDue(rpm?: number | null): boolean {
  return !(validFlow(rpm) && rpm < RUNNING_RPM);
}

export function engineRunning(rpm?: number | null, flow?: number): boolean {
  return validFlow(rpm) ? rpm >= RUNNING_RPM : validFlow(flow) && flow > 0.05;
}

/** Reads row `r` of a log as a value map (missing values left out). */
export function rowValues(log: JourneyLog, r: (number | null)[]): Record<string, number> {
  const v: Record<string, number> = {};
  log.keys.forEach((k, i) => {
    const x = r[i + 2];
    if (x !== null && x !== undefined && Number.isFinite(x)) v[k] = x;
  });
  return v;
}

const percentile = (xs: number[], p: number) => {
  if (!xs.length) return undefined;
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.floor(p * s.length))];
};

/** Coolant this hot, for HOT_MIN_S seconds or more, gives the "hot" tip. */
const HOT_C = COOLANT.hot;
const HOT_MIN_S = 5;

export function analyze(log: JourneyLog, opts: AnalyzeOptions = {}): JourneyAnalysis {
  const rows = log.rows;
  const vals = rows.map((r) => rowValues(log, r));
  // A lone impossible speed (255 km/h for one sample) is a reading error.
  const times = rows.map((r) => r[0] ?? 0);
  for (const i of speedSpikes(times, vals.map((v) => v.speed))) delete vals[i].speed;
  const fuelRows = fuelPerRow(log);
  const breaks = new Set(log.breaks);
  const lphAt = (i: number) => fuelRows[i];
  // Cuts made one after the other may overlap: each second counts once.
  const cuts = [...(log.cuts ?? [])].sort((x, y) => x[0] - y[0]);
  const cutBetween = (from: number, to: number) => {
    let sum = 0;
    for (const [a, b] of cuts) {
      const start = Math.max(a, from);
      const end = Math.min(b, to);
      if (end <= start) continue;
      sum += end - start;
      from = end;
    }
    return sum;
  };

  // Throttle position with the foot off: the lowest values seen while stopped.
  const idleThrottle = percentile(
    vals.filter((v) => (v.speed ?? 0) <= STOPPED_KMH && v.throttle !== undefined).map((v) => v.throttle),
    0.1,
  );

  const a: JourneyAnalysis = {
    runningS: 0,
    movingS: 0,
    idleS: 0,
    distanceKm: 0,
    fuelKm: 0,
    economyFuelL: 0,
    fuelReadS: 0,
    fuelDueS: 0,
    economyReadS: 0,
    idle: emptyBucket(),
    city: emptyBucket(),
    road: emptyBucket(),
    bands: [],
    hardAccels: 0,
    hardBrakes: 0,
    cold: emptyBucket(),
    trimSamples: 0,
    gapS: 0,
    tips: [],
  };
  const bands = new Map<number, SpeedBand>();
  const highRpm = opts.diesel ? HIGH_RPM_DIESEL : HIGH_RPM;
  let highS = 0;
  let rpmKnownS = 0;
  let coastS = 0;
  let coastKnownS = 0;
  let inAccel = false;
  let inBrake = false;
  let firstRunT: number | undefined;
  let warmupContinuous = true;
  let trimSum = 0;
  let ltftSum = 0;
  let ltftN = 0;
  let hotSince: number | undefined;

  for (let i = 0; i < rows.length; i++) {
    const resumed = breaks.has(i);
    const t = rows[i][0] ?? 0;
    const dt = i === 0 ? 0 : t - (rows[i - 1][0] ?? 0);
    const continuous = !resumed && dt > 0 && dt <= MAX_STEP_S;
    const v = vals[i];
    const lph = lphAt(i);
    const running = engineRunning(v.rpm, lph);
    if (!continuous || !running || v.coolant_temp === undefined) hotSince = undefined;
    if (i && !continuous && firstRunT !== undefined) warmupContinuous = false;
    if (a.coolantStart === undefined && v.coolant_temp !== undefined) a.coolantStart = v.coolant_temp;
    if (v.coolant_temp !== undefined) {
      a.maxCoolant = Math.max(a.maxCoolant ?? -Infinity, v.coolant_temp);
      // P4: one odd reading is not overheating; count only while the engine runs continuously.
      if (v.coolant_temp >= HOT_C && running) {
        hotSince ??= t;
        a.hotS = Math.max(a.hotS ?? 0, t - hotSince);
      } else hotSince = undefined;
    }
    if (running && firstRunT === undefined) firstRunT = t;
    if (
      running &&
      warmupContinuous &&
      a.warmupS === undefined &&
      a.coolantStart !== undefined &&
      a.coolantStart < WARM_C &&
      v.coolant_temp !== undefined &&
      v.coolant_temp >= WARM_C
    )
      a.warmupS = t - (firstRunT ?? t);

    if (i === 0) continue;
    if (!continuous) {
      if (dt > 0) a.gapS += Math.max(0, dt - cutBetween(t - dt, t));
      inAccel = inBrake = false;
      continue;
    }
    const speed = v.speed;
    const step = fuelInterval(dt, speed, lph);
    if (fuelDue(v.rpm)) {
      a.fuelDueS += dt;
      if (step.fuelL !== undefined) {
        a.fuelReadS += dt;
        if (validFlow(speed)) a.economyReadS += dt;
      }
    }
    a.distanceKm += step.distanceKm;
    a.fuelKm += step.fuelKm;
    a.economyFuelL += step.economyFuelL;
    if (step.fuelL !== undefined) a.fuelL = (a.fuelL ?? 0) + step.fuelL;
    if (speed !== undefined) a.maxSpeed = Math.max(a.maxSpeed ?? 0, speed);
    if (v.rpm !== undefined) a.maxRpm = Math.max(a.maxRpm ?? 0, v.rpm);

    if (running) {
      a.runningS += dt;
      if (v.rpm !== undefined) {
        rpmKnownS += dt;
        if (v.rpm >= highRpm) highS += dt;
      }
      if (v.coolant_temp !== undefined && v.coolant_temp < WARM_C) add(a.cold, dt, step);
    }

    if (speed !== undefined) {
      const moving = speed > STOPPED_KMH;
      if (moving) a.movingS += dt;
      else if (running) a.idleS += dt;
      if (running || moving) add(!moving ? a.idle : speed <= CITY_MAX_KMH ? a.city : a.road, dt, step);
      if (moving) {
        const from = Math.min(TOP_BAND_KMH, Math.floor(speed / BAND_KMH) * BAND_KMH);
        let b = bands.get(from);
        if (!b) bands.set(from, (b = { from, to: from >= TOP_BAND_KMH ? null : from + BAND_KMH, ...emptyBucket() }));
        add(b, dt, step);
      }
      // Acceleration from the speed change, counted once per manoeuvre.
      const prev = vals[i - 1].speed;
      if (prev !== undefined) {
        const acc = (speed - prev) / 3.6 / dt;
        if (acc >= HARD_ACCEL && !inAccel) a.hardAccels++;
        if (acc <= HARD_BRAKE && !inBrake) a.hardBrakes++;
        inAccel = acc >= HARD_ACCEL;
        inBrake = acc <= HARD_BRAKE;
      }
      // Slowing down in gear without the pedal (fuel cut-off).
      const footOff =
        v.engine_load !== undefined
          ? v.engine_load <= COAST_MAX_LOAD
          : v.throttle !== undefined && idleThrottle !== undefined
            ? v.throttle <= idleThrottle + 2
            : undefined;
      if (moving && footOff !== undefined && v.rpm !== undefined) {
        coastKnownS += dt;
        if (footOff && speed >= COAST_MIN_KMH && v.rpm >= COAST_MIN_RPM) coastS += dt;
      }
    }

    // Mixture: warm engine in confirmed closed loop, not coasting.
    const closed = v.closed_loop_b1 === 1;
    const coasting = v.engine_load !== undefined && v.engine_load < 10 && (v.rpm ?? 0) > 1400;
    if (running && closed && !coasting && v.coolant_temp !== undefined && v.coolant_temp >= WARM_C && v.stft_b1 !== undefined) {
      trimSum += v.stft_b1 + (v.ltft_b1 ?? 0);
      a.trimSamples++;
      if (v.ltft_b1 !== undefined) {
        ltftSum += v.ltft_b1;
        ltftN++;
      }
    }
  }

  for (const b of [a.idle, a.city, a.road, a.cold]) economyOf(b);
  a.bands = [...bands.values()].sort((x, y) => x.from - y.from);
  for (const b of a.bands) economyOf(b);
  a.bestBand = a.bands
    .filter((b) => b.kmPerL !== undefined && b.distanceKm >= Math.max(1, a.distanceKm * 0.05))
    .reduce<SpeedBand | undefined>((best, b) => (!best || b.kmPerL! > best.kmPerL! ? b : best), undefined);
  if (a.fuelKm >= 1 && a.economyFuelL >= 0.05) a.kmPerL = a.fuelKm / a.economyFuelL;
  if (a.movingS > 10) a.avgMovingKmh = movingAverage(a.city.distanceKm + a.road.distanceKm, a.movingS, a.maxSpeed);
  if (rpmKnownS > 60) a.highRpmShare = highS / rpmKnownS;
  if (coastKnownS > 60) a.coastShare = coastS / coastKnownS;
  if (a.trimSamples >= 30) {
    a.trimAvg = trimSum / a.trimSamples;
    if (ltftN >= 30) a.ltftAvg = ltftSum / ltftN;
  }
  if (a.kmPerL !== undefined && opts.avgKmPerL && a.distanceKm >= 3) a.vsAverage = (a.kmPerL / opts.avgKmPerL - 1) * 100;
  a.tips = tipsFor(a);
  return a;
}

function add(b: Bucket, dt: number, step: ReturnType<typeof fuelInterval>) {
  b.timeS += dt;
  b.distanceKm += step.distanceKm;
  b.fuelL += step.fuelL ?? 0;
  b.fuelKm += step.fuelKm;
  b.economyFuelL += step.economyFuelL;
  b.fuelTimeS += step.fuelTimeS;
}

/** Bands at or above `from` km/h (or below `to`), joined into one. */
function joined(bands: SpeedBand[], from: number, to: number): Bucket {
  const b = emptyBucket();
  for (const x of bands) if (x.from >= from && x.from < to) add(b, x.timeS, x);
  economyOf(b, 2);
  return b;
}

const round = (x: number, d = 0) => Math.round(x * 10 ** d) / 10 ** d;

/**
 * Plain-language tips, most useful first. Each one names a fact of this trip
 * and, when there is one, what to do about it. Thresholds are deliberately
 * loose: a tip should point at something real, not at noise.
 */
export function tipsFor(a: JourneyAnalysis): Tip[] {
  const tips: Tip[] = [];
  const fuel = a.fuelL ?? 0;

  if (a.vsAverage !== undefined && Math.abs(a.vsAverage) >= 10)
    tips.push({ id: a.vsAverage > 0 ? "betterThanUsual" : "worseThanUsual", level: a.vsAverage > 0 ? "good" : "info", params: { pct: round(Math.abs(a.vsAverage)) } });

  // Idling: fuel burnt without moving.
  if (a.idle.timeS >= 180 && fuel > 0 && (a.idle.fuelL / fuel >= 0.08 || (a.idle.timeS >= 300 && a.idle.timeS / a.runningS >= 0.15)))
    tips.push({
      id: "idle",
      level: "info",
      params: { min: round(a.idle.timeS / 60), timePct: round((a.idle.timeS / a.runningS) * 100), pct: round((a.idle.fuelL / fuel) * 100) },
    });

  // Fast road driving against moderate road speeds.
  const fast = joined(a.bands, 110, Infinity);
  const steady = joined(a.bands, 80, 100);
  if (fast.kmPerL !== undefined && steady.kmPerL !== undefined && fast.kmPerL < steady.kmPerL * 0.88)
    tips.push({ id: "fast", level: "info", params: { kmh: 110, pct: round((1 - fast.kmPerL / steady.kmPerL) * 100) } });

  if (a.bestBand && a.bands.filter((b) => b.kmPerL !== undefined).length >= 3)
    tips.push({ id: "bestBand", level: "good", params: { from: a.bestBand.from, to: a.bestBand.to ?? a.bestBand.from + BAND_KMH } });

  const per100 = a.distanceKm >= 5 ? ((a.hardAccels + a.hardBrakes) / a.distanceKm) * 100 : 0;
  if (a.hardAccels + a.hardBrakes >= 5 && per100 >= 15)
    tips.push({ id: "hardDriving", level: "info", params: { accels: a.hardAccels, brakes: a.hardBrakes } });

  if (a.highRpmShare !== undefined && a.highRpmShare >= 0.1)
    tips.push({ id: "highRpm", level: "info", params: { pct: round(a.highRpmShare * 100) } });

  if (a.coastShare !== undefined && a.coastShare >= 0.08)
    tips.push({ id: "coasting", level: "good", params: { pct: round(a.coastShare * 100) } });

  if (a.cold.timeS >= 180 && fuel > 0 && a.cold.fuelL / fuel >= 0.15)
    tips.push({ id: "cold", level: "info", params: { min: round(a.cold.timeS / 60), pct: round((a.cold.fuelL / fuel) * 100) } });

  if (a.trimAvg !== undefined && Math.abs(a.trimAvg) > 10)
    tips.push({
      id: a.trimAvg > 0 ? "mixtureLean" : "mixtureRich",
      level: Math.abs(a.trimAvg) > 20 ? "warn" : "info",
      params: { pct: round(Math.abs(a.trimAvg)) },
    });

  if (a.maxCoolant !== undefined && (a.hotS ?? 0) >= HOT_MIN_S) tips.push({ id: "hot", level: "warn", params: { c: round(a.maxCoolant) } });

  return tips;
}

/**
 * Economy minute by minute, for a chart: km/L of each window of `windowS`
 * seconds with at least 0.2 km driven. `t` is the middle of the window.
 */
export function economySeries(log: JourneyLog, windowS = 60): { t: number[]; v: number[] } {
  const iSpeed = log.keys.indexOf("speed") + 2;
  const out = { t: [] as number[], v: [] as number[] };
  if (iSpeed < 2) return out;
  let start = log.rows[0]?.[0] ?? 0;
  let km = 0;
  let l = 0;
  const lph = fuelPerRow(log);
  const breaks = new Set(log.breaks);
  // Same check as the analysis and the live total: a lone impossible speed does not count.
  const spikes = speedSpikes(log.rows.map((r) => r[0] ?? 0), log.rows.map((r) => r[iSpeed] ?? undefined));
  for (let i = 1; i < log.rows.length; i++) {
    const r = log.rows[i];
    const t = r[0] ?? 0;
    const dt = t - (log.rows[i - 1][0] ?? 0);
    if (dt < 0 || breaks.has(i) || dt > MAX_STEP_S) {
      // Clock went back, explicit pause, or gap too long: start a new window.
      start = t;
      km = l = 0;
      continue;
    }
    if (dt > 0) {
      const step = fuelInterval(dt, spikes.has(i) ? undefined : (r[iSpeed] ?? undefined), lph[i]);
      km += step.fuelKm;
      l += step.economyFuelL;
    }
    if (t - start >= windowS) {
      if (km >= 0.2 && l > 0.005) {
        out.t.push((start + t) / 2);
        out.v.push(km / l);
      }
      start = t;
      km = l = 0;
    }
  }
  return out;
}

/** One column of a log as a series, at most `max` points (keeping peaks). */
export function seriesOf(log: JourneyLog, key: string, max = 600): { t: number[]; v: number[] } {
  const idx = key === "lph" ? 1 : log.keys.indexOf(key) + 2;
  const out = { t: [] as number[], v: [] as number[] };
  if (idx < 1) return out;
  const pts = log.rows.filter((r) => Number.isFinite(r[idx])).map((r) => [r[0] ?? 0, r[idx] as number]);
  if (pts.length <= max) {
    for (const [t, v] of pts) {
      out.t.push(t);
      out.v.push(v);
    }
    return out;
  }
  // Min and max of each slice, in time order, so peaks survive.
  const per = Math.ceil(pts.length / (max / 2));
  for (let i = 0; i < pts.length; i += per) {
    const slice = pts.slice(i, i + per);
    let lo = slice[0];
    let hi = slice[0];
    for (const p of slice) {
      if (p[1] < lo[1]) lo = p;
      if (p[1] > hi[1]) hi = p;
    }
    for (const p of lo[0] <= hi[0] ? [lo, hi] : [hi, lo]) {
      if (out.t[out.t.length - 1] === p[0]) continue;
      out.t.push(p[0]);
      out.v.push(p[1]);
    }
  }
  return out;
}

/** Average of one column (e.g. the ethanol % of a flex car), if it was read. */
export function averageOf(log: JourneyLog, key: string): number | undefined {
  const idx = log.keys.indexOf(key) + 2;
  if (idx < 2) return undefined;
  let s = 0;
  let n = 0;
  for (const r of log.rows) {
    const x = r[idx];
    if (x !== null && x !== undefined && Number.isFinite(x)) {
      if (key === "ethanol_percent" && (x < 0 || x > 100)) continue;
      s += x;
      n++;
    }
  }
  return n ? s / n : undefined;
}

/** Turns recording frames into a trip log (fuel flow from `flow`). */
export function logFromFrames(
  frames: { t_ms: number; precise?: boolean; speed_age_ms?: number | null; values: Record<string, number>; missing?: string[] }[],
  flow: (v: Record<string, number>) => number | undefined,
): JourneyLog {
  const present = new Set<string>();
  for (const f of frames) for (const k of Object.keys(f.values)) present.add(k);
  const keys = journeyInputs((k) => present.has(k));
  const rows: (number | null)[][] = [];
  // Newest value of each parameter and when it came: a frame may carry only
  // some of them. Values older than 3 s count as missing, like live.
  const valuesAt = recordingValues();
  // Same speed check as a live trip: an impossible speed is left out, and a
  // frame of another sensor that repeats the cached speed does not count it twice.
  const speedFilter = new SpeedFilter();
  let speedReadAt: number | undefined;
  let last = -Infinity;
  for (const f of frames) {
    const t = f.t_ms / 1000;
    if (t < last) continue;
    const v = valuesAt(f);
    // A cached speed repeated by another sensor's frame is old: use when it was really read.
    if (f.values.speed !== undefined) speedReadAt = t - (Number.isFinite(f.speed_age_ms) ? f.speed_age_ms! : 0) / 1000;
    // One sample per second, like a live trip.
    if (t - last < SAMPLE_EVERY_S * 0.95) continue;
    last = t;
    if (v.speed !== undefined && speedFilter.push(t, v.speed, speedReadAt) === undefined) delete v.speed;
    rows.push([t, flow(v) ?? null, ...keys.map((k) => v[k] ?? null)]);
  }
  const t0 = rows[0]?.[0] ?? 0;
  for (const r of rows) r[0] = (r[0] ?? 0) - t0;
  return { keys, rows };
}

// --- Stage 2: cutting parts out, comparing two trips ----------------------

/** A part of a trip left out of the analysis, in seconds since the start. */
export type Cut = [from: number, to: number];

/** The log without the rows inside any cut (the gap is then skipped like missing data). */
export function applyCuts(log: JourneyLog, cuts: Cut[] | undefined): JourneyLog {
  if (!cuts?.length) return log;
  const inCut = (t: number) => cuts.some(([a, b]) => t >= a && t <= b);
  const remaining: JourneyLog = { keys: log.keys, rows: [], cuts };
  const breaks = new Set(log.breaks);
  let pendingBreak = false;
  log.rows.forEach((row, i) => {
    pendingBreak ||= breaks.has(i);
    if (inCut(row[0] ?? 0)) {
      pendingBreak = true;
      return;
    }
    if (pendingBreak && remaining.rows.length) (remaining.breaks ??= []).push(remaining.rows.length);
    pendingBreak = false;
    if (log.fuelSources) (remaining.fuelSources ??= []).push(log.fuelSources[i] ?? null);
    remaining.rows.push(row);
  });
  return remaining;
}

/** Cuts that keep only `from`–`to` of a trip lasting `end` seconds. */
export function keepOnly(from: number, to: number, end: number): Cut[] {
  const out: Cut[] = [];
  if (from > 0) out.push([0, from - 0.001]);
  if (to < end) out.push([to + 0.001, end]);
  return out;
}

export type Better = "higher" | "lower" | null;

export interface CompareRow {
  id: string;
  a?: number;
  b?: number;
  /** Which way is better, to colour the difference (null = neither). */
  better: Better;
  coverage?: { a?: number; b?: number };
  /** How the numbers are shown: km/L, km, L, %, s, count, km/h, °C, R$. */
  kind: "economy" | "km" | "L" | "share" | "time" | "count" | "speed" | "trim" | "money";
}

const share = (part: number, whole: number | undefined) => (whole ? part / whole : undefined);

/** The numbers worth comparing between two trips, side by side. */
export function compare(a: JourneyAnalysis, b: JourneyAnalysis, costA?: number, costB?: number): CompareRow[] {
  // Litres and cost of a trip whose fuel flow was only partly read are not
  // the whole trip's: they are left out of the comparison.
  const whole = (x: JourneyAnalysis) => ["complete", "unknown"].includes(fuelCoverage(x.fuelReadS, x.fuelDueS));
  if (!whole(a)) costA = undefined;
  if (!whole(b)) costB = undefined;
  const per100 = (x: JourneyAnalysis) => (x.distanceKm >= 5 ? ((x.hardAccels + x.hardBrakes) / x.distanceKm) * 100 : undefined);
  const economy = (id: string, valueA: number | undefined, valueB: number | undefined, aShare?: number, bShare?: number): CompareRow => {
    return {
      id, a: valueA, b: valueB, kind: "economy",
      better: (aShare ?? 0) >= COMPLETE_SHARE && (bShare ?? 0) >= COMPLETE_SHARE ? "higher" : null,
      coverage: { a: aShare, b: bShare },
    };
  };
  const rows: CompareRow[] = [
    { id: "distance", a: a.distanceKm, b: b.distanceKm, better: null, kind: "km" },
    { id: "running", a: a.runningS, b: b.runningS, better: null, kind: "time" },
    { id: "fuel", a: whole(a) ? a.fuelL : undefined, b: whole(b) ? b.fuelL : undefined, better: null, kind: "L" },
    economy("economy", a.kmPerL, b.kmPerL,
      fuelCoverageShare(a.economyReadS, a.fuelDueS), fuelCoverageShare(b.economyReadS, b.fuelDueS)),
    { id: "cost", a: costA, b: costB, better: null, kind: "money" },
    { id: "costPerKm", a: costA !== undefined && a.distanceKm >= 1 ? costA / a.distanceKm : undefined, b: costB !== undefined && b.distanceKm >= 1 ? costB / b.distanceKm : undefined, better: "lower", kind: "money" },
    { id: "avgSpeed", a: a.avgMovingKmh, b: b.avgMovingKmh, better: null, kind: "speed" },
    { id: "idleTime", a: share(a.idle.timeS, a.runningS), b: share(b.idle.timeS, b.runningS), better: "lower", kind: "share" },
    economy("cityEconomy", a.city.kmPerL, b.city.kmPerL,
      fuelCoverageShare(a.city.fuelTimeS, a.city.timeS), fuelCoverageShare(b.city.fuelTimeS, b.city.timeS)),
    economy("roadEconomy", a.road.kmPerL, b.road.kmPerL,
      fuelCoverageShare(a.road.fuelTimeS, a.road.timeS), fuelCoverageShare(b.road.fuelTimeS, b.road.timeS)),
    { id: "hardPer100", a: per100(a), b: per100(b), better: "lower", kind: "count" },
    { id: "highRpm", a: a.highRpmShare, b: b.highRpmShare, better: "lower", kind: "share" },
    { id: "coast", a: a.coastShare, b: b.coastShare, better: "higher", kind: "share" },
    { id: "coldFuel", a: share(a.cold.fuelL, a.fuelL), b: share(b.cold.fuelL, b.fuelL), better: "lower", kind: "share" },
    { id: "trim", a: a.trimAvg, b: b.trimAvg, better: null, kind: "trim" },
  ];
  return rows.filter((r) => r.a !== undefined || r.b !== undefined);
}

/** Difference of b against a in % (undefined when either is missing or a is 0). */
export function diffPct(r: CompareRow): number | undefined {
  return r.a !== undefined && r.b !== undefined && Math.abs(r.a) > 1e-9 ? (r.b / r.a - 1) * 100 : undefined;
}

/** Which trip did better in a row ("a", "b" or null when about even or not comparable). */
export function winner(r: CompareRow): "a" | "b" | null {
  if (!r.better || r.a === undefined || r.b === undefined) return null;
  // Shares (0–1) must differ by 2 points; other numbers by 3%.
  const even = r.kind === "share" ? Math.abs(r.b - r.a) < 0.02 : Math.abs(diffPct(r) ?? 0) < 3 || Math.abs(r.a) < 1e-9;
  if (even) return null;
  return (r.b > r.a) === (r.better === "higher") ? "b" : "a";
}

/**
 * How much better the winner is, in %, for rows where a percentage reads
 * naturally (economy, cost per km): "20% more km per litre", "30% cheaper".
 */
export function advantage(r: CompareRow): number | undefined {
  if (!winner(r) || (r.kind !== "economy" && r.kind !== "money") || r.a === undefined || r.b === undefined) return undefined;
  const hi = Math.max(r.a, r.b);
  const lo = Math.min(r.a, r.b);
  if (lo <= 0) return undefined;
  return r.better === "higher" ? (hi / lo - 1) * 100 : (1 - lo / hi) * 100;
}
