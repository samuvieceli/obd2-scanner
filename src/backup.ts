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
import { FIRST_PROFILE, STANDARD_PROFILE, parsePrefs, validSavedPanels, type Prefs, type Profile } from "./prefs";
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
  /** The main preferences, as the program keeps them. */
  prefs: unknown;
  /** Other small entries of the window storage, as saved there (text). */
  storage: Record<string, string>;
  journeys: BackupJourney[];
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
      profiles: input.prefs.profiles.map((p, i): Profile => ({ ...p, vin: null, name: input.carName(i + 1) })),
      savedPanels: [],
      linkProfiles: [], linkLibrary: [], linkChoice: "auto",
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
    prefs,
    storage: input.storage,
    journeys: anonymous ? input.journeys.map(({ meta, log }) => ({ meta: { ...meta, name: "", note: "" }, log })) : input.journeys,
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
  return {
    backup: { format: BACKUP_FORMAT, version: BACKUP_VERSION, createdAt: v.createdAt, appVersion: v.appVersion, anonymous: v.anonymous === true, prefs: v.prefs, storage, journeys, ...history },
    skipped,
    skippedResults,
  };
}

export interface RestoreCurrent {
  prefs: Prefs;
  /** Ids of the trips already saved. */
  journeyIds: ReadonlySet<string>;
  /** Profiles needed to keep existing trips and results visible and associated with the right car. */
  journeyProfileIds: ReadonlySet<string>;
  /** Names of the storage entries already there. */
  storageKeys: ReadonlySet<string>;
  /** Results and drive history already saved (missing: none). */
  history?: BackupHistory;
}

export interface RestorePlan {
  prefs: Prefs;
  storage: Record<string, string>;
  journeys: BackupJourney[];
  /** Results and drive history to save: what is here plus what was missing. */
  history: BackupHistory;
  /** Cars of the file added as new (merge) or all cars (replace). */
  cars: number;
  /** Trips of the file left out because their car is not in the file. */
  orphans: number;
}

/**
 * What to write for `mode`. Merge keeps everything that is here and adds the
 * cars, trips and connection profiles of the file that are missing. A
 * matching VIN takes precedence over a local ID. Replace takes settings
 * from the file and retains profiles needed by existing trips. Neither
 * mode overwrites trips.
 */
export function planRestore(backup: BackupFile, mode: RestoreMode, current: RestoreCurrent): RestorePlan {
  const incoming = parsePrefs(backup.prefs);
  const replacing = mode === "replace";
  const includesPanels = !backup.anonymous && isRecord(backup.prefs) && Array.isArray(backup.prefs.savedPanels);
  const idMap = new Map<string, string>();
  // Cars here are never dropped, not even by "replace": their recordings,
  // meters and results would be left without a car.
  const profiles = [...current.prefs.profiles];
  const taken = new Set([...current.prefs.profiles, ...incoming.profiles].map((p) => p.id));
  const claimed = new Set<string>();
  let added = 0;
  for (const p of incoming.profiles) {
    const vin = normalizeVin(p.vin);
    // These IDs are shared by different installations. Scope them to the
    // anonymous backup so importing the same file again reuses its profile.
    const incomingId = backup.anonymous && !vin && (p.id === FIRST_PROFILE || p.id === STANDARD_PROFILE)
      ? `anonymous:${backup.createdAt}:${p.id}`
      : p.id;
    // A car here takes at most one car of the file: two cars of the file
    // must never become one (the second one's settings would overwrite it).
    const fits = (c: Profile) => {
      const oldVin = normalizeVin(c.vin);
      return !claimed.has(c.id) && (!vin || !oldVin || vin === oldVin);
    };
    // The id given when the file's id names another car here: always the
    // same for the same file, so restoring it again finds that car.
    const copyId = `copy:${backup.createdAt}:${incomingId}`;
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
    let id = same?.id ?? incomingId;
    if (!same && byId) {
      id = copyId;
      while (taken.has(id)) id = crypto.randomUUID();
      taken.add(id);
    }
    claimed.add(id);
    idMap.set(p.id, id);
    if (same) {
      // The file's settings win, but a VIN here is never erased (a copy
      // without chassis numbers would otherwise detach this car's history).
      if (replacing) profiles[profiles.indexOf(same)] = { ...p, id, vin: vin ?? same.vin };
    } else {
      profiles.push({ ...p, id });
      added++;
    }
  }
  const car = (id: string) => idMap.get(id) ?? id;
  const haveLink = new Set(current.prefs.linkProfiles.map((x) => x.id));
  const haveRecipe = new Set(current.prefs.linkLibrary.map((x) => x.id));
  // Per-car entries of a car the file does not have stay out: their id could name another car here.
  const links = incoming.linkProfiles.filter((x) => idMap.has(x.carProfile)).map((x) => ({ ...x, carProfile: car(x.carProfile) }));
  const prefs: Prefs = replacing ? {
    ...incoming,
    profiles,
    savedPanels: includesPanels ? incoming.savedPanels : current.prefs.savedPanels,
    activeProfile: car(incoming.activeProfile),
    linkProfiles: links,
    protocolMemory: Object.fromEntries(Object.entries(incoming.protocolMemory).flatMap(([key, protocol]) => {
      const [carId, place] = key.split("\n");
      return idMap.has(carId) ? [[`${car(carId)}\n${place}`, protocol]] : [];
    })),
  } : {
    ...current.prefs,
    profiles,
    savedPanels: includesPanels ? validSavedPanels([...current.prefs.savedPanels, ...incoming.savedPanels]) : current.prefs.savedPanels,
    linkProfiles: [...current.prefs.linkProfiles, ...links.filter((x) => !haveLink.has(x.id))],
    linkLibrary: [...current.prefs.linkLibrary, ...incoming.linkLibrary.filter((x) => !haveRecipe.has(x.id))],
  };
  const storage: Record<string, string> = {};
  for (const [key, value] of Object.entries(backup.storage)) {
    const prefix = carPrefix(key);
    if (!prefix && !replacing) continue;
    if (prefix && !idMap.has(key.slice(prefix.length))) continue;
    const target = prefix ? prefix + car(key.slice(prefix.length)) : key;
    if (replacing || !current.storageKeys.has(target)) storage[target] = value;
  }
  const fresh = backup.journeys.filter((j) => !current.journeyIds.has(j.meta.id));
  // A trip of a car missing from the file stays out: giving it to another
  // car (the active one, or one here that only shares its id) would mix them.
  const journeys = fresh
    .filter((j) => idMap.has(j.meta.profileId))
    .map((j) => ({ ...j, meta: { ...j.meta, profileId: idMap.get(j.meta.profileId)! } }));
  const { history } = planHistory(current.history ?? emptyHistory(), backup, (id) => idMap.get(id));
  return { prefs, storage, journeys, history, cars: replacing ? incoming.profiles.length : added, orphans: fresh.length - journeys.length };
}
