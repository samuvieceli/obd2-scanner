import { describe, expect, it } from "vitest";
import { fuelCoverage } from "./fuel-coverage";
import { analyze, applyCuts, compare, economySeries, fuelPerRow, journeyInputs, keepOnly, logFromFrames, seriesOf, winner, advantage, type JourneyLog } from "./journey";

const KEYS = ["speed", "rpm", "engine_load", "throttle", "coolant_temp", "stft_b1", "ltft_b1", "closed_loop_b1"];

type Sample = Partial<Record<(typeof KEYS)[number], number>> & { lph?: number };

/** A log from one sample per second. */
function log(samples: Sample[]): JourneyLog {
  return { keys: KEYS, rows: samples.map((s, i) => [i, s.lph ?? null, ...KEYS.map((k) => s[k] ?? null)]) };
}

const repeat = (n: number, s: Sample): Sample[] => Array.from({ length: n }, () => ({ ...s }));
const warm = { coolant_temp: 90, closed_loop_b1: 1, stft_b1: 1, ltft_b1: 2 };
const idle = (n: number) => repeat(n, { speed: 0, rpm: 800, engine_load: 25, throttle: 12, lph: 0.8, ...warm });
const cruise = (n: number, speed: number, lph: number) => repeat(n, { speed, rpm: speed * 25, engine_load: 40, throttle: 20, lph, ...warm });

