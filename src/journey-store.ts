// Saved trips of the "Viagem" screen, kept in the app window's IndexedDB
// (inside the app data folder, or the portable folder). A long trip has
// thousands of rows, too much for localStorage, so the list (small) and the
// rows (big) live in two stores and the rows are loaded only when a trip is
// opened. Every call fails soft: without storage the trip lives in memory.
import type { FuelRegion, FuelType } from "./fuels";
import type { FuelMethod, FuelSnapshot } from "./fuel-calculation";
import type { Cut, JourneyLog } from "./journey";

export interface JourneyMeta {
  id: string;
  profileId: string;
  /** Name chosen by the user ("Ida para a praia"); empty = date only. */
  name: string;
  note: string;
  /** ms since 1970. */
  startedAt: number;
  /** Wall-clock corrections, independent of elapsed time and sampling. */
  clockChanges?: { atS: number; offsetMs: number }[];
  endedAt?: number;
  /** Optimistic concurrency token, advanced only on commit. */
  revision?: number;
  /** A finished live trip outside retention, kept until explicit removal. */
  recovery?: boolean;
  selectedFuel?: FuelType;
  fuelOrigin?: "vehicle" | "profile" | "recording";
  /** Effective fuel used by the calculation. */
  fuel: FuelType;
  fuelRegion?: FuelRegion;
  fuelSnapshot?: FuelSnapshot;
  /** Average ethanol % the car reported (flex), if any. */
  ethanolPercent?: number;
  source: "live" | "recording";
  /** How the fuel was calculated, and whether the pump calibration was done. */
  method: FuelMethod | null;
  methods?: FuelMethod[];
  calibrated: boolean;
  /** Parts left out of the analysis by the user (seconds since the start). */
  cuts?: Cut[];
  /** Still being recorded. */
  active?: boolean;
  /** Vehicle identity of the live connection when the trip started, while still active. */
  vehicleVin?: string | null;
  /** Totals for the list, filled when the trip ends. */
  distanceKm: number;
  fuelKm?: number;
  economyFuelL?: number;
  fuelL?: number;
  /** Seconds with a fuel reading / seconds when one was due (older trips lack them). */
  fuelReadS?: number;
  fuelDueS?: number;
  runningS: number;
}

const DB = "obd2";
const VERSION = 2;
const META = "journeys";
const LOGS = "journeyLogs";
const BATCHES = "journeyBatches";
export const JOURNEY_RETENTION_MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000;
export const JOURNEY_RETENTION_MAX_COUNT = 30;

type LogHeader = { id: string; log: JourneyLog } | { id: string; keys: string[] };
type Batch = { id: string; from: number; rows: JourneyLog["rows"]; fuelSources?: JourneyLog["fuelSources"]; breaks: number[] };
const batchesOf = (id: string) => IDBKeyRange.bound([id, 0], [id, Number.MAX_SAFE_INTEGER]);

export function expiredJourneyIds(entries: JourneyMeta[], nowMs = Date.now()): string[] {
  const cutoff = nowMs - JOURNEY_RETENTION_MAX_AGE_MS;
  const inactive = entries
    .filter((m) => !m.active && !m.recovery)
    .sort((a, b) => (b.endedAt ?? b.startedAt) - (a.endedAt ?? a.startedAt));
  return inactive
    .filter((m, idx) => idx >= JOURNEY_RETENTION_MAX_COUNT || (m.endedAt ?? m.startedAt) < cutoff)
    .map((m) => m.id);
}

function removeInTx(tx: IDBTransaction, id: string) {
  tx.objectStore(META).delete(id);
  tx.objectStore(LOGS).delete(id);
  tx.objectStore(BATCHES).delete(batchesOf(id));
}

function sameVersion(current: JourneyMeta | undefined, expected: JourneyMeta): boolean {
  return current?.profileId === expected.profileId && (current.revision ?? 0) === (expected.revision ?? 0);
}

export type JourneyWrite = "saved" | "expired" | "failed" | "conflict";

let dbPromise: Promise<IDBDatabase> | null = null;

