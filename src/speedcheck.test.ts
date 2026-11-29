import { describe, expect, it } from "vitest";
import { implausibleJump, SpeedFilter, speedSpikes } from "./speedcheck";
import { PerfDetector } from "./perf";
import { analyze, type JourneyLog } from "./journey";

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
