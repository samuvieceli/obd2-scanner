// Connects the trip computer and pump calibration to the live readings.
import { api } from "./api";
import { isCalc } from "./calc";
import { fuelInterval, fuelReading, instantEconomy, hasMapSample, mapOnly, mapReference, recordingValues, validFuelSnapshot, type FuelMethod, type FuelSnapshot } from "./fuel-calculation";
import { emit, hasLiveReadings, isDemo, needsMapProbe, notSaving, on, pushCalculated, readKeys, recentFuelValues, state, supportStatus } from "./store";
import { prefs, profile, saveEngineSettings, savePrefs, saveProfile, type Profile } from "./prefs";
import { isDieselFuel, regionFuels } from "./fuels";
import { advanceFill, closeFill, HISTORY, loadFill, observeFill, observeMapFill, sameFuelMix, saveFill, startFill, type FillResult, type FillTracker, type FuelMix } from "./refuel";
import { advance, advanceTotals, EngineOffGate, loadMeters, MAX_STEP_S, resetMeter, saveMeters, type TripId, type TripMeters } from "./trips";
import { SpeedFilter } from "./speedcheck";

let snapshotFor: Profile | undefined;
let snapshot: FuelSnapshot | undefined;

const UNSAVED_FUEL = { fuel: "auto", displacementL: null, volumetricEff: null, turbo: null, mafFactor: 1, mafCalibrated: false, mapCalibrated: false } as const;

export function dieselVehicle(): boolean {
  const code = state.vehicle?.identity.fuel_type;
  return isDieselFuel(profile().fuel) || !!code && [4, 19, 23].includes(code);
}

export function captureFuelSnapshot(): FuelSnapshot {
  const p = profile();
  const fuelRegion = prefs().fuelRegion;
  if (notSaving() && !isDemo()) return { ...UNSAVED_FUEL, fuelRegion };
  const fuel = dieselVehicle() && !isDieselFuel(p.fuel) ? regionFuels(fuelRegion).find(isDieselFuel) ?? p.fuel : p.fuel;
  const allowMap = p.fuelMethod !== "maf" && p.fuelMethod !== "pid"
    && supportStatus("fuel_rate") !== "supported" && supportStatus("maf") !== "supported";
  if (snapshotFor === p && snapshot?.fuelRegion === fuelRegion && snapshot.fuel === fuel && snapshot.allowMap === allowMap) return snapshot;
  snapshotFor = p;
  snapshot = {
    fuel,
    fuelRegion,
    displacementL: p.displacementL,
    volumetricEff: p.volumetricEff,
    turbo: p.turbo,
    allowMap,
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
    if (fill?.method === "map") fill.longGap = true;
    fillFor = id;
  }
  return fill;
}

/** Whether this profile offers the pump calibration, and for which calculation. */
export function calibrationMethod(): "maf" | "map" | null {
  const p = profile();
  const m = p.fuelMethod ?? trip.source;
  if (notSaving() || dieselVehicle()) return null;
  if (m === "map" && p.displacementL === null) return null;
  if (m === "map" && !captureFuelSnapshot().allowMap) return null;
  return m === "maf" || m === "map" ? m : null;
}

/** "Tanque cheio": starts adding up the calculated litres. */
export function startFillTracker() {
  const method = calibrationMethod();
  if (!method || method === "map" && !hasLiveReadings()) return;
  fillTracker();
  setFill(newTank(method));
  persist();
  emit("trip");
}

export function cancelFill() {
  fillTracker();
  setFill(null);
  persist();
  emit("trip");
}

function fuelMix(v = recentFuelValues()): FuelMix {
  const { fuel } = profile();
  const ethanol = v.ethanol_percent;
  return {
    fuel, region: prefs().fuelRegion,
    ...(fuel === "auto" && ethanol >= 0 && ethanol <= 100 ? { ethanol } : {}),
  };
}

function newTank(method: "maf" | "map"): FillTracker {
  const f = startFill(method);
  if (method === "map") {
    f.displacementL = profile().displacementL ?? undefined;
    f.mix = fuelMix();
  }
  return f;
}

