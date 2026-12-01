import { describe, expect, it } from "vitest";
import type { LinkTestReport } from "./api";
import { adapterKey, chosenProfile, isCanProtocol, isStandardRule, profileFromTest, shouldAskToOptimize, STANDARD_RULE, validProfiles, withProfile } from "./linkprofile";

const report = (recommended = { shortGroups: true, responseCount: true }): LinkTestReport => ({
  standard: { readingsPerS: 85.3, medianMs: 47, requests: 300, failures: 0 },
  optimized: { readingsPerS: 118.8, medianMs: 13.7, requests: 600, failures: 0 },
  recommended,
  gainPercent: 39.3,
  reason: null,
  pids: [0x0c, 0x0d],
});

const adapter = adapterKey({ version: "ELM327 v2.3", transport: "COM3 @ 38400" });
const onix = { id: "car1", name: "Onix 2022" };

describe("connection profiles", () => {
  it("names the adapter without the port speed", () => {
    expect(adapter).toBe("ELM327 v2.3 (COM3)");
    expect(adapterKey({ version: "", transport: "BLE Vgate iCar Pro" })).toBe("ELM327 (BLE Vgate iCar Pro)");
  });

  it("without a saved profile the standard mode is used", () => {
    expect(chosenProfile([], "auto", "car1", adapter)).toBeNull();
    const p = profileFromTest(report(), adapter, onix, 1);
    expect(chosenProfile([p], "auto", "car2", adapter)).toBeNull();
    expect(chosenProfile([p], "auto", "car1", "ELM327 v1.5 (COM4)")).toBeNull();
    expect(chosenProfile([p], "standard", "car1", adapter)).toBeNull();
  });

  it("automatic picks the profile of this adapter and car; a chosen one wins", () => {
    const p = profileFromTest(report(), adapter, onix, 1);
    expect(p.name).toBe("ELM327 v2.3 (COM3) - Onix 2022");
    expect(chosenProfile([p], "auto", "car1", adapter)).toBe(p);
    expect(chosenProfile([p], p.id, "other", "other")).toBe(p);
    expect(chosenProfile([p], "gone", "car1", adapter)).toBeNull();
  });

  it("a new test replaces the profile of the same adapter and car", () => {
    const first = profileFromTest(report(), adapter, onix, 1);
    const second = profileFromTest(report(STANDARD_RULE), adapter, onix, 2);
    const other = profileFromTest(report(), adapter, { id: "car2", name: "Compass" }, 3);
    const list = withProfile(withProfile(withProfile([], first), other), second);
    expect(list.map((x) => x.testedAt)).toEqual([3, 2]);
    expect(isStandardRule(second.rule)).toBe(true);
  });

  it("keeps only well-formed saved profiles and never a VIN", () => {
    const good = profileFromTest(report(), adapter, onix, 1);
    expect(Object.keys(good)).not.toContain("vin");
    expect(validProfiles([good, { id: "x" }, null, "x", { ...good, rule: { shortGroups: 1 } }])).toEqual([good]);
    expect(validProfiles(undefined)).toEqual([]);
  });

  it("asks only for a real CAN car with its own profile and no answer yet", () => {
    const base = { demo: false, can: true, standardCar: false, decision: undefined, hasProfile: false } as const;
    expect(shouldAskToOptimize(base)).toBe(true);
    expect(shouldAskToOptimize({ ...base, demo: true })).toBe(false);
    expect(shouldAskToOptimize({ ...base, can: false })).toBe(false);
    expect(shouldAskToOptimize({ ...base, standardCar: true })).toBe(false);
    expect(shouldAskToOptimize({ ...base, decision: "standard" })).toBe(false);
    expect(shouldAskToOptimize({ ...base, hasProfile: true })).toBe(false);
  });

  it("knows the CAN protocols", () => {
    expect(["6", "7", "A6", "A9", " 8 "].every(isCanProtocol)).toBe(true);
    expect(["3", "5", "A5", "", "?", "AB"].some(isCanProtocol)).toBe(false);
  });
});
