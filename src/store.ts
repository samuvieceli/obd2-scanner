// Application state shared by all screens, with a tiny publish/subscribe.
import { calcInputs, isCalc } from "./calc";
import { journeyInputs } from "./journey";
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
import { isStringArray, readJson, writeJson } from "./storage";

export type Topic = "maker" | "connection" | "frame" | "findings" | "log" | "recording" | "live-keys" | "session" | "playback" | "trip" | "seek" | "alerts" | "profile" | "link" | "units" | "dtcs" | "journey" | "blackbox";

export interface Series {
  t: number[];
  v: number[];
}

const MAX_POINTS = 6000;
const MAX_LOG = 1500;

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

/**
 * Parameters the black box always reads besides the ones on the screen
 * (see blackbox.ts): together they explain most faults. Those the car lacks
 * are skipped.
 */
export const ESSENTIAL_KEYS = [
  "rpm",
  "speed",
  "coolant_temp",
  "engine_load",
  "throttle",
  "stft_b1",
  "ltft_b1",
  "intake_map",
  "maf",
  "intake_temp",
  "timing_advance",
  "battery_voltage",
];

function loadKeys(name: string): string[] | null {
  return readJson<string[] | null>(name, isStringArray, null);
}

const savedLiveKeys = loadKeys("liveKeys");

