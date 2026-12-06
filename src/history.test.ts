import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang } from "./i18n";
import type { RecordingStatus } from "./api";
import { currentHistoryVehicle, generateRecordingReport, historyFileName, historyVehicleKey, historyVehicleName, promptAfterRecording, type HistoryVehicle } from "./history";
import { FIRST_PROFILE, STANDARD_PROFILE, enterDemoProfile, leaveDemoProfile, matchVin, newProfile, prefs, profile, saveProfile, savePrefs } from "./prefs";
import { state } from "./store";

const mocked = vi.hoisted(() => ({
  ask: vi.fn(),
  historySave: vi.fn(),
  createRecordingReport: vi.fn(),
  openReport: vi.fn(),
  pickExport: vi.fn(),
  exportSession: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: mocked.ask }));
vi.mock("./ui", async (original) => ({ ...(await original<typeof import("./ui")>()), toast: vi.fn() }));
vi.mock("./file-dialog", () => ({ pickExport: mocked.pickExport }));
vi.mock("./api", () => ({ isTauri: () => false, api: {
  exportSession: mocked.exportSession,
  historySave: mocked.historySave,
  createRecordingReport: mocked.createRecordingReport,
} }));
vi.mock("./recording-diagnostics", () => ({ diagnosticsSaved: async () => undefined }));
vi.mock("./views/report", () => ({ buildReportHtml: () => "<html></html>" }));
vi.mock("./views/sessions", () => ({ openReport: mocked.openReport }));

const start = Date.parse("2026-11-30T16:00:00Z");
const vehicle: HistoryVehicle = {
  profileId: null, profileName: null, vin: "9BWAB45UXRT000123",
  timeZone: "America/Sao_Paulo", demo: false,
};
const status: RecordingStatus = {
  recording: false, frames: 0, marks: 0, lastFrames: 12, lastDurationS: 4,
  startedAtUnixMs: start, activeId: null, lastId: "stable-id", lastHistoryVehicle: vehicle,
  lastStartedAtUnixMs: start, lastEndedAtUnixMs: start + 4000, lastCaptureDurationMs: 4000,
  historyError: null, events: [],
};

beforeEach(() => {
  vi.resetAllMocks();
  setLang("pt-BR");
  savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE)], activeProfile: FIRST_PROFILE });
  state.connection = "disconnected";
  state.carSave = "pending";
  state.adapter = null;
  state.vehicle = null;
  mocked.createRecordingReport.mockResolvedValue({ report: {}, historyError: null, historyItem: null });
});

