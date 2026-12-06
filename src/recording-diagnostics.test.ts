import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, type DtcReport, type Readiness, type VehicleInfo } from "./api";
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
