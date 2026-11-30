// Trip A and Trip B: two independent trip meters per car, like the ones on
// the instrument cluster. Each one can be started, paused and reset on its
// own and keeps its totals between sessions (saved per vehicle profile).
//
// Pure logic plus storage, no DOM. The live trip computer (trip.ts) feeds
// every reading to `advance`; only running meters add time, distance and
// fuel. Replayed recordings never touch them: a replay has its own
// temporary trip (see trip.ts).

import { fuelInterval } from "./fuel-calculation";

export type TripId = "a" | "b";
export const TRIP_IDS: TripId[] = ["a", "b"];

export interface TripMeter {
  running: boolean;
  /** Seconds with live data while running. */
  timeS: number;
  distanceKm: number;
  fuelL: number;
  /** Totals from intervals that had both distance and fuel readings. */
  fuelKm: number;
  economyFuelL: number;
  fuelTimeS: number;
  /** When it was last reset (ms since 1970). */
  since: number;
}

export type TripMeters = Record<TripId, TripMeter>;

export function newMeter(now = Date.now()): TripMeter {
  return { running: true, timeS: 0, distanceKm: 0, fuelL: 0, fuelKm: 0, economyFuelL: 0, fuelTimeS: 0, since: now };
}

/** Longest step counted (s): a longer gap means data was missing. */
export const MAX_STEP_S = 10;

/**
 * Adds one step of `dt` seconds at `speed` km/h and `lph` L/h (each may be
 * unknown) to every running meter.
 */
export function advance(meters: TripMeters, dt: number, speed?: number, lph?: number) {
  if (!(dt > 0 && dt <= MAX_STEP_S)) return;
  const step = fuelInterval(dt, speed, lph);
  for (const id of TRIP_IDS) {
    const m = meters[id];
    if (!m.running) continue;
    advanceTotals(m, dt, step);
  }
}

type MeterTotals = Pick<TripMeter, "timeS" | "distanceKm" | "fuelL" | "fuelKm" | "economyFuelL" | "fuelTimeS">;

export function advanceTotals(m: MeterTotals, dt: number, step: ReturnType<typeof fuelInterval>) {
  m.timeS += dt;
  m.distanceKm += step.distanceKm;
  m.fuelKm += step.fuelKm;
  m.economyFuelL += step.economyFuelL;
  if (step.fuelL !== undefined) {
    m.fuelL += step.fuelL;
    m.fuelTimeS += dt;
  }
}

export function resetMeter(meters: TripMeters, id: TripId, now = Date.now()) {
  meters[id] = { ...newMeter(now), running: meters[id].running };
}

/** Average consumption in km/L, once there is enough to be meaningful. */
export function average(m: Pick<TripMeter, "fuelKm" | "economyFuelL">): number | undefined {
  return m.economyFuelL > 0.001 && m.fuelKm > 0.1 ? m.fuelKm / m.economyFuelL : undefined;
}

/** Minimum counted time (s) before the average speed is shown. */
export const MIN_SPEED_TIME_S = 30;

/**
 * Average speed in km/h: distance divided by the counted time (time with the
 * engine running and data coming, so stops in traffic lower it, as on the
 * car's own trip computer).
 */
export function averageSpeed(m: Pick<TripMeter, "timeS" | "distanceKm">): number | undefined {
  return m.timeS >= MIN_SPEED_TIME_S ? m.distanceKm / (m.timeS / 3600) : undefined;
}

const key = (profileId: string) => `trips:${profileId}`;

function valid(m: unknown): m is TripMeter {
  const x = m as TripMeter;
  return !!x && typeof x.running === "boolean" && [x.timeS, x.distanceKm, x.fuelL, x.since].every((n) => typeof n === "number" && Number.isFinite(n) && n >= 0);
}

export function loadMeters(profileId: string, store: Pick<Storage, "getItem"> = localStorage): TripMeters {
  try {
    const raw = JSON.parse(store.getItem(key(profileId)) ?? "null") as Partial<TripMeters> | null;
    return { a: restoreMeter(raw?.a), b: restoreMeter(raw?.b) };
  } catch {
    return { a: newMeter(), b: newMeter() };
  }
}

function restoreMeter(m: unknown): TripMeter {
  if (!valid(m)) return newMeter();
  // Older meters keep their distance, time and liters. Start the paired totals
  // with known coverage because the old data did not record it.
  if ([m.fuelKm, m.economyFuelL, m.fuelTimeS].every((n) => Number.isFinite(n) && n >= 0)) return m;
  return { ...m, fuelKm: 0, economyFuelL: 0, fuelTimeS: 0 };
}

export function saveMeters(profileId: string, meters: TripMeters, store: Pick<Storage, "setItem"> = localStorage) {
  try {
    store.setItem(key(profileId), JSON.stringify(meters));
  } catch {
    /* kept for this session only */
  }
}
