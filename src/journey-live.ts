// The trip being recorded on the "Viagem" screen ("Iniciar viagem" until
// "Encerrar"). Takes one sample per second from the live data, with the fuel
// flow the trip computer calculates, and saves the rows every 30 seconds, so
// a trip survives the program closing: it goes on when the program opens
// again (the time in between is simply left out). Replays never feed it.
import { api } from "./api";
import { analyze, averageOf, engineRunning, fuelDue, journeyFuel, journeyInputs, MAX_STEP_S, SAMPLE_EVERY_S, type JourneyLog } from "./journey";
import { fuelInterval, fuelReading, type FuelMethod, type FuelSnapshot } from "./fuel-calculation";
import { isDieselFuel } from "./fuels";
import { deleteJourney, listJourneys, loadLog, saveJourney, saveJourneyBatch, type JourneyMeta } from "./journey-store";
import { profile } from "./prefs";
import { speedSpikes, SpeedFilter } from "./speedcheck";
import { captureFuelSnapshot } from "./trip";
import { normalizeVin } from "./vin";
import { emit, isSupported, notSaving, on, readKeys, recentFuelValues, setProblemPanel, state } from "./store";

const SAVE_EVERY_MS = 30_000;
/** A trip left open longer than this without new samples is closed when the program opens. */
const STALE_MS = 12 * 3600_000;
/** A trip with fewer samples than this (about a minute) is not kept. */
export const MIN_SAMPLES = 60;

interface ActiveJourney {
  meta: JourneyMeta;
  log: JourneyLog;
  persisted: boolean;
  savedRows: number;
  saveFailed: boolean;
  summary: JourneyTotals;
  checkpoint?: Promise<void>;
}

export let active: ActiveJourney | null = null;
let lastSampleMs = -Infinity;
let lastSaveMs = 0;
let elapsedOrigin = 0;
let sampleAfter = -Infinity;
let breakBeforeSample = false;
/** Same check as the final analysis (`speedSpikes`), applied sample by sample while recording. */
const speedFilter = new SpeedFilter();
let starting = false;
let discarding = false;
let closing = false;
type EndedJourney = { meta: JourneyMeta; log: JourneyLog; saved: boolean };
let ending: Promise<EndedJourney | null> | undefined;
const pendingFinalSaves = new Set<ActiveJourney>();

// The profile deletion dialog owns the inventory until it closes. Wait for
// any final write already in flight, including a trip with no saved rows.
export async function pendingJourneys(profileId: string) {
  if (closing) throw new Error("Closing");
  await ending;
  const owned = [...pendingFinalSaves].filter(t => t.meta.profileId === profileId);
  await Promise.all(owned.map(t => t.checkpoint));
  return owned.filter(t => pendingFinalSaves.has(t)).map(t => t.meta.id);
}

export function profileJourneysRemoved(profileId: string, removed: Set<string>, complete: boolean) {
  let recoverable = 0;
  for (const trip of pendingFinalSaves) {
    if (trip.meta.profileId !== profileId) continue;
    recoverable++;
    if (complete) pendingFinalSaves.delete(trip);
    // On a partial failure the profile remains. Retry from RAM in full.
    else if (removed.has(trip.meta.id)) trip.savedRows = 0;
  }
  return recoverable;
}

/** Keep the sources that actually produced a sample. */
export function noteFuelMethod(meta: JourneyMeta, method?: FuelMethod | null) {
  if (!method) return;
  const methods = (meta.methods ??= meta.method ? [meta.method] : []);
  if (methods.includes(method)) return;
  methods.push(method);
  meta.method = methods[0];
  const s = meta.fuelSnapshot;
  meta.calibrated = methods.every((m) => m === "pid" || (m === "maf" ? s?.mafCalibrated : s?.mapCalibrated));
}

class JourneyTotals {
  private time?: number;
  private distanceKm = 0;
  private fuelKm = 0;
  private economyFuelL = 0;
  private fuelL?: number;
  private fuelReadS = 0;
  private fuelDueS = 0;
  private runningS = 0;
  private ethanolSum = 0;
  private ethanolSamples = 0;

