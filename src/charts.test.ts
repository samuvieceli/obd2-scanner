import { describe, expect, it } from "vitest";
import type { Session } from "./api";
import { fitRecordingWindow, recordedSeries } from "./views/charts";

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
  it("fits a section against either end without losing duration", () => {
    expect(fitRecordingWindow(-13, 17, 120)).toEqual({ min: 0, max: 30 });
    expect(fitRecordingWindow(109, 139, 120)).toEqual({ min: 90, max: 120 });
    expect(fitRecordingWindow(10, 40, 14)).toEqual({ min: 0, max: 14 });
    expect(fitRecordingWindow(0, 0, 0)).toEqual({ min: 0, max: 0 });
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
