// Replays a saved recording as if it were live data: the dashboard, HUD and
// charts show it exactly like a real connection, with play/pause, speed and
// a position slider. Everything runs in the UI; the adapter is not used.
import { api, type AutoEvent, type Session } from "./api";
import { emit, pushFrame, resetDisplayedReadings, state } from "./store";
import { addExtreme, copyExtremes, emptyExtremes, type Extremes } from "./extremes";
import { sampleAges, sampleRpm } from "./playback-frame";
import { playbackFaults } from "./playback-faults";

const TICK_MS = 50;
const DERIVED = ["calc_fuel_flow", "calc_economy"] as const;
const FINDINGS_WINDOW_MS = 120_000;
const CHECKPOINT_INTERVAL_MS = 10_000;
const FRAMES_PER_TICK = 256;
const MAX_CONSUMER_CHECKPOINTS = 600;
export const SPEEDS = [0.5, 1, 2, 4, 8];

export interface PlaybackCheckpoint {
  idx: number;
  tMs: number;
  latest: Record<string, number>;
  latestSources: Record<string, number>;
  lastValid: Record<string, { t: number; v: number; readAt: number }>;
  missing: string[];
  minmax: Extremes;
  lastFrameT: number | undefined;
  lastSpeedT: number | undefined;
  speedReadT: number | undefined;
  preciseFrame: boolean;
  sampleCount: number;
  restore?: (() => void)[];
}

export interface Playback {
  name: string;
  session: Session;
  /** Next frame to emit. */
  idx: number;
  /** Current position in milliseconds since the start of the recording. */
  posMs: number;
  durationMs: number;
  playing: boolean;
  speed: number;
  keys: string[];
  faults: AutoEvent[];
  /** Index of the fault displayed while paused. */
  faultIndex: number | null;
  nextFault: number;
  checkpoints: PlaybackCheckpoint[];
  /** One pair per visited frame, shared across checkpoints. NaN represents a gap. */
  derived: Float64Array[];
  nextCheckpoint: number;
  rebuild?: boolean;
  findingsStatus: "pending" | "ready" | "unavailable";
}

// Capture each consumer only as playback actually reaches a checkpoint.
// Restore runs after the common seek reset and before emitting the remaining frames.
const consumers = new Set<() => () => void>();
export function checkpointState(capture: () => () => void) {
  consumers.add(capture);
  return () => consumers.delete(capture);
}

export function playbackTimeMs(t = state.lastFrameT ?? 0) {
  return state.playback ? (state.playback.session?.started_at_unix_ms ?? 0) + Math.round(t * 1000) : Date.now();
}

let timer = 0;
let lastTickAt = 0;
let seeking = false;
let seekFrame = 0;

/** True while a jump re-sends the frames up to the new position. */
export function isSeeking(): boolean {
  return seeking;
}
let lastFindingsAt = 0;

function rateOf(s: Session): number {
  const n = s.frames.length;
  if (n < 2) return 0;
  const span = (s.frames[n - 1].t_ms - s.frames[0].t_ms) / 1000;
  return span > 0 ? Math.round(((n - 1) / span) * 10) / 10 : 0;
}

function emitUpTo(p: Playback, ms: number, rate: number, maxFrames = FRAMES_PER_TICK): boolean {
  const frames = p.session.frames;
  const stop = Math.min(frames.length, p.idx + maxFrames);
  while (p.idx < stop && frames[p.idx].t_ms <= ms) {
    const cp = p.checkpoints[p.nextCheckpoint];
    if (cp?.idx === p.idx) {
      const stride = Math.ceil(p.checkpoints.length / MAX_CONSUMER_CHECKPOINTS);
      if (!p.rebuild && p.nextCheckpoint % stride === 0 && !cp.restore) {
        cp.restore = Array.from(consumers, (capture) => capture());
        // Derived peaks are available only after replay, not in the raw frame index.
        cp.minmax = copyExtremes(state.minmax);
      }
      p.nextCheckpoint++;
    }
    const f = frames[p.idx++];
    pushFrame({
      t_ms: f.t_ms, speed_age_ms: f.speed_age_ms, sample_ages_ms: f.sample_ages_ms, values: f.values, sources: f.sources,
      missing: f.missing ?? [],
      precise: f.precise, deferred: [], rate_hz: rate,
    });
    const idx = p.idx - 1;
    const block = p.derived[Math.floor(idx / FRAMES_PER_TICK)] ??= new Float64Array(FRAMES_PER_TICK * DERIVED.length);
    const offset = idx % FRAMES_PER_TICK * DERIVED.length;
    block[offset] = state.latest.calc_fuel_flow ?? NaN;
    block[offset + 1] = state.latest.calc_economy ?? NaN;
  }
  return p.idx >= frames.length || frames[p.idx].t_ms > ms;
}

