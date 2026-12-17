import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as journeyStore from "./journey-store";
import { api, type AdapterInfo, type VehicleInfo } from "./api";
import { drivesOf } from "./drives";
import { newProfile, profile, savePrefs } from "./prefs";
import { active, canReadTrip, endJourney, startJourney } from "./journey-live";
import { pushFrame, state } from "./store";
import { IGNITION_HINT_AFTER_MS, identifyVehicleAfterConnect, ignitionHintDue, markDisconnected, noteConnectStage, parseConnectionForm, recheckVehicle, suspendCarForLinkChange } from "./views/connection";
import { applyLinkProfile } from "./views/link-optimization";
import { initDriveSummary } from "./views/drive-summary";
import { relocalizeDtcs } from "./views/diagnostics";

const dialog = vi.hoisted(() => ({ ask: vi.fn(async () => true) }));
vi.mock("./ui", async (original) => ({
  ...await original<typeof import("./ui")>(),
  toast: vi.fn(),
  confirmSheet: dialog.ask,
}));
vi.mock("./playback", async (original) => ({
  ...await original<typeof import("./playback")>(),
  isSeeking: () => true,
}));
vi.mock("./maker", async (original) => ({
  ...await original<typeof import("./maker")>(),
  loadMaker: vi.fn(async () => {}),
}));
vi.mock("./views/link-optimization", () => ({ carIdentified: vi.fn(), applyLinkProfile: vi.fn(async () => {}) }));
const carChoice = vi.hoisted(() => ({ chooseCar: vi.fn(async (): Promise<import("./views/car-choice").CarChoice> => "off") }));
vi.mock("./views/car-choice", () => carChoice);

const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test transport",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};

beforeEach(() => {
  vi.stubGlobal("document", { querySelectorAll: () => [] });
});

it("preserves unavailable trouble-code categories when changing their language", async () => {
  state.dtcs = {
    stored: [], pending: [], permanent: [],
    storedAvailable: false, pendingAvailable: false, permanentSupported: false,
  };
  await relocalizeDtcs();
  expect(state.dtcs).toMatchObject({ storedAvailable: false, pendingAvailable: false, permanentSupported: false });
  state.dtcs = null;
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("recovers damaged connection settings without losing valid fields", () => {
  expect(parseConnectionForm({
    kind: "tcp", host: null, tcpPort: "35001", baud: -1,
    config: { protocol: "7", command_timeout_ms: 0, search_timeout_ms: 4500, multi_pid: false },
  })).toMatchObject({
    kind: "tcp", host: "192.168.0.10", tcpPort: 35000, baud: 0,
    config: { protocol: "7", command_timeout_ms: 2000, search_timeout_ms: 4500, multi_pid: false },
  });
  expect(parseConnectionForm(null)).toEqual(parseConnectionForm({ kind: "unexpected", config: [] }));
});

it("accepts a vehicle reply after the reconnect event replaces the adapter", async () => {
  const oldVin = "9BWAB45UXRT000123";
  const nextVin = "9BWAB45UXRT000124";
  const oldProfile = { ...newProfile("Carro um", "one"), vin: oldVin };
  const nextProfile = { ...newProfile("Carro dois", "two"), vin: nextVin };
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
  savePrefs({ profiles: [oldProfile, nextProfile], activeProfile: oldProfile.id });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = adapter;
  const vehicle = (vin: string, source: AdapterInfo): VehicleInfo => ({
    adapter: source, identity: { vin, calibration_id: null, ecu_name: null },
    vinInfo: null, batteryVoltage: null,
  });
  const newAdapter = { ...adapter };
  state.vehicle = vehicle(oldVin, adapter);
  vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicle(nextVin, newAdapter));
  vi.spyOn(api, "debugHistoryVehicle").mockResolvedValue(undefined);

  await recheckVehicle(newAdapter);

  expect(state.adapter).toBe(newAdapter);
  expect(state.vehicle?.identity.vin).toBe(nextVin);
  expect(profile().id).toBe(nextProfile.id);
});

it("keeps a completed demo drive out of history when disconnect clears the adapter", () => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  });
  vi.stubGlobal("document", { addEventListener() {} });
  initDriveSummary();
  for (const transport of ["Demo", "test transport"]) {
    state.connection = "connected";
    state.carSave = "saving";
    state.polling = true;
    state.adapter = { ...adapter, transport };
    for (let t = 0; t <= 126; t++) {
      pushFrame({ t_ms: t * 1000, values: { rpm: 1800, speed: 30 }, missing: [], deferred: [], rate_hz: 1 });
    }
    markDisconnected();
    expect(drivesOf(profile().id)).toHaveLength(transport === "Demo" ? 0 : 1);
  }
});

