import type { Session } from "./api";
import { isCalc } from "./calc";
import { recordingValues, validFuelSnapshot } from "./fuel-calculation";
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
  if (!values.length) return null;
  values.sort((a, b) => a - b);
  let mean = 0;
  let squares = 0;
  values.forEach((value, index) => {
    const delta = value - mean;
    mean += delta / (index + 1);
    squares += delta * (value - mean);
  });
  const percentile = (p: number) => {
    const position = p * (values.length - 1);
    const lower = Math.floor(position);
    return values[lower] + (values[Math.ceil(position)] - values[lower]) * (position - lower);
  };
  return {
    count: values.length, min: values[0], max: values[values.length - 1], mean,
    median: percentile(0.5), deviation: Math.sqrt(Math.max(0, squares / values.length)),
    p5: percentile(0.05), p95: percentile(0.95),
  };
}

/** Calculate from the original readings, with half-open windows except at the end. */
export async function recordingStatistics(
  session: Session, keys: string[], range?: RecordingRange, includeEnd = true, current = () => true,
): Promise<Map<string, ReadingStatistics | null>> {
  const result = new Map<string, ReadingStatistics | null>();
  const context = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
  const calculated = keys.filter(isCalc);
  const groups = keys.map((): number[] => []);
  const valuesAt = recordingValues();
  const start = range ? recordingFrameIndex(session.frames, range.min) : 0;
  const end = range ? recordingFrameIndex(session.frames, range.max, includeEnd) : session.frames.length;
  for (let index = calculated.length ? 0 : start; index < end && current(); index++) {
    if (index && index % 8192 === 0) await new Promise<void>((resolve) => setTimeout(resolve, 0));
    const frame = session.frames[index];
    // Derived readings need the previous frames to reconstruct the inputs.
    const derived = calculated.length ? calcValues(valuesAt(frame), context) : undefined;
    if (index < start) continue;
    keys.forEach((key, k) => {
      const value = frame.values[key] ?? derived?.[key];
      if (value !== undefined && Number.isFinite(value)) groups[k].push(value);
    });
  }
  for (let k = 0; k < keys.length && current(); k++) {
    result.set(keys[k], summarize(groups[k]));
    if (groups[k].length > 8192) await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  return result;
}
