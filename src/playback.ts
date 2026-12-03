// Replays a saved recording as if it were live data: the dashboard, HUD and
// charts show it exactly like a real connection, with play/pause, speed and
// a position slider. Everything runs in the UI; the adapter is not used.
import { api, type AutoEvent, type Session } from "./api";
import { emit, pushFrame, resetDisplayedReadings, state } from "./store";
import { playbackFaults } from "./playback-faults";

const TICK_MS = 50;
const FINDINGS_WINDOW_MS = 60_000;
const FRAMES_PER_TICK = 256;
export const SPEEDS = [0.5, 1, 2, 4, 8];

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

function emitUpTo(p: Playback, ms: number, rate: number): boolean {
  const frames = p.session.frames;
  const stop = Math.min(frames.length, p.idx + FRAMES_PER_TICK);
  while (p.idx < stop && frames[p.idx].t_ms <= ms) {
    const f = frames[p.idx++];
    const missing = new Set(f.missing);
    if (f.precise && !state.preciseFrame) {
      for (const key of Object.keys(state.latest)) if (key !== "speed") missing.add(key);
    }
    pushFrame({
      t_ms: f.t_ms, speed_age_ms: f.speed_age_ms, values: f.values, sources: f.sources,
      missing: [...missing],
      precise: f.precise, deferred: [], rate_hz: rate,
    });
  }
  return p.idx >= frames.length || frames[p.idx].t_ms > ms;
}

let findingsSeq = 0;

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
    state.findings = found;
    emit("findings");
  } catch {
    /* findings are optional during playback */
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
  };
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

/** Jumps to a position: rebuilds history up to that point. */
export function seek(ms: number, replaying = false, faultIndex?: number) {
  const p = state.playback;
  if (!p) return;
  cancelAnimationFrame(seekFrame);
  ++findingsSeq;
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
  if (!forward) {
    const keepFindings = state.findings;
    resetDisplayedReadings();
    state.findings = keepFindings;
    p.idx = 0;
    // Totals (trip, fuel trim map, drive summary) are rebuilt from the start.
    emit("seek");
  }
  seeking = true;
  const rate = rateOf(p.session);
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
  seekFrame = requestAnimationFrame(apply);
  emit("playback");
}