it("unblocks a real retry without allowing saving after a failed or empty first read", async () => {
  state.connection = "connected";
  state.connectionId++;
  state.adapter = adapter;
  state.vehicle = null;
  state.carSave = "pending";
  state.identifyingVehicle = true;
  const read = vi.spyOn(api, "readVehicleInfo").mockRejectedValueOnce(new Error("timeout")).mockResolvedValueOnce(undefined as never);
  try {
    await identifyVehicleAfterConnect();
    expect(state.identifyingVehicle).toBe(false);
    expect(state.carSave).toBe("pending");
    await recheckVehicle(null, true);
    expect(read).toHaveBeenCalledTimes(2);
    expect(state.identifyingVehicle).toBe(false);
    expect(state.vehicle).toBeNull();
    expect(state.carSave).toBe("pending");
  } finally { markDisconnected(); }
});

it.each(["connection", "revision", "same"])("does not end a newer identity check after a stale response (%s)", async change => {
  state.connection = "connected";
  state.adapter = adapter;
  state.vehicle = null;
  state.identifyingVehicle = true;
  const pending: ((value: VehicleInfo) => void)[] = [];
  vi.spyOn(api, "readVehicleInfo").mockImplementation(() => new Promise(resolve => pending.push(resolve)));
  try {
    const first = identifyVehicleAfterConnect();
    if (change === "connection") state.connectionId++;
    if (change === "revision") state.linkRevision++;
    const second = identifyVehicleAfterConnect();
    pending[0]({ adapter, identity: { vin: null, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null });
    await first;
    expect(state.identifyingVehicle).toBe(true);
    expect(state.vehicle).toBeNull();
    markDisconnected();
    pending[1](undefined as never);
    await second;
    expect(state.identifyingVehicle).toBe(false);
  } finally { markDisconnected(); }
});

it("suggests the ignition only after the car has been silent for a while", () => {
  state.connection = "connecting";
  state.connectionId = 41;
  noteConnectStage(40, 0);
  expect(ignitionHintDue(IGNITION_HINT_AFTER_MS)).toBe(false);
  noteConnectStage(41, 0);
  expect(ignitionHintDue(IGNITION_HINT_AFTER_MS - 1)).toBe(false);
  expect(ignitionHintDue(IGNITION_HINT_AFTER_MS)).toBe(true);
  markDisconnected();
  expect(ignitionHintDue(IGNITION_HINT_AFTER_MS)).toBe(false);
});

describe("a car without VIN after a reconnection", () => {
  const vin = "9BWAB45UXRT000123";
  const setup = (answer: boolean, profileVin: string | null = vin) => {
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
    const carProfile = { ...newProfile("Carro um", "one"), vin: profileVin };
    savePrefs({ profiles: [carProfile], activeProfile: carProfile.id });
    state.connection = "connected";
    state.connectionId = 7;
    state.carSave = "saving";
    state.adapter = adapter;
    state.vehicle = {
      adapter, identity: { vin: profileVin, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null,
    };
    state.recording = { ...state.recording, recording: true, activeId: "rec-1" };
    dialog.ask.mockResolvedValueOnce(answer);
    vi.spyOn(api, "readVehicleInfo").mockResolvedValue({
      adapter, identity: { vin: null, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null,
    });
    const suspended = vi.spyOn(api, "setRecordingSuspended").mockResolvedValue(undefined);
    const stop = vi.spyOn(api, "stopRecording").mockResolvedValue({ ...state.recording, recording: false, activeId: null });
    return { carProfile, stop, suspended };
  };
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

  it("keeps the recording and the profile when it is the same car", async () => {
    const { carProfile, stop } = setup(true);
    suspendCarForLinkChange();
    expect(state.carSave).toBe("pending");
    expect(canReadTrip()).toBe(false);
    await recheckVehicle(adapter);
    await settle();
    expect(dialog.ask).toHaveBeenCalled();
    expect(stop).not.toHaveBeenCalled();
    expect(state.recording.recording).toBe(true);
    expect(profile().id).toBe(carProfile.id);
  });

  it("ends the recording and saves nothing more in the old profile when it is another car", async () => {
    const { carProfile, stop } = setup(false);
    let answer!: (choice: import("./views/car-choice").CarChoice) => void;
    carChoice.chooseCar.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    await recheckVehicle(adapter);
    await settle();
    expect(stop).toHaveBeenCalledWith("rec-1");
    expect(state.recording.recording).toBe(false);
    // Asked which car it is; nothing is saved while the question is open.
    expect(carChoice.chooseCar).toHaveBeenLastCalledWith(null, undefined, expect.any(AbortSignal));
    expect(state.carSave).toBe("pending");
    expect(canReadTrip()).toBe(false);
    const appliedWhileOff = vi.fn();
    vi.mocked(applyLinkProfile).mockImplementationOnce(async () => appliedWhileOff(state.carSave));
    answer("off");
    await settle();
    expect(appliedWhileOff).toHaveBeenCalledWith("off");
    expect(state.carSave).toBe("off");
    // The old car's profile does not take the other car's data.
    expect(profile().id).toBe(carProfile.id);
    expect(canReadTrip()).toBe(false);
  });

  it("suspends sampling until the identity is confirmed on a manual reread", async () => {
    const { carProfile, stop, suspended } = setup(true);
    let answer!: (same: boolean) => void;
    dialog.ask.mockReset().mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const rechecking = recheckVehicle(null, true);
    await settle();
    expect(state.recheckingVehicle).toBe(true);
    expect(state.carSave).toBe("pending");
    expect(canReadTrip()).toBe(false);
    expect(suspended).toHaveBeenCalledTimes(1);
    expect(suspended).toHaveBeenLastCalledWith(state.connectionId, state.linkRevision, true);
    answer(true);
    await rechecking;
    expect(state.recheckingVehicle).toBe(false);
    expect(canReadTrip()).toBe(true);
    expect(suspended).toHaveBeenLastCalledWith(state.connectionId, state.linkRevision, false);
    expect(stop).not.toHaveBeenCalled();
    expect(profile().id).toBe(carProfile.id);
  });

  it("requires confirmation when a reread would move an established connection to another VIN", async () => {
    const { carProfile, stop, suspended } = setup(false);
    const otherVin = "9BWAB45UXRT000124";
    const other = { ...newProfile("Carro dois", "two"), vin: otherVin };
    savePrefs({ profiles: [carProfile, other] });
    vi.mocked(api.readVehicleInfo).mockResolvedValue({
      adapter, identity: { vin: otherVin, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null,
    });
    let answer!: (accept: boolean) => void;
    dialog.ask.mockReset().mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
    const rechecking = recheckVehicle(null, true);
    await settle();
    expect(stop).toHaveBeenCalledWith("rec-1");
    expect(state.carSave).toBe("pending");
    expect(profile().id).toBe(carProfile.id);
    answer(false);
    await rechecking;
    expect(state.carSave).toBe("off");
    expect(profile().id).toBe(carProfile.id);
    expect(suspended).toHaveBeenCalledTimes(1);
  });

  it("puts another car without VIN in its own profile when the driver asks for one", async () => {
    const { carProfile, stop } = setup(false, null);
    carChoice.chooseCar.mockResolvedValueOnce("new");
    await recheckVehicle(adapter);
    await settle();
    expect(stop).toHaveBeenCalledWith("rec-1");
    expect(profile().id).not.toBe(carProfile.id);
    expect(profile().vin).toBeNull();
    expect(state.carSave).toBe("saving");
  });

  it.each([true, false])("waits for confirmation before resuming a trip on a new manual link (%s)", async (same) => {
    const { carProfile } = setup(same);
    state.identifyingVehicle = false;
    vi.spyOn(api, "setLive").mockResolvedValue(undefined);
    vi.spyOn(journeyStore, "saveJourneyBatch").mockResolvedValue("saved");
    await startJourney();
    const trip = active;
    expect(trip?.meta.vehicleVin).toBe(vin);

    markDisconnected();
    state.connection = "connected";
    ++state.connectionId;
    state.adapter = adapter;
    state.identifyingVehicle = true;
    let respond!: (value: boolean) => void;
    dialog.ask.mockReset().mockImplementationOnce(() => new Promise<boolean>((resolve) => { respond = resolve; }));
    // Another car: the driver creates its own profile.
    carChoice.chooseCar.mockResolvedValueOnce("new");
    const identifying = identifyVehicleAfterConnect();
    await settle();
    expect(canReadTrip()).toBe(false);
    expect(active).toBe(trip);
    respond(same);
    await identifying;
    await settle();

    expect(canReadTrip()).toBe(true);
    expect(active).toBe(same ? trip : null);
    expect(profile().id === carProfile.id).toBe(same);
    await endJourney(true);
  });

  it("never leaves recheckingVehicle stuck true on overlapping link changes or vehicle_silent", async () => {
    setup(true);
    let resolveRead!: (v: VehicleInfo) => void;
    vi.mocked(api.readVehicleInfo).mockImplementationOnce(() => new Promise((r) => { resolveRead = r; }));

    const first = recheckVehicle(adapter);
    expect(state.recheckingVehicle).toBe(true);
    // Simulate link drop / vehicle_silent while first recheckVehicle is in flight
    ++state.linkRevision;
    suspendCarForLinkChange();
    expect(state.recheckingVehicle).toBe(false);

    // Resolving the superseded read must not leave recheckingVehicle stuck or overwrite carSave
    resolveRead({ adapter, identity: { vin, calibration_id: null, ecu_name: null }, vinInfo: null, batteryVoltage: null });
    await first;
    expect(state.recheckingVehicle).toBe(false);

    // Subsequent reconnect recovers cleanly and preserves previousSave ("saving")
    ++state.linkRevision;
    await recheckVehicle(adapter);
    expect(state.recheckingVehicle).toBe(false);
    expect(state.carSave).toBe("saving");
  });
});
