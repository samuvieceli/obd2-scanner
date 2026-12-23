// User preferences kept in the browser storage of the app window.
// Every read falls back to defaults, so a blocked or empty storage is fine.
//
// Global preferences (units, alert switches, reconnection) apply to every
// car. Everything that depends on the car (fuel, engine size, alert limits,
// VIN) lives in a vehicle profile; one profile is active at a time and is
// picked automatically when a connected car's VIN matches a profile.
import type { PerfTestId } from "./perf";
import type { Prices } from "./cost";
import type { UnitPrefs } from "./units";
import { emit } from "./store";
import { getLang, LANGS, t, type Lang } from "./i18n";
import { LANG_FUELS, LANG_UNITS, UNIT_PRESETS } from "./unit-presets";
import { normalizeVin } from "./vin";
import { isStringArray, readText, writeJson } from "./storage";

import { equivalentFuel, isFuelRegion, migrateFuel, type FuelRegion, type FuelType } from "./fuels";
import { validFill, type FillTracker, validFuelMix, type FillResult, type FuelMethod, type FuelMix } from "./refuel";
import { validLinkChoices, validProfiles, validRecipes, type LinkProfile, type LinkRecipe, type SavedLinkChoice } from "./linkprofile";
import { validProtocolMemory, type ProtocolMemory } from "./protocolmemory";
import { validDisplacement, validEfficiency, type EngineSettings } from "./engine-settings";
export type { FuelType };

const isLimit = (v: unknown) => v === null || (typeof v === "number" && Number.isFinite(v));
function isAlertRule(v: unknown): v is AlertRule {
  const r = v as AlertRule;
  return !!r && typeof r === "object" && typeof r.key === "string" && isLimit(r.below) && isLimit(r.above) && typeof r.enabled === "boolean";
}
function isFill(v: unknown): v is FillResult {
  const f = v as FillResult;
  return !!f && typeof f === "object" && (f.method === "maf" || f.method === "map") && typeof f.used === "boolean"
    && (f.mix === undefined || validFuelMix(f.mix))
    && [f.at, f.distanceKm, f.pumpL, f.calcL, f.estimate].every((x) => typeof x === "number" && Number.isFinite(x));
}

export interface AlertRule {
  key: string;
  /** Alert when the value goes below this (null = no lower limit). Metric units. */
  below: number | null;
  /** Alert when the value goes above this (null = no upper limit). Metric units. */
  above: number | null;
  enabled: boolean;
}

export interface Profile extends EngineSettings {
  id: string;
  name: string;
  /** Vehicle identification number, learned on the first connection. */
  vin: string | null;
  fuel: FuelType;
  /** Fuel calculation this car allows, learned when reading it (null = not read yet). */
  fuelMethod: FuelMethod | null;
  /** Whether the first MAP-only question has been offered, including when skipped. */
  enginePromptSeen?: true;
  /** "Decide later" was the answer: from then on, only a notice (link-optimization.ts). */
  linkAskLater?: true;
  /** Fuel at the end of the last completed MAP cycle. */
  mapLastFuel?: FuelMix;
  /** Committed atomically with the correction. Checkpoints belong to this cycle only. */
  tankStart?: FillTracker | null;
  /** Correction of the MAF-based consumption (1 = none), see refuel.ts. */
  mafFactor: number;
  /** Past pump calibrations, newest last. */
  fills: FillResult[];
  alerts: AlertRule[];
  /** The one performance test being measured (see `chosenTest`). */
  perfTest?: PerfTestId;
  /** Car model whose manufacturer parameters are offered (see maker.ts). */
  makerModel?: string | null;
  /** Also offer manufacturer parameters nobody confirmed on a real car. */
  makerExperimental?: boolean;
  /** Answer to "optimize the connection?" (unset = not answered / decide later). */
  linkDecision?: "optimize" | "standard";
  /** How a car that gives no VIN is recognized (see `carFingerprint` in views/connection.ts). */
  fingerprint?: string;
}

export interface SavedPanel {
  title: string;
  keys: string[];
}

