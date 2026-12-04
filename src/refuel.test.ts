import { describe, expect, it } from "vitest";
import { advanceFill, closeFill, detectMethod, loadFill, observeFill, observeMapFill, saveFill, startFill, type FillResult, type FuelMix } from "./refuel";

/** Drives `km` at 60 km/h burning `baseLph` (at a correction of 1). */
function drive(km: number, baseLph: number | undefined, method: "maf" | "map" = "map") {
  const f = startFill(method, 0);
  for (let i = 0; i < km * 60; i++) advanceFill(f, 1, 60, baseLph);
  return f;
}

function memory() {
  const data = new Map<string, string>();
  return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), removeItem: (k: string) => void data.delete(k) };
}

describe("fuel calculation method", () => {
  it("prefers fuel rate, then MAF, then MAP", () => {
    const has = (keys: string[]) => (k: string) => keys.includes(k);
    expect(detectMethod(has(["fuel_rate", "maf"]))).toBe("pid");
    expect(detectMethod(has(["maf", "rpm", "intake_map", "intake_temp"]))).toBe("maf");
    expect(detectMethod(has(["rpm", "intake_map", "intake_temp"]))).toBe("map");
    expect(detectMethod(has(["rpm", "intake_map"]))).toBeNull();
  });
});

describe("pump calibration", () => {
  it("adds up distance and base litres", () => {
    const f = drive(100, 6); // 100 km at 60 km/h = 100 min at 6 L/h = 10 L
    expect(f.distanceKm).toBeCloseTo(100, 6);
    expect(f.baseL).toBeCloseTo(10, 6);
    expect(f.missingS).toBe(0);
  });

  it("sets the volumetric efficiency from pump and calculated litres", () => {
    const f = drive(300, 6); // 30 L at 100%
    // The pump gave 24 L: the engine fills 80% of the cylinder.
    const { result, correction } = closeFill(f, 24, 0.85, [], 1);
    expect(result.used).toBe(true);
    expect(result.calcL).toBeCloseTo(25.5, 6);
    expect(result.estimate).toBeCloseTo(0.8, 6);
    expect(correction).toBeCloseTo(0.8, 6);
  });

  it("averages accepted MAP fills and does not include MAF or rejected fills", () => {
    const old: FillResult[] = [
      { at: 0, method: "map", distanceKm: 100, pumpL: 0, calcL: 0, estimate: 0.9, used: true },
      { at: 0, method: "map", distanceKm: 100, pumpL: 0, calcL: 0, estimate: 0.6, used: false, reason: "outOfRange" },
      { at: 0, method: "maf", distanceKm: 100, pumpL: 0, calcL: 0, estimate: 1.2, used: true },
    ];
    const { correction } = closeFill(drive(300, 6), 24, 0.85, old);
    expect(correction).toBeCloseTo(0.85, 6);
  });

  it("keeps only the last fills", () => {
    const old: FillResult[] = Array.from({ length: 10 }, () => ({ at: 0, method: "map", distanceKm: 100, pumpL: 0, calcL: 0, estimate: 1.1, used: true }));
    const { correction } = closeFill(drive(100, 6), 9, 0.85, old);
    expect(correction).toBeCloseTo(1.06, 6);
  });

  it("ignores short trips", () => {
    const r = closeFill(drive(30, 6), 2.5, 0.85, []);
    expect(r.result).toMatchObject({ used: false, reason: "short" });
    expect(r.correction).toBeUndefined();
  });

  it("ignores trips with missing readings", () => {
    const f = drive(200, 6);
    for (let i = 0; i < 2000; i++) advanceFill(f, 1, 60, undefined);
    expect(closeFill(f, 15, 0.85, []).result.reason).toBe("gaps");
  });

  it("keeps the existing MAF handling of a long gap and an observed parked interval", () => {
    const interrupted = drive(200, 6, "maf");
    observeFill(interrupted, 1_000, 2_000, 60);
    expect(closeFill(interrupted, 17, 0.85, [], 601_000).result.reason).toBe("gaps");

    const parked = drive(200, 6, "maf");
    observeFill(parked, 1_000, 2_000, 60);
    observeFill(parked, 2_000, 0, 0);
    expect(closeFill(parked, 17, 0.85, [], 601_000).result.used).toBe(true);
  });

  it("refuses results outside the sane range", () => {
    // Pump says 40 L for 20 L at 100%: 200%, so part of the way was not read.
    expect(closeFill(drive(200, 6), 40, 0.85, []).result.reason).toBe("outOfRange");
    // A MAF factor of 95% is fine, 60% is not.
    expect(closeFill(drive(200, 6, "maf"), 19, 1, []).correction).toBeCloseTo(0.95, 6);
    expect(closeFill(drive(200, 6, "maf"), 12, 1, []).result.reason).toBe("outOfRange");
  });

  it("calibrates at 50 km without a previous correction, using the private reference", () => {
    const { result, correction } = closeFill(drive(50, 2.4), 1.6, null, []);
    expect(result.distanceKm).toBeCloseTo(50);
    expect(result.used).toBe(true);
    expect(correction).toBeCloseTo(0.8);
  });

  it("rejects a MAP cycle with a gap even when the other readings would calibrate", () => {
    const f = drive(50, 6);
    observeMapFill(f, { fuel: "auto", region: "br" }, 11_000);
    expect(closeFill(f, 4, null, []).result).toMatchObject({ used: false, reason: "gaps" });
  });

  it("rejects fuel changes during a cycle or since the previous cycle", () => {
    const f = drive(100, 6);
    const gasoline: FuelMix = { fuel: "gasoline", region: "br" };
    const ethanol: FuelMix = { fuel: "ethanol", region: "br" };
    observeMapFill(f, gasoline, 1000);
    expect(closeFill(f, 8, 0.85, [], 2000, { turbo: false, previousMix: ethanol }).result.reason).toBe("fuelChanged");
    observeMapFill(f, ethanol, 2000);
    expect(closeFill(f, 8, 0.85, [], 3000, { turbo: false }).result.reason).toBe("fuelChanged");
    const flex = drive(100, 6);
    observeMapFill(flex, { fuel: "auto", region: "br", ethanol: 30 }, 1000);
    observeMapFill(flex, { fuel: "auto", region: "br", ethanol: 33 }, 2000);
    expect(closeFill(flex, 8, null, [], 2000).result.used).toBe(true);
    observeMapFill(flex, { fuel: "auto", region: "br", ethanol: 88 }, 3000);
    expect(closeFill(flex, 8, null, [], 3000).result.reason).toBe("fuelChanged");
  });

  it("requires confirmation over 25% from the mean and accepts exactly 25%", () => {
    const f = drive(100, 6);
    const previous = closeFill(f, 8, null, []).result;
    expect(closeFill(f, 10, 0.8, [previous]).result.used).toBe(true);
    const pending = closeFill(f, 11, 0.8, [previous]);
    expect(pending.result).toMatchObject({ used: false, reason: "outlier" });
    expect(pending.correction).toBeUndefined();
    expect(closeFill(f, 11, 0.8, [previous], 1, { turbo: false, confirmOutlier: true }).correction).toBeCloseTo(0.95);
  });

  it("accepts up to 180% only with turbo and cannot confirm an out-of-range result", () => {
    const f = drive(100, 6);
    expect(closeFill(f, 16, null, [], 1, { turbo: true }).correction).toBeCloseTo(1.6);
    expect(closeFill(f, 18, null, [], 1, { turbo: true }).correction).toBeCloseTo(1.8);
    expect(closeFill(f, 16, null, [], 1, { turbo: null, confirmOutlier: true }).result.reason).toBe("outOfRange");
    expect(closeFill(f, 18.1, null, [], 1, { turbo: true, confirmOutlier: true }).result.reason).toBe("outOfRange");
  });

  it("is saved per profile and survives bad data", () => {
    const store = memory();
    const f = drive(10, 6);
    saveFill("car", f, store);
    expect(loadFill("car", store)).toEqual(f);
    expect(loadFill("other", store)).toBeNull();
    saveFill("car", null, store);
    expect(loadFill("car", store)).toBeNull();
    store.setItem("fill:car", "{\"method\":\"x\"}");
    expect(loadFill("car", store)).toBeNull();
  });
});

describe("passo máximo", () => {
  it("conta passos de até 10 s, como as viagens (adaptador lento)", () => {
    const f = startFill("map", 0);
    for (let i = 0; i < 10; i++) advanceFill(f, 10, 60, 5);
    expect(f.timeS).toBe(100);
    advanceFill(f, 11, 60, 5);
    expect(f.timeS).toBe(100);
  });
});