  add(row: JourneyLog["rows"][number], keys: string[], newSegment: boolean, dropSpeed = false) {
    const t = row[0] ?? 0;
    const dt = this.time === undefined ? 0 : t - this.time;
    this.time = t;
    const ethanolIndex = keys.indexOf("ethanol_percent") + 2;
    const ethanol = ethanolIndex >= 2 ? row[ethanolIndex] : undefined;
    if (typeof ethanol === "number" && Number.isFinite(ethanol) && ethanol >= 0 && ethanol <= 100) {
      this.ethanolSum += ethanol;
      this.ethanolSamples++;
    }
    if (newSegment || !(dt > 0 && dt <= MAX_STEP_S)) return;
    const speedIndex = keys.indexOf("speed") + 2;
    const rpmIndex = keys.indexOf("rpm") + 2;
    const rpm = rpmIndex >= 2 ? row[rpmIndex] : undefined;
    const fuel = journeyFuel(row[1], rpm);
    const speed = speedIndex >= 2 && !dropSpeed ? row[speedIndex] ?? undefined : undefined;
    const step = fuelInterval(dt, speed, fuel);
    this.distanceKm += step.distanceKm;
    this.fuelKm += step.fuelKm;
    this.economyFuelL += step.economyFuelL;
    if (engineRunning(rpm, fuel)) this.runningS += dt;
    if (fuelDue(rpm)) {
      this.fuelDueS += dt;
      if (fuel !== undefined) this.fuelReadS += dt;
    }
    if (step.fuelL !== undefined) this.fuelL = (this.fuelL ?? 0) + step.fuelL;
  }

  snapshot() {
    const ethanolPercent = this.ethanolSamples ? this.ethanolSum / this.ethanolSamples : undefined;
    return { distanceKm: this.distanceKm, fuelKm: this.fuelKm, economyFuelL: this.economyFuelL, fuelL: this.fuelL, fuelReadS: this.fuelReadS, fuelDueS: this.fuelDueS, runningS: this.runningS, ethanolPercent };
  }
}

function summarize(log: JourneyLog): JourneyTotals {
  const total = new JourneyTotals();
  const breaks = new Set(log.breaks);
  // Trips saved by older versions may still hold a raw spike: skip it like the final analysis does.
  const speedAt = log.keys.indexOf("speed") + 2;
  const spikes = speedAt >= 2
    ? speedSpikes(log.rows.map((r) => r[0] ?? 0), log.rows.map((r) => r[speedAt] ?? undefined))
    : new Set<number>();
  log.rows.forEach((row, i) => total.add(row, log.keys, breaks.has(i), spikes.has(i)));
  return total;
}

function persist(trip: ActiveJourney): Promise<boolean> {
  if (trip.meta.active) Object.assign(trip.meta, trip.summary.snapshot());
  const meta = { ...trip.meta };
  const until = trip.log.rows.length;
  const write = (trip.checkpoint ?? Promise.resolve()).then(async () => {
    const saved = await saveJourneyBatch(meta, trip.log, trip.savedRows, until).catch(() => false);
    if (saved) {
      trip.savedRows = until;
      trip.persisted = true;
    }
    if (trip.saveFailed !== !saved) {
      trip.saveFailed = !saved;
      if (active === trip) emit("journey-storage");
    }
    return saved;
  });
  trip.checkpoint = write.then(() => undefined);
  return write;
}

async function checkpoint() {
  if (!active || discarding || closing) return;
  lastSaveMs = performance.now();
  await persist(active);
}

async function persistFinished(trip: ActiveJourney): Promise<boolean> {
  const saved = await persist(trip);
  if (saved) pendingFinalSaves.delete(trip);
  return saved;
}

/** Stop adding samples and confirm every pending row before the window can exit. */
export async function saveJourneyBeforeClose(): Promise<boolean> {
  if (state.deletingProfile) return false;
  closing = true;
  // A finish already in progress may delete a short trip or write its final batch.
  await ending?.catch(() => null);
  if (active && !(await persist(active))) return false;
  for (const trip of pendingFinalSaves) {
    if (!(await persistFinished(trip))) return false;
  }
  return true;
}

export function resumeJourneyAfterClose() {
  if (!closing) return;
  closing = false;
  pauseSampling();
  resumeIfNeeded();
}

export function canReadTrip(): boolean {
  return state.connection === "connected" && !state.identifyingVehicle && !state.link && !state.vehicleError && !state.playback && !notSaving();
}

export function tripProfileMatches(): boolean {
  return !active || active.meta.profileId === profile().id;
}

