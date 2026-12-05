import { expect, it } from "vitest";
import { fuelReading, mapReference, recordingValues, validFuelSnapshot, type FuelSnapshot } from "./fuel-calculation";

const fuel = { fuel: "auto", fuelRegion: "br", displacementL: 1.6, volumetricEff: 0.85, mafFactor: 1.1, mafCalibrated: true, mapCalibrated: false } satisfies FuelSnapshot;

it("prefers reported fuel rate including zero, then falls back to calibrated MAF or MAP", () => {
  const map = { rpm: 2000, intake_map: 50, intake_temp: 30 };
  expect(fuelReading({ ...map, maf: 12, fuel_rate: 0 }, fuel)).toEqual({ method: "pid", lph: 0 });
  const maf = fuelReading({ ...map, maf: 12, fuel_rate: -1 }, fuel);
  expect(maf?.method).toBe("maf");
  expect(maf?.lph).toBeCloseTo(maf!.baseLph! * fuel.mafFactor);
  const estimated = fuelReading({ ...map, maf: NaN }, fuel);
  expect(estimated?.method).toBe("map");
  expect(estimated?.lph).toBeCloseTo(estimated!.baseLph! * fuel.volumetricEff);
  expect(fuelReading({ ...map, maf: 12 }, { ...fuel, fuel: "diesel" })).toBeUndefined();
  expect(fuelReading({ rpm: 0, maf: 12 }, fuel)?.lph).toBe(0);
  // MAF 0 while running: falls back to manifold pressure, or no reading at all.
  expect(fuelReading({ ...map, maf: 0 }, fuel)?.method).toBe("map");
  expect(fuelReading({ rpm: 1900, maf: 0 }, fuel)).toBeUndefined();
  expect(fuelReading({ maf: 12 })).toBeUndefined();
});

it("uses recorded flex data, expires slow values and clears explicitly missing samples", () => {
  const next = recordingValues();
  const initial = next({ t_ms: 0, values: { ethanol_percent: 95, maf: 12 } });
  const sparse = next({ t_ms: 5000, values: { maf: 12 } });
  expect(fuelReading(sparse, fuel)).toEqual(fuelReading(initial, fuel));
  const missing = next({ t_ms: 6000, values: { maf: 12 }, missing: ["ethanol_percent"] });
  expect(fuelReading(missing, fuel)!.lph).toBeLessThan(fuelReading(initial, fuel)!.lph);
  expect(next({ t_ms: 6500, values: { rpm: 2000 }, missing: ["maf"] })).toEqual({ rpm: 2000 });
  expect(next({ t_ms: 7000, values: { ethanol_percent: 95 } }).ethanol_percent).toBe(95);
  expect(next({ t_ms: 700_000, values: { speed: 40 } })).toEqual({ speed: 40 });
});

it("counts no fuel while slowing down in gear (fuel cut-off) when air data is used", () => {
  const air = { rpm: 2200, maf: 4, intake_map: 30, intake_temp: 30 };
  expect(fuelReading({ ...air, engine_load: 5 }, fuel)).toMatchObject({ method: "maf", lph: 0 });
  expect(fuelReading({ ...air, engine_load: 5, maf: NaN }, fuel)).toMatchObject({ method: "map", lph: 0 });
  // Not cut: load normal, low rpm (idle), or load unknown.
  expect(fuelReading({ ...air, engine_load: 25 }, fuel)!.lph).toBeGreaterThan(0);
  expect(fuelReading({ ...air, rpm: 900, engine_load: 5 }, fuel)!.lph).toBeGreaterThan(0);
  expect(fuelReading(air, fuel)!.lph).toBeGreaterThan(0);
  // The car's own fuel rate always wins.
  expect(fuelReading({ ...air, engine_load: 5, fuel_rate: 1.2 }, fuel)).toEqual({ method: "pid", lph: 1.2 });
});

it("descarta vazão absurda (0xFFFF) em vez de somar ao consumo", () => {
  expect(fuelReading({ rpm: 2000, fuel_rate: 3276.75 })).toBeUndefined();
});

it("leaves MAP consumption unavailable without both engine values, keeping MAF and fuel rate", () => {
  const v = { rpm: 2000, intake_map: 80, intake_temp: 20 };
  for (const s of [{ ...fuel, displacementL: null }, { ...fuel, volumetricEff: null }]) {
    expect(validFuelSnapshot(s)).toBe(true);
    expect(fuelReading(v, s)).toBeUndefined();
    expect(fuelReading({ ...v, maf: 12 }, s)).toEqual(fuelReading({ ...v, maf: 12 }, fuel));
    expect(fuelReading({ ...v, fuel_rate: 6 }, s)).toEqual({ lph: 6, method: "pid" });
  }
  expect(fuelReading(v, { ...fuel, volumetricEff: 1.6, turbo: true })?.method).toBe("map");
  expect(fuelReading(v, { ...fuel, volumetricEff: 1.6, turbo: false })).toBeUndefined();
});

it("uses the hidden MAP reference only for calibration and respects a recorded source", () => {
  const v = { rpm: 2000, intake_map: 80, intake_temp: 20 };
  const before = { ...fuel, volumetricEff: null, allowMap: true };
  const after = { ...before, volumetricEff: 0.9, mapCalibrated: true };
  expect(mapReference(v, before)).toBeCloseTo(fuelReading(v, after)!.lph / 0.9);
  expect(mapReference(v, { ...before, displacementL: null })).toBeUndefined();
  expect(fuelReading(v, before)).toBeUndefined();
  expect(fuelReading(v, { ...after, allowMap: false })).toBeUndefined();
  expect(fuelReading({ ...v, maf: 12 }, { ...after, allowMap: false })?.method).toBe("maf");
  // Hybrid/coasting with engine off (rpm === 0, speed > 0) returns 0 reference flow.
  expect(mapReference({ rpm: 0, speed: 40 }, before)).toBe(0);
  expect(mapReference({ rpm: 0 }, before)).toBe(0);
});
