import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

it("clears instant consumption during a pause and resumes without counting the gap", async () => {
  const settings = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => settings.get(key) ?? null,
    setItem: (key: string, value: string) => void settings.set(key, value),
  });
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  const { emit, invalidateLiveReadings, pushFrame, state } = await import("./store");
  const { initTrip, meters, trip } = await import("./trip");
  const { prefs, savePrefs } = await import("./prefs");
  initTrip();
  state.connection = "connected";
  state.polling = true;

  const frame = (t: number) => pushFrame({
    t_ms: t,
    values: { speed: 36, fuel_rate: 3.6 },
    missing: [],
    deferred: [],
    rate_hz: 1,
  });
  expect(prefs().tripComputer).toBe(false);
  frame(500);
  expect(trip.kmpl).toBeUndefined();
  expect(meters().a.timeS).toBe(0);

  savePrefs({ tripComputer: true });
  frame(1000);
  frame(2000);
  expect(trip.kmpl).toBe(10);
  const before = { ...meters().a };

  state.polling = false;
  invalidateLiveReadings();
  emit("connection");
  expect(trip.kmpl).toBeUndefined();
  expect(trip.lph).toBeUndefined();
  expect(trip.source).toBeNull();
  expect(meters().a).toEqual(before);

  state.polling = true;
  emit("connection");
  expect(trip.kmpl).toBeUndefined();
  frame(4000);
  expect(trip.kmpl).toBe(10);
  expect(meters().a).toEqual(before);
  frame(5000);
  expect(meters().a.timeS).toBe(before.timeS + 1);
  expect(meters().a.distanceKm).toBeCloseTo(before.distanceKm + 0.01);
});
