import { describe, expect, it, vi } from "vitest";
import { newProfile, parsePrefs } from "./prefs";
import { parseDecimal } from "./engine-settings";

it("starts blank, keeps typed values and validates the turbo range per profile", () => {
  expect(newProfile("Novo")).toMatchObject({ displacementL: null, volumetricEff: null, turbo: null });
  expect(parseDecimal("1,6")).toBe(parseDecimal("1.6"));
  const { profiles } = parsePrefs({ profiles: [
    { id: "old", displacementL: 1.6, volumetricEff: 0.85 },
    { id: "old-edited", displacementL: 2, volumetricEff: 0.9 },
    { id: "manual", displacementL: 1.6, volumetricEff: 0.85, turbo: null },
    { id: "turbo", displacementL: 0.6, volumetricEff: 1.8, turbo: true },
    { id: "invalid", displacementL: 8.1, volumetricEff: 1.3, turbo: false },
  ] });
  expect(profiles.map(({ displacementL, volumetricEff, turbo }) => [displacementL, volumetricEff, turbo])).toEqual([
    // 1.6 L and 0.85 typed by the person stay, even without the turbo field.
    [1.6, 0.85, null], [2, 0.9, null], [1.6, 0.85, null], [0.6, 1.8, true], [null, null, false],
  ]);
});

it("keeps demo values in memory and resets EV on only the selected profile", async () => {
  let stored: string | null = null;
  const write = vi.fn((_key: string, value: string) => { stored = value; });
  vi.stubGlobal("localStorage", { getItem: () => stored, setItem: write });
  try {
    vi.resetModules();
    const { enterDemoProfile, leaveDemoProfile, newProfile, profile, prefs, savePrefs } = await import("./prefs");
    const { resetCalibration } = await import("./trip");
    const other = newProfile("Outro", "other");
    const fill = { at: 1, method: "map", distanceKm: 70, pumpL: 6, calcL: 6, estimate: 0.9, used: true } as const;
    savePrefs({ profiles: [
      { ...profile(), displacementL: 2, turbo: true, volumetricEff: 1.3, fills: [fill, { ...fill, method: "maf" }] },
      { ...other, displacementL: 1, volumetricEff: 0.9, fills: [fill] },
    ] });
    const before = stored;
    enterDemoProfile();
    prefs().profiles[1].fills.length = 0;
    expect(profile()).toMatchObject({ displacementL: 1.6, volumetricEff: 0.85, turbo: false });
    expect(stored).toBe(before);
    leaveDemoProfile();
    resetCalibration("map");
    expect(profile()).toMatchObject({ displacementL: 2, volumetricEff: null, turbo: true, fills: [{ method: "maf" }] });
    expect(prefs().profiles[1]).toMatchObject({ volumetricEff: 0.9, fills: [fill] });
  } finally {
    vi.unstubAllGlobals();
    vi.resetModules();
  }
});

describe("damaged preferences", () => {
  it("accepts only booleans for alerts, sound and automatic reconnection", () => {
    expect(parsePrefs({ alertsEnabled: 0, alertSound: "false", autoReconnect: {} }))
      .toMatchObject({ alertsEnabled: true, alertSound: true, autoReconnect: true, autoConnect: false });
    expect(parsePrefs({ alertsEnabled: false, alertSound: false, autoReconnect: false }))
      .toMatchObject({ alertsEnabled: false, alertSound: false, autoReconnect: false });
  });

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
    expect(first.displacementL).toBeNull();
    expect(first.volumetricEff).toBeNull();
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

  it("fills in the saved layouts on upgrade and ignores damaged layout entries", () => {
    expect(parsePrefs({}).savedPanels).toEqual([]);
    expect(parsePrefs({ savedPanels: [
      { title: " Mistura ", keys: ["rpm", "stft_b1", "rpm"] },
      { title: "mistura", keys: ["speed"] },
      { title: " ", keys: ["rpm"] },
      { title: "Ruim", keys: [42] },
      { title: "Vazio", keys: [" "] },
    ] }).savedPanels).toEqual([{ title: "Mistura", keys: ["rpm", "stft_b1"] }]);
  });
});

