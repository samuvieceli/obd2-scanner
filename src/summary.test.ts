import { describe, expect, it } from "vitest";
import { analyze } from "./journey";
import { fuelCoverage } from "./fuel-coverage";
import { Drive, MIN_DRIVE_S, STOP_HOLD_S, VoltageAverage } from "./summary";

function drive(d: Drive, seconds: number, v: Record<string, number>, lph?: number) {
  let out;
  for (let i = 0; i < seconds; i++) out = d.push(1, v, lph, 1000) ?? out;
  return out;
}

describe("post-trip summary", () => {
  it.each([119, 120])("uses engine-running seconds for the automatic history boundary (%i)", (seconds) => {
    const d = new Drive();
    drive(d, seconds, { rpm: 800, speed: 0 });
    const summary = d.finish("disconnected");
    expect(summary?.runningS).toBe(seconds === 120 ? 120 : undefined);
  });

  it("adds moving and idle time, distance, fuel and peaks", () => {
    const d = new Drive();
    d.push(0, { rpm: 800, speed: 0 });
    drive(d, 60, { rpm: 800, speed: 0, coolant_temp: 70, battery_voltage: 14.2 }, 0.6);
    drive(d, 120, { rpm: 2500, speed: 60, coolant_temp: 92, battery_voltage: 13.9 }, 6);
    d.noteAlert("coolant_temp");
    d.noteAlert("coolant_temp");
    expect(drive(d, STOP_HOLD_S - 1, { rpm: 0, speed: 0 })).toBeUndefined();
    const s = drive(d, 2, { rpm: 0, speed: 0 })!;
    expect(s.reason).toBe("engine_off");
    expect(s.runningS).toBe(180);
    expect(s.idleS).toBe(60);
    expect(s.movingS).toBe(119); // the dropped first moving sample
    // 0 → 60 km/h in one second is impossible: that first sample is dropped.
    expect(s.distanceKm).toBeCloseTo(2, 1);
    expect(s.fuelL).toBeCloseTo(0.01 + 0.2, 5);
    expect(s.avgMovingKmh).toBeCloseTo(60, 0);
    expect(s.maxRpm).toBe(2500);
    expect(s.maxCoolant).toBe(92);
    expect(s.minBatteryRunning).toBeCloseTo(13.9, 5);
    expect(s.alerts).toEqual(["coolant_temp"]);
    expect(s.endedAt).toBe(1000);
  });

  it("judges the battery by its 10-second average, not by one low reading", () => {
    const d = new Drive();
    drive(d, 60, { rpm: 800, speed: 0, battery_voltage: 14.0 });
    drive(d, 1, { rpm: 800, speed: 0, battery_voltage: 12.0 }); // a fan switching on
    drive(d, 60, { rpm: 800, speed: 0, battery_voltage: 14.0 });
    const s = drive(d, STOP_HOLD_S + 1, { rpm: 0, speed: 0 })!;
    expect(s.minBatteryRunning).toBeGreaterThan(13.7);
    // The 15 V right after the start (alternator refilling) is not waited for, nor judged.
    const fresh = new Drive();
    drive(fresh, 15, { rpm: 800, speed: 0, battery_voltage: 11.0 });
    drive(fresh, 120, { rpm: 800, speed: 0, battery_voltage: 13.0 });
    expect(drive(fresh, STOP_HOLD_S + 1, { rpm: 0 })!.minBatteryRunning).toBeCloseTo(13.0, 5);
  });

  it("averages only once 10 s are covered and drops older readings", () => {
    const a = new VoltageAverage();
    expect(a.push(0, 14)).toBeUndefined();
    expect(a.push(5, 14)).toBeUndefined();
    expect(a.push(10, 12)).toBeCloseTo(13.333, 2);
    expect(a.push(20, 12)).toBeUndefined();
    expect(a.push(21, undefined)).toBeUndefined();
  });

  it("skips short drives and engine-off frames before the start", () => {
    const d = new Drive();
    expect(drive(d, 10, { rpm: 0 })).toBeUndefined();
    expect(d.started).toBe(false);
    drive(d, MIN_DRIVE_S - 10, { rpm: 800, speed: 0 });
    expect(drive(d, STOP_HOLD_S + 5, { rpm: 0 })).toBeUndefined();
    expect(d.started).toBe(false);
  });

  it("keeps one drive through start-stop pauses and ignores a garbage speed", () => {
    const d = new Drive();
    let out;
    for (let c = 0; c < 10; c++) {
      out = drive(d, 150, { rpm: 1500, speed: 40 }, 3) ?? out;
      out = drive(d, 8, { rpm: 0, speed: 0 }) ?? out;
    }
    d.push(1, { rpm: 1500, speed: 255 }); // one bad reading
    expect(out).toBeUndefined();
    const s = d.finish("disconnected")!;
    expect(s.runningS).toBe(1501);
    expect(s.maxSpeed).toBe(40);
  });

  it("includes electric driving and does not end a hybrid drive while moving", () => {
    const d = new Drive();
    drive(d, 120, { rpm: 1500, speed: 60 }, 6);
    expect(drive(d, 90, { rpm: 0, speed: 60 })).toBeUndefined();
    drive(d, 30, { rpm: 1500, speed: 60 }, 6);
    const s = d.finish("disconnected")!;
    expect(s.movingS).toBe(240);
    expect(s.runningS).toBe(150);
    expect(s.fuelTimeS).toBe(150);
    expect(s.distanceKm).toBeCloseTo(4);
    expect(s.fuelKm).toBeCloseTo(4);
  });

  it("ignores gaps and missing RPM, and ends on disconnect", () => {
    const d = new Drive();
    drive(d, 150, { rpm: 900, speed: 0 });
    d.push(30, { rpm: 900, speed: 0 }); // gap: not counted
    drive(d, 10, { speed: 0 }); // no RPM answer: not a stop
    const s = d.finish("disconnected")!;
    expect(s.runningS).toBe(150);
    expect(s.reason).toBe("disconnected");
    expect(s.avgMovingKmh).toBeUndefined();
    expect(d.finish("disconnected")).toBeUndefined();
  });
});

