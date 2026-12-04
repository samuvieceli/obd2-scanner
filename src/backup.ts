// Backup copy of what the program remembers (settings, car profiles, pump
// calibrations, connection profiles, saved trips, performance results,
// pre-purchase checks and the drive history) in one JSON file, and the
// safe way back. Pure logic: reading the window storage, the trips database
// and the file dialogs is done by the Settings screen (views/backup.ts).
//
// The file is checked before anything is used: format, version, size and the
// shape of every entry. Restoring never deletes trips or results: "merge" only
// adds what is missing, "replace" lets the file win on settings and profiles.
// The result lists are checked and joined in backup-history.ts.
import { anonymousHistory, emptyHistory, parseHistory, planHistory, type BackupHistory } from "./backup-history";
import { isLang } from "./i18n";
import type { JourneyLog } from "./journey";
import { validFuelSnapshot, type FuelSnapshot } from "./fuel-calculation";
import type { JourneyMeta } from "./journey-store";
import { validLinkChoices, validProfiles } from "./linkprofile";
import { FIRST_PROFILE, STANDARD_PROFILE, parsePrefs, validSavedPanels, type Prefs, type Profile } from "./prefs";
import { validProtocolMemory } from "./protocolmemory";
import { isFiniteNumber, isRecord, isStringArray } from "./storage";
import { THEMES } from "./theme";
import { normalizeVin } from "./vin";

export const BACKUP_FORMAT = "obd2-scanner-backup";
export const BACKUP_VERSION = 1;
/** A backup with many long trips can be big, but not this big. */
export const BACKUP_MAX_BYTES = 256 * 1024 * 1024;
const MAX_ROWS = 3_000_000;
const MAX_KEYS_IN_LOG = 2048;
const MAX_ENTRY_CHARS = 200_000;

/** Small settings kept besides the main preferences. */
const PLAIN_KEYS = ["lang", "theme", "liveKeys", "selectedPanelKeys", "selectedPanelActive", "chartKeys", "dashStyle"] as const;
/** Per-car entries: trip meters and the fill in progress. */
const CAR_PREFIXES = ["trips:", "fill:"] as const;

export interface BackupJourney {
  meta: JourneyMeta;
  log: JourneyLog | null;
}

export interface AnalysisBackup {
  id: string;
  profileId: string;
  startedAtUnixMs: number;
  endedAtUnixMs: number;
  compact: string;
  complete: string;
}

function validAnalysis(value: unknown): value is AnalysisBackup {
  return isRecord(value) && typeof value.id === "string" && validBackupId(value.id) &&
    isText(value.profileId, 120) && value.profileId !== STANDARD_PROFILE && value.profileId !== "" &&
    isFiniteNumber(value.startedAtUnixMs) && Number.isSafeInteger(value.startedAtUnixMs) && value.startedAtUnixMs >= 0 &&
    isFiniteNumber(value.endedAtUnixMs) && Number.isSafeInteger(value.endedAtUnixMs) && value.endedAtUnixMs >= value.startedAtUnixMs &&
    typeof value.compact === "string" && value.compact.startsWith("# OBD2 Scanner · ") &&
    typeof value.complete === "string" && value.complete.startsWith("# OBD2 Scanner · ");
}

/**
 * Version 1 is kept: the result lists are new optional fields, so copies made
 * before them still open (empty lists) and older programs ignore them.
 */
export interface BackupFile extends BackupHistory {
  format: typeof BACKUP_FORMAT;
  version: typeof BACKUP_VERSION;
  createdAt: string;
  appVersion: string;
  /** Chassis numbers and names of cars and trips were removed (to share the file). */
  anonymous: boolean;
  /** Distinguishes independent anonymous exports even when created together. */
  backupId?: string;
  /** The main preferences, as the program keeps them. */
  prefs: unknown;
  /** Other small entries of the window storage, as saved there (text). */
  storage: Record<string, string>;
  journeys: BackupJourney[];
  analyses?: AnalysisBackup[];
}

