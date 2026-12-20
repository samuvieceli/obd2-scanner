// Connection profiles: the fastest way to read live data for one adapter +
// car pair (see crates/obd-core/src/optimize.rs). Three origins:
//   - "Test my connection" measured it here (trust "you");
//   - it comes with the program, measured by the project (src/linkbase.ts);
//   - it was imported from a file someone else exported (trust "other").
// Saved in the preferences, never with the vehicle identification number.
// Without a profile the program reads exactly as before (standard mode). A
// profile only says HOW to ask for data (two on/off options): it carries no
// adapter command, so a file from someone else cannot write anything to the
// car or the adapter, and every profile is checked again at each connection.
import type { AdapterInfo, LinkOptimization, LinkTestReport, LinkTestScenario } from "./api";
import { isFiniteNumber, isRecord } from "./storage";

/**
 * How much a profile can be trusted:
 * "you": measured on this computer with "Test my connection";
 * "project": measured on a real car by the people who make the program;
 * "other": imported from a file (someone else's measurement);
 * "untested": a recipe nobody measured on a real car (hidden unless asked for).
 */
export type LinkTrust = "you" | "project" | "other" | "untested";

/**
 * Which adapter and car a profile was measured with, in words that mean the
 * same on any computer: no port (COM3), no VIN, no profile name.
 */
export interface LinkFit {
  /** Adapter as sold, e.g. "Vgate iCar Pro 2S" (may be empty: a COM port does not tell it). */
  adapterName: string;
  /** What the adapter answers to ATI, e.g. "ELM327 v2.3". */
  adapterVersion: string;
  /** ELM327 protocol number, "6" to "9" for CAN (without the "A" of automatic). */
  protocol: string;
  /** Car make, e.g. "Chevrolet" (empty when unknown). */
  make: string;
  /** Car model, e.g. "Onix" (empty when unknown). */
  model: string;
}

/** A ready-made profile: the rule and how it was measured, for any computer. */
export interface LinkRecipe {
  id: string;
  /** Shown to the person, e.g. "Vgate iCar Pro 2S - Chevrolet Onix 2022". */
  name: string;
  fit: LinkFit;
  rule: LinkOptimization;
  trust: LinkTrust;
  /** When it was measured (ms since 1970). */
  testedAt: number;
  /** Readings per second measured in the standard and optimized ways. */
  standardRate: number;
  optimizedRate: number | null;
}

/** A profile in use on this computer: a recipe tied to one adapter and one car profile. */
export interface LinkProfile extends LinkRecipe {
  /** Adapter as identified on this computer (see `adapterKey`). */
  adapter: string;
  /** Vehicle profile it belongs to (its id, not the VIN). */
  carProfile: string;
  /** Ready-made profile it was copied from, if any. */
  from?: string;
  /** Detailed measurements from a Complete test on this computer. */
  scenarios?: LinkTestScenario[];
}

export const EMPTY_FIT: LinkFit = { adapterName: "", adapterVersion: "", protocol: "", make: "", model: "" };

/** "auto": the profile of this adapter and car, if any. "standard": never. Or a profile id. */
export type LinkChoice = string;

export interface SavedLinkChoice {
  carProfile: string;
  adapter: string;
  choice: LinkChoice;
}

export function linkChoiceFor(choices: readonly SavedLinkChoice[], carProfile: string, adapter: string): LinkChoice {
  return choices.find((entry) => entry.carProfile === carProfile && entry.adapter === adapter)?.choice ?? "auto";
}

/** Automatic is the default, so it needs no stored entry. */
export function withLinkChoice(choices: readonly SavedLinkChoice[], carProfile: string, adapter: string, choice: LinkChoice): SavedLinkChoice[] {
  const remaining = choices.filter((entry) => entry.carProfile !== carProfile || entry.adapter !== adapter);
  return choice === "auto" ? remaining : [...remaining, { carProfile, adapter, choice }];
}

