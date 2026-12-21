import type { RecordingReport, Session } from "./api";
import { isCalc } from "./calc";
import { recordingValues, validFuelSnapshot, type FuelSnapshot } from "./fuel-calculation";
import { SpeedFilter } from "./speedcheck";
import { calcValues } from "./trip";

export interface RecordingRange {
  min: number;
  max: number;
}

/** Recording frames are ordered by elapsed time. */
export function recordingFrameIndex(frames: Session["frames"], seconds: number, after = false) {
  let lo = 0;
  let hi = frames.length;
  while (lo < hi) {
    const middle = Math.floor((lo + hi) / 2);
    const time = frames[middle].t_ms / 1000;
    if (time < seconds || (after && time === seconds)) lo = middle + 1;
    else hi = middle;
  }
  return lo;
}

export interface ReadingStatistics {
  count: number;
  min: number;
  max: number;
  mean: number;
  median: number;
  deviation: number;
  p5: number;
  p95: number;
}

function summarize(values: number[]): ReadingStatistics | null {
  const finite = values.filter((v) => Number.isFinite(v));
  if (!finite.length) return null;
  finite.sort((a, b) => a - b);
  let mean = 0;
  let squares = 0;
  finite.forEach((value, index) => {
    const delta = value - mean;
    mean += delta / (index + 1);
    squares += delta * (value - mean);
  });
  const percentile = (p: number) => {
    const position = p * (finite.length - 1);
    const lower = Math.floor(position);
    return finite[lower] + (finite[Math.ceil(position)] - finite[lower]) * (position - lower);
  };
  return {
    count: finite.length, min: finite[0], max: finite[finite.length - 1], mean,
    median: percentile(0.5), deviation: Math.sqrt(Math.max(0, squares / finite.length)),
    p5: percentile(0.05), p95: percentile(0.95),
  };
}

const FUEL_INPUT_KEYS = new Set([
  "fuel_rate",
  "maf",
  "rpm",
  "intake_map",
  "intake_temp",
  "engine_load",
  "ethanol_percent",
]);

/** Max freshness window in `valueMaxAge` (s), used to bound warm-up scans. */
export const DERIVED_WARMUP_S = 12;

export interface DerivedFrameSample {
  calc_fuel_flow?: number;
  calc_economy?: number;
  fuelTouched: boolean;
  speedTouched: boolean;
}

/** Incremental derived fuel/economy tracker aligned with `obd_core::fuel::SessionFuelTracker`. */
export class SessionDerivedTracker {
  private valuesAt = recordingValues();
  private speedFilter = new SpeedFilter();
  private speedReadT: number | undefined;
  private previousT = -Infinity;
  private precise = false;

  constructor(private context?: FuelSnapshot) {}

  push(frame: Session["frames"][number]): DerivedFrameSample {
    const t = frame.t_ms / 1000;
    if (t < this.previousT || t - this.previousT > 10) {
      this.speedFilter.reset();
      this.speedReadT = undefined;
    }
    this.previousT = t;

    let fuelTouched = frame.precise === true && !this.precise;
    this.precise = frame.precise === true;
    let speedTouched = false;
    for (const key of frame.missing ?? []) {
      if (key === "speed") {
        this.speedReadT = undefined;
        speedTouched = true;
      }
      if (FUEL_INPUT_KEYS.has(key)) fuelTouched = true;
    }
    for (const [key, value] of Object.entries(frame.values)) {
      if (key === "speed") {
        speedTouched = true;
        this.speedReadT = Number.isFinite(value) ? t - (Number.isFinite(frame.speed_age_ms) ? frame.speed_age_ms! : 0) / 1000 : undefined;
      }
      if (FUEL_INPUT_KEYS.has(key)) fuelTouched = true;
    }

    const v = this.valuesAt(frame);
    if (v.speed === undefined) this.speedReadT = undefined;
    const speed = this.speedFilter.push(t, v.speed, this.speedReadT);
    let effective = v;
    if (v.speed !== speed) {
      effective = { ...v };
      if (speed === undefined) delete effective.speed;
      else effective.speed = speed;
    }
    const { calc_fuel_flow, calc_economy } = calcValues(effective, this.context);
    return {
      calc_fuel_flow,
      calc_economy,
      fuelTouched,
      speedTouched: speedTouched || fuelTouched,
    };
  }
}

/** Extracts cached full-recording statistics computed by the Rust backend when all required fields exist. */
export function reportStatistics(report: Pick<RecordingReport, "stats"> | null | undefined): Map<string, ReadingStatistics> | null {
  if (!report?.stats?.length) return null;
  const out = new Map<string, ReadingStatistics>();
  for (const s of report.stats) {
    if (
      s.count > 0 && [s.min, s.max, s.avg].every(Number.isFinite)
      && typeof s.median === "number" && Number.isFinite(s.median)
      && typeof s.p05 === "number" && Number.isFinite(s.p05)
      && typeof s.p95 === "number" && Number.isFinite(s.p95)
      && typeof s.std_dev === "number" && Number.isFinite(s.std_dev)
    ) {
      out.set(s.key, {
        count: s.count,
        min: s.min,
        max: s.max,
        mean: s.avg,
        median: s.median,
        deviation: s.std_dev,
        p5: s.p05,
        p95: s.p95,
      });
    }
  }
  return out;
}

/** Calculate from the original readings, with half-open windows except at the end. */
export async function recordingStatistics(
  session: Session, keys: string[], range?: RecordingRange, includeEnd = true, current = () => true,
  litersPer100km = false,
): Promise<Map<string, ReadingStatistics | null>> {
  const result = new Map<string, ReadingStatistics | null>();
  const context = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
  const calculated = keys.filter(isCalc);
  const groups = keys.map((): number[] => []);
  const tracker = calculated.length ? new SessionDerivedTracker(context) : null;
  const start = range ? recordingFrameIndex(session.frames, range.min) : 0;
  const end = range ? recordingFrameIndex(session.frames, range.max, includeEnd) : session.frames.length;
  const warmupStart = calculated.length && range
    ? recordingFrameIndex(session.frames, range.min - DERIVED_WARMUP_S)
    : start;
  for (let index = calculated.length ? Math.min(start, warmupStart) : start; index < end && current(); index++) {
    if (index && index % 8192 === 0) await new Promise<void>((resolve) => setTimeout(resolve, 0));
    const frame = session.frames[index];
    // Derived readings only need a short warm-up window matching valueMaxAge (<= 12 s).
    const derived = tracker ? tracker.push(frame) : undefined;
    if (index < start) continue;
    keys.forEach((key, k) => {
      let value: number | undefined = frame.values[key];
      // A value the frame says is missing is not worked out again (as in the report).
      if (value === undefined && derived && !frame.missing?.includes(key)) {
        if (key === "calc_fuel_flow" && derived.fuelTouched) value = derived.calc_fuel_flow;
        else if (key === "calc_economy" && derived.speedTouched) value = derived.calc_economy;
      }
      // Reciprocal units change both the ordering and the distribution of samples.
      if (litersPer100km && key === "calc_economy") {
        value = value !== undefined && value > 0 && Number.isFinite(value) ? 100 / value : undefined;
      }
      if (value !== undefined && Number.isFinite(value)) groups[k].push(value);
    });
  }
  for (let k = 0; k < keys.length && current(); k++) {
    result.set(keys[k], summarize(groups[k]));
    if (groups[k].length > 8192) await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  return result;
}
