// Diagnostic reads saved with each recording, so its report can be made
// later from the file alone: vehicle data, trouble codes with the freeze
// frame, readiness and Mode 06 at the start, and the codes, readiness and
// Mode 06 again at the end (a code can appear during the trip, and the misfire
// counters and catalyst test of this drive are only ready after it). Reads
// only: nothing is written to the car.
import { api, type DiagnosticSnapshot } from "./api";
import { getLang } from "./i18n";
import { emit, state } from "./store";

let pending: Promise<void> = Promise.resolve();
let running = 0;

/** True while codes, readiness... are being read for a recording. */
export function savingDiagnostics(): boolean {
  return running > 0;
}

/** Waits for reads still being saved (the report needs them). */
export function diagnosticsSaved(): Promise<void> {
  return pending;
}

/** Each read is optional: a car or adapter that does not answer one just
 * leaves that part out. */
async function attempt<T>(read: () => Promise<T>): Promise<T | undefined> {
  try {
    return await read();
  } catch {
    return undefined;
  }
}

async function capture(moment: "start" | "end", id: string, connectionId: number, linkRevision: number) {
  const current = () => state.connection === "connected" && !state.link &&
    state.connectionId === connectionId && state.linkRevision === linkRevision;
  if (!current()) return;
  const lang = getLang();
  const snap: DiagnosticSnapshot = {};
  if (moment === "start") {
    snap.vehicle = await attempt(api.readVehicleInfo);
    if (!current()) return;
    if (snap.vehicle) state.vehicle = snap.vehicle;
  }
  snap.dtcs = await attempt(() => api.readDtcs(lang));
  if (!current()) return;
  if (snap.dtcs) state.dtcs = snap.dtcs;
  if (moment === "start") {
    snap.freeze = await attempt(() => api.readFreezeFrame(lang));
    if (!current()) return;
    if (snap.freeze) state.freeze = snap.freeze;
  }
  snap.readiness = await attempt(api.readReadiness);
  if (!current()) return;
  if (snap.readiness) state.readiness = snap.readiness;
  snap.mode06 = await attempt(api.readMode06);
  if (!current()) return;
  if (snap.mode06) state.mode06 = snap.mode06;
  // Failed reads leave their part undefined: save only when something was read.
  if (Object.values(snap).some((v) => v !== undefined)) {
    await attempt(() => api.addRecordingDiagnostics(id, { ...snap, moment }, linkRevision));
  }
}

/** Starts saving the reads for `moment` in the background. */
export function saveDiagnostics(moment: "start" | "end", id: string | null) {
  const connectionId = state.connectionId;
  const linkRevision = state.linkRevision;
  if (!id || state.playback) return;
  if (state.connection !== "connected") {
    if (moment === "end") {
      pending = pending.finally(() => {
        void api.finishRecordingDiagnostics(id).catch(() => undefined);
      });
    }
    return;
  }
  // One after the other: the start reads finish before the end ones.
  running++;
  emit("recording");
  pending = pending
    .then(() => capture(moment, id, connectionId, linkRevision))
    .finally(() => {
      running--;
      if (moment === "end") {
        void api.finishRecordingDiagnostics(id).catch(() => undefined);
      }
      emit("recording");
    });
}