export function validLinkChoices(raw: unknown, profiles: readonly LinkProfile[], legacy?: unknown): SavedLinkChoice[] {
  // Older preferences stored one global switch or a single profile ID.
  if (!Array.isArray(raw)) {
    if (typeof legacy !== "string") return [];
    return validLinkChoices(profiles.filter((p) => legacy === "standard" || legacy === p.id)
      .map((p) => ({ carProfile: p.carProfile, adapter: p.adapter, choice: legacy })), profiles);
  }
  const choices: SavedLinkChoice[] = [];
  for (const entry of raw) {
    if (!isRecord(entry) || typeof entry.carProfile !== "string" || !entry.carProfile ||
      typeof entry.adapter !== "string" || !entry.adapter || typeof entry.choice !== "string") continue;
    const { carProfile, adapter, choice } = entry;
    if (choice !== "standard" && !profiles.some((p) => p.id === choice && p.carProfile === carProfile && p.adapter === adapter)) continue;
    if (!choices.some((p) => p.carProfile === carProfile && p.adapter === adapter)) choices.push({ carProfile, adapter, choice });
  }
  return choices;
}

export const STANDARD_RULE: LinkOptimization = { shortGroups: false, responseCount: false };

export const isStandardRule = (r: LinkOptimization) => !r.shortGroups && !r.responseCount;

/**
 * The adapter as one text: its version and the port or Bluetooth name,
 * without the port speed (it can be detected differently next time).
 */
export function adapterKey(a: Pick<AdapterInfo, "version" | "transport">): string {
  const place = a.transport.replace(/\s*@\s*\d+\s*(baud)?\s*$/i, "").trim();
  return `${a.version || "ELM327"} (${place})`;
}

/** The profile to use now, or null for the standard mode. */
export function chosenProfile(list: LinkProfile[], choice: LinkChoice, carProfile: string, adapter: string): LinkProfile | null {
  if (choice === "standard") return null;
  return list.find((p) => p.carProfile === carProfile && p.adapter === adapter && (choice === "auto" || p.id === choice)) ?? null;
}

/** "6" for "A6" or " 6 ": the protocol without the "found automatically" mark. */
export function protocolNumber(n: string): string {
  return n.trim().toUpperCase().replace(/^A(?=.)/, "");
}

