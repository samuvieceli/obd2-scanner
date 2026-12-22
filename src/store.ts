// Application state shared by all screens, with a tiny publish/subscribe.
import { calcInputs, isCalc } from "./calc";
import { FUEL_INPUTS, fuelInputs, mapOnly, valueMaxAge } from "./fuel-calculation";
import { sampleAges, sampleRpm } from "./playback-frame";
import { addExtreme, emptyExtremes } from "./extremes";
import { isDieselFuel, type FuelType } from "./fuels";
import { journeyInputs } from "./journey";
import type { HistoryEntry } from "./history";
import { prefs, profile } from "./prefs";
import { CHART_PRESETS, PRESETS, problemPanelKeys, type ChartPresetId, type PresetId, type ProblemId } from "./presets";
import type {
  AdapterInfo,
  CmdError,
  DtcReport,
  EcuInfo,
  Finding,
  FreezeFrame,
  LinkStatus,
  LiveFrame,
  LogEvent,
  MakerParam,
  PidMeta,
  Readiness,
  RecordingStatus,
  Session,
  TestResult,
  VehicleInfo,
} from "./api";
import { isStringArray, readJson, removeKey, writeJson } from "./storage";

export type Topic = "maker" | "connection" | "frame" | "findings" | "log" | "recording" | "live-keys" | "fuel-inputs" | "fuel-source" | "map-sample" | "session" | "playback" | "trip" | "seek" | "alerts" | "profile" | "link" | "units" | "dtcs" | "journey" | "journey-storage" | "history" | "car-save" | "test-state" | "prefs" | "quick-check" | "drive-summary" | "alert-rules" | "terminal";

export interface Series {
  t: number[];
  v: (number | null)[];
}

/** Live readings kept per parameter for the charts (older ones are dropped). */
export const MAX_POINTS = 6000;
const trimmedSeries = new WeakSet<Series>();
const MAX_LOG = 1500;
const FLOW_KEYS = new Set(FUEL_INPUTS.flatMap(({ keys }) => keys));
const deferredFuelKeys = new Set<string>();

export const DEFAULT_KEYS = [
  "rpm",
  "speed",
  "coolant_temp",
  "engine_load",
  "throttle",
  "stft_b1",
  "ltft_b1",
  "maf",
  "intake_temp",
  "o2_b1s1",
  "o2_b1s2",
  "battery_voltage",
];

function loadKeys(name: string): string[] | null {
  return readJson<string[] | null>(name, isStringArray, null);
}

const savedLiveKeys = loadKeys("liveKeys");
/** False until the person (or the first connection) has chosen a panel. */
let liveKeysChosen = savedLiveKeys !== null;

/** True once a panel was chosen: before that, the first car gets "Daily use". */
export function panelChosen(): boolean {
  return liveKeysChosen;
}