function db(): Promise<IDBDatabase> {
  if (!dbPromise) {
    dbPromise = new Promise((resolve, reject) => {
      if (typeof indexedDB === "undefined") return reject(new Error("no IndexedDB"));
      const req = indexedDB.open(DB, VERSION);
      req.onupgradeneeded = () => {
        const d = req.result;
        if (!d.objectStoreNames.contains(META)) d.createObjectStore(META, { keyPath: "id" });
        if (!d.objectStoreNames.contains(LOGS)) d.createObjectStore(LOGS, { keyPath: "id" });
        if (!d.objectStoreNames.contains(BATCHES)) d.createObjectStore(BATCHES, { keyPath: ["id", "from"] });
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
    dbPromise.catch(() => (dbPromise = null));
  }
  return dbPromise;
}

function run<T>(stores: string[], mode: IDBTransactionMode, work: (tx: IDBTransaction) => (() => T) | void): Promise<T | undefined> {
  return db().then(
    (d) =>
      new Promise<T | undefined>((resolve, reject) => {
        const tx = d.transaction(stores, mode);
        let result: (() => T) | void;
        try {
          result = work(tx);
        } catch (error) {
          // A synchronous failure (e.g. cloning the log) does not cancel
          // previous requests. Roll them back before reporting failure.
          tx.abort();
          reject(error);
          return;
        }
        tx.oncomplete = () => {
          try { resolve(result?.()); } catch (error) { reject(error); }
        };
        tx.onerror = () => reject(tx.error);
        tx.onabort = () => reject(tx.error);
      }),
  );
}

/** All saved trips (every car), newest first. */
export async function listJourneys({ strict = false } = {}): Promise<JourneyMeta[]> {
  try {
    const all = (await run<JourneyMeta[]>([META], "readonly", (tx) => {
      const request = tx.objectStore(META).getAll();
      return () => request.result;
    })) ?? [];
    return all.sort((a, b) => b.startedAt - a.startedAt);
  } catch (error) {
    if (strict) throw error;
    return [];
  }
}

export async function loadLog(id: string, { strict = false, expected }: { strict?: boolean; expected?: JourneyMeta } = {}): Promise<JourneyLog | null> {
  try {
    return (await run<JourneyLog | null>([META, LOGS, BATCHES], "readonly", (tx) => {
      const owner = expected && tx.objectStore(META).get(id);
      const request = tx.objectStore(LOGS).get(id);
      const batches = tx.objectStore(BATCHES).getAll(batchesOf(id));
      return () => {
        if (expected && !sameVersion(owner?.result, expected)) return null;
        const rec = request.result as LogHeader | undefined;
        if (!rec) return null;
        if ("log" in rec) return rec.log;
        const log: JourneyLog = { keys: rec.keys, rows: [], breaks: [] };
        for (const batch of batches.result as Batch[]) {
          if (batch.from !== log.rows.length) return null;
          if (batch.fuelSources) {
            const sources = log.fuelSources ??= [];
            batch.fuelSources.forEach((method,i) => { sources[batch.from+i] = method; });
          }
          for (const row of batch.rows) log.rows.push(row);
          for (const index of batch.breaks) log.breaks!.push(index);
        }
        return log;
      };
    })) ?? null;
  } catch (error) {
    if (strict) throw error;
    return null;
  }
}

/** Adds missing samples only to a trip that still belongs to the same car. */
export async function restoreMissingLog(id: string, profileId: string, log: JourneyLog): Promise<boolean> {
  try {
    return (await run([META, LOGS], "readwrite", (tx) => {
      const meta = tx.objectStore(META).get(id);
      const logs = tx.objectStore(LOGS);
      const existing = logs.get(id);
      let sameTrip = false;
      existing.onsuccess = () => {
        const saved = meta.result as JourneyMeta | undefined;
        sameTrip = saved?.profileId === profileId && !saved.active;
        if (sameTrip && !existing.result) logs.add({ id, log });
      };
      return () => sameTrip;
    })) ?? false;
  } catch {
    return false;
  }
}

/** A metadata edit can never insert or replace a different trip. */
export async function saveJourney(meta: JourneyMeta, log?: JourneyLog, allowed?: () => boolean): Promise<boolean> {
  return await storeJourney(meta, log, { insertOnly: !!log, allowed }) === "saved";
}

export function storeJourney(meta: JourneyMeta, log?: JourneyLog, { insertOnly = false, allowed }: { insertOnly?: boolean; allowed?: () => boolean } = {}) {
  return writeJourney(meta, log, { insertOnly, allowed });
}

export function saveJourneyBatch(meta: JourneyMeta, log: JourneyLog, from: number, until: number): Promise<JourneyWrite> {
  const batch = { id: meta.id, from, rows: log.rows.slice(from, until), fuelSources: log.fuelSources?.slice(from, until), breaks: log.breaks?.filter(i => i >= from && i < until) ?? [] };
  return writeJourney(meta, log, { batch });
}

/** Reads, validates and updates all three stores under one exclusive transaction. */
async function writeJourney(meta: JourneyMeta, log: JourneyLog | undefined,
  { batch, insertOnly, allowed }: { batch?: Batch; insertOnly?: boolean; allowed?: () => boolean }): Promise<JourneyWrite> {
  const { id } = meta;
  const next = { ...meta, revision: (meta.revision ?? 0) + 1 };
  try {
    const result = await run<JourneyWrite>([META, LOGS, BATCHES], "readwrite", tx => {
      const entries = tx.objectStore(META);
      const logs = tx.objectStore(LOGS);
      const parts = tx.objectStore(BATCHES);
      const inventory = entries.getAll();
      const previous = logs.get(id);
      let outcome: JourneyWrite = "conflict";
      previous.onsuccess = () => {
        const all = inventory.result as JourneyMeta[];
        const saved = all.find(m => m.id === id);
        const header = previous.result as LogHeader | undefined;
        if (allowed && !allowed()) return;
        if (saved) {
          if (insertOnly || !sameVersion(saved, meta) || !header || !!saved.active !== !!batch) return;
        } else if (!log || header || meta.revision || (batch && batch.from !== 0)) return;
        if (meta.active && (!batch || (!saved && all.some(m => m.active)))) return;

        outcome = "saved";
        if (!meta.active) {
          const dropped = expiredJourneyIds([...all.filter(m => m.id !== id), next]);
          if (dropped.includes(id)) {
            outcome = "expired";
            // Imports still have their source. A live trip has no other copy.
            if (!batch) return;
            next.recovery = true;
          }
          for (const old of dropped) if (old !== id) removeInTx(tx, old);
        }
        try {
          entries.put(next);
          if (log && batch) {
            if (batch.from === 0) parts.delete(batchesOf(id));
            else if (header && "log" in header) {
              parts.put({ id, from: 0, rows: header.log.rows, fuelSources: header.log.fuelSources, breaks: header.log.breaks ?? [] });
            }
            if (batch.rows.length) parts.add(batch);
            logs.put({ id, keys: log.keys });
          } else if (log) {
            logs.add({ id, log });
          }
        } catch {
          tx.abort();
        }
      };
      return () => outcome;
    });
    if (result === "saved" || (result === "expired" && next.recovery)) meta.revision = next.revision;
    return result ?? "failed";
  } catch {
    return "failed";
  }
}

export async function deleteJourney(id: string, profileId?: string, expected?: JourneyMeta, allowed?: () => boolean): Promise<boolean> {
  try {
    await run([META, LOGS, BATCHES], "readwrite", (tx) => {
      const entries = tx.objectStore(META);
      const remove = () => removeInTx(tx, id);
      if (profileId === undefined) return remove();
      const owner = entries.get(id);
      owner.onsuccess = () => {
        if ((allowed && !allowed()) || (expected && !sameVersion(owner.result, expected)) || (owner.result && owner.result.profileId !== profileId)) tx.abort();
        else remove();
      };
    });
    return true;
  } catch {
    return false;
  }
}
