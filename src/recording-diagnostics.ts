import { normalizeVin } from "./vin";
// Diagnostic reads saved with each recording, so its report can be made
// later from the file alone: vehicle data, trouble codes with the freeze
// frame, readiness and Mode 06 at the start, and the codes, readiness and
// Mode 06 again at the end (a code can appear during the trip, and the misfire
// counters and catalyst test of this drive are only ready after it). Reads
// only: nothing is written to the car.
import { api, type DiagnosticSnapshot } from "./api";
import { debugEvent } from "./debuglog";
import { diagnosticRequest } from "./reading-context";
import { getLang } from "./i18n";
import { emit, state } from "./store";

const errorCode = (e: unknown): string =>
  e && typeof e === "object" && "code" in e && typeof (e as { code?: unknown }).code === "string"
    ? (e as { code: string }).code
    : "unknown";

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

async function capture(moment: "start" | "end", id: string, connectionId: number, linkRevision: number, vehicleEpoch: number) {
  const current = () => state.connection === "connected" && !state.link &&
    !state.identifyingVehicle && !state.recheckingVehicle && !state.playback && state.vehicleEpoch === vehicleEpoch &&
    state.connectionId === connectionId && state.linkRevision === linkRevision;
  if (!current()) return;
  const lang = getLang();
  const snap: DiagnosticSnapshot = {};
  if (moment === "start") {
    snap.vehicle = await attempt(api.readVehicleInfo);
    if (!current()) return;
    if (snap.vehicle) {
      const vin = normalizeVin(state.vehicle?.identity.vin);
      const incoming = normalizeVin(snap.vehicle.identity.vin);
      if (vin && incoming && vin !== incoming) return;
      if (!vin || incoming) state.vehicle = snap.vehicle;
    }
  }
  const latestCodes = diagnosticRequest("dtcs");
  snap.dtcs = await attempt(() => api.readDtcs(lang));
  if (!current()) return;
  if (snap.dtcs && latestCodes()) {
    state.dtcs = snap.dtcs;
    emit("dtcs");
  }
  if (moment === "start") {
    const latestFreeze = diagnosticRequest("freeze");
    snap.freeze = await attempt(() => api.readFreezeFrame(lang));
    if (!current()) return;
    if (snap.freeze && latestFreeze()) {
      state.freeze = snap.freeze;
      emit("dtcs");
    }
  }
  const latestReadiness = diagnosticRequest("readiness");
  snap.readiness = await attempt(api.readReadiness);
  if (!current()) return;
  if (snap.readiness && latestReadiness()) state.readiness = snap.readiness;
  const latestTests = diagnosticRequest("mode06");
  snap.mode06 = await attempt(() => api.readMode06(connectionId, linkRevision));
  if (!current()) return;
  if (snap.mode06 && latestTests()) {
    state.mode06 = snap.mode06;
    emit("dtcs");
  }
  // Failed reads leave their part undefined: save only when something was read.
  if (Object.values(snap).some((v) => v !== undefined)) {
    await api.addRecordingDiagnostics(id, { ...snap, moment }, linkRevision).catch((e) => {
      debugEvent("error", "recording diagnostics save failed", { moment, code: errorCode(e) });
    });
  }
}

/** Starts saving the reads for `moment` in the background. */
export function saveDiagnostics(moment: "start" | "end", id: string | null) {
  const { connectionId, linkRevision, vehicleEpoch } = state;
  if (!id || state.playback) return;
  const connected = state.connection === "connected";
  if (!connected && moment === "start") return;

  // Serialize the whole operation, including the native finish after disconnect.
  running++;
  pending = pending.then(async () => {
    try {
      if (connected) await capture(moment, id, connectionId, linkRevision, vehicleEpoch);
    } catch (e) {
      debugEvent("error", "recording diagnostics capture failed", { moment, code: errorCode(e) });
    } finally {
      if (moment === "end") await api.finishRecordingDiagnostics(id);
    }
  }).catch((e) => {
    debugEvent("error", "recording diagnostics finish failed", { code: errorCode(e) });
  }).finally(() => {
    running--;
    emit("recording");
  });
  emit("recording");
}
