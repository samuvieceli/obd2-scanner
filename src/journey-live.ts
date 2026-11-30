// The trip being recorded on the "Viagem" screen ("Iniciar viagem" until
// "Encerrar"). Takes one sample per second from the live data, with the fuel
// flow the trip computer calculates, and saves the rows every 30 seconds, so
// a trip survives the program closing: it goes on when the program opens
// again (the time in between is simply left out). Replays never feed it.
import { api } from "./api";
import { averageOf, fuelSampler, journeyInputs, MAX_STEP_S, RUNNING_RPM, SAMPLE_EVERY_S, type JourneyLog } from "./journey";
import { deleteJourney, listJourneys, loadLog, saveJourney, saveJourneyBatch, type JourneyMeta } from "./journey-store";
import { profile } from "./prefs";
import { calibratedFills, fuelFlow } from "./trip";
import { emit, isDemo, isSupported, on, readKeys, recentValues, setProblemPanel, state } from "./store";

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
  summary: JourneyTotals;
  checkpoint?: Promise<void>;
}

export let active: ActiveJourney | null = null;
let lastSampleMs = -Infinity;
let lastSaveMs = 0;
let sampleAfter = -Infinity;
let breakBeforeSample = false;
let starting = false;
let discarding = false;

/** Fuel calculation the car allows right now, and whether it was calibrated at the pump. */
function fuelSource(): Pick<JourneyMeta, "method" | "calibrated"> {
  const method = isSupported("fuel_rate") ? "pid" : isSupported("maf") ? "maf" : isSupported("intake_map") ? "map" : null;
  return { method, calibrated: method === "pid" || (method !== null && calibratedFills(method) > 0) };
}

class JourneyTotals {
  private time?: number;
  private sampleFuel = fuelSampler();
  private hasRpm = false;
  private distanceKm = 0;
  private fuelL?: number;
  private runningS = 0;

  add(row: JourneyLog["rows"][number], keys: string[], newSegment: boolean) {
    const t = row[0] ?? 0;
    const dt = this.time === undefined ? 0 : t - this.time;
    this.time = t;
    const fuel = this.sampleFuel(t, row[1], newSegment);
    const speed = keys.indexOf("speed") + 2;
    const rpm = keys.indexOf("rpm") + 2;
    if (rpm >= 2 && !this.hasRpm) {
      this.hasRpm = true;
      // Previously an absent RPM column implied running. Once it exists,
      // earlier samples have missing RPM and contribute no running time.
      this.runningS = 0;
      this.fuelL = undefined;
    }
    if (newSegment || !(dt > 0 && dt <= MAX_STEP_S)) return;
    if (speed >= 2) this.distanceKm += ((row[speed] ?? 0) * dt) / 3600;
    if (rpm >= 2 && (row[rpm] ?? 0) < RUNNING_RPM) return;
    this.runningS += dt;
    if (fuel !== undefined) this.fuelL = (this.fuelL ?? 0) + (fuel * dt) / 3600;
  }

  snapshot() {
    return { distanceKm: this.distanceKm, fuelL: this.fuelL, runningS: this.runningS };
  }
}

function summarize(log: JourneyLog): JourneyTotals {
  const total = new JourneyTotals();
  const breaks = new Set(log.breaks);
  log.rows.forEach((row, i) => total.add(row, log.keys, breaks.has(i)));
  return total;
}

function persist(trip: ActiveJourney): Promise<boolean> {
  Object.assign(trip.meta, trip.summary.snapshot());
  const meta = { ...trip.meta };
  const until = trip.log.rows.length;
  const write = (trip.checkpoint ?? Promise.resolve()).then(async () => {
    const saved = await saveJourneyBatch(meta, trip.log, trip.savedRows, until);
    if (saved) {
      trip.savedRows = until;
      trip.persisted = true;
    }
    return saved;
  });
  trip.checkpoint = write.then(() => undefined);
  return write;
}

async function checkpoint() {
  if (!active || discarding) return;
  lastSaveMs = Date.now();
  await persist(active);
}

export function canReadTrip(): boolean {
  return state.connection === "connected" && !state.link && !state.vehicleError && !state.playback && !isDemo();
}

export function tripProfileMatches(): boolean {
  return !active || active.meta.profileId === profile().id;
}

