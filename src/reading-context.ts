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
      && vehicleEpoch === state.vehicleEpoch && (!vin || vin === state.vehicle?.identity.vin),
  };
}

export type ReadingContext = ReturnType<typeof readingContext>;