/** Build lightweight state checkpoints every CHECKPOINT_INTERVAL_MS for fast backward seeks. */
function buildCheckpoints(session: Session): PlaybackCheckpoint[] {
  const frames = session.frames;
  const latest: Record<string, number> = {};
  const latestSources: Record<string, number> = {};
  const lastValid: Record<string, { t: number; v: number; readAt: number }> = {};
  const missingSet = new Set<string>();
  const minmax = emptyExtremes();
  let lastFrameT: number | undefined;
  let lastSpeedT: number | undefined;
  let speedReadT: number | undefined;
  let preciseFrame = false;
  let sampleCount = 0;

  const snapshot = (idx: number, tMs: number): PlaybackCheckpoint => ({
    idx,
    tMs,
    latest: { ...latest },
    latestSources: { ...latestSources },
    lastValid: { ...lastValid },
    missing: [...missingSet],
    minmax: copyExtremes(minmax),
    lastFrameT,
    lastSpeedT,
    speedReadT,
    preciseFrame,
    sampleCount,
  });

  const out: PlaybackCheckpoint[] = [];
  let nextMs = 0;
  for (let i = 0; i < frames.length; i++) {
    const f = frames[i];
    if (f.t_ms >= nextMs) {
      out.push(snapshot(i, nextMs));
      nextMs = (Math.floor(f.t_ms / CHECKPOINT_INTERVAL_MS) + 1) * CHECKPOINT_INTERVAL_MS;
    }
    const t = f.t_ms / 1000;
    if (lastFrameT !== undefined && t - lastFrameT > 10) {
      for (const key of Object.keys(latest)) {
        delete latest[key];
        delete latestSources[key];
        missingSet.add(key);
      }
    }
    const ages = sampleAges(f);
    lastFrameT = t;
    lastSpeedT = f.values.speed === undefined ? undefined : Math.max(0, f.t_ms - (ages.speed ?? 0)) / 1000;
    if (lastSpeedT !== undefined) speedReadT = lastSpeedT;
    const wasPrecise = preciseFrame;
    preciseFrame = f.precise === true;
    const missing = new Set(f.missing);
    if (f.precise && !wasPrecise) {
      for (const key of Object.keys(latest)) if (key !== "speed") missing.add(key);
    }
    for (const key of missing) {
      delete latest[key];
      delete latestSources[key];
      if (lastValid[key]) missingSet.add(key);
    }
    const previousRpm = latest.rpm;
    for (const [key, value] of Object.entries(f.values)) {
      const source = f.sources?.[key];
      if (source === undefined) delete latestSources[key];
      else latestSources[key] = source;
      if (typeof value === "number" && Number.isFinite(value)) {
        latest[key] = value;
        lastValid[key] = { t, v: value, readAt: (f.t_ms - (ages[key] ?? 0)) / 1000 };
        missingSet.delete(key);
        addExtreme(minmax, key, value, sampleRpm(f, ages, key, previousRpm));
        sampleCount++;
      }
    }
  }
  if (!out.length) out.push(snapshot(0, 0));
  return out;
}

function findCheckpoint(p: Playback, targetMs: number): number {
  const cps = p.checkpoints;
  let lo = 0;
  let hi = cps.length - 1;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (cps[mid].tMs <= targetMs) lo = mid;
    else hi = mid - 1;
  }
  // A forward jump can be cancelled before it reaches its requested position.
  while (lo > 0 && !cps[lo].restore) lo--;
  return lo;
}