describe("fuel reading coverage of a drive", () => {
  const finish = (d: Drive) => drive(d, STOP_HOLD_S + 1, { rpm: 0, speed: 0 })!;

  it("is whole when the flow is read all the time, and a flow of 0 counts as read", () => {
    const d = new Drive();
    d.push(0, { rpm: 800, speed: 0 });
    drive(d, 120, { rpm: 2000, speed: 60 }, 5);
    drive(d, 60, { rpm: 1500, speed: 50 }, 0); // fuel cut-off
    const s = finish(d);
    expect(s.fuelTimeS).toBe(180);
    expect(fuelCoverage(s.fuelTimeS, s.runningS)).toBe("complete");
  });

  it("is partial when the trip computer was switched on halfway", () => {
    const d = new Drive();
    d.push(0, { rpm: 800, speed: 0 });
    drive(d, 300, { rpm: 2000, speed: 60 }); // no flow yet
    drive(d, 300, { rpm: 2000, speed: 60 }, 5);
    const s = finish(d);
    expect(s.fuelTimeS).toBe(300);
    expect(s.fuelL).toBeCloseTo(0.42, 2);
    expect(fuelCoverage(s.fuelTimeS, s.runningS)).toBe("partial");
  });

  it("notices a flow gap while the car stands still with the engine on", () => {
    const d = new Drive();
    d.push(0, { rpm: 800, speed: 0 });
    drive(d, 300, { rpm: 2000, speed: 60 }, 5);
    drive(d, 300, { rpm: 800, speed: 0 }); // stopped, flow lost: no distance, but fuel burnt
    const s = finish(d);
    expect(s.fuelKm).toBeCloseTo(s.distanceKm, 5);
    expect(fuelCoverage(s.fuelTimeS, s.runningS)).toBe("partial");
  });

  it("hides the totals when the flow was almost never read", () => {
    const d = new Drive();
    d.push(0, { rpm: 800, speed: 0 });
    drive(d, 590, { rpm: 2000, speed: 60 });
    drive(d, 10, { rpm: 2000, speed: 60 }, 5);
    const s = finish(d);
    expect(fuelCoverage(s.fuelTimeS, s.runningS)).toBe("none");
  });
});

it("uses only moving distance for the moving average in both summaries", () => {
  const d = new Drive();
  const rows = [];
  for (let i = 0; i <= 660; i++) {
    const speed = i <= 600 ? 3 : 30;
    rows.push([i, 2, speed, 900]);
    d.push(i ? 1 : 0, { rpm: 900, speed }, 2);
  }
  for (const s of [analyze({ keys: ["speed", "rpm"], rows }), d.finish("disconnected")!]) {
    expect(s.distanceKm).toBeCloseTo(1);
    expect(s.avgMovingKmh).toBeCloseTo(30);
    expect(s.avgMovingKmh).toBeLessThanOrEqual(s.maxSpeed!);
  }
});

it("does not bridge isolated battery readings, gaps or engine stops", () => {
  for (const stop of [35, -1]) {
    const d = new Drive();
    for (let i = 1; i <= 140; i++) {
      const samples = stop < 0 ? [30, 90] : [30, 34, 36, 40];
      d.push(1, { rpm: i === stop ? 0 : 900, ...(samples.includes(i) ? { battery_voltage: 11 } : {}) });
    }
    expect(d.finish("disconnected")?.minBatteryRunning).toBeUndefined();
  }
});
