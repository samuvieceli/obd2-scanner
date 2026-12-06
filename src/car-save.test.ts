// Every saved item belongs to the profile of the car it came from: a car is
// saved only once its profile is settled (VIN matched or the person chose),
// and never in the demo (see store.ts `notSaving`, views/connection.ts `reportVin`).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, type AdapterInfo, type Session, type VehicleInfo } from "./api";
import { drivesOf } from "./drives";
import { setLang } from "./i18n";
import { canReadTrip } from "./journey-live";
import { FIRST_PROFILE, STANDARD_PROFILE, adoptVin, newProfile, parsePrefs, prefs, profile, savePrefs } from "./prefs";
import { notSaving, pushFrame, state } from "./store";
import { meters } from "./trip";
import { markDisconnected, reportVin } from "./views/connection";
import { initDriveSummary, lastDrive } from "./views/drive-summary";
import { importOwner } from "./views/journey";

const dialog = vi.hoisted(() => ({ ask: vi.fn(async () => true) }));
vi.mock("./ui", async (original) => ({ ...await original<typeof import("./ui")>(), toast: vi.fn(), toastAction: vi.fn(), confirmSheet: dialog.ask }));
vi.mock("./playback", async (original) => ({ ...await original<typeof import("./playback")>(), isSeeking: () => true }));
vi.mock("./maker", async (original) => ({ ...await original<typeof import("./maker")>(), loadMaker: vi.fn(async () => {}) }));
vi.mock("./views/link-optimization", () => ({ carIdentified: vi.fn(), applyLinkProfile: vi.fn(async () => {}) }));
const carChoice = vi.hoisted(() => ({ chooseCar: vi.fn<typeof import("./views/car-choice").chooseCar>(async () => "off") }));
vi.mock("./views/car-choice", () => carChoice);

const VIN = "9BWAB45UXRT000123";
const OTHER = "9BWAB45UXRT000124";
const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial COM3",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};
const vehicle = (vin: string | null): VehicleInfo => ({
  adapter, identity: { vin, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null,
});
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
let connectionId = 100;

function connect(vin: string | null, transport = adapter.transport) {
  markDisconnected();
  state.connection = "connected";
  state.connectionId = ++connectionId;
  state.adapter = { ...adapter, transport };
  state.vehicle = vehicle(vin);
}

function drive() {
  state.polling = true;
  for (let t = 0; t <= 126; t++) {
    pushFrame({ t_ms: t * 1000, values: { rpm: 1800, speed: 30 }, missing: [], deferred: [], rate_hz: 1 });
  }
}

beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    removeItem: (key: string) => void data.delete(key),
  });
  vi.stubGlobal("document", { addEventListener() {}, documentElement: {} });
  setLang("pt-BR");
  vi.spyOn(api, "debugHistoryVehicle").mockResolvedValue(undefined);
  vi.spyOn(api, "setRecordingSuspended").mockResolvedValue(undefined);
  carChoice.chooseCar.mockReset().mockResolvedValue("off");
  savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE)], activeProfile: FIRST_PROFILE, protocolMemory: {} });
});

