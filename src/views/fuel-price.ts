// Pump price field of one fuel: in Settings and, when the cost of a trip is
// missing, right in its analysis.
import { CURRENCY } from "../cost";
import { parseDecimal } from "../engine-settings";
import { FUELS, flexPair, type FuelId, type FuelRegion, type FuelType } from "../fuels";
import { fmtNum, t } from "../i18n";
import { prefs, replacePrefs } from "../prefs";
import { emit } from "../store";
import { h, toast } from "../ui";
import { displayUnit, toDisplay } from "../units";

const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** The fuels whose price is still missing for the cost of a trip with `fuel`. */
export function missingPrices(fuel: FuelType, region: FuelRegion): FuelId[] {
  const pair = flexPair(region);
  const ids: FuelId[] = fuel === "auto" ? [pair.gasoline, pair.ethanol] : Object.hasOwn(FUELS, fuel) ? [FUELS[fuel].priceAs ?? fuel] : [];
  return ids.filter((id) => !prefs().fuelPrices[id]);
}

/** `saved` runs after a valid change is kept. */
export function fuelPriceField(id: FuelId, region: FuelRegion, saved?: () => void): HTMLElement {
  // Prices are kept per litre and shown per the chosen volume (litre or gallon).
  const perVolume = toDisplay("L", 1);
  const unit = `${CURRENCY[region]}/${displayUnit("L")}`;
  const displayPrice = () => {
    const current = prefs().fuelPrices[id];
    return current ? String(Math.round((current / perVolume) * 1000) / 1000) : "";
  };
  return h(
    "label",
    { class: "field" },
    h("span", null, capitalize(t("cost.priceOf", { fuel: t(`settings.fuelShort.${id}`), unit }))),
    h("input", {
      type: "text",
      inputmode: "decimal",
      placeholder: t("cost.pricePlaceholder"),
      value: displayPrice(),
      onchange: (e: Event) => {
        const input = e.target as HTMLInputElement;
        const raw = input.value.trim();
        const v = raw === "" ? null : parseDecimal(raw) * perVolume;
        if (v !== null && !(v > 0 && v <= 100)) {
          input.value = displayPrice();
          toast(t("cost.invalidPrice", { max: fmtNum(Math.floor(100000 / perVolume) / 1000, 3) }), "error");
          return;
        }
        const current = prefs();
        try {
          replacePrefs({ ...current, fuelPrices: { ...current.fuelPrices, [id]: v } });
        } catch {
          input.value = displayPrice();
          toast(t("engine.saveFailed"), "error");
          return;
        }
        input.value = displayPrice();
        emit("trip");
        saved?.();
      },
    }),
  );
}