export const PANEL_TITLE_MAX = 80;
const panelTitle = (title: string) => title.trim().normalize("NFC");
const panelNameKey = (title: string) => panelTitle(title).toLowerCase();

export function validSavedPanels(raw: unknown): SavedPanel[] {
  if (!Array.isArray(raw)) return [];
  const panels = new Map<string, SavedPanel>();
  for (const value of raw) {
    if (!isRecordLike(value) || typeof value.title !== "string" || !isStringArray(value.keys)) continue;
    const title = panelTitle(value.title);
    const keys = [...new Set(value.keys.filter((key) => key.trim() !== ""))];
    const name = panelNameKey(title);
    if (title && title.length <= PANEL_TITLE_MAX && keys.length && !panels.has(name)) {
      panels.set(name, { title, keys });
    }
  }
  return [...panels.values()];
}

export interface Prefs {
  alertsEnabled: boolean;
  alertSound: boolean;
  /** Connect to the last adapter that worked when the program opens (off until asked for). */
  autoConnect: boolean;
  /** Reopen the connection by itself when it drops. */
  autoReconnect: boolean;
  units: UnitPrefs;
  profiles: Profile[];
  activeProfile: string;
  /** User-named dashboard layouts; only parameter identifiers, shared across cars. */
  savedPanels: SavedPanel[];
  /** Price per litre at the pump, by fuel, for the trip cost (null = not given). */
  fuelPrices: Prices;
  /** Where the car is filled up: which fuels are listed (follows the language). */
  fuelRegion: FuelRegion;
  /** Live trip computer and its Trip A/B meters. */
  tripComputer: boolean;
  /** Connection profiles measured by "Test my connection" (linkprofile.ts). */
  linkProfiles: LinkProfile[];
  /** "auto" (profile of this adapter and car), "standard" or a profile id. */
  linkChoices: SavedLinkChoice[];
  /** Ready-made connection profiles imported from files (not yet tied to a car). */
  linkLibrary: LinkRecipe[];
  /** Protocol found last time per car profile and adapter (protocolmemory.ts). */
  protocolMemory: ProtocolMemory;
  /** Developer Mode toggle (shows raw debug diary controls & topbar shortcut). */
  developerMode: boolean;
}

export const DEFAULT_ALERTS: AlertRule[] = [
  { key: "coolant_temp", below: null, above: 110, enabled: true },
  // Above 15.5 V is overcharge everywhere (limits.ts); short peaks up to it are normal.
  { key: "battery_voltage", below: 11.8, above: 15.5, enabled: true },
  { key: "rpm", below: null, above: 6500, enabled: true },
  { key: "oil_temp", below: null, above: 130, enabled: true },
  { key: "intake_temp", below: null, above: 70, enabled: false },
  { key: "ltft_b1", below: -15, above: 15, enabled: true },
];

/** Id of the first profile (also given to results saved before profiles existed). */
export const FIRST_PROFILE = "default";
/** Fallback without a vehicle association. Older first profiles can own a VIN. */
export const STANDARD_PROFILE = "standard";

export function newProfile(name: string, id = `p${globalThis.crypto?.randomUUID?.() ?? Date.now().toString(36)}`): Profile {
  return { id, name, vin: null, fuel: "auto", displacementL: null, volumetricEff: null, turbo: null, fuelMethod: null, mafFactor: 1, fills: [], alerts: structuredClone(DEFAULT_ALERTS) };
}


type Stored = Partial<Prefs> & { fuel?: unknown; linkChoice?: unknown };

function load(): Prefs {
  try {
    return parsePrefs(JSON.parse(readText("prefs") ?? "{}"));
  } catch {
    return parsePrefs({});
  }
}

const isText = (v: unknown): v is string => typeof v === "string";
const isRecordLike = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Each unit kept only when it is one this program knows. */
function validUnits(raw: unknown, base: UnitPrefs): UnitPrefs {
  const units = { ...base };
  if (!isRecordLike(raw)) return units;
  // Every unit the program knows appears in one of the ready-made sets.
  const presets = Object.values(UNIT_PRESETS);
  for (const key of Object.keys(base) as (keyof UnitPrefs)[]) {
    if (presets.some((preset) => preset[key] === raw[key])) (units as Record<string, unknown>)[key] = raw[key];
  }
  return units;
}

