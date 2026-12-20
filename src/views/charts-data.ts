// Charts: the data side (overlay layout, recorded series reduced for the
// screen, recording windows), kept apart from the screen itself.

import uPlot from "uplot";

import type { Session } from "../api";
import type { Series } from "../store";
import { isCalc } from "../calc";
import { validFuelSnapshot } from "../fuel-calculation";
import { isDieselFuel } from "../fuels";
import { fmtNum } from "../i18n";
import {
  DERIVED_WARMUP_S,
  recordingFrameIndex,
  SessionDerivedTracker,
  type RecordingRange,
} from "../recording-statistics";

export const PALETTE = ["--c1", "--c2", "--c3", "--c4", "--c5", "--c6"];
export const FALLBACK_COLORS = ["#22d3ee", "#a78bfa", "#f59e0b"];
export const WINDOWS = [30, 60, 300, 900, 0]; // seconds, 0 = all
export const MAX_OVERLAY_SERIES = 3;
export type ChartViewMode = "stacked" | "overlay";

export const CATEGORY_ORDER = ["engine", "fuel", "air", "temperature", "emissions", "electrical", "vehicle"];

interface ConvertedCache {
  unit: string;
  t0: number;
  ys: (number | null)[];
}

const converted = new WeakMap<Series, ConvertedCache>();

/**
 * Values of a series in the unit shown on screen, aligned with `s.v`. The
 * result is kept per series and only new readings are converted on the next
 * frame; a unit change or dropped old readings convert everything again (I-3).
 * The returned array is shared: copy it (slice) before handing it out.
 */
export function displaySeries(s: Series, unit: string, convert: (v: number) => number): (number | null)[] {
  const cache = converted.get(s);
  if (cache && cache.unit === unit && cache.t0 === s.t[0] && cache.ys.length <= s.v.length) {
    for (let i = cache.ys.length; i < s.v.length; i++) {
      const x = s.v[i];
      cache.ys.push(x === null ? null : convert(x));
    }
    return cache.ys;
  }
  const ys = s.v.map((x) => (x === null ? null : convert(x)));
  converted.set(s, { unit, t0: s.t[0], ys });
  return ys;
}

/** Minutes covered by a live series, for the "only the last minutes" notice. */
export function seriesMinutes(s: Series): number {
  return s.t.length < 2 ? 0 : Math.max(1, Math.round((s.t[s.t.length - 1] - s.t[0]) / 60));
}

export function overlayKeys(keys: string[]): string[] {
  return keys.slice(0, MAX_OVERLAY_SERIES);
}

export interface OverlayConfigOpts {
  viewing: boolean;
  axisColor: string;
  gridColor: string;
  colors: string[];
  timeLabel: string;
  timeValue: (v: number | null) => string;
  xAxisValues?: uPlot.Axis.Values;
  labelOf: (key: string) => string;
  unitOfKey: (key: string) => string;
  decimalsOf: (key: string) => number;
}

export function buildOverlayConfig(keys: string[], opts: OverlayConfigOpts): {
  keys: string[];
  scales: uPlot.Scales;
  axes: uPlot.Axis[];
  series: uPlot.Series[];
} {
  const capped = overlayKeys(keys);
  const scales: uPlot.Scales = { x: { time: false } };
  const axes: uPlot.Axis[] = [
    {
      stroke: opts.axisColor,
      grid: { stroke: opts.gridColor },
      ticks: { stroke: opts.gridColor },
      label: opts.timeLabel,
      labelSize: 18,
      size: 36,
      values: opts.xAxisValues,
    },
  ];
  const series: uPlot.Series[] = [
    { label: opts.timeLabel, value: (_u, v) => opts.timeValue(v) },
  ];
  capped.forEach((key, i) => {
    const scale = `y${i}`;
    const color = opts.colors[i] ?? FALLBACK_COLORS[i % FALLBACK_COLORS.length];
    const unit = opts.unitOfKey(key);
    const decimals = opts.decimalsOf(key);
    scales[scale] = { auto: true };
    axes.push({
      scale,
      side: i === 0 ? 3 : 1,
      stroke: color,
      grid: i === 0 ? { stroke: opts.gridColor } : { show: false },
      ticks: { stroke: opts.gridColor },
      size: 56,
      values: (_u, vals) => vals.map((v) => fmtNum(v, Math.min(decimals, 2))),
    });
    series.push({
      label: unit ? `${opts.labelOf(key)} (${unit})` : opts.labelOf(key),
      scale,
      stroke: color,
      width: 2,
      spanGaps: false,
      points: { show: opts.viewing ? (_u, _i, first, last) => last - first < 35 : false },
      value: (_u, v) => (v == null ? "—" : `${fmtNum(v, decimals)}${unit ? ` ${unit}` : ""}`),
    });
  });
  return { keys: capped, scales, axes, series };
}

export function cleanupPlots(plots: Iterable<uPlot>, sync: Pick<uPlot.SyncPubSub, "unsub">) {
  for (const plot of plots) {
    sync.unsub(plot);
    plot.destroy();
  }
}

export function allowsEstimates(session: Session): boolean {
  return validFuelSnapshot(session.fuel_snapshot) && !isDieselFuel(session.fuel_snapshot.fuel);
}