/** An outlier is only a preview until the person accepts or discards it. */
export function finishFill(pumpL: number, expected = fillTracker(), outlier?: "accept" | "discard"): FillResult | null {
  const f = fillTracker();
  if (!f || f !== expected || f.method !== calibrationMethod() || !Number.isFinite(pumpL) || pumpL <= 0) return null;
  const p = profile();
  const map = f.method === "map";
  const endingMix = fuelMix();
  if (map && (!hasLiveReadings() || p.displacementL !== f.displacementL
    || Date.now() - (f.lastSampleAt ?? f.since) > MAX_STEP_S * 1000)) f.longGap = true;
  if (map && f.mix && !sameFuelMix(f.mix, endingMix)) f.fuelChanged = true;
  const candidate = closeFill(f, pumpL, correction(f.method), p.fills, Date.now(), {
    turbo: p.turbo, previousMix: p.mapLastFuel, confirmOutlier: outlier === "accept",
  });
  const result: FillResult = outlier === "discard" && candidate.result.used
    ? { ...candidate.result, used: false, reason: "outlier" } : candidate.result;
  if (result.reason === "outlier" && outlier === undefined) return result;
  const change: Partial<Profile> = {};
  if (map) {
    change.mapLastFuel = endingMix;
    if (result.used) {
      const matching = p.fills.filter((r) => r.method === "map" && r.used
        && result.mix && r.mix && sameFuelMix(result.mix, r.mix));
      const recent = [...matching, result].slice(-HISTORY);
      change.fills = [...p.fills.filter((r) => r.method === "maf"), ...recent];
    }
  } else {
    change.fills = [...p.fills.filter((r) => r.method === "map"), ...[...p.fills.filter((r) => r.method === "maf"), result].slice(-20)];
  }
  const next = candidate.correction;
  if (result.used && next !== undefined) {
    if (f.method === "map") change.volumetricEff = Math.round(next * 1000) / 1000;
    else change.mafFactor = Math.round(next * 1000) / 1000;
  }
  saveProfile(change);
  // The tank is full again: the next comparison starts here.
  setFill(newTank(f.method));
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
  if (fillFor && key === `fill:${fillFor}`) {
    fill = loadFill(fillFor);
    if (fill?.method === "map") fill.longGap = true;
  }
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

function recomputeReplayTrip(session: NonNullable<typeof state.playback>["session"], upToIdx: number) {
  Object.assign(trip, emptyTrip());
  clearInstantReadings();
  const limit = Math.min(upToIdx, session.frames.length);
  if (limit > 0) {
    const context = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
    const valuesAt = recordingValues();
    let speedReadT: number | undefined;
    for (let i = 0; i < limit; i++) {
      const f = session.frames[i];
      const t = f.t_ms / 1000;
      const dt = lastT === null ? 0 : t - lastT;
      lastT = t;
      if (f.values.speed !== undefined && Number.isFinite(f.values.speed)) speedReadT = t;
      else if (f.missing?.includes("speed")) speedReadT = undefined;
      const v = valuesAt(f);
      const reading = fuelReading(v, context);
      const lph = reading?.lph;
      trip.lph = lph;
      trip.source = reading?.method ?? null;
      const speed = speedFilter.push(t, v.speed, speedReadT);
      trip.kmpl = instantEconomy(lph, speed);
      if (dt > 0 && dt <= MAX_STEP_S) {
        advanceTotals(trip, dt, fuelInterval(dt, speed, lph));
      }
    }
  }
  emit("trip");
}

export async function setTripComputer(enabled: boolean) {
  const previous = prefs().tripComputer;
  if (enabled === previous) return;
  if (!state.playback) clearInstantReadings();
  savePrefs({ tripComputer: enabled });
  try {
    if (state.connection === "connected" && !state.playback) await api.setLive(readKeys(), state.polling);
    if (!enabled && fill?.method === "map") fill.longGap = true;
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
  const v = recentFuelValues();
  if (!state.playback && !focused && mapOnly(supportStatus) && hasMapSample(v)) {
    learnMethod("map");
    if (needsMapProbe()) emit("map-sample");
  }
  if (!state.playback && (focused || !(computer || chart || state.journeyActive))) {
    if (fill?.method === "map" && !notSaving()) fill.longGap = true;
    if (lastT !== null) clearInstantReadings();
    return;
  }
  // Only values still being read: no phantom distance or fuel from a speed
  // or air flow that stopped updating.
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
    if (f?.method === "map" && context) {
      if (context.displacementL !== f.displacementL) f.longGap = true;
      observeMapFill(f, fuelMix(v), Date.now());
      advanceFill(f, dt, speed, mapReference(v, context));
    } else if (f) {
      observeFill(f, Date.now(), v.rpm, speed);
      advanceFill(f, dt, speed, reading?.method === f.method ? reading.baseLph : reading?.lph === 0 && v.rpm === 0 ? 0 : undefined);
    }
    if (Date.now() - lastSave > SAVE_EVERY_MS) persist();
  }

  if (computer || state.playback) emit("trip");
}

export function initTrip(): () => void {
  const updateFuelPolling = () => {
    if (hasLiveReadings() && !state.playback && !state.problemPanel && !state.extraKeys.length) {
      void api.setLive(readKeys(), true).catch(() => undefined);
    }
  };
  let plannedProfile = { id: profile().id, fuel: profile().fuel };
  let replaying = false;
  const offs = [
    on("frame", onFrame),
    on("fuel-inputs", updateFuelPolling),
    on("car-save", updateFuelPolling),
    on("connection", () => {
      // Throwaway meters (demo, car not saved) start empty on every connection.
      if (state.connection === "connecting") {
        demoMeters = null;
        demoFill = null;
      }
      if (!state.playback && !hasLiveReadings()) {
        clearInstantReadings();
        if (fill?.method === "map") fill.longGap = true;
        persist();
      }
    }),
    on("profile", () => {
      persist();
      if (!state.playback) clearInstantReadings();
      const { id, fuel } = profile();
      if (id !== plannedProfile.id || fuel !== plannedProfile.fuel) {
        plannedProfile = { id, fuel };
        updateFuelPolling();
      }
      emit("trip");
    }),
    // Jumping in a replay re-sends the frames from the checkpoint: keep earlier trip totals.
    on("seek", () => {
      if (state.playback) recomputeReplayTrip(state.playback.session, state.playback.idx);
      else resetTrip();
    }),
    // A new recording replay starts a new trip. Going back to live data must
    // not count the time of the replay into Trip A/B either.
    on("playback", () => {
      if (!!state.playback !== replaying) {
        replaying = !!state.playback;
        if (replaying && fill?.method === "map") fill.longGap = true;
        resetTrip();
      }
    }),
  ];
  window.addEventListener?.("beforeunload", persist);
  return () => {
    offs.forEach((f) => f());
    window.removeEventListener?.("beforeunload", persist);
  };
}