afterEach(() => {
  markDisconnected();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("which car this is", () => {
  it("asks for a new VIN and saves nothing until the answer", async () => {
    let answer!: (choice: import("./views/car-choice").CarChoice) => void;
    carChoice.chooseCar.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    connect(VIN);
    reportVin(VIN);
    expect(carChoice.chooseCar).toHaveBeenCalledWith(VIN, undefined, expect.any(AbortSignal));
    expect(state.carSave).toBe("pending");
    expect(notSaving()).toBe(true);
    expect(canReadTrip()).toBe(false);
    // "Meu carro" never read a VIN: it may be this car.
    answer({ profileId: FIRST_PROFILE });
    await settle();
    expect(profile()).toMatchObject({ id: FIRST_PROFILE, vin: VIN });
    expect(state.carSave).toBe("saving");
    expect(notSaving()).toBe(false);
    expect(prefs().profiles).toHaveLength(1);
  });

  it("picks the profile of a known VIN by itself", () => {
    savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE), { ...newProfile("Onix", "onix"), vin: VIN }] });
    connect(VIN);
    reportVin(VIN);
    expect(carChoice.chooseCar).not.toHaveBeenCalled();
    expect(profile().id).toBe("onix");
    expect(state.carSave).toBe("saving");
  });

  it("never gives a car without VIN to the active profile in silence", async () => {
    savePrefs({ profiles: [{ ...newProfile("Onix", "onix"), vin: VIN }], activeProfile: "onix" });
    connect(null);
    reportVin(null);
    expect(carChoice.chooseCar).toHaveBeenCalledWith(null, undefined, expect.any(AbortSignal));
    await settle();
    // Answered "do not save": the Onix keeps nothing of this car.
    expect(state.carSave).toBe("off");
    expect(profile().id).toBe("onix");
    expect(canReadTrip()).toBe(false);
  });

  it("creates a profile of its own for a car without VIN when asked", async () => {
    savePrefs({ profiles: [{ ...newProfile("Onix", "onix"), vin: VIN }], activeProfile: "onix" });
    carChoice.chooseCar.mockResolvedValueOnce("new");
    connect(null);
    reportVin(null);
    await settle();
    expect(profile().id).not.toBe("onix");
    expect(profile().vin).toBeNull();
    expect(state.carSave).toBe("saving");
  });

  it("uses the custom profile name given in the car-choice dialog", async () => {
    carChoice.chooseCar.mockResolvedValueOnce({ newName: "Onix da casa" });
    connect(VIN);
    reportVin(VIN);
    await settle();
    expect(profile().name).toBe("Onix da casa");
    expect(profile().vin).toBe(VIN);
    expect(state.carSave).toBe("saving");
  });

  it("allows explicitly choosing a known car that is temporarily not giving its VIN", async () => {
    const onix = { ...newProfile("Onix", "onix"), vin: VIN };
    savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE), onix], activeProfile: FIRST_PROFILE });
    carChoice.chooseCar.mockResolvedValueOnce({ profileId: onix.id });
    connect(null);
    state.vehicle = { ...vehicle(null), identity: { vin: null, calibration_id: "CAL123", ecu_name: "ECM-Engine" } };
    reportVin(null);
    expect(state.carSave).toBe("pending");
    await settle();
    expect(state.carSave).toBe("saving");
    expect(profile()).toEqual(onix);
    expect(prefs().profiles).toHaveLength(2);
  });

  it("asks once per connection, not at every new reading of the same car", async () => {
    connect(VIN);
    reportVin(VIN);
    reportVin(VIN);
    await settle();
    expect(carChoice.chooseCar).toHaveBeenCalledTimes(1);
    expect(state.carSave).toBe("off");
  });

  it("suggests a car without VIN by its engine unit and waits for confirmation", async () => {
    savePrefs({ profiles: [{ ...newProfile("Onix", "onix"), vin: VIN }, newProfile("Fusca", "fusca")], activeProfile: "onix" });
    const identity = { vin: null, calibration_id: "CAL123", ecu_name: "ECM-Engine" };
    const old = (pids: number[]) => {
      connect(null);
      state.adapter = { ...adapter, supported_pids: pids };
      state.vehicle = { ...vehicle(null), identity };
    };
    carChoice.chooseCar.mockResolvedValueOnce({ profileId: "fusca" });
    old([12, 13, 5]);
    reportVin(null);
    await settle();
    expect(profile().id).toBe("fusca");
    expect(profile().fingerprint).toBe("CAL123|ECM-Engine|5,12,13");
    // The same central impression can belong to a different physical car.
    savePrefs({ activeProfile: "onix" });
    carChoice.chooseCar.mockClear();
    old([5, 12, 13]);
    let confirm!: (choice: import("./views/car-choice").CarChoice) => void;
    carChoice.chooseCar.mockImplementationOnce(() => new Promise((resolve) => { confirm = resolve; }));
    reportVin(null);
    expect(carChoice.chooseCar).toHaveBeenCalledWith(null, "fusca", expect.any(AbortSignal));
    expect(state.carSave).toBe("pending");
    expect(profile().id).toBe("onix");
    confirm({ profileId: "fusca" });
    await settle();
    expect(profile().id).toBe("fusca");
    expect(state.carSave).toBe("saving");
    // Another unit (another car): asked again.
    old([5, 12, 13]);
    state.vehicle = { ...vehicle(null), identity: { ...identity, calibration_id: "OTHER" } };
    reportVin(null);
    expect(carChoice.chooseCar).toHaveBeenLastCalledWith(null, undefined, expect.any(AbortSignal));
    // Two profiles with the same fingerprint: there is no single suggestion.
    savePrefs({ profiles: [...prefs().profiles, { ...newProfile("Fusca dois", "fusca2"), fingerprint: "CAL123|ECM-Engine|5,12,13" }] });
    old([5, 12, 13]);
    reportVin(null);
    expect(carChoice.chooseCar).toHaveBeenLastCalledWith(null, undefined, expect.any(AbortSignal));
  });

  it("does not accept an old car choice after the physical link changes", async () => {
    let respond!: (choice: import("./views/car-choice").CarChoice) => void;
    carChoice.chooseCar.mockImplementationOnce(() => new Promise((resolve) => { respond = resolve; }));
    connect(VIN);
    reportVin(VIN);
    const oldSignal = carChoice.chooseCar.mock.lastCall?.[2];
    ++state.linkRevision;
    reportVin(VIN);
    expect(oldSignal?.aborted).toBe(true);
    respond({ profileId: FIRST_PROFILE });
    await settle();
    expect(profile().vin).toBeNull();
    expect(state.carSave).toBe("off");
  });

  it("keeps one VIN in one profile", () => {
    savePrefs({ profiles: [{ ...newProfile("Onix", "onix"), vin: VIN }, newProfile("Meu carro", FIRST_PROFILE)] });
    expect(adoptVin(FIRST_PROFILE, VIN)).toBe(false);
    expect(adoptVin("onix", OTHER)).toBe(false);
    expect(adoptVin(FIRST_PROFILE, OTHER)).toBe(true);
    expect(prefs().profiles.map((p) => p.vin)).toEqual([VIN, OTHER]);
  });
});