export type BackupError = "size" | "json" | "format" | "version" | "fields";
export type RestoreMode = "merge" | "replace";

const carPrefix = (key: string) => CAR_PREFIXES.find((p) => key.startsWith(p));

/** The entries of the window storage that belong in a backup. */
export function backupStorage(store: Pick<Storage, "length" | "key" | "getItem">): Record<string, string> {
  const out: Record<string, string> = {};
  for (let i = 0; i < store.length; i++) {
    const key = store.key(i);
    if (!key || (!(PLAIN_KEYS as readonly string[]).includes(key) && !carPrefix(key))) continue;
    const value = store.getItem(key);
    if (value !== null && validEntry(key, value)) out[key] = value;
  }
  return out;
}

function validEntry(key: string, value: string): boolean {
  if (value.length > MAX_ENTRY_CHARS || key.length > 120) return false;
  if (key === "lang") return isLang(value);
  if (key === "theme") return (THEMES as readonly string[]).includes(value);
  if (key === "dashStyle") return value === "gauges" || value === "cards";
  try {
    const v: unknown = JSON.parse(value);
    if (key === "selectedPanelActive") return typeof v === "boolean";
    if (key === "liveKeys" || key === "selectedPanelKeys" || key === "chartKeys") return isStringArray(v);
    const prefix = carPrefix(key);
    return prefix !== undefined && key.length > prefix.length && isRecord(v);
  } catch {
    return false;
  }
}

export function buildBackup(input: {
  prefs: Prefs;
  storage: Record<string, string>;
  journeys: BackupJourney[];
  /** Performance results, pre-purchase checks and drive history. */
  history?: BackupHistory;
  analyses?: AnalysisBackup[];
  appVersion: string;
  now?: Date;
  anonymous: boolean;
  /** Name given to the n-th car when names are removed ("Car 2"). */
  carName: (n: number) => string;
}): BackupFile {
  const { anonymous } = input;
  const prefs: Prefs = anonymous
    ? {
      ...input.prefs,
      profiles: input.prefs.profiles.map((p, i): Profile => ({ ...p, vin: null, fingerprint: undefined, name: input.carName(i + 1) })),
      savedPanels: [],
      linkProfiles: [], linkLibrary: [], linkChoices: [],
      // Adapter ports, Bluetooth ids and addresses stay out of an anonymous copy.
      protocolMemory: {},
    }
    : input.prefs;
  return {
    format: BACKUP_FORMAT,
    version: BACKUP_VERSION,
    createdAt: (input.now ?? new Date()).toISOString(),
    appVersion: input.appVersion,
    anonymous,
    ...(anonymous ? { backupId: crypto.randomUUID() } : {}),
    prefs,
    storage: input.storage,
    journeys: anonymous ? input.journeys.map(({ meta, log }) => ({ meta: cleanMeta({ ...meta, name: "", note: "" }), log })) : input.journeys,
    ...(!anonymous && input.analyses?.length ? { analyses: input.analyses } : {}),
    ...(anonymous ? anonymousHistory(input.history ?? emptyHistory()) : (input.history ?? emptyHistory())),
  };
}

const isText = (v: unknown, max = 200): v is string => typeof v === "string" && v.length <= max;

function validMeta(v: unknown): v is JourneyMeta {
  return (
    isRecord(v) &&
    isText(v.id, 100) && v.id.length > 0 &&
    isText(v.profileId, 100) &&
    typeof v.name === "string" && typeof v.note === "string" &&
    isFiniteNumber(v.startedAt) &&
    (v.endedAt === undefined || isFiniteNumber(v.endedAt)) &&
    isText(v.fuel, 40) &&
    (v.source === "live" || v.source === "recording") &&
    typeof v.calibrated === "boolean" &&
    isFiniteNumber(v.distanceKm) &&
    isFiniteNumber(v.runningS) &&
    (v.method === null || isMethod(v.method))
  );
}

