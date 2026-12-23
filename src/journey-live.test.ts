import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { JourneyLog } from "./journey";
import type { JourneyMeta } from "./journey-store";

const io = vi.hoisted(() => ({
  setLive: vi.fn(),
  saveJourney: vi.fn(),
  deleteJourney: vi.fn(),
  listJourneys: vi.fn(),
  loadLog: vi.fn(),
}));

vi.mock("./api", () => ({ api: { setLive: io.setLive, historyList: async () => [], historyRemoveProfileData: async () => {} } }));
vi.mock("./journey-store", () => ({
  listJourneys: io.listJourneys,
  loadLog: io.loadLog,
  saveJourney: io.saveJourney,
  saveJourneyBatch: io.saveJourney,
  deleteJourney: io.deleteJourney,
}));

beforeEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
  vi.useFakeTimers({ now: 1_000, toFake: ["Date", "performance"] });
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: vi.fn(), removeItem: vi.fn() });
  io.setLive.mockResolvedValue(undefined);
  io.saveJourney.mockResolvedValue("saved");
  io.deleteJourney.mockResolvedValue(true);
  io.listJourneys.mockResolvedValue([]);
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
  it.each(["close", "profile"])("aborts the first checkpoint on %s without saving it twice", async (change) => {
    const { store, journey, prefs, other } = await setup();
    store.state.polling = false;
    let finish!: () => void;
    const writing = new Promise<void>(resolve => {
      io.saveJourney.mockImplementationOnce(() => new Promise(done => {
        finish = () => done("saved");
        resolve();
      }));
    });
    const starting = journey.startJourney();
    await writing;
    if (change === "profile") prefs.setActiveProfile(other.id);
    const closing = change === "close" ? journey.saveJourneyBeforeClose() : undefined;
    finish();
    await expect(starting).rejects.toMatchObject({ code: "journey_start_changed" });
    if (closing) await expect(closing).resolves.toBe(true);
    expect(io.saveJourney).toHaveBeenCalledTimes(1);
    expect(io.deleteJourney).toHaveBeenCalledTimes(1);
    expect(journey.active).toBeNull();
    expect(store.state.journeyActive).toBe(false);
    expect(store.state.polling).toBe(false);
    expect(io.setLive).toHaveBeenCalledTimes(2);
  });

  it("refuses to finish another profile's trip even through a stale button", async () => {
    const { store, journey, prefs, original, other } = await setup();
    await journey.startJourney();
    for (let i = 1; i <= 65; i++) {
      vi.advanceTimersByTime(1000);
      store.pushFrame({ t_ms: i * 1000, values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 1 });
    }
    prefs.setActiveProfile(other.id);
    await journey.endJourney();
    expect(journey.active?.log.rows).toHaveLength(65);
    expect(journey.activeTotals()).toBeNull();
    prefs.setActiveProfile(original.id);
    expect(await journey.endJourney()).toMatchObject({ saved: true, meta: { profileId: original.id } });
  });

  it("blocks a second start after a failed inventory read and allows recovery", async () => {
    io.listJourneys.mockRejectedValueOnce(new Error("disk"));
    const { journey } = await setup();
    await journey.startJourney();
    expect(journey.active).toBeNull();
    await journey.recoverJourneys();
    await journey.startJourney();
    expect(journey.active).not.toBeNull();
  });

  it("does not hide an active trip when its log cannot be read", async () => {
    io.listJourneys.mockResolvedValue([{ id: "open", profileId: "default", startedAt: 1000, active: true }]);
    io.loadLog.mockResolvedValue(null);
    const { journey } = await setup();
    await journey.startJourney();
    expect(journey.active).toBeNull();
    expect(io.saveJourney).not.toHaveBeenCalled();
    expect(io.deleteJourney).not.toHaveBeenCalled();
    expect(journey.recovery.readFailed).toBe(true);
    io.loadLog.mockResolvedValue({ keys: [], rows: [] });
    await journey.recoverJourneys();
    expect(journey.active?.meta.id).toBe("open");
    expect(journey.active?.log.rows).toHaveLength(0);
  });

  it("tells once that a trip left open goes on, only when the car is read", async () => {
    io.listJourneys.mockResolvedValue([{ id: "open", profileId: "default", startedAt: 1000, active: true }]);
    io.loadLog.mockResolvedValue({ keys: [], rows: [] });
    const { store, journey } = await setup();
    expect(journey.active?.meta.id).toBe("open");
    store.state.polling = false;
    expect(journey.takeResumedTrip()).toBeNull();
    store.state.polling = true;
    expect(journey.takeResumedTrip()).toBe(1000);
    expect(journey.takeResumedTrip()).toBeNull();
  });

  it("has nothing to tell about a trip started now", async () => {
    const { store, journey } = await setup();
    await journey.startJourney();
    store.state.polling = true;
    expect(journey.active).not.toBeNull();
    expect(journey.takeResumedTrip()).toBeNull();
  });

  it("uses detected diesel for costs while preserving the driver's setting", async () => {
    const { store, journey, prefs } = await setup();
    prefs.saveProfile({ fuel: "auto" });
    prefs.savePrefs({ fuelRegion: "br", fuelPrices: { gasoline: 6, ethanol: 4, diesel: 8 } });
    store.state.vehicle = { identity: { fuel_type: 4 } } as typeof store.state.vehicle;
    await journey.startJourney();
    const m = journey.active!.meta;
    expect(m).toMatchObject({ fuel: "diesel", selectedFuel: "auto", fuelOrigin: "vehicle" });
    const { journeyCost } = await import("./views/journey-report");
    const cost = journeyCost(m, { fuelL: 10, fuelReadS: 120, fuelDueS: 120 } as import("./journey").JourneyAnalysis);
    expect(cost?.cost).toBe(80);
    expect(cost?.asEthanol).toBeUndefined();
  });

  it.each([false, true])("restores polling after a conflict only on the original link (changed: %s)", async (changed) => {
    const { store, journey } = await setup();
    store.state.polling = false;
    io.saveJourney.mockImplementationOnce(async () => {
      if (changed) store.state.linkRevision++;
      return "conflict";
    });
    await journey.startJourney();
    expect(journey.active).toBeNull();
    expect(io.setLive).toHaveBeenCalledTimes(changed ? 1 : 2);
    if (!changed) expect(io.setLive).toHaveBeenLastCalledWith(store.readKeys(), false, undefined, store.state.connectionId);
  });

  it("aborts when the link changes during the first write", async () => {
    const { store, journey } = await setup();
    io.saveJourney.mockImplementationOnce(async () => {
      store.state.linkRevision++;
      return "saved";
    });
    await expect(journey.startJourney()).rejects.toMatchObject({ code: "journey_start_changed" });
    expect(journey.active).toBeNull();
    expect(store.state.journeyActive).toBe(false);
    expect(io.setLive).toHaveBeenCalledTimes(1);
  });

  it("ignores out-of-range ethanol readings when rebuilding totals", async () => {
    const { journey, prefs } = await setup();
    prefs.saveProfile({ fuel: "auto" });
    await journey.startJourney();
    const m = journey.active!.meta;
    journey.setJourneyTotals(m, { keys: ["ethanol_percent"], rows: [-1, 0, 20, 100, 140].map((v, i) => [i, 1, v]) });
    expect(m.ethanolPercent).toBe(40);
  });

  it("recomputes the blend on trim and undo", async () => {
    const { journey, prefs } = await setup();
    prefs.saveProfile({ fuel: "auto" });
    prefs.savePrefs({ fuelRegion: "br", fuelPrices: { gasoline: 6, ethanol: 4 } });
    await journey.startJourney();
    const m = journey.active!.meta;
    const { journeyCost } = await import("./views/journey-report");
    const { analyze, applyCuts } = await import("./journey");
    const full: JourneyLog = { fuelSources: Array.from({length: 122}, (_, i) => i < 61 ? "maf" : "pid"), keys: ["ethanol_percent", "rpm"], rows: Array.from({ length: 122 }, (_, i) => [i, 60, i < 61 ? 32 : 95, 1500]) };
    journey.setJourneyTotals(m, full);
    const cut = applyCuts(full, [[0, 60]]);
    journey.setJourneyTotals(m, cut);
    expect(m.methods).toEqual(["pid"]);
    expect(journeyCost(m, analyze(cut))?.cost).toBeCloseTo(4);
    journey.setJourneyTotals(m, full);
    expect(m.ethanolPercent).toBe(63.5);
    expect(m.methods).toEqual(["maf", "pid"]);
  });

  it.each([59, 60])("uses recorded samples when deciding whether to keep a completed trip (%i)", async (count) => {
    const { store, journey } = await setup();
    await journey.startJourney();
    for (let i = 0; i < count; i++) {
      vi.advanceTimersByTime(1000);
      store.pushFrame({ t_ms: Date.now(), values: { rpm: 1800, speed: 36 }, missing: [], deferred: [], rate_hz: 1 });
    }
    expect(journey.active?.log.rows).toHaveLength(count);
    const result = await journey.endJourney();
    if (count === 59) {
      expect(result).toBeNull();
      expect(io.deleteJourney).toHaveBeenCalledOnce();
    } else {
      expect(result).toMatchObject({ saved: true, log: { rows: expect.any(Array) } });
      expect(io.deleteJourney).not.toHaveBeenCalled();
    }
  });

  it("reports failed initial and periodic checkpoints and restores every confirmed sample", async () => {
    const { store, journey } = await setup();
    const changes: boolean[] = [];
    store.on("journey-storage", () => changes.push(journey.active!.saveFailed));
    let savedMeta: JourneyMeta | undefined;
    const savedRows: JourneyLog["rows"] = [];
    let abort = true;
    io.saveJourney.mockImplementation(async (meta: JourneyMeta, log: JourneyLog, from: number, until: number) => {
      if (abort) return "failed";
      expect(from).toBe(savedRows.length);
      savedMeta = meta;
      savedRows.push(...log.rows.slice(from, until));
      return "saved";
    });
    const frame = () => {
      vi.advanceTimersByTime(31_000);
      store.pushFrame({ t_ms: Date.now(), values: { rpm: 800, speed: 36 }, missing: [], deferred: [], rate_hz: 1 });
      return journey.active!.checkpoint;
    };

    await journey.startJourney();
    expect(changes).toEqual([true]);
    expect(savedMeta).toBeUndefined();
    abort = false;
    await frame();
    expect(changes).toEqual([true, false]);
    expect(savedRows).toHaveLength(1);

    abort = true;
    await frame();
    expect(changes).toEqual([true, false, true]);
    expect(savedRows).toHaveLength(1);
    expect(journey.active?.log.rows).toHaveLength(2);

    abort = false;
    await frame();
    expect(changes).toEqual([true, false, true, false]);
    expect(savedRows.map((row) => row[0])).toEqual([31, 62, 93]);

    io.listJourneys.mockResolvedValue([savedMeta]);
    io.loadLog.mockResolvedValue({ keys: journey.active!.log.keys, rows: savedRows });
    vi.resetModules();
    const reopened = await import("./journey-live");
    await reopened.initJourney();
    expect(reopened.active?.log.rows).toEqual(journey.active?.log.rows);
    expect(reopened.active?.savedRows).toBe(3);
    expect(reopened.active?.saveFailed).toBe(false);
  });

  it("waits for the in-flight checkpoint and retries a failed close with all remaining rows", async () => {
    const { store, journey } = await setup();
    await journey.startJourney();
    let finishCheckpoint!: (saved: string) => void;
    io.saveJourney.mockReturnValueOnce(new Promise<string>((resolve) => { finishCheckpoint = resolve; }));
    const frame = (ms: number) => {
      vi.advanceTimersByTime(ms);
      store.pushFrame({ t_ms: Date.now(), values: { rpm: 800, speed: 36 }, missing: [], deferred: [], rate_hz: 1 });
    };
    frame(31_000);
    frame(1_000);
    io.saveJourney.mockResolvedValueOnce("failed");
    const closing = journey.saveJourneyBeforeClose();
    frame(1_000);
    await Promise.resolve();
    expect(io.saveJourney).toHaveBeenCalledTimes(2);
    expect(journey.active?.log.rows).toHaveLength(2);

    finishCheckpoint("saved");
    await expect(closing).resolves.toBe(false);
    expect(io.saveJourney).toHaveBeenLastCalledWith(expect.anything(), expect.anything(), 1, 2);
    expect(journey.active?.saveFailed).toBe(true);

    journey.resumeJourneyAfterClose();
    frame(1_000);
    await expect(journey.saveJourneyBeforeClose()).resolves.toBe(true);
    expect(io.saveJourney).toHaveBeenLastCalledWith(expect.anything(), expect.anything(), 1, 3);
    expect(journey.active?.saveFailed).toBe(false);
    expect(journey.active?.log.breaks).toEqual([2]);
  });

  it("keeps a failed final batch available when closing immediately after ending a trip", async () => {
    const { store, journey } = await setup();
    await journey.startJourney();
    store.pushFrame({ t_ms: Date.now(), values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 1 });
    io.saveJourney.mockResolvedValueOnce("failed").mockResolvedValueOnce("failed");

    const ending = journey.endJourney(true);
    const closing = journey.saveJourneyBeforeClose();
    await expect(ending).resolves.toMatchObject({ saved: false });
    await expect(closing).resolves.toBe(false);
    expect(journey.active).toBeNull();
    await expect(journey.saveJourneyBeforeClose()).resolves.toBe(true);
    expect(io.saveJourney.mock.calls.slice(1)).toEqual(Array.from({ length: 3 }, () => [
      expect.objectContaining({ active: false }), expect.objectContaining({ rows: expect.any(Array) }), 0, 1,
    ]));
  });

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
    io.saveJourney.mockResolvedValue("failed");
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