export async function startJourney(): Promise<void> {
  if (active || starting || !canReadTrip()) return;
  const p = profile();
  const adapter = state.adapter;
  starting = true;
  try {
    await api.setLive(readKeys(true), true);
    if (!canReadTrip() || state.adapter !== adapter || profile().id !== p.id) {
      if (canReadTrip() && state.adapter === adapter) {
        await api.setLive(readKeys(), state.polling).catch(() => undefined);
      }
      throw { code: "journey_start_changed", message: "Trip context changed" };
    }
  } finally {
    starting = false;
  }
  const now = Date.now();
  const keys = journeyInputs(isSupported);
  active = {
    meta: {
      id: `j${now.toString(36)}`,
      profileId: p.id,
      name: "",
      note: "",
      startedAt: now,
      fuel: p.fuel,
      source: "live",
      ...fuelSource(),
      active: true,
      distanceKm: 0,
      runningS: 0,
    },
    log: { keys, rows: [] },
    persisted: false,
    savedRows: 0,
    summary: new JourneyTotals(),
  };
  state.journeyActive = true;
  setProblemPanel(null);
  state.polling = true;
  state.readingPaused = false;
  lastSampleMs = -Infinity;
  sampleAfter = state.lastFrameT ?? -Infinity;
  breakBeforeSample = false;
  emit("journey");
  emit("connection");
  await checkpoint();
}

/**
 * Ends the trip. Returns it with `saved` = whether it reached the disk (when
 * not, the screen still shows its analysis from memory), or null when it was
 * too short to keep (it is then deleted).
 */
export async function endJourney(): Promise<{ meta: JourneyMeta; log: JourneyLog; saved: boolean } | null> {
  if (!active || discarding) return null;
  const trip = active;
  const { meta, log } = trip;
  const tooShort = log.rows.length < MIN_SAMPLES;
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
  meta.active = false;
  meta.endedAt = Date.now();
  meta.ethanolPercent = averageOf(log, "ethanol_percent");
  Object.assign(meta, trip.summary.snapshot());
  emit("journey");
  // Stop reading the extra parameters (keeps reading the dashboard's).
  if (state.polling) await api.setLive(readKeys(), true).catch(() => undefined);
  if (tooShort) return null;
  const saved = await persist(trip);
  return { meta, log, saved };
}

/** Live totals of the trip in progress. */
export function activeTotals() {
  return active?.summary.snapshot() ?? null;
}

function onFrame() {
  if (!active || discarding || !state.polling || !canReadTrip() || !tripProfileMatches()) return;
  // Monotonic clock for the pacing: a system clock set back would stop sampling.
  const tick = performance.now();
  if (tick - lastSampleMs < SAMPLE_EVERY_S * 1000 * 0.95) return;
  const now = Date.now();
  const v = recentValues(3, sampleAfter);
  const { meta, log } = active;
  // A parameter the trip needs that was not read when it started (the car
  // answered late): add its column.
  for (const k of journeyInputs(isSupported)) {
    if (log.keys.includes(k)) continue;
    log.keys.push(k);
  }
  if (!log.keys.some((k) => v[k] !== undefined)) return;
  lastSampleMs = tick;
  const newSegment = breakBeforeSample;
  if (newSegment) (log.breaks ??= []).push(log.rows.length);
  breakBeforeSample = false;
  const row = [(now - meta.startedAt) / 1000, fuelFlow(v) ?? null, ...log.keys.map((k) => v[k] ?? null)];
  log.rows.push(row);
  active.summary.add(row, log.keys, newSegment);
  if (now - lastSaveMs > SAVE_EVERY_MS) void checkpoint();
  emit("journey");
}

function pauseSampling(after = state.lastFrameT ?? -Infinity) {
  sampleAfter = after;
  breakBeforeSample = !!active?.log.rows.length;
}

function resumeIfNeeded() {
  if (!active || !tripProfileMatches() || !canReadTrip() || state.polling || state.readingPaused) return;
  const trip = active;
  const adapter = state.adapter;
  void api.setLive(readKeys(), true).then(() => {
    if (active !== trip || state.adapter !== adapter || !canReadTrip()) return;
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
      const lastMs = open.startedAt + lastT * 1000;
      if (Date.now() - lastMs > STALE_MS) {
        // A trip left open for days ends at its last recorded sample.
        Object.assign(open, summarize(log).snapshot(), { active: false, endedAt: lastMs, ethanolPercent: averageOf(log, "ethanol_percent") });
        if (log.rows.length < MIN_SAMPLES) await deleteJourney(open.id);
        else await saveJourney(open);
      } else {
        active = { meta: open, log, persisted: true, savedRows: log.rows.length, summary: summarize(log) };
        state.journeyActive = true;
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
  window.addEventListener("beforeunload", () => void checkpoint());
  resumeIfNeeded();
}
