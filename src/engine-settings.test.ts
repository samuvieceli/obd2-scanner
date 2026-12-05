import { describe, expect, it } from "vitest";
import {
  MAX_DISPLACEMENT,
  MIN_DISPLACEMENT,
  MIN_EFFICIENCY,
  maxEfficiency,
  parseDecimal,
  validDisplacement,
  validEfficiency,
  validEngineFacts,
} from "./engine-settings";

describe("engine settings validation", () => {
  it("validates engine displacement bounds", () => {
    expect(validDisplacement(MIN_DISPLACEMENT)).toBe(MIN_DISPLACEMENT);
    expect(validDisplacement(MAX_DISPLACEMENT)).toBe(MAX_DISPLACEMENT);
    expect(validDisplacement(1.6)).toBe(1.6);
    expect(validDisplacement(0.5)).toBeNull();
    expect(validDisplacement(8.5)).toBeNull();
    expect(validDisplacement("1.6")).toBeNull();
    expect(validDisplacement(NaN)).toBeNull();
  });

  it("validates volumetric efficiency for aspirated vs turbo engines", () => {
    expect(maxEfficiency(false)).toBe(1.2);
    expect(maxEfficiency(null)).toBe(1.2);
    expect(maxEfficiency(true)).toBe(1.8);
    expect(validEfficiency(MIN_EFFICIENCY, false)).toBe(MIN_EFFICIENCY);
    expect(validEfficiency(1.1, false)).toBe(1.1);
    expect(validEfficiency(1.5, false)).toBeNull();
    expect(validEfficiency(1.5, true)).toBe(1.5);
    expect(validEfficiency(1.9, true)).toBeNull();
  });

  it("validates persisted EngineFacts objects", () => {
    expect(validEngineFacts({ displacementL: 1.6, volumetricEff: 0.85, turbo: false, mapCalibrated: true })).toBe(true);
    expect(validEngineFacts({ displacementL: null, volumetricEff: null, turbo: null, mapCalibrated: false })).toBe(true);
    expect(validEngineFacts({ displacementL: 0.2, volumetricEff: 0.85, turbo: false, mapCalibrated: false })).toBe(false);
    expect(validEngineFacts({ displacementL: 2.0, volumetricEff: 1.5, turbo: false, mapCalibrated: false })).toBe(false);
    expect(validEngineFacts({ displacementL: 2.0, volumetricEff: 1.5, turbo: true, mapCalibrated: false })).toBe(true);
    expect(validEngineFacts({ displacementL: 2.0, volumetricEff: 0.85, turbo: false })).toBe(false);
    expect(validEngineFacts(null)).toBe(false);
  });

  it("parses decimal numbers with dot or comma", () => {
    expect(parseDecimal("1.6")).toBe(1.6);
    expect(parseDecimal(" 1,6 ")).toBe(1.6);
    expect(parseDecimal(".85")).toBe(0.85);
    expect(parseDecimal("1,")).toBe(1);
    expect(parseDecimal("1.6L")).toBeNaN();
    expect(parseDecimal("-1.0")).toBeNaN();
    expect(parseDecimal("")).toBeNaN();
  });
});