it("drops a failed final batch only after its profile has been removed", async () => {
  const { store, journey, original } = await setup();
  const { profileData, deleteProfile } = await import("./profile-data");
  await journey.startJourney();
  for (let i = 1; i <= 65; i++) {
    vi.advanceTimersByTime(1000);
    store.pushFrame({ t_ms: i * 1000, values: { rpm: 1800 }, missing: [], deferred: [], rate_hz: 1 });
  }
  await journey.active!.checkpoint;
  io.saveJourney.mockResolvedValueOnce("failed");
  const trip = (await journey.endJourney())!;
  expect(trip.saved).toBe(false);
  store.state.connection = "disconnected";
  const data = await profileData(original);
  expect(data.journeys).toEqual([trip.meta.id]);
  expect(await deleteProfile(original, data)).toBe(true);
  io.saveJourney.mockClear();
  expect(await journey.saveJourneyBeforeClose()).toBe(true);
  expect(io.saveJourney).not.toHaveBeenCalled();
});

it.each([-3600000, 3600000])("keeps elapsed times and checkpoints across a clock change of %i ms", async (shift) => {
  const { journey, store } = await setup();
  await journey.startJourney();
  for (let i = 1; i <= 105; i++) {
    if (i === 36) {
      await journey.active!.checkpoint;
      io.saveJourney.mockClear();
      vi.setSystemTime(Date.now() + shift);
    }
    vi.advanceTimersByTime(1000);
    store.pushFrame({ t_ms: i * 1000, values: { rpm: 1800 }, missing: [], deferred: [], rate_hz: 1 });
  }
  await journey.active!.checkpoint;
  expect(journey.active!.log.rows[35][0]).toBe(36);
  expect(journey.active!.meta.clockChanges).toEqual([{ atS: 36, offsetMs: shift }]);
  expect(io.saveJourney.mock.calls.length).toBeGreaterThanOrEqual(2);
});

