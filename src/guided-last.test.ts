// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it } from "vitest";
import { setLang, t } from "./i18n";
import { FIRST_PROFILE, newProfile, savePrefs } from "./prefs";
import { state } from "./store";
import { keepResult, lastResultCard } from "./views/guided-last";
import { verifyTarget } from "./views/verify";

const previous = { ...state };
const lines = (text: string) => () => [{ text }];
const shown = () => lastResultCard("battery")?.textContent ?? null;

beforeEach(() => {
  setLang("pt-BR");
  savePrefs({ profiles: [newProfile("A", FIRST_PROFILE), newProfile("B", "car-b")], activeProfile: FIRST_PROFILE });
});
afterEach(() => { Object.assign(state, previous); });

it("shows nothing before a test, then the last one, and a halfway test does not replace a complete one", () => {
  expect(shown()).toBeNull();
  keepResult("battery", lines("metade"), false);
  expect(shown()).toContain("metade");
  expect(shown()).toContain("incompleto");
  keepResult("battery", lines("completo"), true);
  keepResult("battery", lines("outra metade"), false);
  expect(shown()).toContain("completo");
  expect(shown()).not.toContain("outra metade");
  keepResult("battery", lines("novo"), true);
  expect(shown()).toContain("novo");
  expect(lastResultCard("o2")).toBeNull();
});

it("belongs to one car: another profile, or a car connected without being saved, does not see it", () => {
  keepResult("battery", lines("carro A"), true);
  savePrefs({ activeProfile: "car-b" });
  expect(shown()).toBeNull();
  savePrefs({ activeProfile: FIRST_PROFILE });
  expect(shown()).toContain("carro A");
  Object.assign(state, { connection: "connected", carSave: "off" });
  keepResult("battery", lines("sem perfil"), true);
  expect(shown()).toContain("sem perfil");
  state.vehicleEpoch += 1;
  expect(shown()).toBeNull();
});

it("offers the picture only for a real car", () => {
  keepResult("battery", lines("x"), true);
  const copy = () => [...lastResultCard("battery")!.querySelectorAll("button")].find((b) => b.textContent === t("share.copy"))!;
  expect(copy().disabled).toBe(false);
  state.adapter = { transport: "Demo" } as typeof state.adapter;
  state.connection = "connected";
  keepResult("battery", lines("x"), true);
  expect(copy().disabled).toBe(true);
});

it("a charging problem starts the battery test at the alternator; a weak battery does not", () => {
  expect(verifyTarget("charging_low")).toEqual({ test: "battery", from: "alternator" });
  expect(verifyTarget("battery_low")).toEqual({ test: "battery" });
});
