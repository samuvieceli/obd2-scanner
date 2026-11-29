import { describe, expect, it } from "vitest";
import { newProfile, type Prefs } from "./prefs";
import { secretsOf, settingsSnapshot } from "./debuglog";

function prefsWith(): Prefs {
  const a = { ...newProfile("Carro do Samuel", "p1"), vin: "9BWZZZ377VT004251" };
  const b = newProfile("Moto", "p2");
  return {
    alertsEnabled: true,
    alertSound: false,
    autoReconnect: true,
    units: {} as Prefs["units"],
    profiles: [a, b],
    activeProfile: "p1",
    fuelPrices: {} as Prefs["fuelPrices"],
    fuelRegion: "br",
    blackbox: true,
    blackboxAlerts: false,
  };
}

describe("debug diary settings", () => {
  it("keeps what changes how the car is read, never names or chassis numbers", () => {
    const snap = settingsSnapshot(prefsWith(), { lang: "pt-BR" });
    const text = JSON.stringify(snap);
    expect(text).not.toContain("Samuel");
    expect(text).not.toContain("Moto");
    expect(text).not.toContain("9BWZZZ");
    expect(snap.autoReconnect).toBe(true);
    expect(snap.lang).toBe("pt-BR");
    const vehicles = snap.vehicles as { active: boolean; hasVin: boolean }[];
    expect(vehicles.map((v) => v.active)).toEqual([true, false]);
    expect(vehicles[0].hasVin).toBe(true);
  });

  it("hands the names and chassis numbers over as secrets to hide", () => {
    expect(secretsOf(prefsWith())).toEqual(["Carro do Samuel", "9BWZZZ377VT004251", "Moto"]);
  });
});
