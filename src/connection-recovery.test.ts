import { afterEach, expect, it, vi } from "vitest";
import { api, type AdapterInfo, type VehicleInfo } from "./api";
import { drivesOf } from "./drives";
import { newProfile, profile, savePrefs } from "./prefs";
import { pushFrame, state } from "./store";
import { markDisconnected, recheckVehicle } from "./views/connection";
import { initDriveSummary } from "./views/drive-summary";
import { relocalizeDtcs } from "./views/diagnostics";

vi.mock("./ui", async (original) => ({
  ...await original<typeof import("./ui")>(),
  toast: vi.fn(),
}));
vi.mock("./playback", async (original) => ({
  ...await original<typeof import("./playback")>(),
  isSeeking: () => true,
}));
vi.mock("./maker", async (original) => ({
  ...await original<typeof import("./maker")>(),
  loadMaker: vi.fn(async () => {}),
}));
vi.mock("./views/link-optimization", () => ({ carIdentified: vi.fn() }));

const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test transport",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};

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

it("accepts a vehicle reply after the reconnect event replaces the adapter", async () => {
  const oldVin = "9BWAB45UXRT000123";
  const nextVin = "9BWAB45UXRT000124";
  const oldProfile = { ...newProfile("Carro um", "one"), vin: oldVin };
  const nextProfile = { ...newProfile("Carro dois", "two"), vin: nextVin };
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
  savePrefs({ profiles: [oldProfile, nextProfile], activeProfile: oldProfile.id });
  state.connection = "connected";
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
    state.polling = true;
    state.adapter = { ...adapter, transport };
    for (let t = 0; t <= 126; t++) {
      pushFrame({ t_ms: t * 1000, values: { rpm: 1800, speed: 30 }, missing: [], deferred: [], rate_hz: 1 });
    }
    markDisconnected();
    expect(drivesOf(profile().id)).toHaveLength(transport === "Demo" ? 0 : 1);
  }
});
