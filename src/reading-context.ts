import { state, vehicleParametersReady } from "./store";

// A physical reconnect can reuse the connection id. Manual identification
// can also switch vehicles without reopening the transport.
export function readingContext() {
  const { connectionId, linkRevision, adapter, vehicleEpoch } = state;
  const vin = state.vehicle?.identity.vin;
  return {
    connectionId,
    linkRevision,
    current: () => vehicleParametersReady() && !state.identifyingVehicle && !state.recheckingVehicle
      && connectionId === state.connectionId && linkRevision === state.linkRevision && adapter === state.adapter
      && vehicleEpoch === state.vehicleEpoch && vin === state.vehicle?.identity.vin,
  };
}

export type ReadingContext = ReturnType<typeof readingContext>;

type Diagnostic = "dtcs" | "freeze" | "mode06" | "readiness" | "ecus";
const requests: Record<Diagnostic, number> = { dtcs: 0, freeze: 0, mode06: 0, readiness: 0, ecus: 0 };

/** Shared by all screens that publish a diagnostic result to the store. */
export function diagnosticRequest(kind: Diagnostic) {
  const id = ++requests[kind];
  const { current } = readingContext();
  return () => requests[kind] === id && current();
}

export function invalidateDiagnostics() {
  requests.dtcs++;
  requests.freeze++;
  requests.mode06++;
  requests.readiness++;
  requests.ecus++;
}