const METHODS = ["pid", "maf", "map"];
const isMethod = (v: unknown) => typeof v === "string" && METHODS.includes(v);
const isCut = (v: unknown) => Array.isArray(v) && v.length === 2 && isFiniteNumber(v[0]) && isFiniteNumber(v[1]);

/**
 * The trip as the program writes it, keeping an optional field only when its
 * shape is right: a damaged one (a file edited by hand, another version) would
 * otherwise be saved and break the Trip screen every time it opens that trip.
 */
function cleanMeta(m: JourneyMeta): JourneyMeta {
  const optional: Record<string, unknown> = {};
  const keep = (key: keyof JourneyMeta, ok: boolean) => { if (ok && m[key] !== undefined) optional[key] = m[key]; };
  keep("fuelRegion", isText(m.fuelRegion, 10));
  keep("fuelSnapshot", isRecord(m.fuelSnapshot) && validFuelSnapshot(m.fuelSnapshot as unknown as FuelSnapshot));
  keep("ethanolPercent", isFiniteNumber(m.ethanolPercent));
  keep("methods", Array.isArray(m.methods) && m.methods.every(isMethod));
  keep("cuts", Array.isArray(m.cuts) && m.cuts.length <= 1000 && m.cuts.every(isCut));
  for (const key of ["fuelKm", "economyFuelL", "fuelL", "fuelReadS", "fuelDueS"] as const) keep(key, isFiniteNumber(m[key]));
  return {
    id: m.id, profileId: m.profileId, name: m.name, note: m.note, startedAt: m.startedAt,
    ...(m.endedAt === undefined ? {} : { endedAt: m.endedAt }),
    fuel: m.fuel, source: m.source, method: m.method, calibrated: m.calibrated,
    distanceKm: m.distanceKm, runningS: m.runningS,
    ...optional,
  };
}

function validLog(v: unknown): v is JourneyLog {
  if (!isRecord(v) || !isStringArray(v.keys) || v.keys.length > MAX_KEYS_IN_LOG || !Array.isArray(v.rows) || v.rows.length > MAX_ROWS) return false;
  if (v.breaks !== undefined && !(Array.isArray(v.breaks) && v.breaks.every(isFiniteNumber))) return false;
  const width = v.keys.length + 2;
  return v.rows.every((row) => Array.isArray(row) && row.length <= width && isFiniteNumber(row[0]) && row.every((x) => x === null || isFiniteNumber(x)));
}

/**
 * Reads and checks a backup file. `skipped`: trips left out because they were
 * damaged; `skippedResults`: the same for results and drive history entries.
 */
export function parseBackup(text: string): { backup: BackupFile; skipped: number; skippedResults: number } | { error: BackupError } {
  if (text.length > BACKUP_MAX_BYTES) return { error: "size" };
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return { error: "json" };
  }
  if (!isRecord(v) || v.format !== BACKUP_FORMAT) return { error: "format" };
  if (v.version !== BACKUP_VERSION) return { error: "version" };
  if (!isRecord(v.prefs) || !isRecord(v.storage) || !Array.isArray(v.journeys) || !isText(v.createdAt, 40) || !isText(v.appVersion, 40)) return { error: "fields" };
  const storage: Record<string, string> = {};
  for (const [key, value] of Object.entries(v.storage)) {
    if (typeof value === "string" && ((PLAIN_KEYS as readonly string[]).includes(key) || carPrefix(key)) && validEntry(key, value)) storage[key] = value;
  }
  const journeys: BackupJourney[] = [];
  const ids = new Set<string>();
  let skipped = 0;
  for (const item of v.journeys) {
    if (isRecord(item) && validMeta(item.meta) && (item.log === null || validLog(item.log)) && !ids.has(item.meta.id)) {
      ids.add(item.meta.id);
      journeys.push({ meta: cleanMeta(item.meta), log: item.log });
    } else skipped++;
  }
  const { history, skipped: skippedResults } = parseHistory(v);
  const analyses = v.anonymous !== true && Array.isArray(v.analyses) ? v.analyses : [];
  const analysisIds = new Set<string>();
  const validAnalyses = analyses.filter((item) => {
    if (!validAnalysis(item) || analysisIds.has(item.id)) return false;
    analysisIds.add(item.id);
    return true;
  });
  return {
    backup: {
      format: BACKUP_FORMAT, version: BACKUP_VERSION, createdAt: v.createdAt, appVersion: v.appVersion,
      anonymous: v.anonymous === true, backupId: validBackupId(v.backupId) ? v.backupId : undefined,
      prefs: v.prefs, storage, journeys, ...history,
      ...(validAnalyses.length ? { analyses: validAnalyses } : {}),
    },
    skipped,
    skippedResults: skippedResults + analyses.length - validAnalyses.length,
  };
}

