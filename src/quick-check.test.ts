// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  readPids: vi.fn(),
  sendRaw: vi.fn(),
  setLive: vi.fn(),
  readDtcs: vi.fn(),
  readReadiness: vi.fn(),
  readFreezeFrame: vi.fn(),
}));
vi.mock("./api", () => ({ api: mocks, isTauri: () => false }));

import { overall } from "./precheck";
import { pushFrame, resetLiveData, state } from "./store";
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
  mocks.readFreezeFrame.mockResolvedValue({ dtc: null, values: [] });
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

it("invalidates the previous check on both reconnection and manual identification", async () => {
  await startQuickCheck();
  expect(quickCheckResult()?.items[0].status).toBe("ok");
  state.recheckingVehicle = true;
  expect(quickCheckResult()).toBeNull();
  state.recheckingVehicle = false;
  state.linkRevision++;
  expect(quickCheckResult()).toBeNull();
  mocks.readDtcs.mockResolvedValue({ stored: [{ code: "P0301" }], pending: [], permanent: [] });
  autoQuickCheck();
  await settle();
  expect(quickCheckResult()?.items[0].status).toBe("bad");
  resetLiveData();
  expect(quickCheckResult()).toBeNull();
});

it.each(["none", "rpm", "all"])("only grades samples from this check (%s)", async (mode) => {
  resetLiveData();
  state.catalog = [{key: "rpm", pid: 12}, {key: "coolant_temp", pid: 5}] as typeof state.catalog;
  state.polling = true;
  const frame = (t_ms: number, values: Record<string, number>) =>
    pushFrame({ t_ms, values, missing: [], deferred: [], rate_hz: 1 });
  frame(1000, { rpm: 0, coolant_temp: 30, battery_voltage: 12.6 });
  vi.useFakeTimers();
  try {
    const pending = startQuickCheck();
    await vi.advanceTimersByTimeAsync(250);
    if (mode === "all") frame(1100, { battery_voltage: 12.7 });
    await vi.advanceTimersByTimeAsync(250);
    expect(mocks.readDtcs).not.toHaveBeenCalled();
    if (mode !== "none") frame(1200, { rpm: 0 });
    if (mode === "all") frame(1300, { coolant_temp: 32 });
    await vi.advanceTimersByTimeAsync(4200);
    await pending;
    const items = quickCheckResult()!.items;
    expect(items.find(i => i.id === "battery")?.status).toBe(mode === "all" ? "ok" : "unknown");
    expect(items.find(i => i.id === "coolant")?.status).toBe(mode === "all" ? "ok" : "unknown");
    expect(overall(items)).toBe(mode === "all" ? "ok" : "warn");
    expect(state.extraKeys).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});
