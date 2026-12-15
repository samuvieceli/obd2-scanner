import { describe, expect, it, vi } from "vitest";
import uPlot from "uplot";
import type { RecordingReport, Session } from "./api";
import { buildOverlayConfig, cleanupPlots, displaySeries, fitRecordingWindow, MAX_OVERLAY_SERIES, overlayKeys, recordedSeries, recordingWindow, seriesMinutes } from "./views/charts-data";
import { historyTrimmed, MAX_POINTS, pushFrame, resetDisplayedReadings, state } from "./store";
import { recordingStatistics, reportStatistics } from "./recording-statistics";
import sampleStatistics from "../crates/obd-core/tests/fixtures/sample_statistics.json";

it("uses the same sample percentiles and population deviation as the backend", async () => {
  for (const example of sampleStatistics) {
    const frames = example.values.map((rpm, index) => ({ t_ms: index * 100, values: { rpm } }));
    const stats = (await recordingStatistics(session(frames), ["rpm"])).get("rpm");
    expect(stats?.mean).toBeCloseTo(example.mean, 12);
    expect(stats?.p5).toBeCloseTo(example.p05, 12);
    expect(stats?.p95).toBeCloseTo(example.p95, 12);
    expect(stats?.deviation).toBeCloseTo(example.std_dev, 12);
  }
});

const session = (frames: Session["frames"]): Session => ({
  format_version: 2,
  app_version: "test",
  started_at_unix_ms: 0,
  adapter: "",
  protocol: "",
  vehicle: { vin: null, calibration_id: null, ecu_name: null },
  pids: [],
  frames,
});

describe("time window in an open recording", () => {
  it("partitions the entire duration into equal windows and can shift by a tenth", () => {
    expect(recordingWindow(360, 12, 2)).toEqual({ min: 60, max: 90 });
    expect(recordingWindow(360, 12, 2, 1)).toEqual({ min: 63, max: 93 });
    expect(recordingWindow(360, 12, 11)).toEqual({ min: 330, max: 360 });
    expect(recordingWindow(0, 1, 0)).toEqual({ min: 0, max: 0 });
  });
  it("fits a section against either end without losing duration", () => {
    expect(fitRecordingWindow(-13, 17, 120)).toEqual({ min: 0, max: 30 });
    expect(fitRecordingWindow(109, 139, 120)).toEqual({ min: 90, max: 120 });
    expect(fitRecordingWindow(10, 40, 14)).toEqual({ min: 0, max: 14 });
    expect(fitRecordingWindow(0, 0, 0)).toEqual({ min: 0, max: 0 });
  });
});

describe("recording statistics", () => {
  it("omits undefined reciprocals without dropping other readings", async () => {
    const samples = session([0, -1, Infinity, Number.MIN_VALUE, 10, 11].map((calc_economy, t_ms) => ({
      t_ms, values: { calc_economy, rpm: 800 },
    })));
    const stats = await recordingStatistics(samples, ["rpm", "calc_economy"], undefined, true, undefined, true);
    expect(stats.get("rpm")?.count).toBe(6);
    expect(stats.get("calc_economy")?.count).toBe(2);
    expect(stats.get("calc_economy")?.mean).toBeCloseTo(9.54545);
  });

  it("uses original finite readings and counts a boundary in just one window", async () => {
    const samples = session([
      { t_ms: 0, values: { rpm: 2 } },
      { t_ms: 100, values: { rpm: 4 } },
      { t_ms: 200, values: { rpm: Number.NaN } },
      { t_ms: 300, values: { rpm: 6 } },
      { t_ms: 400, values: { rpm: 8 } },
    ]);
    const all = await recordingStatistics(samples, ["rpm", "speed"]);
    expect(all.get("rpm")).toEqual({
      count: 4, min: 2, max: 8, mean: 5, median: 5, deviation: Math.sqrt(5), p5: 2.3, p95: 7.699999999999999,
    });
    expect(all.get("speed")).toBeNull();
    const before = await recordingStatistics(samples, ["rpm"], { min: 0, max: 0.3 }, false);
    const after = await recordingStatistics(samples, ["rpm"], { min: 0.3, max: 0.4 });
    expect(before.get("rpm")).toMatchObject({ count: 2, min: 2, max: 4 });
    expect(after.get("rpm")).toMatchObject({ count: 2, min: 6, max: 8 });
    expect((await recordingStatistics(samples, ["rpm"], { min: 0.2, max: 0.2 })).get("rpm")).toBeNull();
  });
});