it("edits and deletes only an existing user layout, and keeps other layouts on disk", async () => {
  let stored = JSON.stringify({ savedPanels: [
    { title: "Mistura", keys: ["rpm", "maf"] },
    { title: "Rotação", keys: ["rpm"] },
  ] });
  const write = vi.fn((_key: string, value: string) => { stored = value; });
  vi.stubGlobal("localStorage", { getItem: () => stored, setItem: write });
  try {
    vi.resetModules();
    const { prefs, removeNamedPanel, updateNamedPanel } = await import("./prefs");
    const [original, other] = prefs().savedPanels;
    expect(updateNamedPanel(original, " rotação ", ["speed"])).toBe("duplicate");
    expect(updateNamedPanel(original, "Vazio", [])).toBe("invalid");
    expect(removeNamedPanel({ title: "Completo", keys: ["rpm"] })).toBe(false);
    expect(updateNamedPanel({ ...original }, "Cópia", ["speed"])).toBe("missing");
    expect(write).not.toHaveBeenCalled();

    const updated = updateNamedPanel(original, " mistura ", original.keys);
    expect(updated).toEqual({ title: "mistura", keys: ["rpm", "maf"] });
    expect(removeNamedPanel(original)).toBe(false);
    const changed = updateNamedPanel(prefs().savedPanels[0], "Mistura em viagem", ["rpm", "speed", "speed"]);
    expect(changed).toEqual({ title: "Mistura em viagem", keys: ["rpm", "speed"] });
    write.mockImplementationOnce(() => { throw new Error("disk full"); });
    expect(() => removeNamedPanel(other)).toThrow("disk full");
    expect(prefs().savedPanels).toHaveLength(2);
    expect(removeNamedPanel(other)).toBe(true);

    vi.resetModules();
    const restored = await import("./prefs");
    expect(restored.prefs().savedPanels).toEqual([changed]);
  } finally {
    vi.unstubAllGlobals();
    vi.resetModules();
  }
});

it("saves multiple named layouts and reads them again after restarting", async () => {
  let stored: string | null = null;
  const write = vi.fn((_key: string, value: string) => { stored = value; });
  vi.stubGlobal("localStorage", { getItem: () => stored, setItem: write });
  try {
    vi.resetModules();
    const { saveNamedPanel } = await import("./prefs");
    expect(saveNamedPanel("Mistura", ["rpm", "stft_b1"])).toBe("saved");
    expect(saveNamedPanel(" Arrefecimento ", ["rpm", "coolant_temp"])).toBe("saved");
    expect(saveNamedPanel("miSTURA", ["speed"])).toBe("duplicate");
    expect(saveNamedPanel("Novo", [])).toBe("invalid");
    expect(write).toHaveBeenCalledTimes(2);
    vi.resetModules();
    const { prefs } = await import("./prefs");
    expect(prefs().savedPanels).toEqual([
      { title: "Mistura", keys: ["rpm", "stft_b1"] },
      { title: "Arrefecimento", keys: ["rpm", "coolant_temp"] },
    ]);
  } finally {
    vi.unstubAllGlobals();
    vi.resetModules();
  }
});

it("duplicates a layout with a free title and restores a deleted one at its old position", async () => {
  let stored = JSON.stringify({ savedPanels: [
    { title: "Mistura", keys: ["rpm", "maf"] },
    { title: "Mistura (cópia)", keys: ["rpm"] },
    { title: "Rotação", keys: ["rpm"] },
  ] });
  vi.stubGlobal("localStorage", { getItem: () => stored, setItem: (_key: string, value: string) => { stored = value; } });
  try {
    vi.resetModules();
    const { duplicateNamedPanel, prefs, removeNamedPanel, restoreNamedPanel } = await import("./prefs");
    const [first] = prefs().savedPanels;
    const copy = duplicateNamedPanel(first, "cópia");
    expect(copy).toEqual({ title: "Mistura (cópia 2)", keys: ["rpm", "maf"] });
    expect(prefs().savedPanels.map((panel) => panel.title)).toEqual(["Mistura", "Mistura (cópia 2)", "Mistura (cópia)", "Rotação"]);
    expect(duplicateNamedPanel({ ...first }, "cópia")).toBe("missing");

    const [, , middle] = prefs().savedPanels;
    expect(removeNamedPanel(middle)).toBe(true);
    expect(restoreNamedPanel(middle, 2)).toBe(middle);
    expect(prefs().savedPanels.map((panel) => panel.title)).toEqual(["Mistura", "Mistura (cópia 2)", "Mistura (cópia)", "Rotação"]);
    expect(restoreNamedPanel({ title: " rotação ", keys: ["rpm"] }, 0)).toBe("duplicate");
  } finally {
    vi.unstubAllGlobals();
    vi.resetModules();
  }
});

it("keeps confirmed engine and calibration values after a failed write and restart", async () => {
  let saved: string | null = null;
  const write = vi.fn((_k: string, v: string) => { saved = v; });
  vi.stubGlobal("localStorage", { getItem: () => saved, setItem: write });
  try {
    vi.resetModules();
    const { profile, saveEngineSettings } = await import("./prefs");
    const { resetCalibration } = await import("./trip");
    saveEngineSettings({ displacementL: 1.6, volumetricEff: 0.9 });
    write.mockImplementation(() => { throw new Error("full"); });
    expect(() => saveEngineSettings({ displacementL: 2 })).toThrow();
    expect(() => resetCalibration("map")).toThrow();
    expect(profile()).toMatchObject({ displacementL: 1.6, volumetricEff: 0.9 });
    vi.resetModules();
    expect((await import("./prefs")).profile()).toMatchObject({ displacementL: 1.6, volumetricEff: 0.9 });
  } finally {
    vi.unstubAllGlobals();
    vi.resetModules();
  }
});
