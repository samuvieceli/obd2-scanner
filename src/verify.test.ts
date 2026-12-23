// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ setLive: vi.fn(), readFreezeFrame: vi.fn() }));
vi.mock("./api", () => ({ api: mocks, isTauri: () => false }));

import type { DtcInfo, DtcReport, Finding, FreezeFrame } from "./api";
import { freezeSentence, readFreezeWithCodes } from "./freeze";
import { setLang, t } from "./i18n";
import { pushFrame, state } from "./store";
import { alertTarget, alertVerifyButton, verifyButton, verifyTarget } from "./views/verify";
import { checkView } from "./views/quick-check";

const finding = (id: string): Finding => ({ id, severity: "warning", values: {} }) as Finding;
const previous = { ...state };

beforeEach(() => {
  setLang("pt-BR");
  vi.resetAllMocks();
  mocks.setLive.mockResolvedValue(undefined);
  Object.assign(state, {
    connection: "connected", link: null, playback: null, vehicleError: null, identifyingVehicle: false, recheckingVehicle: false,
    problemPanel: null, dashboardPreset: null, freeze: null,
    adapter: { version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial", likely_clone: false, supported_pids: [0x05, 0x0c, 0x0d], unsupported_at: [] },
    catalog: [["coolant_temp", 0x05], ["rpm", 0x0c], ["speed", 0x0d]].map(([key, pid]) => ({ key, pid, min: 0, max: 100, unit: "", category: "engine" })),
  });
  location.hash = "";
});
afterEach(() => { Object.assign(state, previous); });

describe("from an active alert to where it is confirmed", () => {
  it("leads to the panel or test of that reading, closing the window first", () => {
    expect(alertTarget("coolant_temp")).toEqual({ panel: "cooling" });
    expect(alertTarget("ltft_b1")).toEqual({ test: "trims" });
    const order: string[] = [];
    alertVerifyButton("coolant_temp", () => order.push(location.hash))!.click();
    expect(order).toEqual([""]);
    expect(location.hash).toBe("#/dashboard");
  });

  it("sends a voltage alert to the alternator only with the engine running", () => {
    state.polling = true;
    pushFrame({ t_ms: 1000, values: { rpm: 0 }, missing: [], deferred: [], rate_hz: 1 });
    expect(alertTarget("battery_voltage")).toEqual({ test: "battery" });
    pushFrame({ t_ms: 2000, values: { rpm: 850 }, missing: [], deferred: [], rate_hz: 1 });
    expect(alertTarget("battery_voltage")).toEqual({ test: "battery", from: "alternator" });
  });

  it("has no button without a place, without a car or over a recording", () => {
    const button = (key: string) => alertVerifyButton(key, () => undefined);
    expect(button("rpm")).toBeNull();
    expect(button("coolant_temp")).not.toBeNull();
    state.connection = "disconnected";
    expect(button("coolant_temp")).toBeNull();
    state.connection = "connected";
    state.playback = {} as typeof state.playback;
    expect(button("coolant_temp")).toBeNull();
  });
});

describe("from a finding to where it is confirmed", () => {
  it("sends each finding to its test or panel, bank 2 away from the bank 1 map", () => {
    expect(verifyTarget("charging_low")).toEqual({ test: "battery", from: "alternator" });
    expect(verifyTarget("battery_low")).toEqual({ test: "battery" });
    expect(verifyTarget("mixture_lean_b1")).toEqual({ test: "trims" });
    expect(verifyTarget("mixture_lean_b2")).toEqual({ panel: "injection" });
    expect(verifyTarget("coolant_overheat")).toEqual({ panel: "cooling" });
  });

  it("has no button for what is fine or cannot be confirmed on screen", () => {
    for (const id of ["coolant_ok", "engine_warming_up", "fuel_low", "speed_no_signal", "unknown"]) expect(verifyButton(finding(id))).toBeNull();
  });

  it("opens the panel, and has no button when it is already on screen or the car has none of its readings", () => {
    verifyButton(finding("coolant_high"))!.click();
    expect(location.hash).toBe("#/dashboard");
    expect(state.liveKeys).toEqual(["coolant_temp", "rpm", "speed"]);
    expect(mocks.setLive).toHaveBeenCalledOnce();
    expect(verifyButton(finding("coolant_high"))).toBeNull();
    // The idle panel is empty in a car that reports nothing.
    state.adapter = { ...state.adapter!, supported_pids: [] };
    expect(verifyButton(finding("idle_high"))).toBeNull();
  });
});

describe("buttons of the quick check", () => {
  const buttons = (items: Parameters<typeof checkView>[0]["items"]) =>
    [...checkView({ at: 0, items }).querySelectorAll(".btn")].map((b) => b.textContent);

  it("gives one button per problem and only one for the codes and their light", () => {
    expect(buttons([
      { id: "codes", status: "bad", params: { n: 1, p: 0 }, variant: "stored" },
      { id: "mil", status: "bad", params: {} },
      { id: "alternator", status: "bad", params: { v: 11.5 }, variant: "low" },
      { id: "coolant", status: "warn", params: { c: 110 }, variant: "warm" },
    ])).toEqual(["codes", "battery", "coolant"].map((k) => t(`journey.check.actions.${k}`)));
  });

  it("shows none for what is fine or was not read", () => {
    expect(buttons([{ id: "codes", status: "ok", params: {} }, { id: "battery", status: "unknown", params: {} }])).toEqual([]);
  });
});

describe("moment of the fault", () => {
  const dtc = { code: "P0301" } as DtcInfo;
  const frame = (values: Record<string, number>): FreezeFrame => ({ dtc, values: Object.entries(values).map(([key, value]) => ({ key, value })) });
  const codes = (stored: DtcInfo[]) => ({ stored, pending: [], permanent: [] }) as unknown as DtcReport;

  it("tells it in one sentence, with only what the car recorded", () => {
    expect(freezeSentence(frame({ speed: 80, rpm: 3200, coolant_temp: 92 }))).toBe("Aconteceu a 80 km/h, com o motor a 3.200 rpm, motor quente (92 °C).");
    expect(freezeSentence(frame({ speed: 0, coolant_temp: 20 }))).toBe("Aconteceu com o carro parado, motor frio (20 °C).");
    expect(freezeSentence(frame({ fuel_pressure: 300 }))).toBeNull();
  });

  it("reads it only when there is a confirmed code, and a car without it changes nothing", async () => {
    await readFreezeWithCodes(codes([]));
    await readFreezeWithCodes(null);
    expect(mocks.readFreezeFrame).not.toHaveBeenCalled();
    mocks.readFreezeFrame.mockRejectedValueOnce(new Error("NO DATA"));
    await readFreezeWithCodes(codes([dtc]));
    expect(state.freeze).toBeNull();
    const f = frame({ speed: 80 });
    mocks.readFreezeFrame.mockResolvedValueOnce(f);
    await readFreezeWithCodes(codes([dtc]));
    expect(state.freeze).toBe(f);
  });

  it("drops the frame of a code that is gone, but not after an incomplete read", async () => {
    const f = { ...frame({ speed: 80 }), dtc };
    state.freeze = f;
    await readFreezeWithCodes({ ...codes([]), storedAvailable: false });
    expect(state.freeze).toBe(f);
    mocks.readFreezeFrame.mockRejectedValueOnce(new Error("NO DATA"));
    await readFreezeWithCodes(codes([dtc]));
    expect(state.freeze).toBe(f);
    await readFreezeWithCodes(codes([]));
    expect(state.freeze).toBeNull();
  });
});