/** "Jeep / Fiat (Goiana, Brasil)" → "Jeep / Fiat": the make without the place. */
export function shortMake(manufacturer: string | null | undefined): string {
  return (manufacturer ?? "").replace(/\s*\(.*$/, "").trim();
}

/** The adapter's name when the connection tells it (Bluetooth LE does; a COM port does not). */
function adapterNameOf(transport: string): string {
  const m = /^BLE\s+(.+)$/i.exec(transport.trim());
  return m ? m[1].trim() : "";
}

/** What is known here about the adapter and the car, in portable words. */
export function fitHere(a: Pick<AdapterInfo, "version" | "transport" | "protocol_number">, manufacturer: string | null | undefined, model = ""): LinkFit {
  return {
    adapterName: adapterNameOf(a.transport),
    adapterVersion: a.version.trim(),
    protocol: protocolNumber(a.protocol_number),
    make: shortMake(manufacturer),
    model: model.trim(),
  };
}

/** "Vgate iCar Pro 2S - Chevrolet Onix" (or the adapter version / "?" when not known). */
export function fitName(fit: LinkFit): string {
  const adapter = fit.adapterName || fit.adapterVersion || "ELM327";
  const car = [fit.make, fit.model].filter(Boolean).join(" ") || "?";
  return `${adapter} - ${car}`;
}

const same = (x: string, y: string) => x.trim().toLowerCase() === y.trim().toLowerCase();

/**
 * Whether a ready-made profile was measured with an adapter and a car like
 * the ones connected: same adapter version, same protocol and the same make
 * (from the VIN). The model and the adapter's brand cannot be read from the
 * car or from a COM port, so the person confirms them before using it, and
 * the check at connection still applies. Missing data never counts as a match.
 */
export function fitMatches(fit: LinkFit, here: LinkFit): boolean {
  if (!fit.adapterVersion || !fit.protocol || !fit.make || !here.adapterVersion || !here.protocol || !here.make) return false;
  if (!same(fit.adapterVersion, here.adapterVersion) || protocolNumber(fit.protocol) !== protocolNumber(here.protocol)) return false;
  // "Jeep" matches "Jeep / Fiat" (one plant builds both).
  const parts = here.make.toLowerCase().split("/").map((x) => x.trim());
  return fit.make.toLowerCase().split("/").map((x) => x.trim()).some((x) => x && parts.includes(x));
}

const TRUST_ORDER: Record<LinkTrust, number> = { you: 0, project: 1, other: 2, untested: 3 };

/** Ready-made profiles for the adapter and car here, most trusted and newest first; never the untested ones. */
export function readyFor(recipes: readonly LinkRecipe[], here: LinkFit): LinkRecipe[] {
  return recipes
    .filter((r) => r.trust !== "untested" && fitMatches(r.fit, here))
    .sort((x, y) => TRUST_ORDER[x.trust] - TRUST_ORDER[y.trust] || y.testedAt - x.testedAt);
}

/** A profile filled from a test (replaces the one of the same adapter and car). */
export function profileFromTest(report: LinkTestReport, adapter: string, car: { id: string; name: string }, now = Date.now(), fit: LinkFit = EMPTY_FIT): LinkProfile {
  return {
    id: `l${globalThis.crypto?.randomUUID?.() ?? now.toString(36)}`,
    name: `${adapter} - ${car.name}`,
    adapter,
    carProfile: car.id,
    fit: { ...fit },
    rule: { ...report.recommended },
    trust: "you",
    testedAt: now,
    standardRate: report.standard.readingsPerS,
    optimizedRate: report.optimized?.readingsPerS ?? null,
    ...(report.scenarios?.length ? { scenarios: report.scenarios } : {}),
  };
}

/** A ready-made profile put to use for this adapter and car (keeps its trust and numbers). */
export function adoptRecipe(r: LinkRecipe, adapter: string, carProfile: string, now = Date.now()): LinkProfile {
  return { ...r, fit: { ...r.fit }, rule: { ...r.rule }, id: `l${globalThis.crypto?.randomUUID?.() ?? now.toString(36)}`, adapter, carProfile, from: r.id };
}

export function withProfile(list: LinkProfile[], p: LinkProfile): LinkProfile[] {
  return [...list.filter((x) => !(x.carProfile === p.carProfile && x.adapter === p.adapter)), p];
}

function isRule(v: unknown): v is LinkOptimization {
  const r = v as LinkOptimization;
  return !!r && typeof r === "object" && typeof r.shortGroups === "boolean" && typeof r.responseCount === "boolean";
}

const TRUSTS: readonly LinkTrust[] = ["you", "project", "other", "untested"];
const isTrust = (v: unknown): v is LinkTrust => TRUSTS.includes(v as LinkTrust);

function isFit(v: unknown): v is LinkFit {
  return isRecord(v) && (["adapterName", "adapterVersion", "protocol", "make", "model"] as const).every((k) => typeof v[k] === "string");
}

function isRecipe(x: unknown): x is LinkRecipe {
  return isRecord(x) && typeof x.id === "string" && typeof x.name === "string" && isFit(x.fit) && isRule(x.rule) && isTrust(x.trust)
    && isFiniteNumber(x.testedAt) && isFiniteNumber(x.standardRate) && (x.optimizedRate === null || isFiniteNumber(x.optimizedRate));
}

const SCENARIOS: readonly string[] = ["fast", "mixed", "wide"];
const TEST_REASONS: readonly string[] = ["not_can", "no_headers", "no_pids", "several_units", "refused", "check_failed", "fallback"];
const nonnegative = (v: unknown): v is number => isFiniteNumber(v) && v >= 0;

function validScenarios(value: unknown): value is LinkTestScenario[] {
  return Array.isArray(value) && value.length <= SCENARIOS.length && value.every((scenario) =>
    isRecord(scenario) && typeof scenario.name === "string" && SCENARIOS.includes(scenario.name) &&
    Array.isArray(scenario.pids) && scenario.pids.length <= 12 &&
    scenario.pids.every((pid) => nonnegative(pid) && Number.isInteger(pid) && pid <= 255) &&
    Array.isArray(scenario.candidates) && scenario.candidates.length === 4 && scenario.candidates.every((c) =>
      isRecord(c) && isRule(c.rule) && (c.reason === null || typeof c.reason === "string" && TEST_REASONS.includes(c.reason)) &&
      isRecord(c.round) && [c.round.readingsPerS, c.round.medianMs, c.round.p95Ms, c.round.requests, c.round.failures].every(nonnegative),
    ),
  );
}

/** "ELM327 v2.3 (COM3)" → "ELM327 v2.3": the version part of an adapter key. */
const versionOfKey = (key: string) => key.replace(/\s*\(.*$/, "").trim();

/**
 * Keeps only well-formed saved profiles (a damaged one must not break a
 * screen). Profiles saved before ready-made ones existed were all measured
 * here: they become "you", with what the adapter key tells about the adapter.
 */
export function validProfiles(v: unknown): LinkProfile[] {
  if (!Array.isArray(v)) return [];
  return v.flatMap((p): LinkProfile[] => {
    if (!isRecord(p) || typeof p.adapter !== "string" || typeof p.carProfile !== "string") return [];
    const old = p.trust === undefined && p.fit === undefined;
    const x = old ? { ...p, trust: "you", fit: { ...EMPTY_FIT, adapterVersion: versionOfKey(p.adapter) } } : p;
    if (!isRecipe(x) || (x.from !== undefined && typeof x.from !== "string")) return [];
    const { scenarios, ...profile } = x;
    return [{ ...profile, ...(validScenarios(scenarios) ? { scenarios } : {}) } as unknown as LinkProfile];
  });
}

/** Keeps only well-formed imported profiles. */
export function validRecipes(v: unknown): LinkRecipe[] {
  return Array.isArray(v) ? v.filter(isRecipe) : [];
}

// ---------------------------------------------------------------------------
// Profile file ("Export" / "Import"): a small JSON text with only the recipe,
// what it was measured with and the numbers. No VIN, no car profile name, no
// port, no person. Reading is strict: unknown fields, long texts or values out
// of range make the whole file be refused.

export const LINK_FILE_FORMAT = "obd2-scanner-link-profile";
export const LINK_FILE_VERSION = 1;
/** A profile file is a few hundred bytes; anything much bigger is not one. */
export const LINK_FILE_MAX_BYTES = 8 * 1024;
const MAX_TEXT = 60;
const MAX_RATE = 10_000;

export interface LinkFile {
  format: typeof LINK_FILE_FORMAT;
  version: typeof LINK_FILE_VERSION;
  name: string;
  fit: LinkFit;
  rule: LinkOptimization;
  measured: { date: string; standardRate: number; optimizedRate: number | null };
}

export type LinkFileError = "size" | "json" | "format" | "version" | "fields";

const round1 = (n: number) => Math.round(n * 10) / 10;

/** "2026-12-01": only the day of the measurement goes in the file. */
const dayOf = (ms: number) => !Number.isFinite(new Date(ms).getTime()) ? "" : new Date(ms).toISOString().slice(0, 10);

export function toLinkFile(r: LinkRecipe, fit: LinkFit = r.fit): LinkFile {
  const clean = Object.fromEntries(Object.entries(fit).map(([k, v]) => [k, cleanText(v)])) as unknown as LinkFit;
  return {
    format: LINK_FILE_FORMAT,
    version: LINK_FILE_VERSION,
    // The name joins three fields of up to 60 characters each: cut it so this
    // program (which refuses longer names) can import its own file.
    name: cleanText(fitName(clean)),
    fit: clean,
    rule: { shortGroups: r.rule.shortGroups, responseCount: r.rule.responseCount },
    measured: { date: dayOf(r.testedAt), standardRate: round1(r.standardRate), optimizedRate: r.optimizedRate === null ? null : round1(r.optimizedRate) },
  };
}

/** "Vgate-iCar-Pro-2S_Chevrolet-Onix.obd2-conexao.json" */
export function linkFileName(fit: LinkFit): string {
  const part = (s: string) => s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^A-Za-z0-9.]+/g, "-").replace(/^-+|-+$/g, "");
  const adapter = part(fit.adapterName || fit.adapterVersion) || "ELM327";
  const car = part([fit.make, fit.model].filter(Boolean).join(" ")) || "carro";
  return `${adapter}_${car}.obd2-conexao.json`;
}