describe("nothing is saved while the car is not settled", () => {
  it("drops a drive of a car not being saved and keeps one of a settled car", () => {
    const dispose = initDriveSummary();
    try {
      for (const choice of ["pending", "off", "saving"] as const) {
        connect(VIN);
        state.carSave = choice;
        drive();
        markDisconnected();
        expect(drivesOf(FIRST_PROFILE)).toHaveLength(choice === "saving" ? 1 : 0);
        if (choice !== "saving") expect(lastDrive).toBeNull();
        else expect(lastDrive).not.toBeNull();
      }
    } finally {
      dispose();
    }
  });

  it("counts Trip A/B on a throwaway meter until the car is settled", () => {
    connect(VIN);
    const throwaway = meters();
    state.carSave = "saving";
    expect(meters()).not.toBe(throwaway);
  });

  it("never saves the demo, whatever the profile state says", () => {
    connect(null, "Demo (clone)");
    state.carSave = "saving";
    expect(notSaving()).toBe(true);
    markDisconnected();
    expect(notSaving()).toBe(false);
  });
});

describe("the demo's Padrão profile", () => {
  it("never survives a restart (program closed during the demo)", () => {
    const loaded = parsePrefs({
      profiles: [{ ...newProfile("Onix", "onix"), vin: VIN }, newProfile("Padrão", STANDARD_PROFILE)],
      activeProfile: STANDARD_PROFILE,
    });
    expect(loaded.profiles.map((p) => p.id)).toEqual(["onix"]);
    expect(loaded.activeProfile).toBe("onix");
  });
});

describe("importing a recording as a trip", () => {
  const session = (adapterName: string, vin: string | null) => ({ adapter: adapterName, vehicle: { vin } }) as unknown as Session;

  it("refuses the demo's recordings", async () => {
    expect(await importOwner(session("ELM327 v2.1 (Demo (clone))", null))).toBeNull();
  });

  it("gives the trip to the profile of the VIN in the file, not to the active one", async () => {
    savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE), { ...newProfile("Onix", "onix"), vin: VIN }], activeProfile: FIRST_PROFILE });
    expect((await importOwner(session("ELM327 (Serial COM3)", VIN)))?.id).toBe("onix");
    expect(await importOwner(session("ELM327 (Serial COM3)", OTHER))).toBeNull();
  });

  it("asks before giving a file without VIN to the active profile", async () => {
    dialog.ask.mockResolvedValueOnce(false);
    expect(await importOwner(session("ELM327 (Serial COM3)", null))).toBeNull();
    dialog.ask.mockResolvedValueOnce(true);
    expect((await importOwner(session("ELM327 (Serial COM3)", null)))?.id).toBe(FIRST_PROFILE);
  });
});