describe("local history", () => {
  it("uses different groups for Default vehicles and falls back to an explicitly selected profile", () => {
    expect(historyVehicleKey(vehicle)).not.toBe(historyVehicleKey({ ...vehicle, vin: "9BWAB45UXRT000124" }));
    expect(historyVehicleKey({ ...vehicle, vin: null, profileId: "manual" })).toBe("profile:manual");
    expect(historyVehicleKey({ ...vehicle, vin: null, profileId: STANDARD_PROFILE })).toBe("unidentified");
  });

  it("gives a car without VIN to the active profile only after the person chose it", () => {
    // Nothing connected: the screens show the active car.
    expect(currentHistoryVehicle()).toMatchObject({ vin: null, profileId: FIRST_PROFILE, profileName: "Meu carro" });
    state.connection = "connected";
    state.adapter = { transport: "Serial COM3" } as typeof state.adapter;
    // Connected, question not answered (or "do not save"): no profile.
    expect(currentHistoryVehicle()).toMatchObject({ vin: null, profileId: null, profileName: null });
    state.carSave = "off";
    expect(currentHistoryVehicle()).toMatchObject({ profileId: null });
    state.carSave = "saving";
    expect(currentHistoryVehicle()).toMatchObject({ vin: null, profileId: FIRST_PROFILE });
  });

  it("shows every item of a car under its current name, in one group", () => {
    const first = { ...newProfile("Meu Onix", FIRST_PROFILE), vin: vehicle.vin };
    const other = { ...newProfile("Outro carro", "other"), vin: "9BWAB45UXRT000124" };
    savePrefs({ profiles: [first, other], activeProfile: other.id });
    expect(historyVehicleName(vehicle)).toBe("Meu Onix");
    // Renamed since the recording: the current name wins.
    expect(historyVehicleName({ ...vehicle, profileId: FIRST_PROFILE, profileName: "Nome gravado" })).toBe("Meu Onix");
    // Found by VIN or by profile id: the same group.
    expect(historyVehicleKey(vehicle)).toBe(`profile:${FIRST_PROFILE}`);
    expect(historyVehicleKey({ ...vehicle, vin: null, profileId: FIRST_PROFILE })).toBe(historyVehicleKey(vehicle));
    expect(historyVehicleKey({ ...vehicle, vin: other.vin })).not.toBe(historyVehicleKey(vehicle));
    expect(historyVehicleName({ ...vehicle, vin: "9BWAB45UXRT000125" })).toBe("Sem perfil");
    expect(historyVehicleName({ ...vehicle, vin: null })).toBe("Sem identificação");
    // A deleted profile keeps the name recorded with the item.
    expect(historyVehicleName({ ...vehicle, vin: null, profileId: "gone", profileName: "Carro antigo" })).toBe("Carro antigo");

    const name = historyFileName({
      kind: "session", vehicle,
      startedAtUnixMs: start, endedAtUnixMs: start + 4000, durationMs: 4000,
    });
    expect(name).toMatch(/^OBD2_Sessão_Meu-Onix_/);
  });

  it("keeps the VIN on one profile without discarding the other profile", () => {
    const first = { ...newProfile("Meu Onix", FIRST_PROFILE), vin: vehicle.vin };
    const duplicate = { ...first, id: "duplicate", name: "Outro nome" };
    savePrefs({ profiles: [first, duplicate] });
    expect(historyVehicleName(vehicle)).toBe("Meu Onix");
    expect(prefs().profiles.find((p) => p.id === "duplicate")?.vin).toBeNull();
  });

  it("requests only a preview while a real connection has saving switched off", async () => {
    state.connection = "connected";
    state.carSave = "off";
    await generateRecordingReport(undefined, status.lastId ?? undefined);
    expect(mocked.createRecordingReport).toHaveBeenCalledWith(undefined, status.lastId, undefined, true);
    expect(mocked.openReport).toHaveBeenCalledWith(expect.any(String), undefined, undefined, undefined, true);
  });

  it("never writes the demo profile or settings to window storage", () => {
    const write = vi.fn();
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: write });
    try {
      enterDemoProfile();
      saveProfile({ fuel: "diesel" });
      savePrefs({ tripComputer: true });
      expect(profile()).toMatchObject({ id: STANDARD_PROFILE, fuel: "diesel" });
      expect(write).not.toHaveBeenCalled();
      leaveDemoProfile();
      expect(profile().id).toBe(FIRST_PROFILE);
      expect(profile().fuel).not.toBe("diesel");
      expect(write).not.toHaveBeenCalled();
    } finally {
      leaveDemoProfile();
      vi.unstubAllGlobals();
    }
  });

  it("gives the demo a fresh Padrão profile and puts the car back when it closes", () => {
    const previous = { ...newProfile("Carro anterior", FIRST_PROFILE), vin: vehicle.vin };
    savePrefs({ profiles: [previous], activeProfile: previous.id });
    enterDemoProfile();
    expect(profile()).toMatchObject({ id: STANDARD_PROFILE, name: "Padrão", vin: null });
    // Changes made during the demo never reach the real car...
    saveProfile({ fuel: "diesel", name: "Mexido na demo" });
    expect(prefs().profiles.find((p) => p.id === previous.id)).toEqual(previous);
    leaveDemoProfile();
    // ...and "Padrão" is gone with them.
    expect(profile()).toEqual(previous);
    expect(prefs().profiles.map((p) => p.id)).toEqual([previous.id]);
    enterDemoProfile();
    expect(profile()).toMatchObject({ id: STANDARD_PROFILE, name: "Padrão", fuel: "auto" });
    leaveDemoProfile();
    expect(matchVin(vehicle.vin!)).toEqual({ kind: "same" });
  });

  it("preserves type, profile, times with offsets, and duration in export names", () => {
    const name = historyFileName({
      kind: "session", vehicle: { ...vehicle, profileName: "Carro / viagem" },
      startedAtUnixMs: start, endedAtUnixMs: start + 4000, durationMs: 4000,
    });
    expect(name).toMatch(/^OBD2_Sessão_Carro-+viagem_/);
    expect(name).toContain("2026-11-30_13-00-00_UTC-03-00");
    expect(name).toContain("2026-11-30_13-00-04_UTC-03-00");
    expect(name).toMatch(/_4-s$/);
  });

  it("prompts with a single dialog instead of native multi-step ask dialogs", async () => {
    type FakeNode = {
      tag: string;
      props: Record<string, unknown> | null;
      children: unknown[];
      checked?: boolean;
      onclick?: () => void;
      close: ReturnType<typeof vi.fn>;
      remove: ReturnType<typeof vi.fn>;
      showModal: ReturnType<typeof vi.fn>;
      addEventListener: ReturnType<typeof vi.fn>;
      append: (...args: unknown[]) => void;
    };
    const allNodes: FakeNode[] = [];
    const makeNode = (tag: string, props: Record<string, unknown> | null, children: unknown[]): FakeNode => {
      const node: FakeNode = {
        tag,
        props,
        children,
        checked: Boolean(props?.checked),
        onclick: props?.onclick as (() => void) | undefined,
        close: vi.fn(),
        remove: vi.fn(),
        showModal: vi.fn(),
        addEventListener: vi.fn(),
        append(...args: unknown[]) {
          this.children.push(...args);
        },
      };
      allNodes.push(node);
      return node;
    };
    vi.stubGlobal("document", { body: { append: vi.fn() } });
    const ui = await import("./ui");
    vi.spyOn(ui, "h").mockImplementation(((tag: string, props: Record<string, unknown> | null, ...children: unknown[]) =>
      makeNode(tag, props, children)) as unknown as typeof ui.h);
    vi.spyOn(ui, "button").mockImplementation(((label: string, onclick: () => void) =>
      makeNode("button", { label, onclick }, [])) as unknown as typeof ui.button);
    try {
      const p = promptAfterRecording(status);
      const pin = allNodes.find((n) => n.tag === "input" && n.props?.type === "checkbox");
      expect(pin).toBeDefined();
      pin!.checked = true;
      const buttons = allNodes.filter((n) => n.tag === "button");
      buttons.at(-1)!.onclick!();
      await p;
      expect(mocked.ask).not.toHaveBeenCalled();
      expect(mocked.historySave).toHaveBeenCalledWith(`session:${status.lastId}`);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
