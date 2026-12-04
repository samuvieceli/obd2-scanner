// Connects the trip computer and pump calibration to the live readings.
import { api } from "./api";
import { isCalc } from "./calc";
import { fuelInterval, fuelReading, instantEconomy, hasMapSample, validFuelSnapshot, type FuelMethod, type FuelSnapshot } from "./fuel-calculation";
import { emit, hasLiveReadings, isDemo, notSaving, on, pushCalculated, readKeys, recentFuelValues, state, supportStatus } from "./store";
import { prefs, profile, saveEngineSettings, savePrefs, saveProfile, type Profile } from "./prefs";
import { isDieselFuel } from "./fuels";
import { advanceFill, closeFill, loadFill, observeFill, saveFill, startFill, type FillResult, type FillTracker } from "./refuel";
import { advance, advanceTotals, EngineOffGate, loadMeters, MAX_STEP_S, resetMeter, saveMeters, type TripId, type TripMeters } from "./trips";
import { SpeedFilter } from "./speedcheck";

let snapshotFor: Profile | undefined;
let snapshot: FuelSnapshot | undefined;

const UNSAVED_FUEL = { fuel: "auto", displacementL: null, volumetricEff: null, turbo: null, mafFactor: 1, mafCalibrated: false, mapCalibrated: false } as const;

export function captureFuelSnapshot(): FuelSnapshot {
  const p = profile();
  const fuelRegion = prefs().fuelRegion;
  if (notSaving() && !isDemo()) return { ...UNSAVED_FUEL, fuelRegion };
  if (snapshotFor === p && snapshot?.fuelRegion === fuelRegion) return snapshot;
  snapshotFor = p;
  snapshot = {
    fuel: p.fuel,
    fuelRegion,
    displacementL: p.displacementL,
    volumetricEff: p.volumetricEff,
    turbo: p.turbo,
    mafFactor: p.mafFactor,
    mafCalibrated: calibratedFills("maf") > 0,
    mapCalibrated: calibratedFills("map") > 0,
  };
  return snapshot;
}

/** The correction in use for a calculation: volumetric efficiency or MAF factor. */
export function correction(method: "maf" | "map"): number | null {
  const p = profile();
  return method === "map" ? p.volumetricEff : p.mafFactor;
}

export function replayFuelSnapshot(): FuelSnapshot | undefined {
  const saved = state.playback?.session.fuel_snapshot;
  return validFuelSnapshot(saved) ? saved : undefined;
}

/** Calculated parameters (calc.ts) for one set of car values. */
export function calcValues(v: Record<string, number>, context?: FuelSnapshot): Record<string, number | undefined> {
  const lph = fuelReading(v, context)?.lph;
  return { calc_fuel_flow: lph, calc_economy: instantEconomy(lph, v.speed) };
}

export interface Trip {
  /** Seconds of live data in this trip. */
  timeS: number;
  distanceKm: number;
  fuelL: number;
  fuelKm: number;
  economyFuelL: number;
  fuelTimeS: number;
  /** Instant values. */
  lph?: number;
  kmpl?: number;
  source: FuelMethod | null;
}

/**
 * Instant values, plus the totals of a replayed recording (a replay never
 * touches Trip A/B: those count only real driving).
 */
const emptyTrip = () => ({ timeS: 0, distanceKm: 0, fuelL: 0, fuelKm: 0, economyFuelL: 0, fuelTimeS: 0, source: null });
export const trip: Trip = emptyTrip();

let lastT: number | null = null;
/** Drops single garbage speed readings before they add distance. */
const speedFilter = new SpeedFilter();
/** Leaves the key-on, engine-off time out of Trip A/B (see trips.ts). */
const engineOff = new EngineOffGate();

// --- Trip A / Trip B (saved per vehicle profile) -----------------------------

let metersFor = "";
let tripMeters: TripMeters | null = null;
let lastSave = 0;
/** Trip A/B of a car not being saved: the demo, or a car whose profile is not settled
 *  or that the person chose not to save (memory only, see `notSaving`). */
let demoMeters: TripMeters | null = null;
const EMPTY_STORE = { getItem: () => null };
const SAVE_EVERY_MS = 10_000;

/** Trip A and B of the active vehicle profile. */
export function meters(): TripMeters {
  // A car not being saved counts on a throwaway meter: never saved, never added to a real one.
  if (notSaving()) return (demoMeters ??= loadMeters("\0demo", EMPTY_STORE));
  const id = profile().id;
  if (!tripMeters || metersFor !== id) {
    if (tripMeters && prefs().profiles.some((p) => p.id === metersFor)) saveMeters(metersFor, tripMeters);
    tripMeters = loadMeters(id);
    metersFor = id;
  }
  return tripMeters;
}