export async function startJourney(): Promise<void> {
  if (active || starting || ending || closing || !canReadTrip()) return;
  const p = profile();
  const fuelSnapshot = captureFuelSnapshot();
  const connectionId = state.connectionId;
  const linkRevision = state.linkRevision;
  const sameLink = () => state.connectionId === connectionId && state.linkRevision === linkRevision;
  starting = true;
  try {
    await api.setLive(readKeys(true), true, undefined, connectionId);
    if (closing || !canReadTrip() || !sameLink() || profile().id !== p.id) {
      if (canReadTrip() && sameLink()) {
        await api.setLive(readKeys(), state.polling, undefined, connectionId).catch(() => undefined);
      }
      throw { code: "journey_start_changed", message: "Trip context changed" };
    }
  } finally {
    starting = false;
  }
  const now = Date.now();
  elapsedOrigin = performance.now();
  const keys = journeyInputs(isSupported, !isDieselFuel(fuelSnapshot.fuel), fuelSnapshot.fuel === "auto");
  active = {
    meta: {
      id: `j${crypto.randomUUID()}`,
      profileId: p.id,
      name: "",
      note: "",
      startedAt: now,
      fuel: p.fuel,
      fuelRegion: fuelSnapshot.fuelRegion,
      fuelSnapshot,
      source: "live",
      method: null,
      calibrated: false,
      active: true,
      vehicleVin: normalizeVin(state.vehicle?.identity.vin),
      distanceKm: 0,
      runningS: 0,
    },
    log: { keys, rows: [] },
    persisted: false,
    savedRows: 0,
    saveFailed: false,
    summary: new JourneyTotals(),
  };
  state.journeyActive = true;
  state.journeyFuel = { profileId: p.id, fuel: p.fuel };
  setProblemPanel(null);
  state.polling = true;
  state.readingPaused = false;
  lastSampleMs = -Infinity;
  sampleAfter = state.lastFrameT ?? -Infinity;
  breakBeforeSample = false;
  speedFilter.reset();
  emit("journey");
  emit("connection");
  await checkpoint();
}

/**
 * Ends the trip. Returns it with `saved` = whether it reached the disk (when
 * not, the screen still shows its analysis from memory), or null when it was
 * too short to keep (it is then deleted).
 */
export async function endJourney(keepShort = false): Promise<EndedJourney | null> {
  if (!active || ending) return null;
  ending = finishJourney(active, keepShort).finally(() => { ending = undefined; });
  return ending;
}

async function finishJourney(trip: ActiveJourney, keepShort: boolean): Promise<EndedJourney | null> {
  const { meta, log } = trip;
  const tooShort = !keepShort && log.rows.length < MIN_SAMPLES;
  if (tooShort) {
    discarding = true;
    try {
      await trip.checkpoint;
      if (trip.persisted && !(await deleteJourney(meta.id))) {
        throw { code: "journey_delete_failed", message: "Trip could not be deleted" };
      }
    } finally {
      discarding = false;
    }
  }
  active = null;
  state.journeyActive = false;
  state.journeyFuel = null;
  meta.active = false;
  delete meta.vehicleVin;
  meta.endedAt = Date.now();
  meta.ethanolPercent = averageOf(log, "ethanol_percent");
  setJourneyTotals(meta, log);
  emit("journey");
  if (trip.saveFailed) emit("journey-storage");
  // Stop reading the extra parameters (keeps reading the dashboard's).
  if (state.polling) void api.setLive(readKeys(), true, undefined, state.connectionId).catch(() => undefined);
  if (tooShort) return null;
  pendingFinalSaves.add(trip);
  const saved = await persistFinished(trip);
  return { meta, log, saved };
}

/** Live totals of the trip in progress. */
export function activeTotals() {
  return active?.summary.snapshot() ?? null;
}

export function setJourneyTotals(meta: JourneyMeta, log: JourneyLog) {
  const { distanceKm, fuelKm, economyFuelL, fuelL, fuelReadS, fuelDueS, runningS } = analyze(log);
  Object.assign(meta, { distanceKm, fuelKm, economyFuelL, fuelL, fuelReadS, fuelDueS, runningS });
}

