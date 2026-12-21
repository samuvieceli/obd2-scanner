// Trip history: the summaries of past drives, kept between sessions so real
// averages can be compared, mostly gasoline against ethanol on flex cars.
//
// Pure logic plus browser storage, no DOM. Each car (profile) keeps its own
// drives; the newest MAX_DRIVES of all cars together are stored.
import { fuelCoverage, type FuelCoverage } from "./fuel-coverage";
import { tripCost, type Prices } from "./cost";
import { FUELS, isFuelRegion, type FuelRegion, type FuelType } from "./fuels";
import { isFiniteNumber, isRecord, readList, updateList, writeJson } from "./storage";
import type { DriveSummary } from "./summary";

export const MAX_DRIVES = 100;
export const DRIVES_KEY = "driveHistory";
const KEY = DRIVES_KEY;

export interface StoredDrive extends DriveSummary {
  profileId: string;
  /** Fuel chosen in the car's settings when the drive ended. */
  fuel: FuelType;
  /** Ethanol share the car reported (flex "auto"), if any. */
  ethanolPercent?: number;
  /** Fuel cost with the pump prices of that day (missing in older drives). */
  cost?: number;
  fuelRegion?: FuelRegion;
}

/** The vehicle profile a drive started with: it keeps the drive even if the profile changes on the way. */
export interface DriveOrigin {
  profileId: string;
  fuel: FuelType;
  ethanolPercent?: number;
}

/**
 * The stored form of a finished drive, with the profile and fuel it started
 * with. The ethanol share still being read is used only when the profile is
 * still the same one (another car's sensor says nothing about this drive).
 */
export function storedDrive(
  s: DriveSummary,
  from: DriveOrigin,
  latestEthanol: number | undefined,
  currentProfileId: string,
  prices: Prices,
  region: FuelRegion,
): StoredDrive {
  const ethanolPercent = from.ethanolPercent ?? (from.profileId === currentProfileId ? latestEthanol : undefined);
  // Almost no fuel reading: no cost for a total that says nothing about the drive.
  const cost = driveHasFuel(s) && driveCoverage(s) !== "none" ? tripCost(s.fuelL, from.fuel, ethanolPercent, prices, region).cost : undefined;
  return { ...s, profileId: from.profileId, fuel: from.fuel, ethanolPercent, fuelRegion: region, cost };
}

export type FuelGroup = "gasoline" | "ethanol" | "mixed" | "other";

/** Which column of the comparison a drive belongs to. */
export function fuelGroup(d: Pick<StoredDrive, "fuel" | "ethanolPercent">): FuelGroup {
  if (d.fuel === "auto") {
    // Brazilian gasoline already has ~30% ethanol: up to 40% counts as
    // gasoline; from 70% on it is ethanol (or E85 outside Brazil).
    if (d.ethanolPercent === undefined) return "other";
    return d.ethanolPercent <= 40 ? "gasoline" : d.ethanolPercent >= 70 ? "ethanol" : "mixed";
  }
  if (!Object.hasOwn(FUELS, d.fuel)) return "other";
  const def = (FUELS as Partial<Record<string, (typeof FUELS)[keyof typeof FUELS]>>)[d.fuel];
  if (!def) return "other";
  if (def.slot === "ethanol") return "ethanol";
  return ["regular", "midgrade", "premium", "e15", "pure"].includes(def.slot) ? "gasoline" : "other";
}

export interface GroupStats {
  group: FuelGroup;
  drives: number;
  distanceKm: number;
  fuelL: number;
  fuelKm: number;
  fuelDrives: number;
  /** Distance divided by fuel over all drives (long drives weigh more). */
  kmPerL?: number;
  /** Share of running time spent idling. */
  idleShare?: number;
  maxCoolant?: number;
}

function economyTotals(d: DriveSummary): { distance: number; liters: number } {
  const liters = d.economyFuelL ?? d.fuelL;
  return { distance: d.fuelKm ?? (liters > 0 ? d.distanceKm : 0), liters };
}

const economy = (distance: number, liters: number) => distance >= 1 && liters >= 0.05 ? distance / liters : undefined;

export function driveEconomy(d: DriveSummary): number | undefined {
  const { distance, liters } = economyTotals(d);
  return economy(distance, liters);
}

/** How much of the drive had a fuel reading (older drives did not keep it: "unknown"). */
export const driveCoverage = (d: Pick<DriveSummary, "fuelTimeS" | "runningS">): FuelCoverage => fuelCoverage(d.fuelTimeS, d.runningS);

export const driveHasFuel = (d: DriveSummary) => (d.fuelTimeS ?? 0) > 0 || d.fuelL > 0;

/** Totals per fuel group, in a fixed order, only groups with drives. */
export function compareByFuel(drives: StoredDrive[]): GroupStats[] {
  const order: FuelGroup[] = ["gasoline", "ethanol", "mixed", "other"];
  return order
    .map((group) => {
      const list = drives.filter((d) => fuelGroup(d) === group);
      const distanceKm = list.reduce((a, d) => a + d.distanceKm, 0);
      const fuelL = list.reduce((a, d) => a + d.fuelL, 0);
      const covered = list.map(economyTotals);
      const fuelKm = covered.reduce((km, d) => km + d.distance, 0);
      const economyFuelL = covered.reduce((l, d) => l + d.liters, 0);
      const running = list.reduce((a, d) => a + d.runningS, 0);
      const idle = list.reduce((a, d) => a + (d.idleS ?? 0), 0);
      const coolants = list.map((d) => d.maxCoolant).filter((v): v is number => v !== undefined);
      return {
        group,
        drives: list.length,
        distanceKm,
        fuelL,
        fuelKm,
        fuelDrives: covered.filter((d) => d.distance > 0 && d.liters > 0).length,
        // Too little fuel or distance gives a meaningless average.
        kmPerL: economy(fuelKm, economyFuelL),
        idleShare: running > 0 ? idle / running : undefined,
        maxCoolant: coolants.length ? Math.max(...coolants) : undefined,
      };
    })
    .filter((g) => g.drives > 0);
}