export const state = {
  connection: "disconnected" as "disconnected" | "connecting" | "connected",
  connectionId: 0,
  linkRevision: 0,
  vehicleEpoch: 0,
  identifyingVehicle: false,
  recheckingVehicle: false,
  /**
   * Whether what this connection produces may be saved: "pending" until the
   * car's profile is settled (VIN matched or the person answered), "saving"
   * into the active profile, "off" when the person chose not to save this car.
   */
  carSave: "pending" as "pending" | "saving" | "off",
  deletingProfile: false,
  adapter: null as AdapterInfo | null,
  vehicleError: null as CmdError | null,
  /** Recovery or reconnection in progress, null when the link is fine. */
  link: null as LinkStatus | null,
  catalog: [] as PidMeta[],
  /** Manufacturer parameters of the car model chosen in the profile (maker.ts). */
  maker: new Map<string, MakerParam>(),
  liveKeys: savedLiveKeys ?? [...DEFAULT_KEYS],
  dashboardPreset: readJson<PresetId | null>("dashboardPreset", (v): v is PresetId => typeof v === "string" && Object.hasOwn(PRESETS, v), null),
  selectedKeys: loadKeys("selectedPanelKeys") ?? savedLiveKeys ?? [...DEFAULT_KEYS],
  selectedPanelActive: readJson("selectedPanelActive", (value): value is boolean => typeof value === "boolean", false),
  savedPanelTitle: null as string | null,
  problemPanel: null as ProblemId | null,
  answeredLiveKeys: new Set<string>(),
  /** Parameters chosen on the Charts screen; null = follow the dashboard. */
  chartKeys: loadKeys("chartKeys"),
  chartPreset: readJson<ChartPresetId | null>("chartPreset", (v): v is ChartPresetId => typeof v === "string" && Object.hasOwn(CHART_PRESETS, v), null),
  polling: false,
  /** The user pressed "Pause reading": opening the Live dashboard or the HUD
   *  does not start reading again until "Resume reading" (reset on connect). */
  readingPaused: false,
  rateHz: 0,
  samplesPerSecond: 0,
  latest: {} as Record<string, number>,
  sampleTimes: {} as Record<string, number>,
  latestSources: {} as Record<string, number>,
  lastSpeedT: undefined as number | undefined,
  /** When the latest speed was really read, in seconds. Kept while frames of other sensors arrive. */
  speedReadT: undefined as number | undefined,
  preciseFrame: false,
  /** Time of the last live frame, in seconds. */
  lastFrameT: undefined as number | undefined,
  minmax: emptyExtremes(),
  history: new Map<string, Series>(),
  findings: [] as Finding[],
  recording: {
    recording: false, frames: 0, marks: 0, lastFrames: 0, lastDurationS: 0, startedAtUnixMs: null,
    activeId: null, lastId: null, lastHistoryVehicle: null, lastStartedAtUnixMs: null, lastEndedAtUnixMs: null,
    lastCaptureDurationMs: null, historyError: null, events: [],
  } as RecordingStatus,
  logs: [] as { t: number; dir: LogEvent["dir"]; text: string }[],
  // Cached diagnostic reads, used by the report.
  dtcs: null as DtcReport | null,
  freeze: null as FreezeFrame | null,
  readiness: null as Readiness | null,
  mode06: null as TestResult[] | null,
  vehicle: null as VehicleInfo | null,
  ecus: null as EcuInfo[] | null,
  /** A recording opened from disk, shown on the Charts screen. */
  viewSession: null as { name: string; session: Session; archive?: HistoryEntry; report?: import("./api").RecordingReport } | null,
  /** A recording being replayed as if it were live (see playback.ts). */
  playback: null as import("./playback").Playback | null,
  appVersion: "",
  /** Data folder beside the program (portable version), or null. */
  portableData: null as string | null,
  /** Parameters that reached the failure limit in the newest live frame. */
  lastDeferred: [] as string[],
  /** A trip of the "Viagem" screen is being recorded (see journey-live.ts). */
  journeyActive: false,
  journeyFuel: null as { profileId: string; fuel: FuelType } | null,
  /** Parameters read only for a moment (the pre-trip check). */
  extraKeys: [] as string[],
  /** What the guided test on screen reads (see focusPolling); null when none. */
  testFocus: null as { keys: string[]; withTrip: boolean } | null,
  /** Demo only: the virtual engine is stopped (ATSIMOFF). */
  demoEngineOff: false,
};

const subs = new Map<Topic, Set<() => void>>();

export function on(topic: Topic, f: () => void): () => void {
  if (!subs.has(topic)) subs.set(topic, new Set());
  subs.get(topic)!.add(f);
  return () => subs.get(topic)!.delete(f);
}

export function emit(topic: Topic) {
  subs.get(topic)?.forEach((f) => {
    try {
      f();
    } catch (e) {
      console.error(e);
    }
  });
}

let catalogRef: PidMeta[] | null = null;
let catalogIndex = new Map<string, PidMeta>();

export function meta(key: string): PidMeta | undefined {
  if (catalogRef !== state.catalog || catalogIndex.size !== state.catalog.length) {
    catalogRef = state.catalog;
    catalogIndex = new Map(state.catalog.map((p) => [p.key, p]));
  }
  const m = catalogIndex.get(key);
  if (m) return m;
  const p = state.maker.get(key);
  return p && { pid: 0, key, unit: p.unit, min: p.min, max: p.max, category: "vehicle" };
}

/** Manufacturer parameter keys (`mfr_corolla_eot`). */
export const isMakerKey = (key: string) => key.startsWith("mfr_");

/** CAN protocols (6-9): the only ones manufacturer parameters are read on. */
/**
 * The virtual car (Connection → Demo). Nothing it produces may become the
 * history of a real car: trip meters, saved drives and trips, pump
 * calibration, the VIN of a profile and the history all skip it.
 */
