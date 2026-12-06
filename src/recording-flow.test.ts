import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, type RecordingStatus, type VehicleInfo } from "./api";
import * as historyMod from "./history";
import { newProfile, savePrefs, STANDARD_PROFILE } from "./prefs";
import { diagnosticsSaved } from "./recording-diagnostics";
import { state } from "./store";
import * as ui from "./ui";
import { toggleRecording } from "./views/dashboard";

const adapter = {
  version: "ELM327 v1.5",
  protocol: "CAN 11/500",
  protocol_number: "6",
  transport: "USB (COM4)",
  likely_clone: false,
  supported_pids: [0x0c, 0x0d, 0x05],
  unsupported_at: [],
};

const vehicleInfo: VehicleInfo = {
  adapter,
  identity: { vin: "9BWAB45UXRT000123", calibration_id: null, ecu_name: null },
  vinInfo: null,
  batteryVoltage: 13.8,
};

function makeRecordingStatus(overrides: Partial<RecordingStatus> = {}): RecordingStatus {
  return {
    recording: false,
    frames: 0,
    marks: 0,
    lastFrames: 0,
    lastDurationS: 0,
    startedAtUnixMs: null,
    activeId: null,
    lastId: null,
    lastHistoryVehicle: null,
    lastStartedAtUnixMs: null,
    lastEndedAtUnixMs: null,
    lastCaptureDurationMs: null,
    historyError: null,
    events: [],
    full: false,
    ...overrides,
  };
}

