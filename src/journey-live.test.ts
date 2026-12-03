import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const io = vi.hoisted(() => ({
  setLive: vi.fn(),
  saveJourney: vi.fn(),
  deleteJourney: vi.fn(),
}));

vi.mock("./api", () => ({ api: { setLive: io.setLive } }));
vi.mock("./journey-store", () => ({
  listJourneys: async () => [],
  saveJourney: io.saveJourney,
  saveJourneyBatch: io.saveJourney,
  deleteJourney: io.deleteJourney,
}));

beforeEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
  vi.useFakeTimers({ now: 1_000, toFake: ["Date", "performance"] });
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: vi.fn() });
  io.setLive.mockResolvedValue(undefined);
  io.saveJourney.mockResolvedValue(true);
  io.deleteJourney.mockResolvedValue(true);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function setup() {
  const store = await import("./store");
  const journey = await import("./journey-live");
  const prefs = await import("./prefs");
  const original = prefs.profile();
  const other = prefs.newProfile("Carro B", "car-b");
  prefs.savePrefs({ profiles: [original, other] });
  store.state.connection = "connected";
  store.state.carSave = "saving";
  store.state.adapter = {
    transport: "Test adapter", version: "ELM327", protocol: "CAN", protocol_number: "6", likely_clone: false,
    supported_pids: [0x0c, 0x0d, 0x52], unsupported_at: [],
  };
  store.state.catalog = ([["rpm", 0x0c], ["speed", 0x0d], ["ethanol_percent", 0x52]] as const).map(([key, pid]) => ({
    key, pid, unit: "", min: 0, max: 100, category: "engine",
  }));
  await journey.initJourney();
  return { store, journey, prefs, original, other };
}

describe("live trips", () => {
  it("starts only after the worker accepts reading and allows retry after a failure", async () => {
    const { store, journey } = await setup();
    let rejectStart!: (error: Error) => void;
    io.setLive.mockReturnValueOnce(new Promise<void>((_, reject) => { rejectStart = reject; }));

    const starting = journey.startJourney();
    expect(journey.active).toBeNull();
    expect(store.state.polling).toBe(false);
    await journey.startJourney();
    expect(io.setLive).toHaveBeenCalledOnce();
    rejectStart(new Error("worker unavailable"));
    await expect(starting).rejects.toThrow("worker unavailable");
    expect(store.state.journeyActive).toBe(false);
    expect(io.saveJourney).not.toHaveBeenCalled();

    await journey.startJourney();
    expect(journey.active).not.toBeNull();
    expect(store.state.polling).toBe(true);
    expect(io.saveJourney).toHaveBeenCalledOnce();
  });

  it("does not create a trip if the profile changes while reading starts", async () => {
    const { store, journey, prefs, other } = await setup();
    let acceptStart!: () => void;
    io.setLive.mockReturnValueOnce(new Promise<void>((resolve) => { acceptStart = resolve; }));
    const starting = journey.startJourney();
    prefs.setActiveProfile(other.id);
    acceptStart();

    await expect(starting).rejects.toMatchObject({ code: "journey_start_changed" });
    expect(journey.active).toBeNull();
    expect(io.setLive).toHaveBeenLastCalledWith(store.readKeys(), false, undefined, store.state.connectionId);
    expect(io.saveJourney).not.toHaveBeenCalled();
  });

  it("resumes in the owning profile without using the other profile's cached readings", async () => {
    const { store, journey, prefs, original, other } = await setup();
    const frame = (values: Record<string, number>) => {
      vi.advanceTimersByTime(1_000);
      store.pushFrame({ t_ms: Date.now(), values, missing: [], deferred: [], rate_hz: 1 });
    };

    await journey.startJourney();
    frame({ rpm: 800, speed: 36, ethanol_percent: 25 });
    prefs.setActiveProfile(other.id);
    frame({ rpm: 1600, speed: 72, ethanol_percent: 90 });
    expect(journey.tripProfileMatches()).toBe(false);
    expect(journey.active?.log.rows).toHaveLength(1);

    prefs.setActiveProfile(original.id);
    frame({ rpm: 800, speed: 36 });
    frame({ rpm: 800, speed: 36 });
    const { log, meta } = journey.active!;
    expect(meta.profileId).toBe(original.id);
    expect(log.rows).toHaveLength(3);
    expect(log.breaks).toEqual([1]);
    expect(log.rows[1][log.keys.indexOf("ethanol_percent") + 2]).toBeNull();
    expect(journey.activeTotals()).toMatchObject({ distanceKm: 0.01, runningS: 1 });
  });

  it("a speed spike does not inflate the live distance, even with an RPM-only frame in between", async () => {
    const { store, journey } = await setup();
    const { analyze } = await import("./journey");
    const frame = (values: Record<string, number>) => {
      vi.advanceTimersByTime(1_000);
      store.pushFrame({ t_ms: Date.now(), values, missing: [], deferred: [], rate_hz: 1 });
    };
    await journey.startJourney();
    for (let i = 0; i < 3; i++) frame({ rpm: 1500, speed: 40 });
    frame({ rpm: 1500, speed: 255 }); // glitch
    frame({ rpm: 1500 }); // another sensor: the cached 255 comes back in the row
    frame({ rpm: 1500, speed: 40 });
    for (let i = 0; i < 3; i++) frame({ rpm: 1500, speed: 40 });
    const { log } = journey.active!;
    const speeds = log.rows.map((r) => r[log.keys.indexOf("speed") + 2]);
    expect(speeds).toEqual([40, 40, 40, null, null, 40, 40, 40, 40]);
    const live = journey.activeTotals()!;
    // 40 km/h for the 6 intervals with a valid speed (the first row starts the clock)
    expect(live.distanceKm).toBeCloseTo((6 * 40) / 3600, 6);
    expect(analyze(log).distanceKm).toBeCloseTo(live.distanceKm, 9);
  });

  it("keeps a persisted short trip open when deletion fails and allows retry", async () => {
    const { journey } = await setup();
    await journey.startJourney();
    io.deleteJourney.mockResolvedValueOnce(false);

    await expect(journey.endJourney()).rejects.toMatchObject({ code: "journey_delete_failed" });
    expect(journey.active).not.toBeNull();
    await expect(journey.endJourney()).resolves.toBeNull();
    expect(journey.active).toBeNull();
  });

  it("can discard a short trip that was kept only in memory", async () => {
    const { journey } = await setup();
    io.saveJourney.mockResolvedValue(false);
    await journey.startJourney();

    await expect(journey.endJourney()).resolves.toBeNull();
    expect(io.deleteJourney).not.toHaveBeenCalled();
  });

  it("counts the time without a fuel reading, also while the car stands still", async () => {
    const { store, journey } = await setup();
    const frame = (values: Record<string, number>) => {
      vi.advanceTimersByTime(1_000);
      store.pushFrame({ t_ms: Date.now(), values, missing: [], deferred: [], rate_hz: 1 });
    };
    await journey.startJourney();
    // Engine on, stopped, and no fuel flow: no distance, but a reading was due.
    for (let i = 0; i < 4; i++) frame({ rpm: 800, speed: 0 });
    // Engine known to be off: no reading is due.
    for (let i = 0; i < 3; i++) frame({ rpm: 0, speed: 0 });
    const totals = journey.activeTotals()!;
    expect(totals.distanceKm).toBe(0);
    expect(totals.fuelDueS).toBe(3);
    expect(totals.fuelReadS).toBe(0);
  });
});