function restoreCheckpoint(p: Playback, cp: PlaybackCheckpoint, rate: number) {
  resetDisplayedReadings();
  p.idx = cp.idx;
  state.latest = { ...cp.latest };
  state.latestSources = { ...cp.latestSources };
  state.minmax = copyExtremes(cp.minmax);
  state.lastFrameT = cp.lastFrameT;
  state.lastSpeedT = cp.lastSpeedT;
  state.speedReadT = cp.speedReadT;
  state.preciseFrame = cp.preciseFrame;
  state.rateHz = cp.idx > 0 ? rate : 0;

  if (cp.idx === 0) return;
  const start = Math.max(0, cp.idx - 6000);
  const frames = p.session.frames;
  let prevT: number | undefined;
  let prevPrecise = false;
  for (let i = start; i < cp.idx; i++) {
    const f = frames[i];
    const t = f.t_ms / 1000;
    if (prevT !== undefined && t - prevT > 10) {
      for (const s of state.history.values()) {
        if (s.v.at(-1) !== null) {
          s.t.push(prevT + 0.0001);
          s.v.push(null);
        }
      }
    }
    prevT = t;
    const missing = new Set(f.missing);
    if (f.precise && !prevPrecise) {
      for (const [key, s] of state.history) {
        if (key !== "speed" && s.v.at(-1) !== null) missing.add(key);
      }
    }
    prevPrecise = f.precise === true;
    const block = p.derived[Math.floor(i / FRAMES_PER_TICK)];
    const offset = i % FRAMES_PER_TICK * DERIVED.length;
    for (let j = 0; j < DERIVED.length; j++) {
      const key = DERIVED[j];
      const value = block[offset + j];
      if (!Number.isFinite(value)) {
        missing.add(key);
        continue;
      }
      let series = state.history.get(key);
      if (!series) {
        series = { t: [], v: [] };
        state.history.set(key, series);
      }
      series.t.push(t);
      series.v.push(value);
      if (i === cp.idx - 1) {
        state.latest[key] = value;
        state.sampleTimes[key] = t;
      }
    }
    for (const key of missing) {
      const s = state.history.get(key);
      if (s && s.v.at(-1) !== null) {
        s.t.push(t);
        s.v.push(null);
      }
    }
    for (const [key, value] of Object.entries(f.values)) {
      if (typeof value !== "number" || !Number.isFinite(value)) continue;
      let s = state.history.get(key);
      if (!s) {
        s = { t: [], v: [] };
        state.history.set(key, s);
      }
      s.t.push(t);
      s.v.push(value);
      if (s.t.length > 6000) {
        s.t.splice(0, s.t.length - 6000);
        s.v.splice(0, s.v.length - 6000);
      }
    }
  }
  const missingSet = new Set(cp.missing);
  for (const [key, lv] of Object.entries(cp.lastValid)) {
    if (!missingSet.has(key)) state.sampleTimes[key] = lv.readAt;
    if (!state.history.has(key)) {
      const s: { t: number[]; v: (number | null)[] } = { t: [lv.t], v: [lv.v] };
      if (missingSet.has(key)) {
        s.t.push(cp.lastFrameT ?? lv.t);
        s.v.push(null);
      }
      state.history.set(key, s);
    }
  }
}

let findingsSeq = 0;

function invalidateFindings(p: Playback) {
  ++findingsSeq;
  state.findings = [];
  p.findingsStatus = "pending";
  emit("findings");
}

async function refreshFindings(p: Playback) {
  const frames = p.session.frames;
  const end = p.idx;
  let start = end;
  let samples = 0;
  while (start > 0 && end - start < 4096 && frames[end - 1].t_ms - frames[start - 1].t_ms <= FINDINGS_WINDOW_MS) {
    samples += Object.keys(frames[start - 1].values).length;
    if (samples > 65_536) break;
    start--;
  }
  const seq = ++findingsSeq;
  try {
    const found = await api.interpretFrames(frames.slice(start, end));
    // A later request (a jump while dragging) or the end of playback wins.
    if (seq !== findingsSeq || state.playback !== p) return;
    p.findingsStatus = "ready";
    state.findings = found;
    emit("findings");
  } catch {
    if (seq !== findingsSeq || state.playback !== p) return;
    p.findingsStatus = "unavailable";
    state.findings = [];
    emit("findings");
  }
}

function tick() {
  const p = state.playback;
  if (!p || !p.playing || seeking) return;
  const now = performance.now();
  const next = p.faults[p.nextFault];
  p.posMs = Math.min(p.durationMs, p.posMs + (now - lastTickAt) * p.speed, next?.t_ms ?? Infinity);
  lastTickAt = now;
  const caughtUp = emitUpTo(p, p.posMs, rateOf(p.session));
  if (caughtUp && next?.t_ms === p.posMs) {
    p.playing = false;
    p.faultIndex = p.nextFault;
    advanceFaults(p, p.posMs);
  } else if (caughtUp && p.posMs >= p.durationMs) {
    p.playing = false;
  }
  if (now - lastFindingsAt > 1000 || !p.playing) {
    lastFindingsAt = now;
    void refreshFindings(p);
  }
  emit("playback");
}