describe("synthetic recording start -> stop -> post-prompt flow", () => {
  const realVehicle = {
    vin: "9BWAB45UXRT000123",
    profileId: "onix-2022",
    profileName: "Meu Onix",
    timeZone: "America/Sao_Paulo",
    demo: false,
  };

  beforeEach(() => {
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
    vi.stubGlobal("document", { querySelectorAll: () => [], body: { append: () => {} } });
    const carProfile = { ...newProfile("Meu Onix", "onix-2022"), vin: "9BWAB45UXRT000123" };
    savePrefs({
      profiles: [carProfile],
      activeProfile: carProfile.id,
    });
    state.connection = "connected";
    state.connectionId = 10;
    state.linkRevision = 1;
    state.carSave = "saving";
    state.adapter = adapter;
    state.vehicle = vehicleInfo;
    state.polling = true;
    state.playback = null;
    state.recording = makeRecordingStatus();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("completes real-car recording start, stop, end diagnostics, and post-recording save prompt", async () => {
    const recId = "550e8400-e29b-41d4-a716-446655440000";
    vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicleInfo);
    vi.spyOn(api, "readDtcs").mockResolvedValue({ stored: [], pending: [], permanent: [] });
    vi.spyOn(api, "readFreezeFrame").mockResolvedValue({ dtc: null, values: [] });
    vi.spyOn(api, "readReadiness").mockResolvedValue({ mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] });
    vi.spyOn(api, "readMode06").mockResolvedValue([]);
    vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);
    const finishSpy = vi.spyOn(api, "finishRecordingDiagnostics").mockResolvedValue(undefined);
    const startSpy = vi.spyOn(api, "startRecording").mockResolvedValue(
      makeRecordingStatus({ recording: true, activeId: recId, startedAtUnixMs: 1_700_000_000_000 }),
    );
    const stopResult = makeRecordingStatus({
      recording: false,
      activeId: null,
      lastId: recId,
      lastFrames: 120,
      lastDurationS: 45,
      lastHistoryVehicle: realVehicle,
      lastStartedAtUnixMs: 1_700_000_000_000,
      lastEndedAtUnixMs: 1_700_000_045_000,
      lastCaptureDurationMs: 45_000,
    });
    const stopSpy = vi.spyOn(api, "stopRecording").mockResolvedValue(stopResult);
    const promptSpy = vi.spyOn(historyMod, "promptAfterRecording").mockResolvedValue(undefined);
    vi.spyOn(ui, "toast").mockImplementation(() => undefined);

    await toggleRecording();
    expect(startSpy).toHaveBeenCalledWith(10, expect.objectContaining({ profileId: "onix-2022", demo: false }), expect.anything(), expect.any(String));
    expect(state.recording.recording).toBe(true);

    await toggleRecording();
    await diagnosticsSaved();

    expect(stopSpy).toHaveBeenCalledWith(recId);
    expect(state.recording.recording).toBe(false);
    expect(state.recording.lastId).toBe(recId);
    expect(promptSpy).toHaveBeenCalledWith(stopResult);
    expect(finishSpy).toHaveBeenCalledWith(recId);
  });

  it("still prompts and triggers Passo 2 when connection closes or activeId is missing during stop", async () => {
    const recId = "550e8400-e29b-41d4-a716-446655440001";
    state.recording = makeRecordingStatus({ recording: true, activeId: null, frames: 30 });
    const stopResult = makeRecordingStatus({
      recording: false,
      activeId: null,
      lastId: recId,
      lastFrames: 30,
      lastDurationS: 10,
      lastHistoryVehicle: realVehicle,
    });
    vi.spyOn(api, "stopRecording").mockImplementation(async () => {
      // Simulate connection drop right as the user clicked Stop.
      state.connection = "disconnected";
      state.connectionId = 11;
      return stopResult;
    });
    const finishSpy = vi.spyOn(api, "finishRecordingDiagnostics").mockResolvedValue(undefined);
    const promptSpy = vi.spyOn(historyMod, "promptAfterRecording").mockResolvedValue(undefined);
    vi.spyOn(ui, "toast").mockImplementation(() => undefined);

    await toggleRecording();
    await diagnosticsSaved();

    expect(state.recording.recording).toBe(false);
    expect(promptSpy).toHaveBeenCalledWith(stopResult);
    expect(finishSpy).toHaveBeenCalledWith(recId);
  });

  it("notifies the user instead of failing silently when stopped with zero frames", async () => {
    const recId = "550e8400-e29b-41d4-a716-446655440002";
    state.recording = makeRecordingStatus({ recording: true, activeId: recId, frames: 0 });
    vi.spyOn(api, "stopRecording").mockResolvedValue(
      makeRecordingStatus({ recording: false, lastId: recId, lastFrames: 0 }),
    );
    vi.spyOn(api, "finishRecordingDiagnostics").mockResolvedValue(undefined);
    const promptSpy = vi.spyOn(historyMod, "promptAfterRecording").mockResolvedValue(undefined);
    const toastSpy = vi.spyOn(ui, "toast").mockImplementation(() => undefined);

    await toggleRecording();
    expect(promptSpy).not.toHaveBeenCalled();
    expect(toastSpy).toHaveBeenCalledWith(expect.any(String), "info");
    expect(STANDARD_PROFILE).toBe("standard");
  });

  it("blocks manual recording when saving is disabled for the connection, unless explicitly allowed for pre-purchase", async () => {
    state.carSave = "off";
    const startSpy = vi.spyOn(api, "startRecording").mockResolvedValue(
      makeRecordingStatus({ recording: true, activeId: "pp-id", startedAtUnixMs: 1_700_000_000_000 }),
    );
    vi.spyOn(ui, "toast").mockImplementation(() => undefined);
    vi.spyOn(api, "readVehicleInfo").mockResolvedValue(vehicleInfo);
    vi.spyOn(api, "readDtcs").mockResolvedValue({ stored: [], pending: [], permanent: [] });
    vi.spyOn(api, "readFreezeFrame").mockResolvedValue({ dtc: null, values: [] });
    vi.spyOn(api, "readReadiness").mockResolvedValue({ mil_on: false, dtc_count: 0, compression_ignition: false, monitors: [] });
    vi.spyOn(api, "readMode06").mockResolvedValue([]);
    vi.spyOn(api, "addRecordingDiagnostics").mockResolvedValue(true);

    // Manual dashboard/sessions recording is blocked when `carSave === "off"`.
    await toggleRecording();
    expect(startSpy).not.toHaveBeenCalled();

    // Pre-purchase test drive explicitly allows memory-only capture (`demo: true`).
    await toggleRecording({ prompt: false, allowUnsaved: true });
    await diagnosticsSaved();
    expect(startSpy).toHaveBeenCalledWith(10, expect.objectContaining({ demo: true }), expect.anything(), expect.any(String));
  });
});
