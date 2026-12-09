// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  readPids: vi.fn(),
  sendRaw: vi.fn(),
  setLive: vi.fn(),
  readDtcs: vi.fn(),
  readReadiness: vi.fn(),
}));
vi.mock("./api", () => ({ api: mocks, isTauri: () => false }));

import { state } from "./store";
import { autoQuickCheck, quickCheckResult, quickCheckRunning, startQuickCheck } from "./views/quick-check";

const settle = async () => {
  for (let i = 0; i < 20 && quickCheckRunning(); i++) await new Promise((r) => setTimeout(r, 0));
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.readPids.mockResolvedValue({ rpm: 0, coolant_temp: 30, module_voltage: 12.1 });
  mocks.sendRaw.mockResolvedValue("12.6V");
  mocks.setLive.mockResolvedValue(undefined);
  mocks.readDtcs.mockResolvedValue({ stored: [], pending: [], permanent: [] });
  mocks.readReadiness.mockResolvedValue({ mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] });
  state.connection = "connected";
  state.connectionId += 1;
  state.linkRevision = 1;
  state.link = null;
  state.playback = null;
  state.vehicleError = null;
  state.identifyingVehicle = false;
  state.recheckingVehicle = false;
  state.journeyActive = false;
  state.polling = false;
  state.adapter = { version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial", likely_clone: false, supported_pids: [0x0c, 0x05], unsupported_at: [] };
});

describe("quick check on connecting", () => {
  it("runs once per connection, reads each value once and leaves the reading stopped", async () => {
    autoQuickCheck();
    autoQuickCheck();
    await settle();
    expect(mocks.readDtcs).toHaveBeenCalledTimes(1);
    expect(mocks.setLive).not.toHaveBeenCalled();
    expect(mocks.sendRaw).toHaveBeenCalledWith("ATRV", 1000);
    expect(state.polling).toBe(false);
    const battery = quickCheckResult()!.items.find((i) => i.id === "battery")!;
    // The adapter's own measurement (ATRV) wins over the computer's.
    expect(battery.params.v).toBe(12.6);

    // Another car: a new connection gets its own check, the old result is gone.
    state.connectionId += 1;
    expect(quickCheckResult()).toBeNull();
    autoQuickCheck();
    await settle();
    expect(mocks.readDtcs).toHaveBeenCalledTimes(2);
  });

  it("uses the computer's voltage when the adapter cannot measure", async () => {
    mocks.sendRaw.mockResolvedValue("?");
    await startQuickCheck();
    expect(quickCheckResult()!.items.find((i) => i.id === "battery")!.params.v).toBe(12.1);
  });

  it("waits for the car to be identified and skips a connection busy with a recording", async () => {
    state.identifyingVehicle = true;
    autoQuickCheck();
    await settle();
    expect(mocks.readDtcs).not.toHaveBeenCalled();

    state.identifyingVehicle = false;
    state.journeyActive = true;
    autoQuickCheck();
    state.journeyActive = false;
    autoQuickCheck();
    await settle();
    expect(mocks.readDtcs).not.toHaveBeenCalled();
  });
});
