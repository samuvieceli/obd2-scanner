import { describe, expect, it } from "vitest";
import type { DtcInfo, DtcReport } from "./api";
import { dtcPatterns } from "./dtcpatterns";

const info = (code: string): DtcInfo => ({ code, description: "", system: "", generic: true, known: true, brand: null, translated: true });
const report = (stored: string[], pending: string[] = [], permanent: string[] = []): DtcReport => ({
  stored: stored.map(info),
  pending: pending.map(info),
  permanent: permanent.map(info),
});
const ids = (...codes: string[]) => dtcPatterns(report(codes)).map((f) => f.id);
const one = (id: string, ...codes: string[]) => {
  const f = dtcPatterns(report(codes)).find((x) => x.id === id);
  if (!f) throw new Error(`${id} missing for ${codes}`);
  return f;
};

describe("code patterns", () => {
  it("nothing to say about a single ordinary code or none", () => {
    expect(dtcPatterns(null)).toEqual([]);
    expect(ids()).toEqual([]);
    expect(ids("P0171")).toEqual([]);
    expect(ids("P0420")).toEqual([]);
    expect(ids("P0442", "P0455")).toEqual([]);
  });

  it("lean on both banks: shared causes, MAF code moves it up", () => {
    const f = one("dtc_lean_both", "P0171", "P0174");
    expect(f.codes).toEqual(["P0171", "P0174"]);
    expect(f.causes?.[0]).toBe("vacuum_leak");
    const m = one("dtc_lean_both", "P0174", "P0171", "P0101");
    expect(m.causes?.[0]).toBe("maf_dirty");
    expect(m.clues).toEqual(["maf_code"]);
    expect(m.codes).toEqual(["P0101", "P0171", "P0174"]);
  });

  it("rich on both banks, but not on one bank only", () => {
    const f = one("dtc_rich_both", "P0172", "P0175");
    expect(f.codes).toEqual(["P0172", "P0175"]);
    expect(f.causes?.[0]).toBe("fuel_pressure_high");
    expect(ids("P0172")).toEqual([]);
  });

  it("codes from stored, pending and permanent count together, once", () => {
    const f = dtcPatterns(report(["P0171"], ["P0174"], ["P0171"]));
    expect(f.map((x) => x.id)).toEqual(["dtc_lean_both"]);
    expect(f[0].codes).toEqual(["P0171", "P0174"]);
  });

  it("misfires: lean first, shared, or one cylinder", () => {
    expect(ids("P0171", "P0300")).toEqual(["dtc_lean_misfire"]);
    expect(ids("P0301", "P0304")).toEqual(["dtc_misfire_multiple"]);
    const t = one("dtc_misfire_multiple", "P0300", "P0016");
    expect(t.causes?.[0]).toBe("timing_off");
    expect(t.clues).toEqual(["timing_codes"]);
    const s = one("dtc_misfire_single", "P0303");
    expect(s.values).toEqual({ cyl: 3 });
    expect(s.causes?.[0]).toBe("spark_plug");
    expect(one("dtc_misfire_single", "P0311").values).toEqual({ cyl: 11 });
    const leanOne = one("dtc_lean_misfire", "P0171", "P0302");
    expect(leanOne.causes).toContain("injector_cyl");
    expect(one("dtc_lean_misfire", "P0171", "P0300").causes).not.toContain("injector_cyl");
  });

  it("catalyst code with misfires: misfires first", () => {
    const f = one("dtc_catalyst_first", "P0420", "P0302");
    expect(f.causes).toEqual(["misfire", "catalyst_worn"]);
    expect(f.clues).toEqual(["misfire_damage"]);
    expect(one("dtc_catalyst_first", "P0430", "P0172", "P0137").causes).toEqual(["rich_mixture", "o2_worn", "catalyst_worn"]);
    expect(one("dtc_catalyst_first", "P0420", "P2096").causes).toEqual(["o2_worn", "catalyst_worn"]);
    expect(one("dtc_catalyst_first", "P0420", "P2195").causes).toEqual(["o2_worn", "catalyst_worn"]);
    // Heater codes are not sensor codes.
    expect(ids("P0420", "P0141")).toEqual([]);
  });

  it("several 5 V sensors together point to their shared supply", () => {
    expect(one("dtc_sensor_reference", "P0108", "P0123").causes?.[0]).toBe("shared_reference");
    expect(ids("P0642", "P0117")).toContain("dtc_sensor_reference");
    // MAF and its built-in air temperature sensor are one part, not "several sensors".
    expect(ids("P0102", "P0113")).not.toContain("dtc_sensor_reference");
    expect(ids("P0102", "P0113", "P0108")).toContain("dtc_sensor_reference");
    // Two codes of the same sensor are just that sensor.
    expect(ids("P0122", "P0123")).toEqual([]);
  });

  it("network and voltage codes", () => {
    expect(one("dtc_network", "U0100", "U0121").causes?.[0]).toBe("low_voltage");
    expect(one("dtc_network", "U0100", "U0121", "P0562").clues).toEqual(["voltage_code"]);
    expect(ids("U0100")).toEqual([]);
    expect(one("dtc_voltage", "P0562", "P0118", "P0335").causes?.[0]).toBe("alternator");
    expect(one("dtc_voltage", "P0563", "P0118", "P0335").causes?.[0]).toBe("regulator");
    expect(ids("P0562", "P0118")).toEqual([]);
  });

  it("timing, coolant sensor and O2 heaters", () => {
    expect(one("dtc_timing", "P0016", "P0017").causes?.[0]).toBe("timing_chain");
    expect(ids("P0016")).toEqual([]);
    expect(one("dtc_coolant_sensor", "P0128", "P0117").causes?.[0]).toBe("sensor_faulty");
    expect(ids("P0128")).toEqual([]);
    expect(one("dtc_o2_heaters", "P0135", "P0141").causes?.[0]).toBe("heater_fuse");
    // Two codes of the same heater: that heater.
    expect(ids("P0135", "P0031")).toEqual([]);
  });
});
