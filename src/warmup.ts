// Engine warm-up indicator (dashboard and HUD).
//
// The engine wears most when it is pushed hard while still cold: the oil is
// thick and the parts have not expanded to their working clearances.
// Coolant temperature is the usual sign; the oil warms more slowly, so when
// the car also reports oil temperature it must be warm too.
//
// - below 60 °C coolant: cold, drive gently;
// - 60–80 °C (or oil below 70 °C): warming up;
// - 80 °C up to the overheating limit: ready for normal use;
// - at or above the overheating limit (default 110 °C): hot / overheating.

export type WarmState = "cold" | "warming" | "ready" | "hot";

export const COLD_BELOW_C = 60;
export const READY_FROM_C = 80;
export const OIL_READY_FROM_C = 70;
export const HOT_FROM_C = 108;

/** Warm-up state, or undefined without a coolant reading. */
export function warmState(coolant: number | undefined, oil?: number, hotFromC = HOT_FROM_C): WarmState | undefined {
  if (coolant === undefined || !Number.isFinite(coolant)) return undefined;
  if (coolant >= hotFromC) return "hot";
  if (coolant < COLD_BELOW_C) return "cold";
  if (coolant < READY_FROM_C) return "warming";
  if (oil !== undefined && oil < OIL_READY_FROM_C) return "warming";
  return "ready";
}