/** Fuel prices: only finite positive numbers (or null = not given). */
function validPrices(raw: unknown): Prices {
  if (!isRecordLike(raw)) return {};
  return Object.fromEntries(Object.entries(raw).filter(([, v]) => v === null || (typeof v === "number" && Number.isFinite(v) && v > 0))) as Prices;
}

/** Turns whatever was saved (older versions, damaged entries, a backup file) into usable preferences. */
export function parsePrefs(raw: unknown): Prefs {
  const stored: Stored = raw && typeof raw === "object" ? (raw as Stored) : {};
  let profiles = Array.isArray(stored.profiles) && stored.profiles.length
    ? stored.profiles
    : [newProfile(t("profiles.defaultName"), FIRST_PROFILE)];
  // Fill fields an older or damaged file lacks, so no screen meets "undefined".
  // A hand-edited or damaged file (or backup) may carry any type in any field:
  // each one is checked so no screen breaks on it at every start.
  const seen = new Set<string>();
  profiles = profiles.filter((p) => isRecordLike(p)).map((p, i) => {
    let id = isText(p.id) && p.id ? p.id : `p${i}`;
    while (seen.has(id)) id = `${id}-${i}`;
    seen.add(id);
    const base = newProfile(t("profiles.newName", { n: i + 1 }), id);
    const merged = { ...base, ...p, id };
    const turbo = typeof merged.turbo === "boolean" ? merged.turbo : null;
    const fills = (Array.isArray(merged.fills) ? merged.fills.filter(isFill) : []).slice(-200);
    // What the person typed is kept as it is (no guessing about old defaults).
    const displacementL = validDisplacement(merged.displacementL);
    const volumetricEff = validEfficiency(merged.volumetricEff, turbo);
    return {
      ...merged,
      name: isText(merged.name) && merged.name.trim() ? merged.name : base.name,
      vin: isText(merged.vin) && merged.vin ? merged.vin : null,
      displacementL,
      volumetricEff,
      turbo,
      fuelMethod: merged.fuelMethod === "pid" || merged.fuelMethod === "maf" || merged.fuelMethod === "map" ? merged.fuelMethod : null,
      enginePromptSeen: merged.enginePromptSeen === true ? true : undefined,
      linkAskLater: merged.linkAskLater === true ? true : undefined,
      tankStart: merged.tankStart === null || validFill(merged.tankStart) ? merged.tankStart : undefined,
      mapLastFuel: validFuelMix(merged.mapLastFuel) ? merged.mapLastFuel : undefined,
      makerModel: isText(merged.makerModel) ? merged.makerModel : null,
      fingerprint: isText(merged.fingerprint) && merged.fingerprint.length <= 2000 ? merged.fingerprint : undefined,
      fuel: migrateFuel(isText(merged.fuel) ? merged.fuel : undefined),
      // Entries checked one by one: one damaged rule or fill must not break
      // the screens that list them (Settings would open blank).
      alerts: Array.isArray(merged.alerts) ? merged.alerts.filter(isAlertRule) : base.alerts,
      fills: volumetricEff === null ? fills.filter((f) => f.method !== "map") : fills,
      mafFactor: Number.isFinite(merged.mafFactor) && merged.mafFactor > 0 ? merged.mafFactor : 1,
    };
  });
  // "Padrão" belongs to the demo only and lives while it is open: one left
  // behind (program closed during the demo, an older version) is dropped.
  profiles = uniqueProfileVins(profiles.filter((p) => p.id !== STANDARD_PROFILE));
  if (!profiles.length) profiles = [newProfile(t("profiles.defaultName"), FIRST_PROFILE)];
  const active = profiles.some((p) => p.id === stored.activeProfile) ? stored.activeProfile! : profiles[0].id;
  const linkProfiles = validProfiles(stored.linkProfiles);
  const linkChoices = validLinkChoices(stored.linkChoices, linkProfiles, stored.linkChoice)
    .filter((entry) => profiles.some((p) => p.id === entry.carProfile));
  return {
    alertsEnabled: typeof stored.alertsEnabled === "boolean" ? stored.alertsEnabled : true,
    alertSound: typeof stored.alertSound === "boolean" ? stored.alertSound : true,
    autoConnect: stored.autoConnect === true,
    autoReconnect: typeof stored.autoReconnect === "boolean" ? stored.autoReconnect : true,
    tripComputer: stored.tripComputer === true,
    // First run: the units usual for the language the program opened in.
    units: validUnits(stored.units, UNIT_PRESETS[LANG_UNITS[getLang()]]),
    profiles,
    activeProfile: active,
    savedPanels: validSavedPanels(stored.savedPanels),
    fuelPrices: validPrices(stored.fuelPrices),
    linkProfiles,
    linkChoices,
    linkLibrary: validRecipes(stored.linkLibrary),
    protocolMemory: validProtocolMemory(stored.protocolMemory, profiles.map((p) => p.id)),
    developerMode: stored.developerMode === true,
    // Older versions only knew Brazilian fuels.
    fuelRegion: isFuelRegion(stored.fuelRegion) ? stored.fuelRegion : stored.profiles || stored.fuel ? "br" : LANG_FUELS[getLang()],
  };
}