export interface RestoreCurrent {
  prefs: Prefs;
  /** Id and owner of each trip already saved. */
  journeyOwners: ReadonlyMap<string, string>;
  /** Names of the storage entries already there. */
  storageKeys: ReadonlySet<string>;
  /** Results and drive history already saved (missing: none). */
  history?: BackupHistory;
}

export interface RestorePlan {
  prefs: Prefs;
  storage: Record<string, string>;
  journeys: BackupJourney[];
  /** Samples for previously restored trips that still have the same owner. */
  journeyRepairs: { id: string; profileId: string; log: JourneyLog }[];
  /** Results and drive history to save: what is here plus what was missing. */
  history: BackupHistory;
  analyses: AnalysisBackup[];
  /** Cars of the file added as new (merge) or all cars (replace). */
  cars: number;
  /** Items of the file left out because their owner could not be verified. */
  orphans: number;
}

function validBackupId(v: unknown): v is string {
  return typeof v === "string" && /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i.test(v);
}

/** Older files have no export ID. Include the source profiles in their stable scope. */
function backupScope(backup: BackupFile, profileIds: readonly string[]): string {
  if (validBackupId(backup.backupId)) return backup.backupId.toLowerCase();
  let hash = 2166136261;
  for (const part of [backup.createdAt, ...profileIds, ...backup.journeys.map((j) => j.meta.id)]) {
    for (let i = 0; i < part.length; i++) hash = Math.imul(hash ^ part.charCodeAt(i), 16777619);
    hash = Math.imul(hash ^ 0xff, 16777619);
  }
  return `legacy-${(hash >>> 0).toString(36)}`;
}

/**
 * What to write for `mode`. Merge keeps everything that is here and adds the
 * cars, trips and connection profiles of the file that are missing. A
 * matching VIN takes precedence over a local ID. Replace takes settings
 * from the file and retains profiles needed by existing trips. Neither
 * mode overwrites trips.
 */