describe("economy the frame says is missing", () => {
  // Codex case on PR #343: 4 L/h, 1800 rpm, 20, 40 and 20 km/h a second apart,
  // the middle frame saying calc_economy is missing. The report keeps 2 readings.
  const frames = () => session([20, 40, 20].map((speed, i) => ({
    t_ms: i * 1000,
    values: { rpm: 1800, fuel_rate: 4, speed },
    ...(i === 1 ? { missing: ["calc_economy"] } : {}),
  })));

  it("is not worked out again in the statistics", async () => {
    const stats = await recordingStatistics(frames(), ["calc_economy"], undefined, true, undefined, true);
    expect(stats.get("calc_economy")).toMatchObject({ count: 2, min: 20, max: 20 });
  });

  it("is a gap in the chart, and a saved value still wins over the worked-out one", async () => {
    const series = await recordedSeries(frames(), ["calc_economy"], () => true);
    expect(series.get("calc_economy")?.v).toEqual([5, null, 5]);
    const saved = session([{ t_ms: 0, values: { rpm: 1800, fuel_rate: 4, speed: 40, calc_economy: 20 } }]);
    expect((await recordedSeries(saved, ["calc_economy"], () => true)).get("calc_economy")?.v).toEqual([20]);
  });
});

describe("recorded chart samples", () => {
  it("separates readings across a long pause even with no intervening frames", async () => {
    const series = await recordedSeries(session([
      { t_ms: 0, values: { rpm: 800 } },
      { t_ms: 200, values: { speed: 0 } },
      { t_ms: 1000, values: { speed: 10 } },
      { t_ms: 1100, values: { rpm: 1200 } },
      { t_ms: 15_200, values: { rpm: 1600 } },
    ]), ["rpm", "speed"], () => true);
    expect(series.get("rpm")?.t).toEqual([0, 1.1, (1.1 + 15.2) / 2, 15.2]);
    expect(series.get("rpm")?.v).toEqual([800, 1200, null, 1600]);
    expect(series.get("speed")).toEqual({ t: [0.2, 1], v: [0, 10] });
  });

  it("keeps peaks and gaps even when both occur within one downsampled bin", async () => {
    const frames = Array.from({ length: 3002 }, (_, i) => ({
      t_ms: i * 100 + (i >= 2 ? 15_000 : 0),
      values: { rpm: i === 1 ? 5400 : 900 },
    }));
    const series = await recordedSeries(session(frames), ["rpm"], () => true);
    const rpm = series.get("rpm")!;
    expect(rpm.t.slice(0, 4)).toEqual([0, 0.1, (0.1 + 15.2) / 2, 15.2]);
    expect(rpm.v.slice(0, 4)).toEqual([900, 5400, null, 900]);
  });

  it("breaks the line when a sensor is explicitly missing, even for a short gap", async () => {
    const data = await recordedSeries(session([
      { t_ms: 0, values: { rpm: 810 } },
      { t_ms: 100, values: {}, missing: ["rpm"] },
      { t_ms: 200, values: {}, missing: ["rpm"] },
      { t_ms: 300, values: { rpm: 830 } },
    ]), ["rpm"], () => true);
    expect(data.get("rpm")).toEqual({ t: [0, 0.1, 0.3], v: [810, null, 830] });
  });

  it("keeps consecutive missing intervals separated by a reading in the same bin", async () => {
    const frames = Array.from({ length: 6001 }, (_, i): Session["frames"][number] => ({
      t_ms: i * 100,
      values: i === 1 || i === 3 ? {} : { rpm: 800 + i },
      ...(i === 1 || i === 3 ? { missing: ["rpm"] } : {}),
    }));
    const data = await recordedSeries(session(frames), ["rpm"], () => true);
    expect(data.get("rpm")?.v.slice(0, 5)).toEqual([800, null, 802, null, 804]);
  });
});