export const state = {
  connection: "disconnected" as "disconnected" | "connecting" | "connected",
  adapter: null as AdapterInfo | null,
  vehicleError: null as CmdError | null,
  /** Recovery or reconnection in progress, null when the link is fine. */
  link: null as LinkStatus | null,
  catalog: [] as PidMeta[],
  /** Manufacturer parameters of the car model chosen in the profile (maker.ts). */
  maker: new Map<string, MakerParam>(),
  liveKeys: savedLiveKeys ?? [...DEFAULT_KEYS],
  selectedKeys: loadKeys("selectedPanelKeys") ?? savedLiveKeys ?? [...DEFAULT_KEYS],
  selectedPanelActive: readJson("selectedPanelActive", (value): value is boolean => typeof value === "boolean", false),
  unavailableLiveKeys: new Set<string>(),
  /** Parameters chosen on the Charts screen; null = follow the dashboard. */
  chartKeys: loadKeys("chartKeys"),
  polling: false,
  /** The user pressed "Pause reading": opening the Live dashboard or the HUD
   *  does not start reading again until "Resume reading" (reset on connect). */
  readingPaused: false,
  rateHz: 0,
  latest: {} as Record<string, number>,
  /** Time of the last live frame, in seconds. */
  lastFrameT: undefined as number | undefined,
  minmax: {} as Record<string, [number, number]>,
  history: new Map<string, Series>(),
  findings: [] as Finding[],
  recording: { recording: false, frames: 0, marks: 0, lastFrames: 0, lastDurationS: 0, startedAtUnixMs: null } as RecordingStatus,
  logs: [] as { t: number; dir: LogEvent["dir"]; text: string }[],
  // Cached diagnostic reads, used by the report.
  dtcs: null as DtcReport | null,
  freeze: null as FreezeFrame | null,
  readiness: null as Readiness | null,
  mode06: null as TestResult[] | null,
  vehicle: null as VehicleInfo | null,
  ecus: null as EcuInfo[] | null,
  /** A recording opened from disk, shown on the Charts screen. */
  viewSession: null as { name: string; session: Session } | null,
  /** A recording being replayed as if it were live (see playback.ts). */
  playback: null as import("./playback").Playback | null,
  appVersion: "",
  /** Data folder beside the program (portable version), or null. */
  portableData: null as string | null,
  /** Frames of a recording recovered at start-up (interrupted last time). */
  recoveredFrames: null as number | null,
  /** Parameters the car stopped answering in the newest live frame. */
  lastDropped: [] as string[],
  /** A trip of the "Viagem" screen is being recorded (see journey-live.ts). */
  journeyActive: false,
  /** Parameters read only for a moment (the pre-trip check). */
  extraKeys: [] as string[],
  /** The black box is on (Settings): it adds ESSENTIAL_KEYS to the reading. */
  blackbox: true,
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

export function meta(key: string): PidMeta | undefined {
  const m = state.catalog.find((p) => p.key === key);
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
 * calibration, the VIN of a profile, the black box and the AI copies all skip it.
 */
export function isDemo(): boolean {
  return !!state.adapter?.transport.startsWith("Demo");
}

export function adapterIsCan(): boolean {
  return ["6", "7", "8", "9"].includes((state.adapter?.protocol_number ?? "").replace(/^A/, ""));
}

/** Keys the connected vehicle supports (battery voltage is read from the adapter). */
export function isSupported(key: string): boolean {
  if (state.playback) return state.playback.keys.includes(key);
  if (key === "battery_voltage") return true;
  if (isMakerKey(key)) return state.maker.has(key) && adapterIsCan();
  const m = meta(key);
  return !!m && !!state.adapter && state.adapter.supported_pids.includes(m.pid)
    && !state.adapter.unsupported_pid_keys?.includes(key);
}

/** A parameter the current session can still read. */
export function isLiveAvailable(key: string): boolean {
  return isSupported(key) && !state.unavailableLiveKeys.has(key);
}

/** True when live values are available: a connection or a replayed recording. */
export function hasLiveSource(): boolean {
  return state.connection === "connected" || !!state.playback;
}

/** Keys shown on the dashboard and HUD right now. */
export function displayKeys(): string[] {
  return state.playback ? state.playback.keys : state.liveKeys.filter(isLiveAvailable);
}

export function setLiveKeys(keys: string[]) {
  state.liveKeys = keys;
  writeJson("liveKeys", keys);
  emit("live-keys");
}

/** Save manual edits separately so ready-made panels can be used temporarily. */
export function setDashboardPanel(keys: string[], selected: boolean) {
  if (selected) state.selectedKeys = keys;
  // Persist the migrated selection before the first preset overwrites liveKeys.
  writeJson("selectedPanelKeys", state.selectedKeys);
  state.selectedPanelActive = selected;
  writeJson("selectedPanelActive", selected);
  setLiveKeys(keys);
}

/** Keeps the chart choice and makes sure those parameters are read too. */
export function setChartKeys(keys: string[] | null) {
  state.chartKeys = keys;
  try {
    if (keys) localStorage.setItem("chartKeys", JSON.stringify(keys));
    else localStorage.removeItem("chartKeys");
  } catch {
    /* ignore */
  }
}

/**
 * Everything the adapter must read: the dashboard parameters plus those
 * chosen only for the charts (for a calculated value, the ones it needs)
 * during a trip of the "Viagem" screen, what its analysis needs and, with
 * the black box on, the essential parameters.
 */
export function readKeys(): string[] {
  const out = state.liveKeys.filter(isLiveAvailable);
  for (const k of state.chartKeys ?? []) {
    const add = isCalc(k) ? (calcInputs(k, isSupported) ?? []) : isSupported(k) ? [k] : [];
    for (const a of add) if (!out.includes(a)) out.push(a);
  }
  if (state.journeyActive) for (const a of journeyInputs(isSupported)) if (!out.includes(a)) out.push(a);
  for (const a of state.extraKeys) if (isSupported(a) && !out.includes(a)) out.push(a);
  if (state.blackbox && !state.playback) for (const a of ESSENTIAL_KEYS) if (isSupported(a) && !out.includes(a)) out.push(a);
  return out.filter((key) => !state.unavailableLiveKeys.has(key));
}

/** Adds values computed by the app (see calc.ts) to the history at time `t` (s). */
export function pushCalculated(t: number, values: Record<string, number | undefined>) {
  for (const [k, v] of Object.entries(values)) {
    if (v === undefined || !Number.isFinite(v)) continue;
    addPoint(k, t, v);
  }
}

function addPoint(k: string, t: number, v: number) {
  // A damaged recording may hold null or NaN: skipped, like a missing value.
  if (typeof v !== "number" || !Number.isFinite(v)) return;
  state.latest[k] = v;
  const mm = state.minmax[k];
  state.minmax[k] = mm ? [Math.min(mm[0], v), Math.max(mm[1], v)] : [v, v];
  let s = state.history.get(k);
  if (!s) {
    s = { t: [], v: [] };
    state.history.set(k, s);
  }
  s.t.push(t);
  s.v.push(v);
  if (s.t.length > MAX_POINTS) {
    s.t.splice(0, s.t.length - MAX_POINTS);
    s.v.splice(0, s.v.length - MAX_POINTS);
  }
}

export function pushFrame(f: LiveFrame) {
  const t = f.t_ms / 1000;
  state.lastFrameT = t;
  for (const [k, v] of Object.entries(f.values)) addPoint(k, t, v);
  state.rateHz = f.rate_hz;
  state.lastDropped = f.dropped;
  emit("frame");
}

/**
 * Latest values that are still being read: those that came within `maxAgeS`
 * seconds of the latest frame. A value that stopped being read (a guided
 * test or the precise mode reads only a few, or the car stopped answering
 * it) is left out instead of repeating its last reading forever.
 */
export function recentValues(maxAgeS = 3): Record<string, number> {
  const out: Record<string, number> = {};
  const now = state.lastFrameT;
  if (now === undefined) return out;
  for (const [k, s] of state.history) {
    const n = s.t.length;
    if (n && s.t[n - 1] >= now - maxAgeS) out[k] = s.v[n - 1];
  }
  return out;
}

/**
 * Value to show on the big displays (HUD, mini window): undefined once the
 * reading stopped (link lost, reading paused), so an old speed is never
 * shown as if it were live. Replays show their own values.
 */
export function shownValue(key: string): number | undefined {
  if (!state.playback && (state.connection !== "connected" || !state.polling)) return undefined;
  return state.latest[key];
}

/** Value of `key` only if it came in the latest frame (not an old reading). */
export function freshValue(key: string): number | undefined {
  const s = state.history.get(key);
  if (!s || !s.t.length || s.t[s.t.length - 1] !== state.lastFrameT) return undefined;
  return s.v[s.v.length - 1];
}

export function pushLog(e: LogEvent) {
  state.logs.push({ t: Date.now(), dir: e.dir, text: e.text });
  if (state.logs.length > MAX_LOG) state.logs.splice(0, state.logs.length - MAX_LOG);
  emit("log");
}

export function resetLiveData() {
  state.lastDropped = [];
  state.latest = {};
  state.lastFrameT = undefined;
  state.minmax = {};
  state.history.clear();
  state.findings = [];
  state.dtcs = null;
  state.freeze = null;
  state.readiness = null;
  state.mode06 = null;
  state.vehicle = null;
  state.ecus = null;
}
