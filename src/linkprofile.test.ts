import { describe, expect, it } from "vitest";
import type { LinkTestReport } from "./api";
import { BUILT_IN_PROFILES } from "./linkbase";
import {
  adapterKey,
  adoptRecipe,
  chosenProfile,
  EMPTY_FIT,
  fitHere,
  fitMatches,
  fitName,
  isCanProtocol,
  isStandardRule,
  LINK_FILE_FORMAT,
  linkFileName,
  parseLinkFile,
  profileFromTest,
  protocolNumber,
  readyFor,
  shortMake,
  shouldAskToOptimize,
  STANDARD_RULE,
  toLinkFile,
  validProfiles,
  validRecipes,
  withProfile,
  withRecipe,
  type LinkFit,
  type LinkRecipe,
} from "./linkprofile";

const report = (recommended = { shortGroups: true, responseCount: true }): LinkTestReport => ({
  standard: { readingsPerS: 85.3, medianMs: 47, p95Ms: 55, requests: 300, failures: 0 },
  optimized: { readingsPerS: 118.8, medianMs: 13.7, p95Ms: 17, requests: 600, failures: 0 },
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
    expect(chosenProfile([p], p.id, "car1", adapter)).toBe(p);
    expect(chosenProfile([p], p.id, "other", "other")).toBeNull();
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

const onixHere: LinkFit = fitHere({ version: "ELM327 v2.3", transport: "COM3 @ 38400", protocol_number: "A7" }, "Chevrolet / GM (Brasil)");
const recipe = (over: Partial<LinkRecipe> = {}): LinkRecipe => ({
  id: "r1",
  name: "Vgate iCar Pro 2S - Chevrolet Onix",
  fit: { adapterName: "Vgate iCar Pro 2S", adapterVersion: "ELM327 v2.3", protocol: "7", make: "Chevrolet", model: "Onix" },
  rule: { shortGroups: true, responseCount: true },
  trust: "project",
  testedAt: Date.UTC(2026, 11, 1, 12),
  standardRate: 85.3,
  optimizedRate: 118.8,
  ...over,
});

describe("ready-made connection profiles", () => {
  it("describes the adapter and the car without port, VIN or profile name", () => {
    expect(onixHere).toEqual({ adapterName: "", adapterVersion: "ELM327 v2.3", protocol: "7", make: "Chevrolet / GM", model: "" });
    expect(fitHere({ version: "ELM327 v1.5", transport: "BLE IOS-Vlink", protocol_number: "6" }, null).adapterName).toBe("IOS-Vlink");
    expect(protocolNumber(" a6 ")).toBe("6");
    expect(protocolNumber("A")).toBe("A");
    expect(shortMake("Chevrolet (Brasil)")).toBe("Chevrolet");
    expect(shortMake(null)).toBe("");
    expect(fitName(recipe().fit)).toBe("Vgate iCar Pro 2S - Chevrolet Onix");
    expect(fitName(EMPTY_FIT)).toBe("ELM327 - ?");
  });

  it("matches only the same adapter version, protocol and make", () => {
    const fit = recipe().fit;
    expect(fitMatches(fit, onixHere)).toBe(true);
    expect(fitMatches(fit, { ...onixHere, adapterVersion: "ELM327 v1.5" })).toBe(false);
    expect(fitMatches(fit, { ...onixHere, protocol: "6" })).toBe(false);
    expect(fitMatches(fit, { ...onixHere, make: "Fiat" })).toBe(false);
    expect(fitMatches({ ...fit, make: "Jeep" }, { ...onixHere, make: "Jeep / Fiat" })).toBe(true);
    // Missing data never counts as a match (VIN not read, protocol unknown).
    expect(fitMatches(fit, { ...onixHere, make: "" })).toBe(false);
    expect(fitMatches({ ...fit, make: "" }, onixHere)).toBe(false);
    expect(fitMatches(fit, { ...onixHere, protocol: "" })).toBe(false);
  });

  it("offers the most trusted, newest profile and never an untested one", () => {
    const other = recipe({ id: "o", trust: "other", testedAt: 9e12 });
    const untested = recipe({ id: "u", trust: "untested" });
    const project = recipe({ id: "p" });
    expect(readyFor([other, untested, project], onixHere).map((x) => x.id)).toEqual(["p", "o"]);
    expect(readyFor([untested], onixHere)).toEqual([]);
    expect(readyFor([project], { ...onixHere, protocol: "6" })).toEqual([]);
  });

  it("ships the profile measured on the Onix 2022, tested by the project", () => {
    const ready = readyFor(BUILT_IN_PROFILES, onixHere);
    expect(ready.map((x) => x.name)).toEqual(["Vgate iCar Pro 2S - Chevrolet Onix 2022"]);
    expect(ready[0].trust).toBe("project");
    expect(ready[0].rule).toEqual({ shortGroups: true, responseCount: true });
    expect(validRecipes(BUILT_IN_PROFILES)).toHaveLength(BUILT_IN_PROFILES.length);
    expect(JSON.stringify(BUILT_IN_PROFILES)).not.toMatch(/vin|COM\d/i);
  });

  it("ties a ready-made profile to this adapter and car, keeping its trust", () => {
    const used = adoptRecipe(recipe(), adapter, "car1", 5);
    expect(used).toMatchObject({ adapter, carProfile: "car1", from: "r1", trust: "project", rule: recipe().rule });
    expect(chosenProfile([used], "auto", "car1", adapter)).toBe(used);
    expect(validProfiles([used])).toEqual([used]);
  });

  it("keeps profiles saved before ready-made ones existed, as tested by you", () => {
    const old = { id: "l1", name: "x", adapter: "ELM327 v2.3 (COM3)", carProfile: "car1", rule: { shortGroups: true, responseCount: true }, testedAt: 1, standardRate: 80, optimizedRate: 110 };
    const [kept] = validProfiles([old]);
    expect(kept.trust).toBe("you");
    expect(kept.fit.adapterVersion).toBe("ELM327 v2.3");
    expect(validProfiles([{ ...old, trust: "boss" }])).toEqual([]);
  });

  it("measures with the portable description of the adapter and car", () => {
    const p = profileFromTest(report(), adapter, onix, 1, onixHere);
    expect(p.trust).toBe("you");
    expect(p.fit).toEqual(onixHere);
  });
});

describe("connection profile files", () => {
  const text = (o: unknown) => JSON.stringify(o);
  const file = () => toLinkFile(recipe());

  it("writes only the recipe, what it was measured with and the numbers", () => {
    const f = toLinkFile(adoptRecipe(recipe(), adapter, "car1", 5));
    expect(Object.keys(f).sort()).toEqual(["fit", "format", "measured", "name", "rule", "version"]);
    expect(text(f)).not.toMatch(/COM3|car1|vin|carProfile|adapter"/i);
    expect(f.measured).toEqual({ date: "2026-12-01", standardRate: 85.3, optimizedRate: 118.8 });
    expect(f.format).toBe(LINK_FILE_FORMAT);
    expect(linkFileName(f.fit)).toBe("Vgate-iCar-Pro-2S_Chevrolet-Onix.obd2-conexao.json");
    expect(linkFileName({ ...EMPTY_FIT, adapterVersion: "ELM327 v2.3", make: "Citroën" })).toBe("ELM327-v2.3_Citroen.obd2-conexao.json");
  });

  it("cleans the names typed when exporting", () => {
    const f = toLinkFile(recipe(), { ...recipe().fit, model: " Onix\n  Plus ", adapterName: "x".repeat(99) });
    expect(f.fit.model).toBe("Onix Plus");
    expect(f.fit.adapterName).toHaveLength(60);
    // The joined name also fits, so the file can be read back.
    expect(f.name.length).toBeLessThanOrEqual(60);
    expect("recipe" in parseLinkFile(text(f))).toBe(true);
  });

  it("imports its own file when the adapter, make and model names are long", () => {
    const fit = { ...recipe().fit, adapterName: "a".repeat(60), make: "Mercedes-Benz", model: "Sprinter 415 CDI Furgão Teto Alto" };
    const r = parseLinkFile(text(toLinkFile(recipe(), fit)), Date.UTC(2026, 11, 3));
    expect("recipe" in r).toBe(true);
  });

  it("reads a file back as someone else's measurement", () => {
    const now = Date.UTC(2026, 11, 2);
    const r = parseLinkFile(text(file()), now);
    expect("recipe" in r && r.recipe).toMatchObject({ trust: "other", id: expect.stringMatching(/^i-[0-9a-f-]{36}$/i), rule: recipe().rule, fit: recipe().fit, standardRate: 85.3 });
    const r2 = parseLinkFile(text(file()), now);
    expect("recipe" in r && "recipe" in r2 && r.recipe.id !== r2.recipe.id).toBe(true);
    // A file cannot call itself "tested by us".
    expect(parseLinkFile(text({ ...file(), trust: "project" }), now)).toEqual({ error: "fields" });
  });

  it("refuses anything that is not exactly a profile file", () => {
    const now = Date.UTC(2026, 11, 2);
    const f = file();
    expect(parseLinkFile(text({ ...file(), measured: { ...file().measured, date: "2026-02-31" } }), now)).toEqual({ error: "fields" });
    const bad = (o: unknown) => parseLinkFile(typeof o === "string" ? o : text(o), now);
    expect(bad("{")).toEqual({ error: "json" });
    expect(bad({ ...f, format: "other" })).toEqual({ error: "format" });
    expect(bad([f])).toEqual({ error: "format" });
    expect(bad({ ...f, version: 2 })).toEqual({ error: "version" });
    expect(bad({ ...f, rule: { ...f.rule, command: "ATPP" } })).toEqual({ error: "fields" });
    expect(bad({ ...f, rule: { shortGroups: "yes", responseCount: true } })).toEqual({ error: "fields" });
    expect(bad({ ...f, fit: { ...f.fit, protocol: "3" } })).toEqual({ error: "fields" });
    expect(bad({ ...f, fit: { ...f.fit, adapterVersion: "" } })).toEqual({ error: "fields" });
    expect(bad({ ...f, fit: { ...f.fit, make: "Chev\u0000rolet" } })).toEqual({ error: "fields" });
    expect(bad({ ...f, fit: { ...f.fit, model: "x".repeat(61) } })).toEqual({ error: "fields" });
    expect(bad({ ...f, measured: { ...f.measured, standardRate: -1 } })).toEqual({ error: "fields" });
    expect(bad({ ...f, measured: { ...f.measured, optimizedRate: 1e9 } })).toEqual({ error: "fields" });
    expect(bad({ ...f, measured: { ...f.measured, date: "2030-01-01" } })).toEqual({ error: "fields" });
    expect(bad({ ...f, measured: { ...f.measured, date: "1.12.2026" } })).toEqual({ error: "fields" });
    expect(bad(" ".repeat(9000))).toEqual({ error: "size" });
  });

  it("replaces a profile imported twice", () => {
    const a = recipe({ id: "a", trust: "other" });
    const b = recipe({ id: "b", trust: "other" });
    expect(withRecipe(withRecipe([], a), b).map((x) => x.id)).toEqual(["b"]);
    expect(validRecipes([a, { ...a, fit: null }, null])).toEqual([a]);
  });
});