describe("trip analysis", () => {
  it("reads what the analysis needs and the best fuel calculation the car allows", () => {
    const has = (k: string) => ["speed", "rpm", "maf", "intake_map", "intake_temp", "coolant_temp"].includes(k);
    expect(journeyInputs(has)).toEqual(["speed", "rpm", "coolant_temp", "maf"]);
    const mapOnly = (k: string) => ["speed", "rpm", "intake_map", "intake_temp"].includes(k);
    expect(journeyInputs(mapOnly)).toEqual(["speed", "rpm", "intake_map", "intake_temp"]);
  });

  it("reads the battery during a trip, so the summary can judge the alternator", () => {
    const has = (k: string) => ["speed", "rpm", "maf", "battery_voltage"].includes(k);
    expect(journeyInputs(has)).toEqual(["speed", "rpm", "battery_voltage", "maf"]);
  });

  it("adds up distance, fuel and economy, split by stopped, city and road", () => {
    // 10 min stopped, 30 min at 40 km/h (20 km), 30 min at 100 km/h (50 km).
    const a = analyze(log([...idle(600), ...cruise(1800, 40, 2.5), ...cruise(1800, 100, 5)]));
    expect(a.distanceKm).toBeCloseTo(70, 0);
    expect(a.idle.timeS).toBeCloseTo(600, -1);
    expect(a.city.distanceKm).toBeCloseTo(20, 0);
    expect(a.road.distanceKm).toBeCloseTo(50, 0);
    // 0.133 L stopped + 1.25 L city + 2.5 L road.
    expect(a.fuelL).toBeCloseTo(3.88, 1);
    expect(a.city.kmPerL).toBeCloseTo(16, 0);
    expect(a.road.kmPerL).toBeCloseTo(20, 0);
    expect(a.kmPerL).toBeCloseTo(70 / 3.88, 0);
    expect(a.avgMovingKmh).toBeCloseTo(70, 0);
    expect(a.bands.map((b) => b.from)).toEqual([40, 100]);
    expect(a.bestBand?.from).toBe(100);
  });

  it("leaves gaps out (program closed, link lost)", () => {
    const l = log(cruise(600, 60, 3));
    // A 2-hour hole in the middle.
    for (let i = 300; i < l.rows.length; i++) l.rows[i][0] = (l.rows[i][0] as number) + 7200;
    const a = analyze(l);
    expect(a.runningS).toBeCloseTo(598, 0);
    expect(a.distanceKm).toBeCloseTo(10, 0);
  });

  it("leaves short recording pauses out of distance and does not hold fuel across them", () => {
    const l = log([...cruise(2, 36, 3), ...cruise(2, 36, NaN)]);
    l.breaks = [2];
    expect(fuelPerRow(l)).toEqual([3, 3, undefined, undefined]);
    expect(analyze(l)).toMatchObject({ distanceKm: 0.02, runningS: 2, gapS: 1 });

    const trimmed = applyCuts(l, [[2, 2]]);
    expect(trimmed.breaks).toEqual([2]);
    expect(analyze(trimmed)).toMatchObject({ distanceKm: 0.01, runningS: 1, gapS: 2 });
  });

  it("does not call a part the person cut out missing data", () => {
    const l = log(cruise(600, 60, 3));
    expect(analyze(applyCuts(l, [[100, 400]])).gapS).toBeLessThan(3);
    // Overlapping cuts count each second once; a real hole still shows.
    expect(analyze(applyCuts(l, [[100, 300], [200, 400]])).gapS).toBeLessThan(3);
    for (let i = 500; i < l.rows.length; i++) l.rows[i][0] = (l.rows[i][0] as number) + 120;
    expect(analyze(applyCuts(l, [[100, 300], [200, 400]])).gapS).toBeCloseTo(123, 0);
  });

  it("shows no fuel numbers when the car gives nothing to calculate them from", () => {
    const a = analyze(log(cruise(300, 60, NaN).map((s) => ({ ...s, lph: undefined }))));
    expect(a.fuelL).toBeUndefined();
    expect(a.kmPerL).toBeUndefined();
    expect(a.distanceKm).toBeCloseTo(5, 0);
  });

  it("uses only covered distance for economy when RPM and flow disappear", () => {
    const l = log([...cruise(181, 100, 10), ...repeat(180, { speed: 100 })]);
    const a = analyze(l);
    expect(a.distanceKm).toBeCloseTo(10);
    expect(a.fuelKm).toBeCloseTo(5);
    expect(a.fuelL).toBeCloseTo(0.5);
    expect(a.kmPerL).toBeCloseTo(10);
    expect(a.road.kmPerL).toBeCloseTo(10);
    expect(economySeries(l, 360).v[0]).toBeCloseTo(10);
  });

  it("leaves a lone 255 km/h sample out of the economy chart, like the analysis and the totals", () => {
    const samples = cruise(120, 100, 10);
    samples[60] = { ...samples[60], speed: 255 };
    const l = log(samples);
    const a = analyze(l);
    // Chart window over the whole trip: same km/L as the summary (100 km/h at 10 L/h = 10 km/L).
    expect(a.kmPerL).toBeCloseTo(10);
    expect(economySeries(l, 119).v[0]).toBeCloseTo(a.kmPerL!, 5);
  });

  it("counts measured fuel cut and confirmed engine-off movement as zero, while leaving missing readings out", () => {
    const l = log([...cruise(181, 100, 10), ...cruise(60, 100, 0), ...repeat(60, { speed: 100, rpm: 0 }), ...repeat(60, { speed: 100 })]);
    const a = analyze(l);
    expect(a.distanceKm).toBeCloseTo(10);
    expect(a.fuelKm).toBeCloseTo(100 / 12);
    expect(a.fuelL).toBeCloseTo(0.5);
  });

  it("points at long idling and at fast road driving", () => {
    const a = analyze(log([...idle(900), ...cruise(1200, 90, 4.5), ...cruise(1200, 120, 8)]));
    const ids = a.tips.map((t) => t.id);
    expect(ids).toContain("idle");
    expect(ids).toContain("fast");
    const fast = a.tips.find((t) => t.id === "fast")!;
    // 20 km/L at 90 against 15 km/L at 120: 25% worse.
    expect(fast.params.pct).toBe(25);
  });

  it("counts hard accelerations and braking once per manoeuvre", () => {
    const s: Sample[] = [...cruise(5, 20, 2)];
    for (const v of [32, 44, 56]) s.push({ ...cruise(1, v, 6)[0] }); // +12 km/h per second
    s.push(...cruise(10, 56, 3));
    for (const v of [40, 24]) s.push({ ...cruise(1, v, 0.5)[0] }); // −16 km/h per second
    s.push(...cruise(5, 24, 2));
    const a = analyze(log(s));
    expect(a.hardAccels).toBe(1);
    expect(a.hardBrakes).toBe(1);
  });

  it("measures the time slowing down in gear and at high engine speed", () => {
    const coast = repeat(120, { speed: 60, rpm: 2000, engine_load: 5, throttle: 12, lph: 0.6, ...warm });
    const revs = repeat(120, { speed: 80, rpm: 4200, engine_load: 70, throttle: 60, lph: 9, ...warm });
    const a = analyze(log([...idle(30), ...cruise(360, 60, 3), ...coast, ...revs]));
    expect(a.coastShare).toBeCloseTo(120 / 600, 1);
    expect(a.highRpmShare).toBeCloseTo(120 / 630, 1);
    expect(a.tips.map((t) => t.id)).toEqual(expect.arrayContaining(["coasting", "highRpm"]));

    // When load/throttle are missing for part of moving time, coastShare divides by coastKnownS, not movingS.
    const noLoad = repeat(600, { speed: 60, rpm: 2000, lph: 3, ...warm });
    const partialCoast = analyze(log([...coast, ...noLoad]));
    expect(partialCoast.coastShare).toBeCloseTo(1, 2);
  });

  it("follows the warm-up and the fuel used with a cold engine", () => {
    const s: Sample[] = [];
    for (let i = 0; i < 900; i++) s.push({ speed: 40, rpm: 1800, engine_load: 35, lph: 3, coolant_temp: 25 + i / 15, closed_loop_b1: 0 });
    s.push(...cruise(600, 40, 2));
    const a = analyze(log(s));
    expect(a.coolantStart).toBe(25);
    // 70 °C after (70 − 25) × 15 = 675 s.
    expect(a.warmupS).toBeCloseTo(675, -1);
    expect(a.cold.timeS).toBeCloseTo(675, -1);
    expect(a.tips.map((t) => t.id)).toContain("cold");
  });

  it("warns about overheating only when it lasts, not for one odd reading", () => {
    const spike = [...cruise(60, 60, 3), { ...cruise(1, 60, 3)[0], coolant_temp: 112 }, ...cruise(60, 60, 3)];
    expect(analyze(log(spike)).tips.map((t) => t.id)).not.toContain("hot");
    const hot = [...cruise(60, 60, 3), ...repeat(10, { ...cruise(1, 60, 3)[0], coolant_temp: 110 }), ...cruise(60, 60, 3)];
    const a = analyze(log(hot));
    expect(a.hotS).toBe(9);
    expect(a.tips.find((t) => t.id === "hot")?.params).toEqual({ c: 110 });
  });

  it("does not infer continuous temperature or warm-up across missing data", () => {
    const keys = ["coolant_temp"];
    const noSamples = analyze({ keys, rows: [[0, 1, 108], [60, 1, 108]] });
    const noTemperature = analyze({ keys, rows: [[0, 1, 108], [1, 1, null], [6, 1, 108]] });
    for (const result of [noSamples, noTemperature]) {
      expect(result.hotS).toBe(0);
      expect(result.tips.map((tip) => tip.id)).not.toContain("hot");
    }
    const warmAfterGap = analyze({ keys, rows: [[0, 1, 65], [300, 1, 71]] });
    expect(warmAfterGap.gapS).toBe(300);
    expect(warmAfterGap.warmupS).toBeUndefined();
  });

  it("flags a lean mixture only with a warm engine in closed loop", () => {
    const lean = repeat(300, { speed: 60, rpm: 2000, engine_load: 40, lph: 3, coolant_temp: 90, closed_loop_b1: 1, stft_b1: 8, ltft_b1: 9 });
    // Open loop samples with wild trims are ignored.
    const open = repeat(300, { speed: 60, rpm: 2000, engine_load: 40, lph: 3, coolant_temp: 90, closed_loop_b1: 0, stft_b1: -20, ltft_b1: 0 });
    const a = analyze(log([...lean, ...open]));
    expect(a.trimAvg).toBeCloseTo(17, 0);
    expect(a.tips.find((t) => t.id === "mixtureLean")?.level).toBe("info");
    expect(analyze(log(cruise(300, 60, 3))).trimAvg).toBeCloseTo(3, 0);
  });

  it("compares with the car's usual economy", () => {
    const a = analyze(log(cruise(1800, 80, 4)), { avgKmPerL: 16 });
    // 20 km/L against 16: 25% better.
    expect(a.vsAverage).toBeCloseTo(25, 0);
    expect(a.tips[0].id).toBe("betterThanUsual");
  });

  it("gives economy minute by minute and thins long series keeping peaks", () => {
    const l = log(cruise(600, 60, 3));
    const e = economySeries(l);
    expect(e.v.length).toBeGreaterThanOrEqual(9);
    expect(e.v[0]).toBeCloseTo(20, 0);
    const big = log([...cruise(3000, 50, 3), { ...cruise(1, 150, 3)[0] }, ...cruise(3000, 50, 3)]);
    const s = seriesOf(big, "speed", 200);
    expect(s.v.length).toBeLessThanOrEqual(200);
    expect(Math.max(...s.v)).toBe(150);

    // Resets window on explicit breaks and large time gaps (> MAX_STEP_S) so gaps never create mid-gap points.
    const withGap = log(cruise(120, 60, 3));
    for (let i = 60; i < withGap.rows.length; i++) withGap.rows[i][0] = (withGap.rows[i][0] as number) + 3600;
    const eg = economySeries(withGap, 50);
    expect(eg.t.every((t) => t < 60 || t > 3660)).toBe(true);

    const withBreak = log(cruise(80, 60, 3));
    withBreak.breaks = [20];
    expect(economySeries(withBreak, 50).t.every((t) => t > 20)).toBe(true);
  });

  it("turns recording frames into one sample per second, keeping values that came in other frames", () => {
    const frames = [];
    for (let i = 0; i < 40; i++) {
      // Two frames per second; speed and rpm come in alternate frames.
      frames.push({ t_ms: 10_000 + i * 500, values: i % 2 ? { rpm: 2000, maf: 10 } : { speed: 50 } });
    }
    const l = logFromFrames(frames, (v) => (v.maf !== undefined ? v.maf * 0.3 : undefined));
    expect(l.keys).toEqual(["speed", "rpm", "maf"]);
    expect(l.rows.length).toBe(20);
    expect(l.rows[0][0]).toBe(0);
    expect(l.rows[5]).toEqual([5, 3, 50, 2000, 10]);
  });

  it("cuts parts out of a trip: keeping one stretch or taking a stop out", () => {
    const l = log([...cruise(600, 60, 3), ...idle(300), ...cruise(600, 100, 5)]);
    // Take the 5-minute stop out.
    const noStop = analyze(applyCuts(l, [[600, 899]]));
    expect(noStop.idle.timeS).toBeLessThan(5);
    expect(noStop.distanceKm).toBeCloseTo(26.7, 0);
    // Keep only the road part.
    const road = analyze(applyCuts(l, keepOnly(900, 1499, 1499)));
    expect(road.distanceKm).toBeCloseTo(16.7, 0);
    expect(road.city.distanceKm).toBe(0);
    expect(applyCuts(l, undefined)).toBe(l);
  });

  it("shows partial economy and suppresses a winner when speed or fuel readings are missing", () => {
    const complete = analyze(log(cruise(1201, 60, 8)));
    const partial = analyze(log(cruise(1201, 60, 4).map((sample, i) => i < 240 ? sample : { ...sample, lph: undefined })));
    const rows = compare(complete, partial);
    for (const id of ["economy", "cityEconomy"]) {
      const row = rows.find((item) => item.id === id)!;
      expect(row.a).toBeCloseTo(7.5);
      expect(row.b).toBeCloseTo(15);
      expect(row.coverage?.a).toBe(1);
      expect(row.coverage?.b).toBeCloseTo(239 / 1200);
      expect(winner(row)).toBeNull();
      expect(advantage(row)).toBeUndefined();
    }
    const missingSpeed = analyze(log(cruise(1201, 60, 4).map((sample, i) => i < 240 ? sample : { ...sample, speed: undefined })));
    const economy = compare(complete, missingSpeed).find((item) => item.id === "economy")!;
    expect(fuelCoverage(missingSpeed.fuelReadS, missingSpeed.fuelDueS)).toBe("complete");
    expect(economy.coverage?.b).toBeCloseTo(239 / 1200);
    expect(winner(economy)).toBeNull();
  });

  it("compares two trips and says which did better", () => {
    const a = analyze(log(cruise(1800, 80, 5))); // 16 km/L
    const b = analyze(log(cruise(1800, 80, 4))); // 20 km/L
    const rows = compare(a, b, 30, 24);
    const eco = rows.find((r) => r.id === "economy")!;
    expect(eco.a).toBeCloseTo(16);
    expect(winner(eco)).toBe("b");
    expect(advantage(eco)).toBeCloseTo(25);
    const perKm = rows.find((r) => r.id === "costPerKm")!;
    expect(winner(perKm)).toBe("b");
    // R$ 24 against R$ 30 for the same distance: 20% cheaper.
    expect(advantage(perKm)).toBeCloseTo(20);
    // Neither is better at distance: no winner.
    expect(winner(rows.find((r) => r.id === "distance")!)).toBeNull();
  });
});