export function isDemo(): boolean {
  return !!state.adapter?.transport.startsWith("Demo");
}

/**
 * Nothing this connection produces is kept: the demo, a car whose profile is
 * not settled yet, or one the person chose not to save. While disconnected it
 * is false, so the screens show the active profile's own data.
 */
export function notSaving(): boolean {
  return isDemo() || (state.connection === "connected" && state.carSave !== "saving");
}

export function adapterIsCan(): boolean {
  return ["6", "7", "8", "9"].includes((state.adapter?.protocol_number ?? "").replace(/^A/, ""));
}

export function supportStatus(key: string): "supported" | "unsupported" | "unconfirmed" {
  return state.playback
    ? (state.playback.keys.includes(key) ? "supported" : "unsupported")
    : vehicleSupportStatus(key);
}

function vehicleSupportStatus(key: string): ReturnType<typeof supportStatus> {
  if (key === "battery_voltage") return "supported";
  if (isMakerKey(key)) {
    if (!state.maker.has(key) || !adapterIsCan()) return "unsupported";
    return state.answeredLiveKeys.has(key) ? "supported" : "unconfirmed";
  }
  const m = meta(key);
  const a = state.adapter;
  if (!m || !a || a.unsupported_pid_keys?.includes(key)) return "unsupported";
  const unconfirmed = a.unconfirmed_pid_keys?.includes(key)
    || (!a.supported_pids.includes(m.pid) && a.unconfirmed_pid_from != null && m.pid >= a.unconfirmed_pid_from);
  if (unconfirmed) return state.answeredLiveKeys.has(key) ? "supported" : "unconfirmed";
  return a.supported_pids.includes(m.pid) ? "supported" : "unsupported";
}

export function isSupported(key: string): boolean {
  return supportStatus(key) === "supported";
}

/** An explicitly selected parameter can be tried while support is unconfirmed. */
export function isLiveAvailable(key: string): boolean {
  return supportStatus(key) !== "unsupported";
}

/** Polling may be paused while the support catalogue remains usable. */
export function vehicleParametersReady(): boolean {
  return state.connection === "connected" && !!state.adapter && !state.vehicleError && !state.link && !state.playback;
}

export function confirmedParameterKeys(): string[] {
  if (!vehicleParametersReady()) return [];
  return [...new Set(["battery_voltage", ...state.catalog.map((item) => item.key), ...state.maker.keys()])].filter(isSupported);
}

export function needsMapProbe(): boolean {
  const p = profile();
  return vehicleParametersReady() && !p.enginePromptSeen && p.fuelMethod !== "pid" && p.fuelMethod !== "maf"
    && mapOnly(vehicleSupportStatus) && !notSaving();
}

/** True when live values are available: a connection or a replayed recording. */
export function hasLiveSource(): boolean {
  return state.connection === "connected" || !!state.playback;
}

/** True while the connected vehicle is able to send live readings. */
export function hasLiveReadings(): boolean {
  return state.connection === "connected" && state.polling && !state.recheckingVehicle && !state.link && !state.vehicleError;
}

/** Saved layouts keep explicit choices, even before this connection confirms them. */
export function dashboardAllowsUnconfirmed(): boolean {
  return state.selectedPanelActive || state.savedPanelTitle !== null
    || (liveKeysChosen && state.dashboardPreset === null && prefs().savedPanels.some(({ keys }) =>
      keys.length === state.liveKeys.length && keys.every((key, index) => key === state.liveKeys[index])));
}

function selectedLiveKeys(): string[] {
  return state.liveKeys.filter(dashboardAllowsUnconfirmed() ? isLiveAvailable : isSupported);
}

/** Keys shown on the dashboard and HUD right now. */
export function displayKeys(): string[] {
  if (state.playback) return state.playback.keys;
  return state.problemPanel ? problemPanelKeys(state.problemPanel, isSupported) : selectedLiveKeys();
}

/** Focus is temporary and leaves both saved dashboard selections intact. */
export function setProblemPanel(id: ProblemId | null) {
  if (state.problemPanel === id) return;
  state.problemPanel = id;
  invalidateLiveReadings();
  emit("live-keys");
}

export function setLiveKeys(keys: string[], preset: PresetId | null = null) {
  liveKeysChosen = true;
  state.liveKeys = keys;
  state.dashboardPreset = preset;
  if (!isDemo()) {
    writeJson("liveKeys", keys);
    if (preset) writeJson("dashboardPreset", preset);
    else removeKey("dashboardPreset");
  }
  emit("live-keys");
}

