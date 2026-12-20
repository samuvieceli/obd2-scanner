import { describe, expect, it } from "vitest";
import { advance, average, EngineOffGate, averageSpeed, loadMeters, newMeter, resetMeter, saveMeters, type TripMeters } from "./trips";

import { loadFill, saveFill } from "./refuel";

it("tolerates a blocked localStorage getter for trips and refuels", () => {
  const descriptor = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true, get() { throw new Error("blocked"); },
  });
  try {
    const meters = loadMeters("car");
    expect(meters.a.distanceKm).toBe(0);
    saveMeters("car", meters);
    expect(loadFill("car")).toBeNull();
    saveFill("car", null);
  } finally {
    if (descriptor) Object.defineProperty(globalThis, "localStorage", descriptor);
    else Reflect.deleteProperty(globalThis, "localStorage");
  }
});

const fresh = (): TripMeters => ({ a: newMeter(0), b: newMeter(0) });

/** In-memory replacement for localStorage. */
function memory() {
  const data = new Map<string, string>();
  return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), data };
}

describe("Trip A and Trip B", () => {
  it("count distance, fuel and time while running", () => {
    const m = fresh();
    // One hour in 1 s steps at 60 km/h using 6 L/h.
    for (let i = 0; i < 3600; i++) advance(m, 1, 60, 6);
    expect(m.a.distanceKm).toBeCloseTo(60, 6);
    expect(m.a.fuelL).toBeCloseTo(6, 6);
    expect(m.a.timeS).toBe(3600);
    expect(average(m.a)).toBeCloseTo(10, 6);
    expect(m.b).toEqual(m.a);
  });

  it("are independent: pausing or resetting one leaves the other alone", () => {
    const m = fresh();
    advance(m, 1, 36, 3);
    m.b.running = false;
    advance(m, 1, 36, 3);
    expect(m.a.distanceKm).toBeCloseTo(0.02, 6);
    expect(m.b.distanceKm).toBeCloseTo(0.01, 6);
    resetMeter(m, "a", 123);
    expect(m.a).toEqual({ running: true, timeS: 0, distanceKm: 0, fuelL: 0, fuelKm: 0, economyFuelL: 0, fuelTimeS: 0, since: 123 });
    expect(m.b.distanceKm).toBeCloseTo(0.01, 6);
    // Reset keeps the paused state of the meter.
    resetMeter(m, "b", 5);
    expect(m.b.running).toBe(false);
    m.b.running = true;
    advance(m, 1, 36, 3);
    expect(m.b.distanceKm).toBeCloseTo(0.01, 6);
  });

  it("ignore gaps in the data and missing values", () => {
    const m = fresh();
    advance(m, 30, 100, 10); // 30 s without readings: not counted
    advance(m, 0, 100, 10);
    expect(m.a.timeS).toBe(0);
    advance(m, 1, undefined, 2);
    expect(m.a.distanceKm).toBe(0);
    expect(m.a.fuelL).toBeCloseTo(2 / 3600, 9);
    expect(average(m.a)).toBeUndefined();
  });

  it("keeps distance and fuel totals independent while averaging only covered intervals", () => {
    const m = fresh();
    for (let i = 0; i < 180; i++) advance(m, 1, 100, 10);
    for (let i = 0; i < 180; i++) advance(m, 1, 100);
    advance(m, 10, undefined, 10);
    expect(m.a.distanceKm).toBeCloseTo(10);
    expect(m.a.fuelL).toBeCloseTo(0.5 + 100 / 3600);
    expect(average(m.a)).toBeCloseTo(10);
  });

  it("average speed is distance over counted time, stops included", () => {
    const m = fresh();
    for (let i = 0; i < 600; i++) advance(m, 1, 90, 6); // 10 min at 90 km/h
    for (let i = 0; i < 600; i++) advance(m, 1, 0, 0.8); // 10 min stopped, engine on
    expect(averageSpeed(m.a)).toBeCloseTo(45, 6);
    // Too little time: not shown yet.
    expect(averageSpeed({ timeS: 10, distanceKm: 0.2 })).toBeUndefined();
  });

  it("are saved per vehicle profile", () => {
    const store = memory();
    const m = fresh();
    advance(m, 1, 72, 6);
    m.b.running = false;
    saveMeters("car1", m, store);
    expect(loadMeters("car1", store)).toEqual(m);
    // Another car starts from zero.
    expect(loadMeters("car2", store).a.distanceKm).toBe(0);
  });

  it("recover from damaged saved data", () => {
    const store = memory();
    store.setItem("trips:car1", '{"a":{"running":true,"timeS":-1},"b":"x"}');
    const m = loadMeters("car1", store);
    expect(m.a.timeS).toBe(0);
    expect(m.b.running).toBe(true);
    store.setItem("trips:car1", "not json");
    expect(loadMeters("car1", store).a.distanceKm).toBe(0);
  });

  it("restores previous totals without inventing historical fuel coverage", () => {
    const store = memory();
    const old = { running: false, timeS: 360, distanceKm: 10, fuelL: 0.5, since: 1 };
    store.setItem("trips:car1", JSON.stringify({ a: old }));
    const m = loadMeters("car1", store);
    expect(m.a).toMatchObject(old);
    expect(average(m.a)).toBeUndefined();
  });

  it("leaves the key-on, engine-off time out of the average speed", () => {
    const m = { a: newMeter(), b: newMeter() };
    const gate = new EngineOffGate();
    for (let i = 0; i < 600; i++) advance(m, 1, 60, 6, 2000, gate); // 10 km in 10 min
    // Key left on with the engine off for 20 min: not counted.
    for (let i = 0; i < 1200; i++) advance(m, 1, 0, 0, 0, gate);
    for (let i = 0; i < 600; i++) advance(m, 1, 60, 6, 2000, gate);
    expect(m.a.timeS).toBe(1200);
    expect(averageSpeed(m.a)).toBeCloseTo(60, 5);
    expect(m.a.fuelTimeS).toBe(1200);
  });

  it("still counts a short stop with the engine off (start-stop, hybrid)", () => {
    const m = { a: newMeter(), b: newMeter() };
    const gate = new EngineOffGate();
    for (let i = 0; i < 60; i++) advance(m, 1, 60, 6, 2000, gate);
    for (let i = 0; i < 40; i++) advance(m, 1, 0, 0, 0, gate);
    expect(m.a.timeS).toBe(60); // held until it is clear
    advance(m, 1, 5, 2, 900, gate);
    expect(m.a.timeS).toBe(101);
    // A hybrid moving on the electric motor (engine off, speed > 0) counts at once.
    advance(m, 1, 30, 0, 0, gate);
    expect(m.a.timeS).toBe(102);
    // Without the RPM nothing changes.
    advance(m, 1, 0, 0, undefined, gate);
    expect(m.a.timeS).toBe(103);
  });
});

it.each(["reset", "pause"])("keeps deferred stop time per meter after %s", (action) => {
  for (const seconds of [90, 181]) {
    const m = fresh();
    const gate = new EngineOffGate();
    if (action === "pause") m.a.running = false;
    for (let i = 0; i < seconds; i++) advance(m, 1, 0, 0, 0, gate);
    if (action === "reset") resetMeter(m, "a");
    m.a.running = true;
    advance(m, 1, 5, 2, 900, gate);
    expect([m.a.timeS, m.a.fuelTimeS]).toEqual([1, 1]);
    expect([m.b.timeS, m.b.fuelTimeS]).toEqual(seconds === 90 ? [91, 91] : [1, 1]);
  }
});