it("preserves elapsed time and separates segments when the clock went back before restart", async () => {
  const { journey, store } = await setup();
  await journey.startJourney();
  vi.advanceTimersByTime(100000);
  store.pushFrame({ t_ms: 100000, values: { rpm: 800, speed: 36 }, missing: [], deferred: [], rate_hz: 1 });
  await journey.active!.checkpoint;
  io.listJourneys.mockResolvedValue([journey.active!.meta]);
  io.loadLog.mockResolvedValue(journey.active!.log);
  vi.setSystemTime(Date.now() - 3600000);
  vi.resetModules();
  const reopened = await setup();
  reopened.store.state.polling = true;
  vi.advanceTimersByTime(1000);
  reopened.store.pushFrame({ t_ms: 1000, values: { rpm: 800, speed: 36 }, missing: [], deferred: [], rate_hz: 1 });
  expect(reopened.journey.active!.log.rows.map(r => r[0])).toEqual([100, 101]);
  expect(reopened.journey.active!.log.breaks).toEqual([1]);
  expect(reopened.journey.activeTotals()?.distanceKm).toBe(0);
});

it("retains the whole pending trip if profile deletion fails after removing its saved prefix", async () => {
  const { journey, store, original } = await setup();
  await journey.startJourney();
  for (let i = 1; i <= 65; i++) {
    vi.advanceTimersByTime(1000);
    store.pushFrame({ t_ms: i * 1000, values: { rpm: 800 }, missing: [], deferred: [], rate_hz: 1 });
  }
  await journey.active!.checkpoint;
  io.saveJourney.mockResolvedValueOnce("failed");
  const trip = (await journey.endJourney())!;
  store.state.deletingProfile = true;
  expect(await journey.saveJourneyBeforeClose()).toBe(false);
  expect(journey.profileJourneysRemoved(original.id, new Set([trip.meta.id]), false)).toBe(1);
  store.state.deletingProfile = false;
  expect(await journey.saveJourneyBeforeClose()).toBe(true);
  expect(io.saveJourney).toHaveBeenLastCalledWith(expect.anything(), expect.anything(), 0, 65);
});