/** Save manual edits separately so ready-made panels can be used temporarily. */
export function setDashboardPanel(keys: string[], selected: boolean, savedTitle: string | null = null, preset: PresetId | null = null) {
  state.savedPanelTitle = savedTitle;
  setProblemPanel(null);
  if (selected) state.selectedKeys = keys;
  // Persist the migrated selection before the first preset overwrites liveKeys.
  if (!isDemo()) writeJson("selectedPanelKeys", state.selectedKeys);
  state.selectedPanelActive = selected;
  if (!isDemo()) writeJson("selectedPanelActive", selected);
  setLiveKeys(keys, preset);
}

/** Keeps the chart choice and makes sure those parameters are read too. */
export function setChartKeys(keys: string[] | null, preset: ChartPresetId | null = null) {
  state.chartKeys = keys;
  state.chartPreset = preset;
  if (isDemo()) return;
  if (keys) writeJson("chartKeys", keys);
  else removeKey("chartKeys");
  if (preset) writeJson("chartPreset", preset);
  else removeKey("chartPreset");
}

/**
 * The focus panel replaces the normal polling list. A trip in progress or
 * a pre-trip check needs its own data and takes priority. A guided test reads
 * only its own values, whoever asks for the list; a test made while driving
 * (`withTrip`) also keeps what the trip and the trip computer need.
 */
export function readKeys(includeJourney = state.journeyActive && (!state.journeyFuel || state.journeyFuel.profileId === profile().id)): string[] {
  const supports = (key: string) => vehicleSupportStatus(key) === "supported";
  const available = (key: string) => vehicleSupportStatus(key) !== "unsupported";
  const focus = state.testFocus;
  if (focus && !focus.withTrip) return [...focus.keys];
  if (!focus && state.problemPanel && !includeJourney) {
    return state.extraKeys.length ? state.extraKeys.filter(supports) : problemPanelKeys(state.problemPanel, supports);
  }
  const out = new Set(focus ? focus.keys : state.liveKeys.filter(dashboardAllowsUnconfirmed() ? available : supports));
  if (!focus && needsMapProbe()) {
    for (const key of FUEL_INPUTS[2].keys) out.add(key);
    // The question about the engine waits for the car to be stopped.
    if (supports("speed")) out.add("speed");
  }
  const fuel = profile().fuel;
  const journeyFuel = state.journeyFuel?.fuel ?? fuel;
  const estimates = !isDieselFuel(fuel);
  let liveFuelRequested = prefs().tripComputer;
  for (const k of focus ? [] : state.chartKeys ?? []) {
    const add = isCalc(k) ? (calcInputs(k, supports, estimates) ?? []) : available(k) ? [k] : [];
    if (isCalc(k) && add.length) liveFuelRequested = true;
    for (const a of add) out.add(a);
  }
  if (includeJourney) for (const a of journeyInputs(supports, !isDieselFuel(journeyFuel), journeyFuel === "auto")) out.add(a);
  for (const a of state.extraKeys) if (supports(a)) out.add(a);
  if (liveFuelRequested || includeJourney) {
    const useAir = (liveFuelRequested && estimates) || (includeJourney && !isDieselFuel(journeyFuel));
    const useEthanol = (liveFuelRequested && fuel === "auto") || (includeJourney && journeyFuel === "auto");
    const flow = fuelInputs(supports, useAir);
    const fallback = fuelInputs((key) => supports(key) && !deferredFuelKeys.has(key), useAir);
    for (const key of flow?.keys ?? []) out.add(key);
    // Keep the preferred source for the worker's slow retry while requesting
    // one fallback. Stop the extra requests when the preferred source recovers.
    for (const key of fallback?.keys ?? []) out.add(key);
    if (prefs().tripComputer && supports("speed")) out.add("speed");
    // The RPM tells a stop in traffic from the key left on with the engine off (trips.ts).
    if (prefs().tripComputer && supports("rpm")) out.add("rpm");
    // Air-based estimates need the load to tell the fuel cut-off while slowing down.
    if (fallback && fallback.method !== "pid" && supports("engine_load")) out.add("engine_load");
    if (fallback && fallback.method !== "pid" && useEthanol && supports("ethanol_percent")) out.add("ethanol_percent");
  }
  if (available("closed_loop_b1") && [...out].some((key) => /^(stft|ltft)_b[12]$/.test(key))) {
    out.add("closed_loop_b1");
  }
  return [...out];
}