const MAX_LINE_GAP_S = 10;
type RecordedPoint = [index: number, value: number];
type RecordedBin = { first?: RecordedPoint; last?: RecordedPoint; min?: RecordedPoint; max?: RecordedPoint };

/** Keep the extremes in each interval so narrow peaks survive downsampling. */
export async function recordedSeries(
  session: Session, keys: string[], current: () => boolean, range?: RecordingRange,
): Promise<Map<string, Series>> {
  const result = new Map(keys.map((key) => [key, { t: [], v: [] } as Series]));
  const frames = session.frames;
  const lastRead: (number | undefined)[] = keys.map(() => undefined);
  const series = keys.map((key) => result.get(key)!);
  const appendBin = (s: Series, b: RecordedBin) => {
    const points = [...new Set([b.first, b.min, b.max, b.last])].filter((p) => p !== undefined).sort((a, b) => a[0] - b[0]);
    for (const [index, value] of points) {
      s.t.push(frames[index].t_ms / 1000);
      s.v.push(value);
    }
  };
  const first = range ? Math.max(0, recordingFrameIndex(frames, range.min) - 1) : 0;
  const end = range ? Math.min(frames.length, recordingFrameIndex(frames, range.max, true) + 1) : frames.length;
  const stride = Math.max(1, Math.ceil((end - first) / 1500));
  const useDerived = keys.some(isCalc);
  const context = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
  const tracker = useDerived ? new SessionDerivedTracker(context) : null;
  const blocksPerYield = Math.max(1, Math.floor(8192 / stride));
  const warmupStart = useDerived && first > 0
    ? Math.min(first, recordingFrameIndex(frames, Math.max(0, frames[first].t_ms / 1000 - DERIVED_WARMUP_S)))
    : first;
  if (tracker) for (let i = warmupStart; i < first && current(); i++) {
    tracker.push(frames[i]);
    if (i > warmupStart && (i - warmupStart) % 8192 === 0) await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  let blocks = 0;
  for (let start = first; start < end && current(); start += stride) {
    const bins = keys.map((): RecordedBin => ({}));
    for (let i = start; i < Math.min(start + stride, end); i++) {
      const f = frames[i];
      const derived = tracker ? tracker.push(f) : undefined;
      const time = f.t_ms / 1000;
      for (let k = 0; k < keys.length; k++) {
        const key = keys[k];
        const calcKey = key === "calc_fuel_flow" || key === "calc_economy";
        const touched = !calcKey || (key === "calc_fuel_flow" ? !!derived?.fuelTouched : !!derived?.speedTouched);
        // A value saved in the frame wins; one the frame says is missing is
        // not worked out again (as in the report).
        const saved = f.values[key];
        const saidMissing = !!f.missing?.includes(key);
        if (calcKey && saved === undefined && !saidMissing && !touched) continue;
        const v = saidMissing ? undefined
          : saved ?? (key === "calc_fuel_flow" ? derived?.calc_fuel_flow : key === "calc_economy" ? derived?.calc_economy : undefined);
        const previous = lastRead[k];
        if (v === undefined || !Number.isFinite(v)) {
          if (previous !== undefined && time > previous && (calcKey || f.missing?.includes(key))) {
            appendBin(series[k], bins[k]);
            bins[k] = {};
            series[k].t.push(time);
            series[k].v.push(null);
            lastRead[k] = undefined;
          }
          continue;
        }
        if (previous !== undefined && time - previous > MAX_LINE_GAP_S) {
          appendBin(series[k], bins[k]);
          bins[k] = {};
          series[k].t.push((previous + time) / 2);
          series[k].v.push(null);
        }
        lastRead[k] = time;
        const bin = bins[k];
        const point: RecordedPoint = [i, v];
        bin.first ??= point;
        bin.last = point;
        if (!bin.min || v < bin.min[1]) bin.min = point;
        if (!bin.max || v > bin.max[1]) bin.max = point;
      }
    }
    bins.forEach((bin, index) => appendBin(series[index], bin));
    if (++blocks === blocksPerYield) {
      blocks = 0;
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
    }
  }
  return result;
}

export function fitRecordingWindow(min: number, max: number, duration: number) {
  const width = Math.min(duration, max - min);
  if (!(width > 0) || !Number.isFinite(width)) return { min: 0, max: duration };
  const from = Math.max(0, Math.min(min, duration - width));
  return { min: from, max: from + width };
}

export function recordingWindow(duration: number, count: number, index: number, offset = 0) {
  if (!(count > 0) || !Number.isFinite(count)) return { min: 0, max: duration };
  const width = duration / count;
  const start = index + offset / 10;
  return { min: start * width, max: start + 1 === count ? duration : (start + 1) * width };
}

export function recordingTime(seconds: number, digits = 0): string {
  const factor = 10 ** digits;
  const rounded = Math.round(Math.max(0, seconds) * factor);
  const total = Math.floor(rounded / factor);
  const fraction = digits ? fmtNum((rounded % factor) / factor, digits).slice(1) : "";
  const clockSeconds = String(total % 60).padStart(2, "0");
  const minutes = Math.floor(total / 60);
  return minutes < 60
    ? `${String(minutes).padStart(2, "0")}:${clockSeconds}${fraction}`
    : `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, "0")}:${clockSeconds}${fraction}`;
}