export function planRestore(backup: BackupFile, mode: RestoreMode, current: RestoreCurrent): RestorePlan {
  const replacing = mode === "replace";
  const rawPrefs = isRecord(backup.prefs) ? backup.prefs : {};
  const includesPanels = !backup.anonymous && Array.isArray(rawPrefs.savedPanels);
  // Keep VIN aliases from the file even when parsing its preferences removed a duplicate VIN.
  const rawProfiles = Array.isArray(rawPrefs.profiles) ? rawPrefs.profiles : [];
  const validOrigin = (p: unknown): p is Record<string, unknown> & { id: string } =>
    isRecord(p) && isText(p.id) && !!p.id && p.id !== STANDARD_PROFILE;
  const sourceProfiles = rawProfiles.filter(validOrigin);
  const sourceVins = new Map<string, string | null>();
  const ambiguousIds = new Set<string>();
  for (const p of sourceProfiles) {
    if (sourceVins.has(p.id)) ambiguousIds.add(p.id);
    sourceVins.set(p.id, normalizeVin(isText(p.vin) ? p.vin : null));
  }
  const incoming = parsePrefs({ ...rawPrefs, profiles: sourceProfiles.filter((p) => !ambiguousIds.has(p.id)) });
  const sourceCars = incoming.profiles.filter((p) => sourceVins.has(p.id) && !ambiguousIds.has(p.id));
  const scope = backupScope(backup, sourceCars.map((p) => p.id));
  const idMap = new Map<string, string>();
  // Cars here are never dropped, not even by "replace": their recordings,
  // meters and results would be left without a car.
  const profiles = [...current.prefs.profiles];
  const sourceIds = new Set(sourceCars.map((p) => p.id));
  const claimed = new Set<string>();
  let added = 0;
  for (const [index, p] of sourceCars.entries()) {
    const vin = backup.anonymous ? null : sourceVins.get(p.id) ?? null;
    // Anonymous IDs and the shared first-profile ID cannot identify a local car.
    const incomingId = backup.anonymous ? `anonymous-${scope}-${index + 1}`
      : p.id === FIRST_PROFILE ? `backup-${scope}-${index + 1}` : p.id;
    // A car here takes at most one car of the file: two cars of the file
    // must never become one (the second one's settings would overwrite it).
    const fits = (c: Profile) => {
      const oldVin = normalizeVin(c.vin);
      return !claimed.has(c.id) && (!vin || !oldVin || vin === oldVin);
    };
    // The id given when the file's id names another car here: always the
    // same for the same file, so restoring it again finds that car.
    let copyId = `copy-${scope}-${index + 1}`;
    while (sourceIds.has(copyId) || profiles.some((c) => c.id === copyId && !fits(c))) copyId += "-x";
    const byId = profiles.find((c) => c.id === incomingId);
    // One VIN, one car: a VIN already here (or already taken from this file)
    // is always that car, never a second profile with the same VIN.
    const sameVin = vin ? profiles.find((c) => normalizeVin(c.vin) === vin) : undefined;
    if (sameVin && claimed.has(sameVin.id)) {
      idMap.set(p.id, sameVin.id);
      continue;
    }
    const same = sameVin ||
      (byId && fits(byId) ? byId : undefined) ||
      (byId ? profiles.find((c) => c.id === copyId && fits(c)) : undefined);
    const id = same?.id ?? (byId ? copyId : incomingId);
    claimed.add(id);
    idMap.set(p.id, id);
    if (same) {
      // The file's settings win, but a VIN here is never erased (a copy
      // without chassis numbers would otherwise detach this car's history).
      if (replacing || (!same.vin && vin)) {
        const settings = replacing ? p : same;
        profiles[profiles.indexOf(same)] = {
          ...settings, id, vin: vin ?? same.vin,
          fingerprint: backup.anonymous ? same.fingerprint : settings.fingerprint,
        };
      }
    } else {
      profiles.push({ ...p, id, vin, fingerprint: backup.anonymous ? undefined : p.fingerprint });
      added++;
    }
  }
  const car = (id: string) => idMap.get(id) ?? id;
  const haveLink = new Set(current.prefs.linkProfiles.map((x) => x.id));
  const haveRecipe = new Set(current.prefs.linkLibrary.map((x) => x.id));
  // Per-car entries of a car the file does not have stay out: their id could name another car here.
  let orphans = 0;
  const importedLinks = backup.anonymous ? [] : validProfiles(rawPrefs.linkProfiles);
  const links = importedLinks.flatMap((link) => {
    const owner = idMap.get(link.carProfile);
    if (owner) return [{ ...link, carProfile: owner }];
    orphans++;
    return [];
  });
  const choices = (backup.anonymous ? [] : validLinkChoices(rawPrefs.linkChoices, importedLinks, rawPrefs.linkChoice)).flatMap((entry) => {
    const owner = idMap.get(entry.carProfile);
    if (owner) return [{ ...entry, carProfile: owner }];
    orphans++;
    return [];
  });
  const rawProtocols = isRecord(rawPrefs.protocolMemory) ? rawPrefs.protocolMemory : {};
  const protocolCars = Object.keys(rawProtocols).map((key) => key.split("\n", 1)[0]);
  const protocols = backup.anonymous ? {} : validProtocolMemory(rawProtocols, protocolCars);
  const mappedProtocols = Object.fromEntries(Object.entries(protocols).flatMap(([key, protocol]) => {
    const [carId, place] = key.split("\n");
    const owner = idMap.get(carId);
    if (owner) return [[`${owner}\n${place}`, protocol]];
    orphans++;
    return [];
  }));
  const retainedLinks = current.prefs.linkProfiles.filter((link) => !claimed.has(link.carProfile));
  const retainedChoices = current.prefs.linkChoices.filter((entry) => backup.anonymous || !claimed.has(entry.carProfile));
  const replacedLinks = [...retainedLinks, ...links.filter((link) => !retainedLinks.some((keep) => keep.id === link.id))];
  const mergedLinks = [...current.prefs.linkProfiles, ...links.filter((link) => !haveLink.has(link.id))];
  const mergedChoices = choices.filter((entry) => !current.prefs.linkProfiles.some((link) => link.carProfile === entry.carProfile && link.adapter === entry.adapter));
  const retainedProtocols = Object.fromEntries(Object.entries(current.prefs.protocolMemory).filter(([key]) => !claimed.has(key.split("\n", 1)[0])));
  const prefs: Prefs = replacing ? {
    ...incoming,
    profiles,
    savedPanels: includesPanels ? incoming.savedPanels : current.prefs.savedPanels,
    activeProfile: idMap.get(incoming.activeProfile) ?? current.prefs.activeProfile,
    linkProfiles: replacedLinks,
    linkChoices: validLinkChoices([...retainedChoices, ...choices], replacedLinks),
    linkLibrary: backup.anonymous ? current.prefs.linkLibrary : incoming.linkLibrary,
    protocolMemory: validProtocolMemory({ ...retainedProtocols, ...mappedProtocols }, profiles.map((p) => p.id)),
  } : {
    ...current.prefs,
    profiles,
    savedPanels: includesPanels ? validSavedPanels([...current.prefs.savedPanels, ...incoming.savedPanels]) : current.prefs.savedPanels,
    linkProfiles: mergedLinks,
    linkChoices: validLinkChoices([...current.prefs.linkChoices, ...mergedChoices], mergedLinks),
    linkLibrary: backup.anonymous ? current.prefs.linkLibrary : [...current.prefs.linkLibrary, ...incoming.linkLibrary.filter((x) => !haveRecipe.has(x.id))],
  };
  const storage: Record<string, string> = {};
  for (const [key, value] of Object.entries(backup.storage)) {
    const prefix = carPrefix(key);
    if (!prefix && !replacing) continue;
    if (prefix && !idMap.has(key.slice(prefix.length))) {
      orphans++;
      continue;
    }
    const target = prefix ? prefix + car(key.slice(prefix.length)) : key;
    if (replacing || !current.storageKeys.has(target)) storage[target] = value;
  }
  const journeys: BackupJourney[] = [];
  const journeyRepairs: RestorePlan["journeyRepairs"] = [];
  for (const [index, { meta, log }] of backup.journeys.entries()) {
    const owner = idMap.get(meta.profileId);
    const id = backup.anonymous ? `anonymous-${scope}-trip-${index + 1}` : meta.id;
    const existingOwner = current.journeyOwners.get(id);
    if (!owner || (existingOwner !== undefined && existingOwner !== owner)) {
      orphans++;
    } else if (existingOwner === undefined) {
      journeys.push({ meta: { ...meta, id, profileId: owner }, log });
    } else if (log) {
      journeyRepairs.push({ id, profileId: owner, log });
    }
  }
  const results = planHistory(current.history ?? emptyHistory(), backup, (id) => idMap.get(id));
  const analyses = backup.anonymous ? [] : (backup.analyses ?? []).flatMap((item) => {
    const profileId = idMap.get(item.profileId);
    if (!profileId || profileId === STANDARD_PROFILE) {
      orphans++;
      return [];
    }
    return [{ ...item, profileId }];
  });
  return { prefs, storage, journeys, journeyRepairs, history: results.history, analyses, cars: replacing ? sourceCars.length : added, orphans: orphans + results.orphans };
}