let cache: Prefs | null = null;
let demoPrefs: Prefs | null = null;

function uniqueProfileVins(profiles: Profile[]): Profile[] {
  const seen = new Set<string>();
  return profiles.map((p) => {
    const vin = typeof p.vin === "string" ? normalizeVin(p.vin) : null;
    const unique = vin && p.id !== STANDARD_PROFILE && !seen.has(vin) ? vin : null;
    if (unique) seen.add(unique);
    return unique === p.vin ? p : { ...p, vin: unique };
  });
}

export function prefs(): Prefs {
  if (demoPrefs) return demoPrefs;
  cache ??= load();
  return cache;
}

/** Puts restored preferences in place of the current ones. */
export function replacePrefs(next: Prefs) {
  const checked = {
    ...next,
    profiles: uniqueProfileVins(next.profiles),
    savedPanels: next.savedPanels.slice(-100),
  };
  if (demoPrefs) {
    demoPrefs = checked;
    return;
  }
  // Throws on a full or blocked disk on purpose, before `cache` changes:
  // callers (panels, profiles, connection profiles) then keep what was there
  // and tell the person, instead of a change that vanishes on restart.
  localStorage.setItem("prefs", JSON.stringify(checked));
  cache = checked;
}

/** Save only on explicit submission. A failed write leaves the previous panels intact. */
export function saveNamedPanel(title: string, keys: string[]): "saved" | "invalid" | "duplicate" {
  const result = writeNamedPanel(title, keys);
  return typeof result === "string" && result !== "missing" ? result : "saved";
}

export function updateNamedPanel(original: SavedPanel, title: string, keys: string[]) {
  return writeNamedPanel(title, keys, original);
}

function writeNamedPanel(title: string, keys: string[], original?: SavedPanel): SavedPanel | "invalid" | "duplicate" | "missing" {
  const [panel] = validSavedPanels([{ title, keys }]);
  if (!panel) return "invalid";
  const current = prefs();
  if (original && !current.savedPanels.includes(original)) return "missing";
  if (current.savedPanels.some((existing) => existing !== original && panelNameKey(existing.title) === panelNameKey(panel.title))) return "duplicate";
  const savedPanels = original
    ? current.savedPanels.map((existing) => existing === original ? panel : existing)
    : [...current.savedPanels, panel];
  replacePrefs({ ...current, savedPanels });
  return panel;
}

/** Copy with a free title ("X (cópia)", "X (cópia 2)"…); the copy goes right after the original. */
export function duplicateNamedPanel(panel: SavedPanel, copyWord: string): SavedPanel | "missing" {
  const current = prefs();
  const index = current.savedPanels.indexOf(panel);
  if (index < 0) return "missing";
  const used = new Set(current.savedPanels.map((existing) => panelNameKey(existing.title)));
  const base = panel.title.slice(0, PANEL_TITLE_MAX - copyWord.length - 6);
  let title = `${base} (${copyWord})`;
  for (let n = 2; used.has(panelNameKey(title)); n++) title = `${base} (${copyWord} ${n})`;
  const copy = { title, keys: [...panel.keys] };
  const savedPanels = [...current.savedPanels];
  savedPanels.splice(index + 1, 0, copy);
  replacePrefs({ ...current, savedPanels });
  return copy;
}

