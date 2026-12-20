import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang } from "./i18n";
import type { RecordingStatus } from "./api";
import { setExportPrivacy } from "./privacy";
import { currentHistoryVehicle, historyFileName, historyVehicleKey, historyVehicleName, openExternalRecordingReport, openSavedSessionReport, promptAfterRecording, type HistoryEntry, type HistoryVehicle } from "./history";
import { FIRST_PROFILE, STANDARD_PROFILE, enterDemoProfile, leaveDemoProfile, matchVin, newProfile, prefs, profile, saveProfile, savePrefs } from "./prefs";
import { state } from "./store";

const mocked = vi.hoisted(() => ({
  ask: vi.fn(),
  historySave: vi.fn(),
  historyList: vi.fn(),
  historyReadReport: vi.fn(),
  recordingFileIdentity: vi.fn(),
  recordingReport: vi.fn(),
  getPrivacy: vi.fn(),
  buildReportHtml: vi.fn(() => "<html></html>"),
  openReport: vi.fn(),
}));

vi.mock("./ui", async (original) => ({ ...(await original<typeof import("./ui")>()), toast: vi.fn(), confirmSheet: mocked.ask }));
vi.mock("./api", () => ({ isTauri: () => false, api: {
  historySave: mocked.historySave,
  historyList: mocked.historyList,
  historyReadReport: mocked.historyReadReport,
  recordingFileIdentity: mocked.recordingFileIdentity,
  recordingReport: mocked.recordingReport,
  getPrivacy: mocked.getPrivacy,
} }));
vi.mock("./recording-diagnostics", () => ({ diagnosticsSaved: async () => undefined }));
vi.mock("./views/report", () => ({ buildReportHtml: mocked.buildReportHtml }));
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
  mocked.getPrivacy.mockResolvedValue({ effective: "private", persisted: "private", pending: false, diaryConfirmed: true });
  mocked.historyList.mockResolvedValue([]);
  mocked.historyReadReport.mockResolvedValue({});
  mocked.recordingFileIdentity.mockResolvedValue({ adapter: "ELM327", vin: vehicle.vin });
  mocked.recordingReport.mockResolvedValue({});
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

    // Private (default): no profile name in the file name (P19).
    expect(historyFileName({ kind: "session", vehicle, startedAtUnixMs: start })).toBe("OBD2_Sessão_2026-11-30_13-00-00");
    setExportPrivacy("full");
    expect(historyFileName({ kind: "session", vehicle, startedAtUnixMs: start })).toMatch(/^OBD2_Sessão_Meu-Onix_2026-11-30_13-00-00$/);
    setExportPrivacy("private");
  });

  it("keeps the VIN on one profile without discarding the other profile", () => {
    const first = { ...newProfile("Meu Onix", FIRST_PROFILE), vin: vehicle.vin };
    const duplicate = { ...first, id: "duplicate", name: "Outro nome" };
    savePrefs({ profiles: [first, duplicate] });
    expect(historyVehicleName(vehicle)).toBe("Meu Onix");
    expect(prefs().profiles.find((p) => p.id === "duplicate")?.vin).toBeNull();
  });

  it("opens external JSON reports in memory and restricts to preview when saving is switched off", async () => {
    state.connection = "connected";
    state.carSave = "off";
    await openExternalRecordingReport("C:\\temp\\gravacao.json", "gravacao.json");
    expect(mocked.recordingFileIdentity).toHaveBeenCalledWith("C:\\temp\\gravacao.json");
    expect(mocked.recordingReport).toHaveBeenCalledWith("C:\\temp\\gravacao.json");
    expect(mocked.openReport).toHaveBeenCalledWith(expect.any(String), undefined, undefined, undefined, true, undefined, expect.any(Function));
  });

  it("refuses external demo JSON files when opening a report", async () => {
    mocked.recordingFileIdentity.mockResolvedValueOnce({ adapter: "ELM327 (Demo (clone))", vin: null });
    await openExternalRecordingReport("C:\\temp\\demo.json", "demo.json");
    expect(mocked.recordingReport).not.toHaveBeenCalled();
    expect(mocked.openReport).not.toHaveBeenCalled();
  });

  it("reads saved session reports directly from History", async () => {
    const entry: HistoryEntry = {
      id: `session:${status.lastId}`,
      kind: "session",
      vehicle: { ...vehicle, profileId: FIRST_PROFILE, profileName: "Nome antigo", previousProfileNames: ["Inicial", "Segundo"] },
      startedAtUnixMs: start,
      endedAtUnixMs: start + 4000,
      durationMs: 4000,
      saved: false,
      revision: 1,
    };
    mocked.historyList.mockResolvedValueOnce([entry]);
    state.connection = "connected";
    state.carSave = "saving";
    await openSavedSessionReport(status.lastId!);
    expect(mocked.buildReportHtml).toHaveBeenCalledWith({}, undefined, expect.objectContaining({
      privateNames: ["Nome antigo", "Inicial", "Segundo", "Meu carro"],
    }));
    expect(mocked.historyReadReport).toHaveBeenCalledWith(`session:${status.lastId}`);
    expect(mocked.openReport).toHaveBeenCalledWith(expect.any(String), expect.stringMatching(/^OBD2_Sessão_/), expect.any(Function), false, false, expect.any(Function), expect.any(Function));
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

  it("cleans the profile name for a file name in full privacy", () => {
    setExportPrivacy("full");
    const name = historyFileName({
      kind: "session", vehicle: { ...vehicle, profileName: "Carro / viagem" },
      startedAtUnixMs: start,
    });
    setExportPrivacy("private");
    expect(name).toMatch(/^OBD2_Sessão_Carro-+viagem_2026-11-30_13-00-00$/);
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