/** Adds values computed by the app (see calc.ts) to the history at time `t` (s). */
export function pushCalculated(t: number, values: Record<string, number | undefined>) {
  for (const [k, v] of Object.entries(values)) {
    if (v === undefined || !Number.isFinite(v)) {
      addGap(k, t);
    } else {
      addPoint(k, t, v);
    }
  }
}

function addPoint(k: string, t: number, v: number, rpm = state.latest.rpm, readAt = t) {
  // A damaged recording may hold null or NaN: skipped, like a missing value.
  if (typeof v !== "number" || !Number.isFinite(v)) return;
  state.latest[k] = v;
  state.sampleTimes[k] = readAt;
  addExtreme(state.minmax, k, v, rpm);
  let s = state.history.get(k);
  if (!s) {
    s = { t: [], v: [] };
    state.history.set(k, s);
  }
  appendPoint(s, t, v);
}

function addGap(key: string, t: number) {
  delete state.latest[key];
  delete state.sampleTimes[key];
  delete state.latestSources[key];
  const s = state.history.get(key);
  if (s && s.v.at(-1) !== null) appendPoint(s, t, null);
}

function appendPoint(s: Series, t: number, v: number | null) {
  s.t.push(t);
  s.v.push(v);
  if (s.t.length > MAX_POINTS + 512) {
    s.t.splice(0, s.t.length - MAX_POINTS);
    s.v.splice(0, s.v.length - MAX_POINTS);
    trimmedSeries.add(s);
  }
}

/** Whether this live series already lost its oldest readings to MAX_POINTS (I-3). */
export function historyTrimmed(s: Series | undefined): boolean {
  return !!s && trimmedSeries.has(s);
}

export function pushFrame(f: LiveFrame) {
  const t = f.t_ms / 1000;
  const previous = state.lastFrameT;
  if (previous !== undefined && t - previous > 10) {
    for (const key of Object.keys(state.latest)) addGap(key, previous + 0.0001);
  }
  const ages = sampleAges(f);
  state.lastFrameT = t;
  state.lastSpeedT = f.values.speed === undefined ? undefined : (f.t_ms - (Number.isFinite(ages.speed) ? ages.speed : 0)) / 1000;
  if (state.lastSpeedT !== undefined) state.speedReadT = state.lastSpeedT;
  if (f.precise && !state.preciseFrame) {
    for (const key of Object.keys(state.latest)) if (key !== "speed") addGap(key, t);
  }
  state.preciseFrame = f.precise === true;
  for (const key of f.missing) addGap(key, t);
  const previousRpm = state.latest.rpm;
  let supportChanged = false;
  const adapter = state.adapter;
  const hasUnknownPids = adapter?.unconfirmed_pid_from != null || !!adapter?.unconfirmed_pid_keys?.length;
  let fuelInputsChanged = false;
  if (!state.playback) {
    for (const key of f.deferred) {
      if (!FLOW_KEYS.has(key) || deferredFuelKeys.has(key)) continue;
      deferredFuelKeys.add(key);
      fuelInputsChanged = true;
    }
  }
  for (const [key, value] of Object.entries(f.values)) {
    if (!state.playback && Number.isFinite(value) && deferredFuelKeys.delete(key)) fuelInputsChanged = true;
    if (!state.playback && (hasUnknownPids || isMakerKey(key)) && Number.isFinite(value)
        && supportStatus(key) === "unconfirmed") {
      state.answeredLiveKeys.add(key);
      supportChanged = true;
    }
    const source = f.sources?.[key];
    if (source === undefined) delete state.latestSources[key];
    else state.latestSources[key] = source;
    addPoint(key, t, value, sampleRpm(f, ages, key, previousRpm), (f.t_ms - (ages[key] ?? 0)) / 1000);
  }
  state.rateHz = f.rate_hz;
  state.samplesPerSecond = f.samples_per_s ?? 0;
  state.lastDeferred = f.deferred;
  emit("frame");
  if (supportChanged) emit("live-keys");
  if (fuelInputsChanged) emit("fuel-inputs");
}