/** Texts as typed by a person: one line, no control characters, not too long. */
function cleanText(s: string): string {
  return s.replace(/[\u0000-\u001f\u007f]+/g, " ").replace(/\s+/g, " ").trim().slice(0, MAX_TEXT);
}

const hasKeys = (o: Record<string, unknown>, keys: readonly string[]) => {
  const own = Object.keys(o);
  return own.length === keys.length && keys.every((k) => own.includes(k));
};

const okText = (v: unknown): v is string => typeof v === "string" && v.length <= MAX_TEXT && !/[\u0000-\u001f\u007f]/.test(v);
const okRate = (v: unknown): v is number => isFiniteNumber(v) && v > 0 && v <= MAX_RATE;

/**
 * Reads a profile file. The result is always trusted as "other" (a file
 * cannot call itself "tested by the project") and gets a new id.
 */
export function parseLinkFile(text: string, now = Date.now()): { recipe: LinkRecipe } | { error: LinkFileError } {
  if (new TextEncoder().encode(text).length > LINK_FILE_MAX_BYTES) return { error: "size" };
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return { error: "json" };
  }
  if (!isRecord(v) || v.format !== LINK_FILE_FORMAT) return { error: "format" };
  if (v.version !== LINK_FILE_VERSION) return { error: "version" };
  const { fit, rule, measured } = v;
  const fitKeys = ["adapterName", "adapterVersion", "protocol", "make", "model"] as const;
  if (
    !hasKeys(v, ["format", "version", "name", "fit", "rule", "measured"])
    || !okText(v.name)
    || !isRecord(fit) || !hasKeys(fit, fitKeys) || !fitKeys.every((k) => okText(fit[k]))
    || !isRecord(rule) || !hasKeys(rule, ["shortGroups", "responseCount"]) || !isRule(rule)
    || !isRecord(measured) || !hasKeys(measured, ["date", "standardRate", "optimizedRate"])
    || !okRate(measured.standardRate) || !(measured.optimizedRate === null || okRate(measured.optimizedRate))
    || typeof measured.date !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(measured.date)
  ) return { error: "fields" };
  const f = fit as unknown as LinkFit;
  // Only CAN cars were measured; a version is needed to match an adapter.
  if (!/^[6-9]$/.test(f.protocol) || !f.adapterVersion.trim()) return { error: "fields" };
  const testedAt = Date.parse(`${measured.date}T12:00:00Z`);
  if (!Number.isFinite(testedAt) || dayOf(testedAt) !== measured.date || testedAt < Date.UTC(2020, 0, 1) || testedAt > now + 86_400_000) return { error: "fields" };
  const clean: LinkFit = { adapterName: cleanText(f.adapterName), adapterVersion: cleanText(f.adapterVersion), protocol: f.protocol, make: cleanText(f.make), model: cleanText(f.model) };
  return {
    recipe: {
      id: typeof crypto !== "undefined" && typeof crypto.randomUUID === "function" ? `i-${crypto.randomUUID()}` : `i${now.toString(36)}`,
      name: cleanText(v.name) || fitName(clean),
      fit: clean,
      rule: { shortGroups: rule.shortGroups as boolean, responseCount: rule.responseCount as boolean },
      trust: "other",
      testedAt,
      standardRate: measured.standardRate,
      optimizedRate: measured.optimizedRate as number | null,
    },
  };
}

/** Adds an imported profile, replacing one with the same name (the same file imported twice). */
export function withRecipe(list: LinkRecipe[], r: LinkRecipe): LinkRecipe[] {
  return [...list.filter((x) => x.name !== r.name), r];
}

/**
 * Whether to ask "optimize the connection?" for this car: a real CAN car with
 * its own vehicle profile, no answer given for it yet and no saved profile
 * of this adapter and car. "Decide later" leaves the answer empty, so the
 * question comes back on the next connection.
 */
export function shouldAskToOptimize(o: { demo: boolean; can: boolean; standardCar: boolean; decision: "optimize" | "standard" | undefined; hasProfile: boolean }): boolean {
  return !o.demo && o.can && !o.standardCar && o.decision === undefined && !o.hasProfile;
}

/** CAN protocols 6 to 9 ("A6" = found automatically), like AdapterInfo::is_can in Rust. */
export function isCanProtocol(n: string): boolean {
  return /^A?[6-9]$/i.test(n.trim());
}