it("recovers multiple interrupted trips only for their owners", async () => {
  const a = { id: "a", profileId: "default", startedAt: 1000, active: true };
  const b = { ...a, id: "b", profileId: "car-b" };
  io.listJourneys.mockResolvedValue([a, b]);
  io.loadLog.mockResolvedValue({ keys: [], rows: [[1, 0]] });
  const { journey, prefs, other } = await setup();
  expect(journey.recovery.pending).toHaveLength(2);
  await journey.recoverJourneys("b");
  expect(io.loadLog).not.toHaveBeenCalled();
  const store = await import("./store");
  store.state.polling = true;
  io.setLive.mockClear();
  await journey.recoverJourneys("a");
  expect(io.setLive).toHaveBeenCalledTimes(1);
  expect(journey.active?.meta.id).toBe("a");
  await journey.endJourney(true);
  await journey.startJourney();
  expect(journey.active).toBeNull();
  prefs.setActiveProfile(other.id);
  io.listJourneys.mockResolvedValue([b]);
  await journey.recoverJourneys("b");
  expect(journey.active?.meta.id).toBe("b");
});

it("keeps stale trips pending until finalization commits", async () => {
  io.listJourneys.mockResolvedValue([{ id: "stale", profileId: "default", startedAt: -50_000_000, active: true }]);
  io.loadLog.mockResolvedValue({ keys: [], rows: [[1, 0]] });
  io.saveJourney.mockResolvedValueOnce("failed");
  const { journey } = await setup();
  await journey.startJourney();
  expect(journey.active).toBeNull();
  expect(journey.recovery.readFailed).toBe(true);
  expect(io.deleteJourney).not.toHaveBeenCalled();
  await journey.recoverJourneys();
  expect(journey.recovery.pending).toHaveLength(0);
  await journey.startJourney();
  expect(journey.active).not.toBeNull();
});

it("does not report a recovery copy as a normal save or retry it on close", async () => {
  const { journey } = await setup();
  await journey.startJourney();
  io.saveJourney.mockResolvedValueOnce("expired");
  expect(await journey.endJourney(true)).toMatchObject({ saved: false, expired: true, meta: { recovery: true } });
  expect(await journey.saveJourneyBeforeClose()).toBe(true);
  expect(io.saveJourney).toHaveBeenCalledTimes(2);
});
