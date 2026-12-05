import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FIRST_PROFILE, STANDARD_PROFILE, newProfile, savePrefs } from "./prefs";
import { canImportVehicleData, importOwner, profileForRecordingVin, recordingIsDemo } from "./recording-owner";
import { state } from "./store";

vi.mock("./ui", async (original) => ({ ...await original<typeof import("./ui")>(), toast: vi.fn() }));
const dialog = vi.hoisted(() => ({ ask: vi.fn(async () => true) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: dialog.ask }));

const VIN = "9BWAB45UXRT000123";
const OTHER = "9BWAB45UXRT000124";

beforeEach(() => {
  const store = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  });
  state.connection = "disconnected";
  state.connectionId = 1;
  state.linkRevision = 1;
  state.carSave = "pending";
  state.adapter = null;
  state.restoringBackup = false;
  state.deletingProfile = false;
  dialog.ask.mockReset().mockResolvedValue(true);
  savePrefs({
    profiles: [newProfile("Meu carro", FIRST_PROFILE), { ...newProfile("Onix", "onix"), vin: VIN }],
    activeProfile: FIRST_PROFILE,
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("recording owner", () => {
  it("recognizes demo adapters", () => {
    expect(recordingIsDemo({ adapter: "Demo" })).toBe(true);
    expect(recordingIsDemo({ adapter: "ELM327 (Demo (clone))" })).toBe(true);
    expect(recordingIsDemo({ adapter: "ELM327 (Serial COM3)" })).toBe(false);
  });

  it("blocks importing while connecting, deleting, restoring, or unsaved", () => {
    expect(canImportVehicleData()).toBe(true);
    state.connection = "connecting";
    expect(canImportVehicleData()).toBe(false);
    state.connection = "connected";
    state.carSave = "pending";
    expect(canImportVehicleData()).toBe(false);
    state.carSave = "saving";
    expect(canImportVehicleData()).toBe(true);
    state.deletingProfile = true;
    expect(canImportVehicleData()).toBe(false);
    state.deletingProfile = false;
    state.restoringBackup = true;
    expect(canImportVehicleData()).toBe(false);
  });

  it("never matches Standard profile by VIN", () => {
    savePrefs({ profiles: [{ ...newProfile("Padrão", STANDARD_PROFILE), vin: VIN }] });
    expect(profileForRecordingVin({ adapter: "Serial", vin: VIN })).toBeUndefined();
  });

  it("rejects demo recordings, unknown VINs, and stale link confirmations", async () => {
    expect(await importOwner({ adapter: "Demo", vin: VIN })).toBeNull();
    expect(await importOwner({ adapter: "Serial", vin: OTHER })).toBeNull();
    expect(await importOwner({ adapter: "Serial", vin: VIN })).toMatchObject({ id: "onix" });

    let respond!: (yes: boolean) => void;
    dialog.ask.mockImplementationOnce(() => new Promise((r) => { respond = r; }));
    const pending = importOwner({ adapter: "Serial", vin: null });
    ++state.linkRevision;
    respond(true);
    expect(await pending).toBeNull();
  });
});