export function startPlayback(name: string, session: Session) {
  stopPlayback(false);
  resetDisplayedReadings();
  const keys = recordingKeys(session);
  const faults = playbackFaults(session);
  state.playback = {
    name,
    session,
    idx: 0,
    posMs: 0,
    durationMs: recordingDurationMs(session, faults),
    playing: true,
    speed: 1,
    keys,
    faults,
    faultIndex: null,
    nextFault: 0,
    checkpoints: buildCheckpoints(session),
    derived: [],
    nextCheckpoint: 1,
    findingsStatus: "pending",
  };
  lastFindingsAt = -Infinity;
  invalidateFindings(state.playback);
  emit("seek");
  emit("playback");
  emitUpTo(state.playback, 0, rateOf(session));
  lastTickAt = performance.now();
  timer = window.setInterval(tick, TICK_MS);
  emit("live-keys");
}

export function recordingDurationMs(session: Session, faults = playbackFaults(session)): number {
  let end = Math.max(0, session.frames.at(-1)?.t_ms ?? 0, faults.at(-1)?.t_ms ?? 0);
  for (const mark of session.marks ?? []) if (Number.isFinite(mark) && mark > end) end = mark;
  return end;
}

export function recordingKeys(session: Session): string[] {
  if (session.frameKeys) return session.frameKeys;
  const keys = new Set<string>();
  for (const frame of session.frames) for (const key of Object.keys(frame.values)) keys.add(key);
  return [...keys];
}

export function stopPlayback(notify = true) {
  if (timer) clearInterval(timer);
  timer = 0;
  cancelAnimationFrame(seekFrame);
  seekFrame = 0;
  seeking = false;
  if (!state.playback) return;
  state.playback = null;
  resetDisplayedReadings();
  if (notify) {
    emit("playback");
    emit("live-keys");
    emit("findings");
    emit("frame");
  }
}

export function togglePlay() {
  const p = state.playback;
  if (!p) return;
  if (!p.playing) {
    if (p.posMs >= p.durationMs) seek(0, true);
    p.faultIndex = null;
  }
  p.playing = !p.playing;
  if (!p.playing && !seeking) void refreshFindings(p);
  lastTickAt = performance.now();
  emit("playback");
}

function advanceFaults(p: Playback, ms: number) {
  while (p.nextFault < p.faults.length && p.faults[p.nextFault].t_ms <= ms) p.nextFault++;
}

export function jumpToFault(index: number) {
  const p = state.playback;
  const fault = p?.faults[index];
  if (!p || !fault) return;
  seek(fault.t_ms, false, index);
}

export function setSpeed(speed: number) {
  if (!state.playback) return;
  tick();
  if (!state.playback) return;
  state.playback.speed = speed;
  emit("playback");
}

/** Jumps to a position: restores nearest checkpoint on backward seek and replays delta frames. */
export function seek(ms: number, replaying = false, faultIndex?: number) {
  const p = state.playback;
  if (!p) return;
  cancelAnimationFrame(seekFrame);
  seekFrame = 0;
  invalidateFindings(p);
  const target = Math.max(0, Math.min(p.durationMs, ms));
  // Forward: carry on from where playback is (same result as replaying
  // from the start, without re-sending hours of frames).
  const forward = target >= p.posMs;
  p.posMs = target;
  const exact = faultIndex ?? p.faults.findIndex((e) => e.t_ms === target);
  p.faultIndex = !replaying && exact >= 0 ? exact : null;
  if (p.faultIndex !== null) p.playing = false;
  p.nextFault = 0;
  if (!replaying) advanceFaults(p, target);
  const rate = rateOf(p.session);
  seeking = true;
  // Use populated checkpoints also when repeating a long forward jump.
  // Keep the common short return synchronous and chunk longer/cancelled jumps.
  const checkpoint = findCheckpoint(p, target);
  const cp = p.checkpoints[checkpoint];
  if (p.rebuild || !forward || cp.idx > p.idx + FRAMES_PER_TICK) {
    p.rebuild = false;
    p.nextCheckpoint = checkpoint + 1;
    restoreCheckpoint(p, cp, rate);
    emit("seek");
    cp.restore?.forEach((restore) => restore());
  }
  const apply = () => {
    if (state.playback !== p) return;
    if (!emitUpTo(p, target, rate)) {
      seekFrame = requestAnimationFrame(apply);
      return;
    }
    seekFrame = 0;
    seeking = false;
    lastTickAt = performance.now();
    void refreshFindings(p);
    emit("playback");
  };
  if (!forward) apply();
  else {
    seekFrame = requestAnimationFrame(apply);
    emit("playback");
  }
}