describe("fuel reading coverage of a trip", () => {
  /** Engine running, car stopped, flow not read (null in the log). */
  const idleNoFlow = (n: number) => repeat(n, { speed: 0, rpm: 800, engine_load: 25, throttle: 12, ...warm });

  it("counts a fully read trip as whole", () => {
    const a = analyze(log([...idle(300), ...cruise(600, 60, 4)]));
    expect(a.fuelDueS).toBeCloseTo(899, 0);
    expect(a.fuelReadS).toBeCloseTo(a.fuelDueS, 5);
    expect(fuelCoverage(a.fuelReadS, a.fuelDueS)).toBe("complete");
  });

  it("detects a flow gap while the car stands still, which adds no distance", () => {
    // 10 min cruising with flow, then 10 min stopped with the engine on and no flow reading.
    const a = analyze(log([...cruise(600, 60, 4), ...idleNoFlow(600)]));
    // The distance check alone would call this whole: every kilometre had a reading.
    expect(a.fuelKm).toBeCloseTo(a.distanceKm, 5);
    expect(fuelCoverage(a.fuelReadS, a.fuelDueS)).toBe("partial");
    expect(a.fuelReadS / a.fuelDueS).toBeCloseTo(0.5, 1);
  });

  it("detects a trip computer switched on halfway through the drive", () => {
    const noFlow = repeat(600, { speed: 60, rpm: 1800, engine_load: 40, throttle: 20, ...warm });
    const a = analyze(log([...noFlow, ...cruise(600, 60, 4)]));
    expect(fuelCoverage(a.fuelReadS, a.fuelDueS)).toBe("partial");
    // The litres are only the second half's.
    expect(a.fuelL).toBeCloseTo(0.67, 1);
  });

  it("treats a flow of exactly zero as a reading, and a missing flow as a gap", () => {
    // Fuel cut-off while coasting: 0 L/h is a valid reading.
    const zero = analyze(log([...cruise(300, 60, 4), ...cruise(300, 60, 0)]));
    expect(zero.fuelReadS).toBeCloseTo(zero.fuelDueS, 5);
    expect(fuelCoverage(zero.fuelReadS, zero.fuelDueS)).toBe("complete");
    // The same seconds with no value at all are not.
    const missing = analyze(log([...cruise(300, 60, 4), ...repeat(300, { speed: 60, rpm: 1800, ...warm })]));
    expect(fuelCoverage(missing.fuelReadS, missing.fuelDueS)).toBe("partial");
  });

  it("does not expect a reading while the engine is known to be off", () => {
    const a = analyze(log([...idle(300), ...repeat(300, { speed: 0, rpm: 0, coolant_temp: 90 })]));
    expect(a.fuelDueS).toBeCloseTo(299, 0);
    expect(fuelCoverage(a.fuelReadS, a.fuelDueS)).toBe("complete");
  });

  it("hides the totals when the flow was almost never read", () => {
    const a = analyze(log(repeat(600, { speed: 50, rpm: 1500, ...warm })));
    expect(a.fuelL).toBeUndefined();
    expect(a.fuelReadS).toBe(0);
    const mostlyMissing = analyze(log([...cruise(60, 50, 3), ...repeat(540, { speed: 50, rpm: 1500, ...warm })]));
    expect(fuelCoverage(mostlyMissing.fuelReadS, mostlyMissing.fuelDueS)).toBe("none");
  });

  it("leaves litres and cost of a partly read trip out of a comparison", () => {
    const whole = analyze(log(cruise(600, 60, 4)));
    const partial = analyze(log([...cruise(300, 60, 4), ...idleNoFlow(300)]));
    const rows = compare(whole, partial, 10, 5);
    const row = (id: string) => rows.find((r) => r.id === id);
    expect(row("fuel")).toMatchObject({ a: whole.fuelL, b: undefined });
    expect(row("cost")).toMatchObject({ a: 10, b: undefined });
    expect(row("costPerKm")?.b).toBeUndefined();
  });

  it("ignores overheating when the engine is off, skips regressive timestamps in frames, and requires closed loop for trims", () => {
    // Key-on engine-off hot coolant does not increment hotS.
    const keyOnHot = repeat(20, { speed: 0, rpm: 0, lph: 0, coolant_temp: 112 });
    expect(analyze(log(keyOnHot)).hotS).toBeUndefined();

    // Missing closed_loop_b1 is not assumed closed loop for trim averaging.
    const unknownLoop = repeat(40, { speed: 60, rpm: 2000, lph: 4, coolant_temp: 90, stft_b1: 12 });
    expect(analyze(log(unknownLoop)).trimAvg).toBeUndefined();

    // Regressive frame timestamps do not enter the monotonic 1 Hz log.
    const parsed = logFromFrames(
      [
        { t_ms: 0, values: { speed: 40 } },
        { t_ms: 2000, values: { speed: 50 } },
        { t_ms: 1000, values: { speed: 99 } },
        { t_ms: 3000, values: { speed: 60 } },
      ],
      () => undefined,
    );
    expect(parsed.rows.map((r) => r[2])).toEqual([40, 50, 60]);
  });
});
