import { describe, expect, it } from "vitest";
import { implausibleJump, SpeedFilter, speedSpikes } from "./speedcheck";
import { PerfDetector } from "./perf";
import { analyze, logFromFrames, type JourneyLog } from "./journey";
import { Drive } from "./summary";

describe("speed plausibility", () => {
  it("tells a real change of speed from a reading error", () => {
    expect(implausibleJump(0, 8, 0.1)).toBe(false); // small steps always pass
    expect(implausibleJump(50, 90, 1)).toBe(false); // 11 m/s²: a very hard brake/launch, possible
    expect(implausibleJump(60, 255, 1)).toBe(true);
    expect(implausibleJump(100, 0, 0.5)).toBe(true);
  });

  it("live: drops one glitch, follows a jump that stays", () => {
    const f = new SpeedFilter();
    expect(f.push(0, 60)).toBe(60);
    expect(f.push(1, 255)).toBeUndefined();
    expect(f.push(2, 61)).toBe(61);
    expect(f.push(3, 0)).toBeUndefined();
    expect(f.push(4, 0)).toBe(0); // still 0: the car really is stopped (or the old value was wrong)
  });

  it("live: a cached speed repeated by another sensor's frame is judged once", () => {
    const f = new SpeedFilter();
    expect(f.push(0, 40, 0)).toBe(40);
    expect(f.push(1, 255, 1)).toBeUndefined(); // new sample: glitch
    expect(f.push(2, 255, 1)).toBeUndefined(); // RPM-only frame, same cached sample: still the glitch
    expect(f.push(3, 40, 3)).toBe(40); // new sample
    // a good speed repeated from the cache stays good and does not move the reference
    expect(f.push(4, 40, 3)).toBe(40);
    // without the read time every call is a new sample (old behaviour)
    const g = new SpeedFilter();
    g.push(0, 40);
    expect(g.push(1, 255)).toBeUndefined();
    expect(g.push(2, 255)).toBe(255);
  });

  it("recording: the spike and its cached repeat leave the trip log, like a live trip", () => {
    const frames: { t_ms: number; values: Record<string, number> }[] = [
      { t_ms: 0, values: { speed: 40, rpm: 1500 } },
      { t_ms: 1000, values: { speed: 40, rpm: 1500 } },
      { t_ms: 2000, values: { speed: 255, rpm: 1500 } },
      { t_ms: 3000, values: { rpm: 1500 } }, // RPM only: the cached 255 is still there
      { t_ms: 4000, values: { speed: 40, rpm: 1500 } },
      { t_ms: 5000, values: { speed: 40, rpm: 1500 } },
    ];
    const log = logFromFrames(frames, () => undefined);
    const i = log.keys.indexOf("speed") + 2;
    expect(log.rows.map((r) => r[i])).toEqual([40, 40, null, null, 40, 40]);
    expect(analyze(log).distanceKm).toBeCloseTo((3 * 40) / 3600, 6);
  });

  it("recording: a frame that repeats the cached speed (with its age) does not make the spike look new", () => {
    const frames: { t_ms: number; speed_age_ms?: number; values: Record<string, number> }[] = [
      { t_ms: 0, values: { speed: 40, rpm: 1500 } },
      { t_ms: 1000, values: { speed: 40, rpm: 1500 } },
      { t_ms: 2000, values: { speed: 255, rpm: 1500 } },
      { t_ms: 3000, speed_age_ms: 1000, values: { speed: 255, rpm: 1500 } },
      { t_ms: 4000, speed_age_ms: 2000, values: { speed: 255, rpm: 1500 } },
      { t_ms: 5000, values: { speed: 40, rpm: 1500 } },
    ];
    const log = logFromFrames(frames, () => undefined);
    const i = log.keys.indexOf("speed") + 2;
    expect(log.rows.map((r) => r[i])).toEqual([40, 40, null, null, null, 40]);
  });

  it("drive summary: the spike is not counted twice by a frame of another sensor", () => {
    const d = new Drive();
    for (let i = 0; i < 130; i++) {
      const spike = i === 60 || i === 61; // 61 is an RPM-only frame repeating the cached 255
      d.push(i === 0 ? 0 : 1, { speed: spike ? 255 : 40, rpm: 1500 }, undefined, 0, i === 61 ? 60 : i);
    }
    const s = d.finish("disconnected", 0)!;
    expect(s.maxSpeed).toBe(40);
    // 129 intervals at 40 km/h, minus the two skipped ones
    expect(s.distanceKm).toBeCloseTo((127 * 40) / 3600, 6);
  });

  it("log: finds isolated spikes only", () => {
    const t = [0, 1, 2, 3, 4, 5];
    expect([...speedSpikes(t, [60, 61, 255, 62, undefined, 63])]).toEqual([2]);
    expect([...speedSpikes(t, [0, 10, 20, 30, 40, 50])]).toEqual([]);
  });

  it("a 255 km/h glitch does not finish a 0-100 run", () => {
    const d = new PerfDetector();
    const out = [];
    for (let i = 0; i <= 60; i++) {
      const t = i / 2;
      const real = t < 3 ? 0 : Math.min(130, (t - 3) * 12.5); // 0-100 in 8 s
      out.push(...d.push(t, t === 4 ? 255 : real));
    }
    const r = out.filter((x) => x.test === "0-100");
    expect(r).toHaveLength(1);
    expect(r[0].timeS).toBeGreaterThan(7.5);
  });

  it("trip: a glitch does not change top speed, and missing fuel data does not inflate km/L", () => {
    const keys = ["speed", "rpm"];
    const rows: (number | null)[][] = [];
    for (let i = 0; i < 600; i++) {
      const fuelKnown = i % 3 !== 0 || i < 300; // flow missing for long stretches in the 2nd half
      rows.push([i * 1, fuelKnown ? 3 : null, i === 100 ? 255 : 40, 2000]);
    }
    // Make the gaps longer than the hold time: blank 20 s blocks.
    for (let i = 300; i < 600; i++) if (Math.floor(i / 20) % 2 === 0) rows[i][1] = null;
    const a = analyze({ keys, rows } as JourneyLog);
    expect(a.maxSpeed).toBe(40);
    expect(a.hardAccels).toBe(0);
    // True economy: 40 km/h at 3 L/h = 13.3 km/L.
    expect(a.kmPerL).toBeCloseTo(13.3, 0);
    expect(a.fuelKm).toBeLessThan(a.distanceKm);
  });
});
