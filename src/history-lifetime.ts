import type { Session } from "./api";
import { stopPlayback } from "./playback";
import { emit, state } from "./store";

// Hold no frame data after navigation. An external JSON has no archive identity.
const playbackOwners = new WeakMap<Session, string>();
const revisions = new Map<string, number>();

export function trackPlayback(session: Session, id: string) {
  playbackOwners.set(session, id);
}

/** Capture before the first await, including when opening a report or copying. */
export function historyReadGuard(id?: string) {
  const revision = id && revisions.get(id);
  return () => !id || revision === revisions.get(id);
}

/** Called only for items whose removal was confirmed by the native archive. */
export function historyRemoved(ids: string[]) {
  if (!ids.length) return;
  const removed = new Set(ids);
  for (const id of removed) revisions.set(id, (revisions.get(id) ?? 0) + 1);
  if (state.viewSession?.archive && removed.has(state.viewSession.archive.id)) state.viewSession = null;
  if (state.playback && removed.has(playbackOwners.get(state.playback.session) ?? "")) stopPlayback();
  const r = state.recording;
  if (r?.lastId && removed.has("session:" + r.lastId)) {
    state.recording = {
      ...r, lastId: null, lastHistoryVehicle: null, lastFrames: 0, lastDurationS: 0,
      lastStartedAtUnixMs: null, lastEndedAtUnixMs: null, lastCaptureDurationMs: null,
      events: r.recording ? r.events : [],
    };
    emit("recording");
  }
  emit("history");
}