/** Puts a just-deleted panel back at its old position (the "Desfazer" button). */
export function restoreNamedPanel(panel: SavedPanel, index: number): SavedPanel | "duplicate" {
  const current = prefs();
  if (current.savedPanels.some((existing) => panelNameKey(existing.title) === panelNameKey(panel.title))) return "duplicate";
  const savedPanels = [...current.savedPanels];
  savedPanels.splice(Math.min(index, savedPanels.length), 0, panel);
  replacePrefs({ ...current, savedPanels });
  return panel;
}

export function removeNamedPanel(panel: SavedPanel): boolean {
  const current = prefs();
  if (!current.savedPanels.includes(panel)) return false;
  replacePrefs({ ...current, savedPanels: current.savedPanels.filter((existing) => existing !== panel) });
  return true;
}

export function savePrefs(change: Partial<Prefs>) {
  const next = { ...prefs(), ...change };
  if (change.profiles) next.profiles = uniqueProfileVins(change.profiles);
  if (demoPrefs) {
    demoPrefs = next;
  } else {
    cache = next;
    writeJson("prefs", cache); // if it fails: not remembered, still applied for this session
  }
  if (change.profiles || change.alertsEnabled !== undefined) emit("alert-rules");
}

/** The active vehicle profile. */
export function profile(): Profile {
  const p = prefs();
  return p.profiles.find((x) => x.id === p.activeProfile) ?? p.profiles[0];
}

export function saveProfile(change: Partial<Profile>, id = profile().id) {
  savePrefs({ profiles: prefs().profiles.map((p) => (p.id === id ? { ...p, ...change } : p)) });
}

/** User-confirmed changes must reach disk before any observer sees them. */
export function saveProfileStrict(change: Partial<Profile>, id = profile().id) {
  const current = prefs();
  if (!current.profiles.some(p => p.id === id)) throw new Error("Missing profile");
  replacePrefs({ ...current, profiles: current.profiles.map(p => p.id === id ? { ...p, ...change } : p) });
  emit("alert-rules");
}

export function saveEngineSettings(change: Partial<EngineSettings>, id = profile().id) {
  const p = prefs().profiles.find((entry) => entry.id === id);
  if (!p) throw new Error("Missing profile");
  const next = { ...p, ...change };
  const volumetricEff = validEfficiency(next.volumetricEff, next.turbo);
  saveProfileStrict({
    ...change,
    displacementL: validDisplacement(next.displacementL),
    volumetricEff,
    ...(Object.hasOwn(change, "volumetricEff") || volumetricEff === null
      ? { fills: p.fills.filter((f) => f.method !== "map") } : {}),
  }, id);
  emit("profile");
}

/**
 * Lists the fuels of another region and moves every car to the same kind of
 * fuel sold there (regular gasoline stays regular gasoline, diesel stays
 * diesel, flex "auto" stays "auto"). Nothing is deleted: prices typed for
 * the other region stay saved for when it comes back.
 */
export function setFuelRegion(region: FuelRegion) {
  savePrefs({ fuelRegion: region, profiles: prefs().profiles.map((p) => ({ ...p, fuel: equivalentFuel(p.fuel, region) })) });
}

/**
 * A name the program gave ("Meu carro", "Carro 2") in the language `to`;
 * a name the user typed stays as it is.
 */
export function relabelProfileName(name: string, from: Lang, to: Lang): string {
  const texts = (l: Lang) => LANGS.find((x) => x.id === l)!.messages.profiles;
  const [a, b] = [texts(from), texts(to)];
  if (name === LANGS.find((x) => x.id === from)!.messages.archive.defaultProfile) {
    return LANGS.find((x) => x.id === to)!.messages.archive.defaultProfile;
  }
  if (name === a.defaultName) return b.defaultName;
  const [before, after] = a.newName.split("{n}");
  const n = name.startsWith(before) && name.endsWith(after) ? name.slice(before.length, name.length - after.length) : "";
  return /^\d+$/.test(n) ? b.newName.replace("{n}", n) : name;
}

