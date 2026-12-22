// @vitest-environment happy-dom
import { beforeEach, expect, it, vi } from "vitest";
import { setLang } from "./i18n";
import { prefs, savePrefs } from "./prefs";
import { fuelPriceField, missingPrices } from "./views/fuel-price";

beforeEach(() => {
  setLang("pt-BR");
  document.body.replaceChildren();
  savePrefs({ fuelPrices: {} });
});

it("asks only the prices the trip still needs", () => {
  const [gasoline, ethanol] = missingPrices("auto", "br");
  expect(ethanol).toBeDefined();
  expect(missingPrices(gasoline, "br")).toEqual([gasoline]);
  savePrefs({ fuelPrices: { [gasoline]: 6.29 } });
  expect(missingPrices("auto", "br")).toEqual([ethanol]);
  expect(missingPrices(gasoline, "br")).toEqual([]);
});

it("keeps a valid price, tells who asked, and refuses an invalid one", () => {
  const [id] = missingPrices("auto", "br");
  const saved = vi.fn();
  const input = fuelPriceField(id, "br", saved).querySelector("input")!;
  const type = (value: string) => { input.value = value; input.dispatchEvent(new Event("change")); };
  type("6,29");
  expect(prefs().fuelPrices[id]).toBeCloseTo(6.29);
  expect(saved).toHaveBeenCalledTimes(1);
  type("-2");
  expect(prefs().fuelPrices[id]).toBeCloseTo(6.29);
  expect(input.value).toBe("6.29");
  expect(saved).toHaveBeenCalledTimes(1);
});