// --- Pump calibration ("Tanque cheio" / "Abasteci", see refuel.ts) ----------

let fillFor = "";
let fill: FillTracker | null = null;
let demoFill: FillTracker | null = null;

function setFill(f: FillTracker | null) {
  if (notSaving()) demoFill = f;
  else fill = f;
}

/** The running pump calibration of the active profile, if any. */
export function fillTracker(): FillTracker | null {
  // Pump calibration of the virtual car is memory only too.
  if (notSaving()) return demoFill;
  const id = profile().id;
  if (fillFor !== id) {
    if (fillFor && prefs().profiles.some((p) => p.id === fillFor)) saveFill(fillFor, fill);
    fill = loadFill(id);
    fillFor = id;
  }
  return fill;
}

/** Whether this profile offers the pump calibration, and for which calculation. */
export function calibrationMethod(): "maf" | "map" | null {
  const p = profile();
  const m = p.fuelMethod ?? trip.source;
  if (notSaving() || isDieselFuel(p.fuel)) return null;
  if (m === "map" && (p.displacementL === null || p.volumetricEff === null)) return null;
  return m === "maf" || m === "map" ? m : null;
}

/** "Tanque cheio": starts adding up the calculated litres. */
export function startFillTracker() {
  const method = calibrationMethod();
  if (!method) return;
  fillTracker();
  setFill(startFill(method));
  persist();
  emit("trip");
}

export function cancelFill() {
  fillTracker();
  setFill(null);
  persist();
  emit("trip");
}

/**
 * "Abasteci": compares the pump litres with the calculation, updates the
 * correction when the result is trustworthy and starts the next tank.
 */
export function finishFill(pumpL: number): FillResult | null {
  const f = fillTracker();
  if (!f || f.method !== calibrationMethod()) return null;
  const p = profile();
  const current = correction(f.method);
  if (current === null) return null;
  const { result, correction: next } = closeFill(f, pumpL, current, p.fills);
  const change: Partial<typeof p> = { fills: [...p.fills, result].slice(-20) };
  if (next !== undefined) {
    if (f.method === "map") change.volumetricEff = Math.round(next * 1000) / 1000;
    else change.mafFactor = Math.round(next * 1000) / 1000;
  }
  // The virtual car shows the result but never changes the profile's calibration.
  if (!notSaving()) saveProfile(change);
  // The tank is full again: the next comparison starts here.
  setFill(startFill(f.method));
  persist();
  emit("profile");
  return result;
}

/** Fills that shaped the current correction (0 = not calibrated yet). */
export function calibratedFills(method: "maf" | "map"): number {
  return profile().fills.filter((r) => r.used && r.method === method).length;
}

/** "Restaurar padrão": back to the default correction, forgetting the fills. */
export function resetCalibration(method: "maf" | "map") {
  if (notSaving()) return;
  if (method === "map") {
    if (fillTracker()?.method === "map") cancelFill();
    saveEngineSettings({ volumetricEff: null });
    return;
  }
  const p = profile();
  saveProfile({ mafFactor: 1, fills: p.fills.filter((r) => r.method !== method) });
  emit("profile");
}

/** Save the method after observing it; a support bit alone may be wrong. */
function learnMethod(method: FuelMethod | null) {
  if (!state.adapter || state.playback || notSaving()) return;
  const previous = profile().fuelMethod;
  if (method && method !== previous && (method === "pid" || previous === null || previous === "map" && method === "maf")) {
    saveProfile({ fuelMethod: method });
    emit("fuel-source");
  }
}

function persist() {
  if (notSaving()) return;
  // A deleted profile's meters must not come back (see profile-data.ts).
  const exists = (id: string) => prefs().profiles.some((p) => p.id === id);
  if (tripMeters && exists(metersFor)) saveMeters(metersFor, tripMeters);
  if (fillFor && exists(fillFor)) saveFill(fillFor, fill);
  lastSave = Date.now();
}

/** Refresh a restored value before the next checkpoint or window unload. */
export function refreshRestoredTripEntry(key: string) {
  if (tripMeters && key === `trips:${metersFor}`) tripMeters = loadMeters(metersFor);
  if (fillFor && key === `fill:${fillFor}`) fill = loadFill(fillFor);
}

export function setTripRunning(id: TripId, running: boolean) {
  meters()[id].running = running;
  persist();
  emit("trip");
}

export function resetTripMeter(id: TripId) {
  resetMeter(meters(), id);
  persist();
  emit("trip");
}

