import { describe, expect, it } from "vitest";
import { makerOffered, stateLabel, unconfirmedMakerGroups } from "./maker";
import { pidText, setLang } from "./i18n";
import { pidCode, pidDetails, pidMatches } from "./ui";
import { confirmedParameterKeys, state } from "./store";
import type { MakerParam } from "./api";

const param = (over: Partial<MakerParam>): MakerParam => ({
  key: "mfr_test",
  name: "Test",
  service: 0x22,
  identifier: "1074",
  header: "700",
  request_group: 0,
  bit: 0,
  group: "Engine",
  unit: "",
  min: 0,
  max: 1,
  verified: true,
  ...over,
});

describe("manufacturer parameters", () => {
  it("names on/off values and mapped values in the chosen language", () => {
    state.maker = new Map([
      ["mfr_lamp", param({ key: "mfr_lamp", states: [{ raw: 0, word: "off" }, { raw: 1, word: "on" }] })],
      ["mfr_gear", param({ key: "mfr_gear", states: [{ raw: 14, en: "Neutral", pt: "N (neutro)" }] })],
      ["mfr_temp", param({ key: "mfr_temp", unit: "°C" })],
    ]);
    setLang("pt-BR");
    expect(stateLabel("mfr_lamp", 1)).toBe("ligado");
    expect(stateLabel("mfr_gear", 14)).toBe("N (neutro)");
    // A raw value without a name is shown as the number.
    expect(stateLabel("mfr_gear", 3)).toBe("3");
    // Ordinary numbers are left to the usual formatting.
    expect(stateLabel("mfr_temp", 90)).toBeNull();
    setLang("en-US");
    expect(stateLabel("mfr_gear", 14)).toBe("Neutral");
    expect(stateLabel("mfr_lamp", 0)).toBe("off");
  });

  it("offers experimental parameters only when asked", () => {
    expect(makerOffered(param({ verified: true }))).toBe(true);
    expect(makerOffered(param({ verified: false }))).toBe(false);
  });

  it("lists only this car's confirmed keys and groups remaining catalogue checks", () => {
    const keys = ["mfr_confirmed", "mfr_one", "mfr_two", "mfr_other", "mfr_experimental"];
    const params = keys.map((key, i) => param({ key, request_group: i < 3 ? 1 : 2, verified: i < 4 }));
    state.catalog = [
      { pid: 0x0C, key: "rpm", unit: "rpm", min: 0, max: 8000, category: "engine" },
      { pid: 0x77, key: "unknown", unit: "", min: 0, max: 1, category: "engine" },
    ];
    state.maker = new Map(params.map((p) => [p.key, p]));
    state.connection = "connected";
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
      supported_pids: [0x0C], unconfirmed_pid_from: 0x61, unsupported_at: [],
    };
    state.answeredLiveKeys = new Set(["mfr_confirmed"]);
    expect(confirmedParameterKeys()).toEqual(["battery_voltage", "rpm", "mfr_confirmed"]);
    expect(unconfirmedMakerGroups(params)).toEqual([["mfr_one", "mfr_two"], ["mfr_other"]]);

    state.vehicleError = { code: "unable_to_connect", message: "" };
    expect(confirmedParameterKeys()).toEqual([]);
    state.vehicleError = null;
    state.connection = "disconnected";
    state.adapter = null;
    state.answeredLiveKeys.clear();
  });

  it("keeps manufacturer explanations and request identifiers searchable", () => {
    const key = "mfr_test";
    state.maker.set(key, param({ name: "Pressão do óleo do motor", description: "Circuito de lubrificação", bit: 8, verified: false }));
    setLang("pt-BR");
    expect(pidText(key).desc).toBe("Circuito de lubrificação");
    expect(pidText(key).note).toContain("experimental");
    expect(pidDetails(key)).toContain("22 1074 · CAN 700 · bit 8");
    for (const query of ["pressao oleo", "22 1074", "221074", "can 700", "lubrificacao"]) expect(pidMatches(key, query), query).toBe(true);
  });

  it("accepts common code formats without treating adapter voltage as PID 00", () => {
    state.catalog = [{ pid: 0x0C, key: "rpm", unit: "rpm", min: 0, max: 8000, category: "engine" }];
    for (const query of ["rotacao", "RPM", "0C", "0x0C", "PID 0C", "01 0C", "010C"]) expect(pidMatches("rpm", query), query).toBe(true);
    expect(pidCode("battery_voltage")).toBe("ATRV");
    expect(pidMatches("battery_voltage", "PID 00")).toBe(false);
  });
});
