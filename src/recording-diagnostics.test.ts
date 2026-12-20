import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, type DtcReport, type Readiness, type TestResult, type VehicleInfo } from "./api";
import { diagnosticsSaved, saveDiagnostics, savingDiagnostics } from "./recording-diagnostics";
import { state } from "./store";

const vehicle: VehicleInfo = {
  adapter: {
    version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial",
    likely_clone: false, supported_pids: [], unsupported_at: [],
  },
  identity: { vin: "9BWAB45UXRT000123", calibration_id: null, ecu_name: null },
  vinInfo: null,
  batteryVoltage: 12.6,
};
const dtcs: DtcReport = { stored: [], pending: [], permanent: [] };
const readiness: Readiness = { mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] };

beforeEach(() => {
  state.connection = "connected";
  state.adapter = vehicle.adapter;
  state.connectionId = 1;
  state.linkRevision = 1;
  state.link = null;
  state.playback = null;
  state.vehicle = null;
  state.dtcs = null;
  state.freeze = null;
  state.readiness = null;
  state.mode06 = null;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("recording diagnostics", () => {
  it.each(["connected", "disconnected"] as const)("waits for native finalization while %s", async (connection) => {
    state.connection = connection;
    vi.spyOn(api, "readDtcs").mockResolvedValue(dtcs);
    vi.spyOn(api, "readReadiness").mockResolvedValue(readiness);
    vi.spyOn(api, "readMode06").mockResolvedValue([]);
    vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);
    let release!: () => void;
    const finish = vi.spyOn(api, "finishRecordingDiagnostics").mockImplementation(() => new Promise<void>((resolve) => { release = resolve; }));
    saveDiagnostics("end", "rec");
    let done = false;
    const waiting = diagnosticsSaved().then(() => { done = true; });
    await vi.waitFor(() => expect(finish).toHaveBeenCalled());
    expect(done).toBe(false);
    expect(savingDiagnostics()).toBe(true);
    release();
    await waiting;
    expect(savingDiagnostics()).toBe(false);
  });

  it("runs the next capture after an unexpected capture or finish failure", async () => {
    vi.spyOn(api, "readDtcs").mockResolvedValue(dtcs);
    vi.spyOn(api, "readReadiness").mockResolvedValue(readiness);
    vi.spyOn(api, "readMode06").mockResolvedValue([]);
    const add = vi.spyOn(api, "addRecordingDiagnostics").mockImplementationOnce(() => { throw Error("sync error"); }).mockResolvedValue(true);
    const finish = vi.spyOn(api, "finishRecordingDiagnostics").mockRejectedValueOnce(Error("ipc")).mockResolvedValue(undefined);
    saveDiagnostics("end", "first");
    saveDiagnostics("end", "next");
    await diagnosticsSaved();
    expect(add).toHaveBeenCalledTimes(2);
    expect(finish.mock.calls).toEqual([["first"], ["next"]]);
  });

  it("ignores start when disconnected, but still notifies end diagnostics finalization", async () => {
    const spy = vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);
    const finishSpy = vi.spyOn(api, "finishRecordingDiagnostics").mockResolvedValue(undefined);
    saveDiagnostics("start", null);
    state.connection = "disconnected";
    saveDiagnostics("start", "rec-1");
    saveDiagnostics("end", "rec-1");
    await diagnosticsSaved();
    expect(spy).not.toHaveBeenCalled();
    expect(finishSpy).toHaveBeenCalledWith("rec-1");
  });

  it("captures start and end diagnostics in order and survives optional read failures", async () => {
    vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicle);
    vi.spyOn(api, "readDtcs").mockResolvedValue(dtcs);
    vi.spyOn(api, "readFreezeFrame").mockRejectedValue(new Error("no freeze"));
    vi.spyOn(api, "readReadiness").mockResolvedValue(readiness);
    vi.spyOn(api, "readMode06").mockRejectedValue(new Error("no mode06"));
    const addSpy = vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);

    saveDiagnostics("start", "rec-1");
    expect(savingDiagnostics()).toBe(true);
    saveDiagnostics("end", "rec-1");
    await diagnosticsSaved();

    expect(savingDiagnostics()).toBe(false);
    expect(addSpy).toHaveBeenCalledTimes(2);
    expect(addSpy.mock.calls[0][1]).toMatchObject({ moment: "start", vehicle, dtcs, readiness });
    expect(addSpy.mock.calls[1][1]).toMatchObject({ moment: "end", dtcs, readiness });
  });

  it("reads Mode 06 again at the end, when this drive's tests are ready", async () => {
    const early = [{ mid: 0xa2, tid: 0x0b, uas_id: 0x24, value: 0, min: 0, max: 10, passed: true, unit: "", scaled: true }] as unknown as TestResult[];
    const late = [{ ...early[0], value: 4 }];
    vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicle);
    vi.spyOn(api, "readDtcs").mockResolvedValue(dtcs);
    vi.spyOn(api, "readFreezeFrame").mockRejectedValue(new Error("no freeze"));
    vi.spyOn(api, "readReadiness").mockResolvedValue(readiness);
    vi.spyOn(api, "readMode06").mockResolvedValueOnce(early).mockResolvedValueOnce(late);
    const addSpy = vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);

    saveDiagnostics("start", "rec-1");
    saveDiagnostics("end", "rec-1");
    await diagnosticsSaved();

    expect(addSpy.mock.calls[0][1]).toMatchObject({ moment: "start", mode06: early });
    expect(addSpy.mock.calls[1][1]).toMatchObject({ moment: "end", mode06: late });
    expect(state.mode06).toEqual(late);
  });

  it("aborts saving if the link revision changes mid-capture", async () => {
    let resolveVehicle!: (v: VehicleInfo) => void;
    const called = new Promise<void>((r) => {
      vi.spyOn(api, "readVehicleInfo").mockImplementation(() => {
        r();
        return new Promise((reply) => { resolveVehicle = reply; });
      });
    });
    const dtcSpy = vi.spyOn(api, "readDtcs").mockResolvedValue(dtcs);
    const addSpy = vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);

    saveDiagnostics("start", "rec-1");
    await called;
    ++state.linkRevision;
    resolveVehicle(vehicle);
    await diagnosticsSaved();

    expect(dtcSpy).not.toHaveBeenCalled();
    expect(addSpy).not.toHaveBeenCalled();
    expect(state.vehicle).toBeNull();
  });
});

it("drops pending and queued reads after reidentification on the same transport", async () => {
  const { resetLiveData } = await import("./store");
  let complete!: (r: DtcReport) => void;
  const response = new Promise<DtcReport>(resolve => { complete = resolve; });
  const read = vi.spyOn(api, "readDtcs").mockReturnValue(response);
  const add = vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);
  vi.spyOn(api, "finishRecordingDiagnostics").mockResolvedValue(undefined);
  saveDiagnostics("end", "first");
  saveDiagnostics("end", "queued");
  await vi.waitFor(() => expect(read).toHaveBeenCalledOnce());
  resetLiveData();
  complete(dtcs);
  await diagnosticsSaved();
  expect(read).toHaveBeenCalledOnce();
  expect(state.dtcs).toBeNull();
  expect(add).not.toHaveBeenCalled();
});
