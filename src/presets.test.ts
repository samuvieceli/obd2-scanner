import { describe, expect, it } from "vitest";
import { chartPresetKeys, matchChartPreset, matchPreset, presetAfterClick, presetKeys } from "./presets";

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
});

describe("chart presets", () => {
  it("keeps what is available and follows the dashboard with null", () => {
    const has = new Set(["stft_b1", "ltft_b1", "lambda_b1s1", "intake_map", "rpm"]);
    expect(chartPresetKeys("mixture", (k) => has.has(k))).toEqual(["stft_b1", "ltft_b1", "lambda_b1s1", "intake_map", "rpm"]);
    expect(chartPresetKeys("dashboard", () => true)).toBeNull();
    expect(matchChartPreset(null, () => true)).toBe("dashboard");
    expect(matchChartPreset(["rpm", "ltft_b1", "stft_b1", "lambda_b1s1", "intake_map"], (k) => has.has(k))).toBe("mixture");
  });

  it("compares turbo commands and readings in both views, with MAP as a fallback", () => {
    const supported = new Set(["intake_map", "boost_pressure_cmd_a", "baro_pressure", "wastegate_cmd_a"]);
    const has = (key: string) => supported.has(key);
    const expected = ["intake_map", "boost_pressure_cmd_a", "baro_pressure", "wastegate_cmd_a"];
    expect(presetKeys("turbo", has)).toEqual(expected);
    expect(chartPresetKeys("turbo", has)).toEqual(expected);
    supported.add("boost_pressure_a");
    expect(chartPresetKeys("turbo", has)).toEqual(["boost_pressure_a", ...expected.slice(1)]);
  });
});