/** Entries every screen relies on; a damaged one is left out. */
function isDrive(v: unknown): v is StoredDrive {
  return (
    isRecord(v) &&
    typeof v.profileId === "string" &&
    isFiniteNumber(v.endedAt) &&
    [v.runningS, v.distanceKm, v.fuelL].every(n => isFiniteNumber(n) && n >= 0) &&
    [v.idleS, v.fuelKm, v.economyFuelL, v.fuelTimeS, v.maxCoolant].every(n => n === undefined || isFiniteNumber(n)) &&
    Array.isArray(v.alerts)
  );
}

export function loadDrives(store?: Pick<Storage, "getItem">): StoredDrive[] {
  return readList(KEY, isDrive, store);
}

/** Saves the list, keeping the newest MAX_DRIVES. False when storage is full or blocked (kept for this session only). */
export function saveDrives(list: StoredDrive[], store?: Pick<Storage, "setItem">): boolean {
  return writeJson(KEY, list.slice(-MAX_DRIVES), store);
}

/** Adds a drive. False when the saved list could not be read or saved: it is then left as it was. */
export function addDrive(d: StoredDrive): boolean {
  return updateList(KEY, (list) => [...list, d].slice(-MAX_DRIVES));
}

/** Removes the stored entries `drop` picks; the rest stay exactly as saved. */
function dropDrives(drop: (d: Record<string, unknown>) => boolean): boolean {
  return updateList(KEY, (list) => {
    const kept = list.filter((v) => !(isRecord(v) && drop(v)));
    return kept.length === list.length ? list : kept;
  });
}

/** Drives of one car, oldest first. */
export function drivesOf(profileId: string): StoredDrive[] {
  return loadDrives().filter((d) => d.profileId === profileId);
}

/** Forgets one drive of a car (identified by when it ended). */
export function removeDrive(profileId: string, endedAt: number): boolean {
  return dropDrives((d) => d.profileId === profileId && d.endedAt === endedAt);
}

export interface MonthTotals {
  /** "2026-11" */
  month: string;
  drives: number;
  distanceKm: number;
  fuelL: number;
  fuelKm: number;
  economyFuelL: number;
  hasFuel: boolean;
  /** Drives whose fuel flow was read only in part: the litres (and cost) are a lower bound. */
  partialFuel: number;
  /** Never add prices in different currencies. */
  costs: Map<FuelRegion, number>;
  /** Drives without a cost (older ones, or no price set). */
  noCost: number;
  kmPerL?: number;
}

/** Old records only identify the currency when the fuel is region-specific. */
export function driveRegion(d: StoredDrive): FuelRegion | undefined {
  if (isFuelRegion(d.fuelRegion)) return d.fuelRegion;
  return d.fuel !== "auto" ? FUELS[d.fuel]?.region : undefined;
}

/** Totals per calendar month (local time), newest month first. */
export function monthlyTotals(drives: StoredDrive[]): MonthTotals[] {
  const by = new Map<string, MonthTotals>();
  for (const d of drives) {
    const at = new Date(d.endedAt);
    const month = `${at.getFullYear()}-${String(at.getMonth() + 1).padStart(2, "0")}`;
    let m = by.get(month);
    if (!m) by.set(month, (m = { month, drives: 0, distanceKm: 0, fuelL: 0, fuelKm: 0, economyFuelL: 0, hasFuel: false, partialFuel: 0, noCost: 0, costs: new Map() }));
    m.drives++;
    m.distanceKm += d.distanceKm;
    // Almost-unread fuel is hidden on the drive itself; keep it out of the month's litres too.
    const hidden = driveHasFuel(d) && driveCoverage(d) === "none";
    if (!hidden) m.fuelL += d.fuelL;
    const covered = economyTotals(d);
    m.fuelKm += covered.distance;
    m.economyFuelL += covered.liters;
    m.hasFuel ||= driveHasFuel(d) && !hidden;
    if (driveHasFuel(d) && ["partial", "none"].includes(driveCoverage(d))) m.partialFuel++;
    const region = driveRegion(d);
    if (region && isFiniteNumber(d.cost)) m.costs.set(region, (m.costs.get(region) ?? 0) + d.cost);
    else m.noCost++;
  }
  const out = [...by.values()].sort((a, b) => b.month.localeCompare(a.month));
  for (const m of out) m.kmPerL = economy(m.fuelKm, m.economyFuelL);
  return out;
}

/** Usual economy of this car with a fuel group, from the history (≥ 3 drives, ≥ 20 km). */
export function usualKmPerL(drives: StoredDrive[], group: FuelGroup): number | undefined {
  const g = compareByFuel(drives).find((s) => s.group === group);
  return g && g.fuelDrives >= 3 && g.fuelKm >= 20 ? g.kmPerL : undefined;
}

/** Forgets one car's drives; the other cars keep theirs. */
/** Forgets one car's drives; the other cars keep theirs. False when the list could not be read or saved. */
export function clearDrives(profileId: string): boolean {
  return dropDrives((d) => d.profileId === profileId);
}
