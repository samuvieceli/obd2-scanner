import { sampleAges } from "./playback-frame";
import type { AutoEvent, Session } from "./api";

export function playbackFaults(session: Session): AutoEvent[] {
  return (session.events ?? [])
    .filter((e): e is AutoEvent =>
      (e.kind === "dtc_stored" || e.kind === "dtc_pending" || e.kind === "mil" || e.kind === "alert")
      && Number.isFinite(e.t_ms) && e.t_ms >= 0)
    .sort((a, b) => a.t_ms - b.t_ms);
}

export function faultSamples(session: Session, event: AutoEvent) {
  const frames = session.frames;
  let left = 0;
  let right = frames.length;
  while (left < right) {
    const mid = Math.floor((left + right) / 2);
    if (frames[mid].t_ms <= event.t_ms) left = mid + 1;
    else right = mid;
  }
  const samples = new Map<string, { key: string; value: number; ageMs: number }>();
  const keys = session.frameKeys;
  for (let i = left - 1; i >= 0; i--) {
    const frame = frames[i];
    const ages = sampleAges(frame);
    for (const [key, value] of Object.entries(frame.values)) {
      if (!samples.has(key) && Number.isFinite(value)) {
        samples.set(key, { key, value, ageMs: event.t_ms - frame.t_ms + (ages[key] ?? 0) });
      }
    }
    if (keys && samples.size >= keys.length) break;
  }
  return [...samples.values()];
}

export function faultFreezeFrame(session: Session, event: AutoEvent) {
  if (!event.code || (event.kind !== "dtc_stored" && event.kind !== "mil")) return;
  return session.diagnostics?.find((s) => s.t_ms === event.t_ms && s.freeze?.dtc?.code === event.code)?.freeze;
}