function onFrame() {
  if (!active || discarding || closing || !state.polling || !canReadTrip() || !tripProfileMatches()) return;
  // Monotonic clock for the pacing: a system clock set back would stop sampling.
  const tick = performance.now();
  if (tick - lastSampleMs < SAMPLE_EVERY_S * 1000 * 0.95) return;
  const elapsed = (tick - elapsedOrigin) / 1000;
  const v = recentFuelValues(sampleAfter);
  const { meta, log } = active;
  // A parameter the trip needs that was not read when it started (the car
  // answered late): add its column.
  const context: FuelSnapshot = meta.fuelSnapshot ?? captureFuelSnapshot();
  for (const k of journeyInputs(isSupported, !isDieselFuel(context.fuel), context.fuel === "auto")) {
    if (log.keys.includes(k)) continue;
    log.keys.push(k);
  }
  if (!log.keys.some((k) => v[k] !== undefined)) return;
  lastSampleMs = tick;
  const newSegment = breakBeforeSample;
  if (newSegment) {
    (log.breaks ??= []).push(log.rows.length);
    speedFilter.reset();
  }
  breakBeforeSample = false;
  // An impossible speed (255 km/h for one sample) is a reading error: leave it out
  // of the row, so the live totals and the final analysis see the same trip.
  // A frame of another sensor repeats the cached speed: same sample, same verdict.
  if (v.speed !== undefined && speedFilter.push(elapsed, v.speed, state.speedReadT) === undefined) {
    delete v.speed;
  }
  const fuel = fuelReading(v, context);
  noteFuelMethod(meta, fuel?.method);
  const wall = Date.now();
  const offset = wall - meta.startedAt - elapsed * 1000;
  if (Math.abs(offset - (meta.clockChanges?.at(-1)?.offsetMs ?? 0)) > 1000) {
    (meta.clockChanges ??= []).push({ atS: elapsed, offsetMs: offset });
  }
  const row = [elapsed, fuel?.lph ?? null, ...log.keys.map((k) => v[k] ?? null)];
  log.rows.push(row);
  active.summary.add(row, log.keys, newSegment);
  if (tick - lastSaveMs >= SAVE_EVERY_MS) void checkpoint();
  emit("journey");
}

function pauseSampling(after = state.lastFrameT ?? -Infinity) {
  sampleAfter = after;
  breakBeforeSample = !!active?.log.rows.length;
}

function resumeIfNeeded() {
  if (!active || closing || !tripProfileMatches() || !canReadTrip() || state.polling || state.readingPaused) return;
  const trip = active;
  const connectionId = state.connectionId;
  const linkRevision = state.linkRevision;
  void api.setLive(readKeys(), true, undefined, connectionId).then(() => {
    if (active !== trip || state.connectionId !== connectionId || state.linkRevision !== linkRevision || !canReadTrip() || !tripProfileMatches() || state.readingPaused) return;
    state.polling = true;
    emit("connection");
  }).catch(() => undefined);
}

export async function initJourney() {
  // A trip left running when the program closed goes on.
  const open = (await listJourneys()).find((m) => m.active);
  if (open && !active && !starting) {
    const log = await loadLog(open.id);
    if (!active && !starting && log) {
      const lastT = log.rows.at(-1)?.[0] ?? 0;
      const lastMs = open.startedAt + lastT * 1000 + (open.clockChanges?.at(-1)?.offsetMs ?? 0);
      if (Date.now() - lastMs > STALE_MS) {
        // A trip left open for days ends at its last recorded sample.
        setJourneyTotals(open, log);
        delete open.vehicleVin;
        Object.assign(open, { active: false, endedAt: lastMs, ethanolPercent: averageOf(log, "ethanol_percent") });
        if (log.rows.length < MIN_SAMPLES) await deleteJourney(open.id);
        else await saveJourney(open);
      } else {
        lastSaveMs = performance.now();
        elapsedOrigin = lastSaveMs - Math.max(0, lastT * 1000) - Math.max(0, Date.now() - lastMs);
        active = { meta: open, log, persisted: true, savedRows: log.rows.length, saveFailed: false, summary: summarize(log) };
        state.journeyActive = true;
        state.journeyFuel = { profileId: open.profileId, fuel: open.fuel };
        pauseSampling();
        emit("journey");
      }
    }
  }
  on("frame", onFrame);
  on("connection", () => {
    if (!active) return;
    if (state.connection !== "connected") {
      pauseSampling(-Infinity);
      void checkpoint();
      return;
    }
    if (!state.polling || !canReadTrip()) pauseSampling();
    resumeIfNeeded();
  });
  on("profile", () => {
    if (!active) return;
    pauseSampling();
    resumeIfNeeded();
  });
  on("playback", () => {
    if (active && state.playback) pauseSampling(-Infinity);
    else resumeIfNeeded();
  });
  resumeIfNeeded();
}