/** Makes `id` the active profile and tells every screen. */
export function setActiveProfile(id: string) {
  if (id === prefs().activeProfile) return;
  savePrefs({ activeProfile: id });
  emit("profile");
}

/**
 * The demo uses "Padrão", a profile made fresh for it: nothing the person
 * changes there touches a real car, and it is gone when the demo closes.
 */
export function enterDemoProfile() {
  if (demoPrefs) return;
  const current = structuredClone(prefs());
  demoPrefs = {
    ...current,
    profiles: [...current.profiles, {
      ...newProfile(t("archive.defaultProfile"), STANDARD_PROFILE),
      displacementL: 1.6,
      volumetricEff: 0.85,
      turbo: false,
    }],
    activeProfile: STANDARD_PROFILE,
  };
  emit("profile");
}

export function leaveDemoProfile() {
  if (!demoPrefs) return;
  demoPrefs = null;
  emit("profile");
}

/** Profiles a car without a known VIN may be: real ones whose VIN was never read. */
export function profilesWithoutVin(): Profile[] {
  return prefs().profiles.filter((p) => p.id !== STANDARD_PROFILE && !normalizeVin(p.vin));
}

/**
 * Gives `vin` to a profile that has none yet ("Meu carro" before its first
 * connection) and makes it active. Refused when another profile owns that
 * VIN or this one already has another: one car, one profile.
 */
export function adoptVin(id: string, vin: string): boolean {
  const normalized = normalizeVin(vin);
  const target = prefs().profiles.find((p) => p.id === id);
  if (!normalized || !target || target.id === STANDARD_PROFILE || normalizeVin(target.vin)) return false;
  if (prefs().profiles.some((p) => normalizeVin(p.vin) === normalized)) return false;
  const current = prefs();
  replacePrefs({ ...current, activeProfile: id, profiles: current.profiles.map((p) => p.id === id ? { ...p, vin: normalized } : p) });
  emit("profile");
  return true;
}

/** New profile for a car that gives no VIN, made active. */
export function addProfileWithoutVin(name?: string): Profile {
  const clean = name?.trim().slice(0, 40);
  const created = newProfile(clean || t("profiles.newName", { n: prefs().profiles.length + 1 }), crypto.randomUUID());
  const current = prefs();
  replacePrefs({ ...current, profiles: [...current.profiles, created], activeProfile: created.id });
  emit("profile");
  return created;
}

/** What to tell the user after the connected car's VIN became known. */
export type VinMatch = { kind: "same" } | { kind: "switched"; profile: Profile } | { kind: "unknown" };

/** Picks the profile of the connected car by its VIN. */
export function matchVin(vin: string): VinMatch {
  const connected = normalizeVin(vin);
  if (!connected) return { kind: "unknown" };
  const active = profile();
  const owner = prefs().profiles.find((p) => p.id !== STANDARD_PROFILE && normalizeVin(p.vin) === connected);
  if (owner) {
    if (owner.id === active.id) return { kind: "same" };
    setActiveProfile(owner.id);
    return { kind: "switched", profile: owner };
  }
  return { kind: "unknown" };
}

export function addProfileForVin(vin: string, name?: string, activate = true): Profile {
  const normalized = normalizeVin(vin);
  const known = normalized ? prefs().profiles.find((p) => p.id !== STANDARD_PROFILE && p.vin === normalized) : undefined;
  if (known) {
    if (activate) setActiveProfile(known.id);
    return known;
  }
  const created = { ...newProfile(name || t("profiles.newName", { n: prefs().profiles.length + 1 }), crypto.randomUUID()), vin: normalized };
  const current = prefs();
  replacePrefs({ ...current, profiles: [...current.profiles, created], activeProfile: activate ? created.id : current.activeProfile });
  emit("profile");
  return created;
}
