import { describe, expect, it } from "vitest";
import { parsePrefs } from "./prefs";

describe("damaged preferences", () => {
  it("replaces fields of the wrong type instead of keeping them", () => {
    const p = parsePrefs({
      profiles: [{ id: 5, name: 7, vin: 12, displacementL: "x", volumetricEff: -1, fuelMethod: "bogus", makerModel: 3 }, { id: "a" }, { id: "a" }, null],
      units: "zz",
      fuelPrices: "s",
    });
    expect(p.profiles.map((x) => x.id)).toEqual(["p0", "a", "a-2"]);
    const [first] = p.profiles;
    expect(typeof first.name).toBe("string");
    expect(first.vin).toBeNull();
    expect(first.displacementL).toBe(1.6);
    expect(first.volumetricEff).toBe(0.85);
    expect(first.fuelMethod).toBeNull();
    expect(first.makerModel).toBeNull();
    expect(Object.keys(p.units).sort()).toEqual(["consumption", "distance", "pressure", "speed", "temp", "torque", "volume"]);
    expect(p.fuelPrices).toEqual({});
  });

  it("keeps known units and valid prices, drops the rest", () => {
    const p = parsePrefs({ units: { speed: "mph", temp: "K" }, fuelPrices: { gasoline: 6.1, ethanol: "4", diesel: null, x: Infinity } });
    expect(p.units.speed).toBe("mph");
    expect(["°C", "°F"]).toContain(p.units.temp);
    expect(p.fuelPrices).toEqual({ gasoline: 6.1, diesel: null });
  });

  it("never ends up without a car", () => {
    expect(parsePrefs({ profiles: [null, 3] }).profiles).toHaveLength(1);
  });
});
