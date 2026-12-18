import { afterEach, expect, it, vi } from "vitest";

const pids = { rpm: 0x0c, speed: 0x0d, intake_map: 0x0b, intake_temp: 0x0f, maf: 0x10, fuel_rate: 0x5e };
const map = { rpm: 1900, intake_map: 55, intake_temp: 25, speed: 60 };

async function setup(sources = [pids.rpm, pids.speed, pids.intake_map, pids.intake_temp], transport = "test") {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    removeItem: (key: string) => void data.delete(key),
  });
  vi.stubGlobal("window", { addEventListener: () => {} });
  const store = await import("./store");
  const prefs = await import("./prefs");
  const trip = await import("./trip");
  store.state.adapter = { version: "ELM327", protocol: "CAN", protocol_number: "6", transport, likely_clone: false, supported_pids: sources, unsupported_at: [] };
  store.state.catalog = Object.entries(pids).map(([key, pid]) => ({ key, pid, unit: "", min: 0, max: 100, category: "engine" }));
  store.state.connection = "connected";
  store.state.polling = true;
  store.state.carSave = "saving";
  trip.initTrip();
  let timestamp = 0;
  const frame = (values: Record<string, number>, missing: string[] = []) => {
    timestamp += 1000;
    store.pushFrame({ t_ms: timestamp, values, missing, deferred: [], rate_hz: 1 });
  };
  return { ...store, ...prefs, ...trip, frame, data };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

it("offers the question only after a valid MAP sample, once for each saved profile", async () => {
  const car = await setup();
  const shown = vi.fn(() => car.saveProfile({ enginePromptSeen: true }));
  car.on("map-sample", shown);
  expect(car.readKeys()).toEqual(expect.arrayContaining(["rpm", "intake_map", "intake_temp"]));
  car.frame({ rpm: 0, intake_map: 100, intake_temp: 25 });
  car.frame({ rpm: 1900, intake_map: 55 }, ["intake_temp"]);
  expect(shown).not.toHaveBeenCalled();
  car.frame(map);
  car.frame(map);
  expect(shown).toHaveBeenCalledTimes(1);
  expect(car.profile().displacementL).toBeNull();
  expect(car.profile().volumetricEff).toBeNull();
  car.emit("connection");
  car.frame(map);
  expect(shown).toHaveBeenCalledTimes(1);
  const other = car.newProfile("Outro", "other");
  car.savePrefs({ profiles: [...car.prefs().profiles, other], activeProfile: other.id });
  car.frame(map);
  expect(shown).toHaveBeenCalledTimes(2);
});

it.each([[pids.maf, "test"], [pids.fuel_rate, "test"], [undefined, "Demo synthetic"]])(
  "does not offer a MAP question for source %s on %s", async (source, transport) => {
    const ids = [pids.rpm, pids.speed, pids.intake_map, pids.intake_temp];
    const car = await setup(source === undefined ? ids : [...ids, source], transport);
    const shown = vi.fn();
    car.on("map-sample", shown);
    car.frame(map);
    expect(shown).not.toHaveBeenCalled();
    expect(car.profile().fuelMethod).toBeNull();
  },
);

it("does not estimate or calibrate MAP fuel for a diesel profile", async () => {
  const car = await setup();
  car.savePrefs({ tripComputer: true });
  car.saveProfile({ fuel: "diesel" });
  car.saveEngineSettings({ displacementL: 2, volumetricEff: 0.9 });
  car.frame(map);
  expect(car.dieselVehicle()).toBe(true);
  expect(car.trip.lph).toBeUndefined();
  expect(car.calibrationMethod()).toBeNull();
  car.startFillTracker();
  expect(car.fillTracker()).toBeNull();
});

it("calibrates a blank EV, keeps the old snapshot, and discards a missed connection", async () => {
  const car = await setup();
  car.savePrefs({ tripComputer: true });
  car.frame(map);
  expect(car.calibrationMethod()).toBeNull();
  car.saveEngineSettings({ displacementL: 2 });
  const before = car.captureFuelSnapshot();
  expect(before.volumetricEff).toBeNull();
  car.startFillTracker();
  for (let i = 0; i < 3060; i++) car.frame(map);
  expect(car.trip.lph).toBeUndefined();
  const fill = car.fillTracker()!;
  expect(fill.distanceKm).toBeGreaterThan(50);
  const write = vi.spyOn(localStorage, "setItem").mockImplementationOnce(() => { throw new Error("full"); });
  expect(() => car.finishFill(fill.baseL * 0.8)).toThrow();
  expect(car.fillTracker()).toBe(fill);
  expect(car.captureFuelSnapshot().volumetricEff).toBeNull();
  write.mockRestore();
  expect(car.finishFill(fill.baseL * 0.8)?.used).toBe(true);
  expect(car.captureFuelSnapshot()).toMatchObject({ volumetricEff: 0.8, mapCalibrated: true });
  expect(before.volumetricEff).toBeNull();

  for (let i = 0; i < 3060; i++) car.frame(map);
  car.state.polling = false;
  car.emit("connection");
  car.state.polling = true;
  car.frame(map);
  const resumed = car.fillTracker()!;
  expect(car.finishFill(resumed.baseL * 0.81)).toMatchObject({ used: false, reason: "gaps" });
  expect(car.calibratedFills("map")).toBe(1);
  car.saveEngineSettings({ volumetricEff: 0.8 });
  expect(car.calibratedFills("map")).toBe(0);
  expect(car.captureFuelSnapshot()).toMatchObject({ volumetricEff: 0.8, mapCalibrated: false });
});

it("does not apply the same pump adjustment twice after checkpoint failure", async () => {
  const car = await setup();
  car.savePrefs({ tripComputer: true });
  car.frame(map);
  car.saveEngineSettings({ displacementL: 2 });
  car.startFillTracker();
  for (let i = 0; i < 3060; i++) car.frame(map);
  const old = car.fillTracker()!;
  const key = "fill:" + car.profile().id;
  localStorage.setItem(key, JSON.stringify(old));
  const write = vi.spyOn(localStorage, "setItem").mockImplementation((k, v) => {
    if (k === key) throw Error("full");
    car.data.set(k, v);
  });
  expect(car.finishFill(old.baseL * 0.8)?.used).toBe(true);
  write.mockRestore();
  vi.resetModules();
  const reloaded = await import("./trip");
  expect(reloaded.fillTracker()?.cycle).not.toBe(old.cycle);
  expect(reloaded.fillTracker()?.baseL).toBe(0);
  expect(reloaded.calibratedFills("map")).toBe(1);
});