describe("overlay mode and sync cleanup", () => {
  it("limits overlaid series and independent Y axes to at most 3", () => {
    const keys = ["rpm", "speed", "coolant_temp", "throttle", "engine_load"];
    expect(MAX_OVERLAY_SERIES).toBe(3);
    expect(overlayKeys(keys)).toEqual(["rpm", "speed", "coolant_temp"]);

    const cfg = buildOverlayConfig(keys, {
      viewing: true,
      axisColor: "#8ea0bd",
      gridColor: "rgba(142,160,189,0.15)",
      colors: ["#22d3ee", "#a78bfa", "#f59e0b", "#34d399"],
      timeLabel: "Time",
      timeValue: (v) => (v == null ? "—" : String(v)),
      labelOf: (k) => k.toUpperCase(),
      unitOfKey: (k) => (k === "rpm" ? "rpm" : k === "speed" ? "km/h" : "°C"),
      decimalsOf: () => 0,
    });

    expect(cfg.keys).toEqual(["rpm", "speed", "coolant_temp"]);
    expect(cfg.series).toHaveLength(4); // x + 3 Y series
    expect(cfg.axes).toHaveLength(4); // x + 3 independent Y axes
    expect(Object.keys(cfg.scales)).toEqual(["x", "y0", "y1", "y2"]);
    expect(cfg.series.slice(1).map((s) => s.scale)).toEqual(["y0", "y1", "y2"]);
    expect(cfg.axes.slice(1).map((a) => a.scale)).toEqual(["y0", "y1", "y2"]);
    expect(cfg.axes.slice(1).map((a) => a.side)).toEqual([3, 1, 1]);
  });

  it("filters speed spikes for derived economy, warms up across a window boundary, and breaks series on missing inputs", async () => {
    const fuelSession: Session = {
      ...session([
        { t_ms: 0, values: { rpm: 1500, fuel_rate: 4, speed: 40 } },
        { t_ms: 19_000, values: { rpm: 1800, fuel_rate: 5, speed: 40 } }, // inside [min - 12s, min) warmup window
        { t_ms: 21_000, values: { speed: 42 } },
        { t_ms: 22_000, values: { fuel_rate: 5, speed: 255 } }, // impossible spike (> 15 m/s²)
        { t_ms: 23_500, values: { speed: 42 } },
        { t_ms: 24_500, values: {}, missing: ["fuel_rate"] },
      ]),
    };
    const windowStats = await recordingStatistics(fuelSession, ["calc_fuel_flow", "calc_economy"], { min: 21, max: 24.5 });
    expect(windowStats.get("calc_fuel_flow")?.count).toBe(1); // fuel_rate touched at t=22
    expect(windowStats.get("calc_economy")?.count).toBe(2); // t=21 (warmed up from 19s) and t=23.5; t=22 spike dropped
    expect(windowStats.get("calc_economy")?.max).toBeCloseTo(42 / 5, 5);

    const series = await recordedSeries(fuelSession, ["calc_economy"], () => true, { min: 21, max: 25 });
    const eco = series.get("calc_economy")!;
    expect(eco.v).not.toContain(255 / 5);
    expect(eco.v.at(-1)).toBeNull();
  });

  it("extracts full-session stats from RecordingReport only when Rust median and bounds are present", () => {
    const rep = {
      stats: [
        { key: "calc_fuel_flow", unit: "L/h", min: 0.8, avg: 4.5, max: 12.0, count: 50, p05: 1.0, p95: 9.5, std_dev: 2.1, median: 4.2 },
        { key: "legacy_rpm", unit: "rpm", min: 800, avg: 1500, max: 3000, count: 50, p05: 850, p95: 2500, std_dev: 400 },
      ],
    } as Pick<RecordingReport, "stats">;
    const map = reportStatistics(rep);
    expect(map?.get("calc_fuel_flow")).toEqual({
      count: 50, min: 0.8, max: 12.0, mean: 4.5, median: 4.2, deviation: 2.1, p5: 1.0, p95: 9.5,
    });
    expect(map?.has("legacy_rpm")).toBe(false);
  });

  it("unsubscribes and destroys all plots on sync cleanup", () => {
    const sync = uPlot.sync("obd-charts-test");
    const destroyA = vi.fn();
    const destroyB = vi.fn();
    const plotA = { destroy: destroyA } as unknown as uPlot;
    const plotB = { destroy: destroyB } as unknown as uPlot;
    sync.sub(plotA);
    sync.sub(plotB);
    expect(sync.plots).toHaveLength(2);

    cleanupPlots([plotA, plotB], sync);

    expect(sync.plots).toHaveLength(0);
    expect(destroyA).toHaveBeenCalledTimes(1);
    expect(destroyB).toHaveBeenCalledTimes(1);
  });
});

describe("live chart conversion and the kept readings (I-3)", () => {
  it("converts only the new readings and redoes everything when the unit changes", () => {
    const s = { t: [0, 1, 2], v: [10, null, 30] as (number | null)[] };
    const convert = vi.fn((v: number) => v * 2);
    expect(displaySeries(s, "°F", convert)).toEqual([20, null, 60]);
    expect(convert).toHaveBeenCalledTimes(2);
    s.t.push(3);
    s.v.push(40);
    expect(displaySeries(s, "°F", convert)).toEqual([20, null, 60, 80]);
    expect(convert).toHaveBeenCalledTimes(3);
    expect(displaySeries(s, "°C", (v) => v)).toEqual([10, null, 30, 40]);
  });

  it("converts again when old readings were dropped", () => {
    const s = { t: [0, 1, 2], v: [1, 2, 3] as (number | null)[] };
    displaySeries(s, "x", (v) => v);
    s.t.splice(0, 1);
    s.v.splice(0, 1);
    s.t.push(3);
    s.v.push(4);
    expect(displaySeries(s, "x", (v) => v)).toEqual([2, 3, 4]);
  });

  it("marks a live series only after it lost its oldest readings", () => {
    resetDisplayedReadings();
    for (let i = 0; i < MAX_POINTS; i++) pushFrame({ t_ms: i * 100, values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 10 });
    expect(historyTrimmed(state.history.get("rpm"))).toBe(false);
    for (let i = MAX_POINTS; i < MAX_POINTS + 600; i++) pushFrame({ t_ms: i * 100, values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 10 });
    const s = state.history.get("rpm")!;
    expect(historyTrimmed(s)).toBe(true);
    expect(seriesMinutes(s)).toBe(Math.round((s.t.at(-1)! - s.t[0]) / 60));
    expect(historyTrimmed(undefined)).toBe(false);
  });
});
