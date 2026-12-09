import { describe, expect, it } from "vitest";
import { PROBLEM_IDS, chartPresetKeys, matchChartPreset, matchPreset, presetAfterClick, presetKeys, problemPanelKeys } from "./presets";

describe("dashboard presets", () => {
  it("keeps only what the car supports, picking the first alternative", () => {
    const has = new Set(["speed", "rpm", "coolant_temp", "battery_voltage", "intake_map", "intake_temp"]);
    expect(presetKeys("daily", (k) => has.has(k))).toEqual(["speed", "rpm", "coolant_temp", "battery_voltage", "intake_map", "intake_temp"]);
    const maf = new Set([...has, "maf"]);
    expect(presetKeys("daily", (k) => maf.has(k))).toEqual(["speed", "rpm", "coolant_temp", "battery_voltage", "maf"]);
  });

  it("recognizes the active preset", () => {
    const all = () => true;
    expect(matchPreset(presetKeys("turbo", all), all)).toBe("turbo");
    expect(matchPreset(["rpm"], all)).toBeUndefined();
  });

  it("full shows everything supported, and a second click goes back to it", () => {
    const has = new Set(["speed", "rpm", "coolant_temp"]);
    const all = ["speed", "rpm", "maf", "coolant_temp"];
    expect(presetKeys("full", (k) => has.has(k), all)).toEqual(["speed", "rpm", "coolant_temp"]);
    expect(matchPreset(["rpm", "speed", "coolant_temp"], (k) => has.has(k), all)).toBe("full");
    expect(matchPreset([], () => false, all)).toBeUndefined();
    expect(presetAfterClick("turbo", "turbo")).toBe("full");
    expect(presetAfterClick("turbo", "daily")).toBe("turbo");
    expect(presetAfterClick("full", "full")).toBe("full");
  });

  it("groups cooling, charging and emissions by their own signals", () => {
    const has = new Set(["coolant_temp_1", "oil_temp", "module_voltage", "rpm", "o2_b1s1", "o2_b1s2", "speed"]);
    const supported = (key: string) => has.has(key);
    expect(presetKeys("cooling", supported)).toEqual(["coolant_temp_1", "oil_temp", "rpm", "speed"]);
    expect(presetKeys("electrical", supported)).toEqual(["module_voltage", "rpm"]);
    expect(presetKeys("emissions", supported)).toEqual(["o2_b1s1", "o2_b1s2"]);
  });
});

describe("focused engine panels", () => {
  const onix = new Set(["rpm", "engine_load", "stft_b1", "ltft_b1", "intake_map", "timing_advance", "throttle", "coolant_temp", "evap_purge", "o2_b1s1",
    "mfr_onix_misfire_cyl1", "mfr_onix_misfire_cyl2", "mfr_onix_misfire_cyl3", "mfr_onix_oil_temp", "mfr_onix_time_since_start", "baro_pressure", "intake_temp"]);
  const supported = (key: string) => onix.has(key);

  it("builds each panel from what the car confirms, never from unknown keys", () => {
    for (const id of ["idle", "misfire", "purge", "airflow", "warmup"] as const) {
      const keys = presetKeys(id, supported);
      expect(keys.length).toBeGreaterThan(2);
      expect(keys.every(supported)).toBe(true);
      expect(matchPreset(keys, supported)).toBe(id);
    }
  });

  it("uses the Onix manufacturer readings where the standard ones are missing", () => {
    expect(presetKeys("misfire", supported)).toContain("mfr_onix_misfire_cyl2");
    expect(presetKeys("warmup", supported)).toContain("mfr_onix_oil_temp");
    expect(presetKeys("purge", supported)).toContain("evap_purge");
  });
});

describe("existing panels on the Onix", () => {
  const has = new Set(["rpm", "speed", "coolant_temp", "intake_map", "intake_temp", "baro_pressure", "module_voltage", "stft_b1", "o2_b1s1",
    "mfr_onix_boost", "mfr_onix_intake_pressure_desired", "mfr_onix_oil_temp", "mfr_onix_trans_temp", "mfr_onix_injection_time", "mfr_onix_ignition_voltage"]);
  const supported = (key: string) => has.has(key);

  it("shows the Onix boost, oil, transmission, injection and ignition readings", () => {
    expect(presetKeys("turbo", supported)).toEqual(expect.arrayContaining(["mfr_onix_boost", "mfr_onix_intake_pressure_desired"]));
    expect(presetKeys("cooling", supported)).toEqual(expect.arrayContaining(["mfr_onix_oil_temp", "mfr_onix_trans_temp"]));
    expect(presetKeys("injection", supported)).toContain("mfr_onix_injection_time");
    expect(presetKeys("electrical", supported)).toContain("mfr_onix_ignition_voltage");
    expect(chartPresetKeys("turbo", supported)).toContain("mfr_onix_boost");
    expect(chartPresetKeys("temperatures", supported)).toContain("mfr_onix_trans_temp");
  });

  it("leaves them out on cars without them", () => {
    expect(presetKeys("turbo", (k) => k === "rpm")).not.toContain("mfr_onix_boost");
  });
});

