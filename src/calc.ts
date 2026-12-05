// Calculated parameters: values the car does not send, computed by the app
// from the ones it does (see fuel-calculation.ts). They can be charted
// like any other parameter; choosing one makes the app read its inputs.
import { fuelInputs } from "./fuel-calculation";

export const CALC_KEYS = ["calc_fuel_flow", "calc_economy"] as const;

/** Metric unit of each calculated value (km/L is shown in the chosen economy unit). */
export const CALC_UNITS: Record<string, string> = { calc_fuel_flow: "L/h", calc_economy: "km/L" };

export function isCalc(key: string): boolean {
  return (CALC_KEYS as readonly string[]).includes(key);
}

/**
 * Car parameters a calculated value needs, among those available (`has`),
 * or null when it cannot be computed. Same order of preference as the trip
 * computer: fuel rate PID, else MAF, else MAP + rpm + intake temperature.
 */
export function calcInputs(key: string, has: (key: string) => boolean, estimates = true): string[] | null {
  const flow = fuelInputs(has, estimates);
  if (!flow) return null;
  if (key !== "calc_fuel_flow" && key !== "calc_economy") return null;
  if (key === "calc_economy" && !has("speed")) return null;
  const out = [...flow.keys];
  // Optional DFCO inputs when estimating from air flow: load + rpm detect fuel cut-off.
  if (flow.method !== "pid" && has("engine_load")) {
    out.push("engine_load");
    if (!out.includes("rpm") && has("rpm")) out.push("rpm");
  }
  if (key === "calc_economy") out.push("speed");
  return out;
}