export function invalidateLiveReadings() {
  if (state.playback || state.lastFrameT === undefined) return;
  const t = state.lastFrameT + 0.0001;
  for (const key of Object.keys(state.latest)) addGap(key, t);
  state.rateHz = 0;
  state.samplesPerSecond = 0;
  state.lastDeferred = [];
}

/**
 * Latest values that are still being read: those that came within `maxAgeS`
 * seconds of the latest frame. A value that stopped being read (a guided
 * test or the precise mode reads only a few, or the car stopped answering
 * it) is left out instead of repeating its last reading forever.
 */
export function recentValues(maxAgeS: number | ((key: string) => number) = 3, afterT = -Infinity): Record<string, number> {
  const out: Record<string, number> = {};
  const now = state.lastFrameT;
  if (now === undefined) return out;
  for (const [k, s] of state.history) {
    const n = s.t.length;
    const value = s.v[n - 1];
    const age = typeof maxAgeS === "function" ? maxAgeS(k) : maxAgeS;
    const at = state.sampleTimes[k] ?? s.t[n - 1];
    if (n && value != null && at >= now - age && at > afterT) out[k] = value;
  }
  return out;
}

export function recentValue(key: string, maxAgeS = 3): number | undefined {
  const at = state.sampleTimes[key];
  if (at === undefined || state.lastFrameT === undefined || state.lastFrameT - at > maxAgeS) return;
  return state.latest[key];
}

export const recentFuelValues = (afterT = -Infinity) => recentValues(valueMaxAge, afterT);

/**
 * Value to show on the big displays (HUD, mini window): undefined once the
 * reading stopped (link lost, reading paused), so an old speed is never
 * shown as if it were live. Replays show their own values.
 */
export function shownValue(key: string): number | undefined {
  if (!state.playback && !hasLiveReadings()) return undefined;
  return state.latest[key];
}

/** Value of `key` only if it came in the latest frame (not an old reading). */
export function freshValue(key: string): number | undefined {
  const s = state.history.get(key);
  if (!s || !s.t.length || s.t[s.t.length - 1] !== state.lastFrameT) return undefined;
  return s.v[s.v.length - 1] ?? undefined;
}

let trafficConnection = state.connectionId;
let trafficRevision = state.linkRevision;
let trafficEpoch = state.vehicleEpoch;

export function clearTraffic() {
  state.logs.length = 0;
  emit("log");
}

function syncTraffic() {
  if (trafficConnection === state.connectionId && trafficRevision === state.linkRevision &&
      trafficEpoch === state.vehicleEpoch && state.connection !== "disconnected") return;
  trafficConnection = state.connectionId;
  trafficRevision = state.linkRevision;
  trafficEpoch = state.vehicleEpoch;
  clearTraffic();
}
on("connection", syncTraffic);
on("link", syncTraffic);

export function pushLog(e: LogEvent) {
  if (e.connectionId !== state.connectionId || state.connection === "disconnected" ||
      (state.connection !== "connecting" && e.linkRevision !== state.linkRevision)) return;
  syncTraffic();
  state.logs.push({ t: Date.now(), dir: e.dir, text: e.text });
  if (state.logs.length > MAX_LOG + 256) state.logs.splice(0, state.logs.length - MAX_LOG);
  emit("log");
}

export function resetDisplayedReadings() {
  state.rateHz = 0;
  state.samplesPerSecond = 0;
  state.lastDeferred = [];
  state.latest = {};
  state.sampleTimes = {};
  state.lastFrameT = undefined;
  state.lastSpeedT = undefined;
  state.speedReadT = undefined;
  state.preciseFrame = false;
  state.latestSources = {};
  state.minmax = emptyExtremes();
  state.history.clear();
  state.findings = [];
}

const activeTests = new Set<string>();

export function setTestActive(id: string, active: boolean) {
  const before = activeTests.size > 0;
  if (active) activeTests.add(id);
  else activeTests.delete(id);
  if ((activeTests.size > 0) !== before) emit("test-state");
}

export function hasActiveTest(): boolean {
  return activeTests.size > 0;
}

export function resetLiveData() {
  state.vehicleEpoch++;
  syncTraffic();
  resetDisplayedReadings();
  state.answeredLiveKeys.clear();
  deferredFuelKeys.clear();
  state.dtcs = null;
  state.freeze = null;
  state.readiness = null;
  state.mode06 = null;
  state.vehicle = null;
  state.ecus = null;
  emit("dtcs");
}