describe("problem panels", () => {
  it("keeps the focused lists short even when the vehicle reports every signal", () => {
    for (const id of PROBLEM_IDS) {
      const keys = problemPanelKeys(id, () => true);
      expect(keys.length).toBeGreaterThan(0);
      expect(keys.length).toBeLessThanOrEqual(7);
      expect(new Set(keys).size).toBe(keys.length);
    }
  });

  it("requires both oxygen sensors from the same bank and prefers a measured lambda when available", () => {
    const has = new Set(["o2_b1s1", "lambda_b1s1", "o2_b2s2", "rpm", "coolant_temp"]);
    const supported = (key: string) => has.has(key);
    expect(problemPanelKeys("catalystB1", supported)).toEqual([]);
    expect(problemPanelKeys("catalystB2", supported)).toEqual([]);
    has.add("o2_b1s2");
    has.add("o2_b2s1");
    expect(problemPanelKeys("catalystB1", supported)).toEqual(["lambda_b1s1", "o2_b1s2", "coolant_temp", "rpm"]);
    expect(problemPanelKeys("catalystB2", supported)).toEqual(["o2_b2s1", "o2_b2s2", "coolant_temp", "rpm"]);
  });

  it("offers an alternative coolant signal but does not substitute oil temperature", () => {
    expect(problemPanelKeys("overheating", (key) => key === "oil_temp")).toEqual([]);
    expect(problemPanelKeys("overheating", (key) => ["coolant_temp_1", "oil_temp"].includes(key))).toEqual(["coolant_temp_1", "oil_temp"]);
  });
});

describe("chart presets", () => {
  it("keeps what is available and follows the dashboard with null", () => {
    const has = new Set(["stft_b1", "ltft_b1", "lambda_b1s1", "intake_map", "rpm"]);
    expect(chartPresetKeys("mixture", (k) => has.has(k))).toEqual(["stft_b1", "ltft_b1", "lambda_b1s1", "intake_map", "rpm"]);
    expect(chartPresetKeys("dashboard", () => true)).toBeNull();
    expect(matchChartPreset(null, () => true)).toBe("dashboard");
    expect(matchChartPreset(["rpm", "ltft_b1", "stft_b1", "lambda_b1s1", "intake_map"], (k) => has.has(k))).toBe("mixture");
  });

  it("keeps boost and manifold pressure as separate readings in both views", () => {
    const supported = new Set(["intake_map", "boost_pressure_cmd_a", "baro_pressure", "wastegate_cmd_a"]);
    const has = (key: string) => supported.has(key);
    const expected = ["intake_map", "boost_pressure_cmd_a", "baro_pressure", "wastegate_cmd_a"];
    expect(presetKeys("turbo", has)).toEqual(expected);
    expect(chartPresetKeys("turbo", has)).toEqual(expected);
    supported.add("boost_pressure_a");
    expect(presetKeys("turbo", has)).toEqual(["boost_pressure_a", ...expected]);
    expect(chartPresetKeys("turbo", has)).toEqual(["boost_pressure_a", ...expected]);
    supported.delete("intake_map");
    expect(presetKeys("turbo", has)).toEqual(["boost_pressure_a", ...expected.slice(1)]);
    expect(chartPresetKeys("turbo", has)).toEqual(["boost_pressure_a", ...expected.slice(1)]);
    supported.add("intake_map_a");
    supported.add("intake_map_b");
    const extended = ["boost_pressure_a", "intake_map_a", "intake_map_b", ...expected.slice(1)];
    expect(presetKeys("turbo", has)).toEqual(extended);
    expect(chartPresetKeys("turbo", has)).toEqual(extended);
  });

  it("includes ethanol content and supply pressure only where available", () => {
    const supported = new Set(["stft_b1", "rpm", "fuel_rail_pressure", "ethanol_percent"]);
    const has = (key: string) => supported.has(key);
    expect(presetKeys("injection", has)).toEqual(["stft_b1", "ethanol_percent", "fuel_rail_pressure", "rpm"]);
    expect(chartPresetKeys("mixture", has)).toEqual(["stft_b1", "ethanol_percent", "rpm"]);
    supported.delete("ethanol_percent");
    supported.add("fuel_pressure");
    expect(presetKeys("injection", has)).toEqual(["stft_b1", "fuel_pressure", "fuel_rail_pressure", "rpm"]);
    expect(chartPresetKeys("mixture", has)).toEqual(["stft_b1", "fuel_pressure", "rpm"]);
    supported.delete("fuel_rail_pressure");
    expect(presetKeys("injection", has)).toEqual(["stft_b1", "fuel_pressure", "rpm"]);
  });
});