function clearInstantReadings() {
  trip.lph = undefined;
  trip.kmpl = undefined;
  trip.source = null;
  lastT = null;
  speedFilter.reset();
  engineOff.reset();
}

export function resetTrip() {
  Object.assign(trip, emptyTrip());
  clearInstantReadings();
  emit("trip");
}

export async function setTripComputer(enabled: boolean) {
  const previous = prefs().tripComputer;
  if (enabled === previous) return;
  if (!state.playback) clearInstantReadings();
  savePrefs({ tripComputer: enabled });
  try {
    if (state.connection === "connected" && !state.playback) await api.setLive(readKeys(), state.polling);
  } catch (error) {
    savePrefs({ tripComputer: previous });
    throw error;
  } finally {
    if (!state.playback) clearInstantReadings();
    persist();
    emit("trip");
  }
}

function onFrame() {
  if (!state.playback && !hasLiveReadings()) return;
  const computer = prefs().tripComputer;
  const focused = !state.playback && (state.problemPanel !== null || state.extraKeys.length > 0);
  const chart = !focused && state.chartKeys?.some(isCalc);
  if (!state.playback && (focused || !(computer || chart || state.journeyActive))) {
    if (lastT !== null) clearInstantReadings();
    return;
  }
  // Only values still being read: no phantom distance or fuel from a speed
  // or air flow that stopped updating.
  const v = recentFuelValues();
  const t = state.lastFrameT;
  if (t === undefined) return;
  const dt = lastT === null ? 0 : t - lastT;
  lastT = t;
  const context = state.playback ? replayFuelSnapshot() : captureFuelSnapshot();
  const reading = fuelReading(v, context);
  const lph = reading?.lph;
  trip.lph = lph;
  trip.source = reading?.method ?? null;
  const speed = speedFilter.push(t, v.speed, state.speedReadT);
  trip.kmpl = instantEconomy(lph, speed);
  if (!state.playback) {
    const observed = reading?.method;
    if (observed === "pid" || observed === "maf") learnMethod(observed);
    else if (context && !isDieselFuel(context.fuel)
      && supportStatus("fuel_rate") === "unsupported" && supportStatus("maf") === "unsupported" && hasMapSample(v)) learnMethod("map");
  }
  // Kept like a car value so the Charts screen can draw it.
  if (computer || chart || state.playback) pushCalculated(t, { calc_fuel_flow: lph, calc_economy: trip.kmpl });
  if (state.playback) {
    if (dt > 0 && dt <= MAX_STEP_S) {
      advanceTotals(trip, dt, fuelInterval(dt, speed, lph));
    }
  } else if (computer) {
    advance(meters(), dt, speed, lph, v.rpm, engineOff);
    const f = fillTracker();
    if (f) {
      observeFill(f, Date.now(), v.rpm, speed);
      advanceFill(f, dt, speed, reading?.method === f.method ? reading.baseLph : reading?.lph === 0 && v.rpm === 0 ? 0 : undefined);
    }
    if (Date.now() - lastSave > SAVE_EVERY_MS) persist();
  }

  if (computer || state.playback) emit("trip");
}

export function initTrip() {
  on("frame", onFrame);
  const updateFuelPolling = () => {
    if (hasLiveReadings() && !state.playback && !state.problemPanel && !state.extraKeys.length
        && (prefs().tripComputer || state.journeyActive || state.chartKeys?.some(isCalc))) {
      void api.setLive(readKeys(), true).catch(() => undefined);
    }
  };
  on("fuel-inputs", updateFuelPolling);
  on("connection", () => {
    // Throwaway meters (demo, car not saved) start empty on every connection.
    if (state.connection === "connecting") {
      demoMeters = null;
      demoFill = null;
    }
    if (!state.playback && !hasLiveReadings()) clearInstantReadings();
    if (state.connection !== "connected") persist();
  });
  let plannedProfile = { id: profile().id, fuel: profile().fuel };
  on("profile", () => {
    persist();
    if (!state.playback) clearInstantReadings();
    const { id, fuel } = profile();
    if (id !== plannedProfile.id || fuel !== plannedProfile.fuel) {
      plannedProfile = { id, fuel };
      updateFuelPolling();
    }
    emit("trip");
  });
  window.addEventListener("beforeunload", persist);
  // Jumping in a replay re-sends the frames from the start: count them once.
  on("seek", resetTrip);
  // A new recording replay starts a new trip. Going back to live data must
  // not count the time of the replay into Trip A/B either.
  let replaying = false;
  on("playback", () => {
    if (!!state.playback !== replaying) {
      replaying = !!state.playback;
      resetTrip();
    }
  });
}
