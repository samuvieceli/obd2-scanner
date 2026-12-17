import { sampleAges } from "./playback-frame";
import { isDieselFuel, isFuelRegion, isValidFuel, lookupFuelProps, type FuelRegion, type FuelType } from "./fuels";
import { validDisplacement, validEfficiency } from "./engine-settings";

export type FuelMethod = "pid" | "maf" | "map";

/** Calculation settings of a recording, independent of the currently selected car. */
export interface FuelSnapshot {
  fuel: FuelType;
  fuelRegion: FuelRegion;
  displacementL: number | null;
  volumetricEff: number | null;
  turbo?: boolean | null;
  /** Whether MAP is a source for this car. Older recordings allowed a fallback. */
  allowMap?: boolean;
  mafFactor: number;
  mafCalibrated: boolean;
  mapCalibrated: boolean;
}

export function validFuelSnapshot(s?: FuelSnapshot | null): s is FuelSnapshot {
  return !!s && isValidFuel(s.fuel) && isFuelRegion(s.fuelRegion)
    && (s.displacementL === null || validDisplacement(s.displacementL) !== null)
    && (s.volumetricEff === null || validEfficiency(s.volumetricEff, s.turbo ?? null) !== null)
    && (s.turbo == null || typeof s.turbo === "boolean")
    && (s.allowMap === undefined || typeof s.allowMap === "boolean")
    && Number.isFinite(s.mafFactor) && s.mafFactor > 0
    && typeof s.mafCalibrated === "boolean" && typeof s.mapCalibrated === "boolean";
}

export const FUEL_INPUTS: ReadonlyArray<{ method: FuelMethod; keys: string[] }> = [
  { method: "pid", keys: ["fuel_rate"] },
  { method: "maf", keys: ["maf"] },
  { method: "map", keys: ["rpm", "intake_map", "intake_temp"] },
];

export function fuelInputs(has: (key: string) => boolean, estimates = true) {
  return FUEL_INPUTS.find(({ method, keys }) => (estimates || method === "pid") && keys.every(has));
}

/** Dynamic signals are fresh for 3 s; the fuel mixture is sampled less often. */
export function valueMaxAge(key: string): number {
  return key === "ethanol_percent" ? 12 : 3;
}

export function validFlow(value?: number | null): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

export function hasMapSample(v: Record<string, number>): boolean {
  return validFlow(v.rpm) && v.rpm > 0 && validFlow(v.intake_map) && v.intake_map > 0
    && Number.isFinite(v.intake_temp) && v.intake_temp > -273.15;
}

export function mapOnly(
  support: (key: string) => "supported" | "unsupported" | "unconfirmed",
): boolean {
  return support("fuel_rate") === "unsupported" && support("maf") === "unsupported"
    && FUEL_INPUTS[2].keys.every((key) => support(key) === "supported");
}

/** Internal fuel flow at 100% VE for pump calibration. */
export function mapReference(v: Record<string, number>, s: FuelSnapshot): number | undefined {
  const reading = fuelReading(v, { ...s, volumetricEff: 1 });
  if (reading?.method === "map" || (v.rpm === 0 && reading?.lph === 0)) return reading?.lph;
  return undefined;
}

function airFromMap(v: Record<string, number>, displacementL: number): number | undefined {
  if (!validFlow(v.rpm) || v.rpm <= 0 || !validFlow(v.intake_map) || v.intake_map === 0 || !Number.isFinite(v.intake_temp) || v.intake_temp <= -273.15) return undefined;
  const density = (v.intake_map * 1000) / (287.05 * (v.intake_temp + 273.15)); // kg/m³
  const engineVolume = (v.rpm / 120) * (displacementL / 1000); // m³/s, four-stroke engine
  return density * engineVolume * 1000;
}

export interface FuelReading {
  lph: number;
  method: FuelMethod | null;
  /** Estimate before the pump correction, for the active calibration. */
  baseLph?: number;
}

/** Deceleration fuel cut-off: very low load at an engine speed it never idles at (as in trims.ts). */
/** Above this flow (L/h) a reading is a glitch (e.g. 0xFFFF), not fuel burnt. */
export const MAX_PLAUSIBLE_LPH = 500;
export const FUEL_CUT_LOAD = 10;
export const FUEL_CUT_RPM = 1400;

/** Actual ECU flow first, then air-based estimates for a known non-diesel fuel. */
export function fuelReading(v: Record<string, number>, s?: FuelSnapshot): FuelReading | undefined {
  if (validFlow(v.fuel_rate) && v.fuel_rate <= MAX_PLAUSIBLE_LPH) return { lph: v.fuel_rate, method: "pid" };
  if (v.rpm === 0) return { lph: 0, method: null };
  if (!s || !isValidFuel(s.fuel) || !isFuelRegion(s.fuelRegion) || !Number.isFinite(s.mafFactor) || s.mafFactor <= 0 || isDieselFuel(s.fuel)) return undefined;
  // MAF 0 with the engine running is a glitch (one such reading in a real session), not zero air.
  const method = validFlow(v.maf) && v.maf > 0 ? "maf" : "map";
  if (method === "map" && s.allowMap === false) return undefined;
  const displacement = validDisplacement(s.displacementL);
  const correction = method === "maf" ? s.mafFactor : validEfficiency(s.volumetricEff, s.turbo ?? null);
  const air = method === "maf" ? v.maf : displacement === null ? undefined : airFromMap(v, displacement);
  if (air === undefined || correction === null) return undefined;
  // Slowing down in gear the injection is cut: air still flows, fuel does not.
  // Only when the load is read (the parameter is then requested with the air data).
  if (validFlow(v.engine_load) && v.engine_load < FUEL_CUT_LOAD && validFlow(v.rpm) && v.rpm > FUEL_CUT_RPM) return { lph: 0, method, baseLph: 0 };
  const ethanol = v.ethanol_percent;
  const props = lookupFuelProps(s.fuel, validFlow(ethanol) && ethanol <= 100 ? ethanol : undefined, s.fuelRegion);
  if (!props) return undefined;
  const baseLph = ((air / props.afr) * 3600) / props.density;
  const lph = baseLph * correction;
  return validFlow(lph) && lph <= MAX_PLAUSIBLE_LPH ? { lph, method, baseLph } : undefined;
}

/** Instant economy in km/L. At a standstill or during fuel cut display L/h instead. */
export function instantEconomy(lph: number | undefined, speed: number | undefined): number | undefined {
  if (!validFlow(lph) || !validFlow(speed) || speed <= 3 || lph <= 0.05) return undefined;
  const kmpl = speed / lph;
  return kmpl <= 100 ? kmpl : undefined;
}

export const MOVING_KMH = 3;

/** Only distance covered in the same intervals as the moving time. */
export function movingAverage(movingKm: number, movingS: number, maximum?: number) {
  if (movingS <= 10) return undefined;
  return Math.min(maximum ?? Infinity, movingKm * 3600 / movingS);
}

/** Distance and fuel can be measured independently. Economy uses paired readings. */
export function fuelInterval(dt: number, speed?: number, lph?: number) {
  const distanceKm = validFlow(speed) ? (speed * dt) / 3600 : 0;
  const fuelL = validFlow(lph) ? (lph * dt) / 3600 : undefined;
  const paired = fuelL !== undefined && validFlow(speed);
  return { distanceKm, fuelL, fuelKm: paired ? distanceKm : 0, economyFuelL: paired ? fuelL : 0, fuelTimeS: fuelL === undefined ? 0 : dt };
}

/** Sparse frames use the same freshness and explicit missing readings as live data. */
export function recordingValues() {
  const seen = new Map<string, { t: number; value: number }>();
  let previous = -Infinity;
  let precise = false;
  return (frame: { t_ms: number; values: Record<string, number>; precise?: boolean; missing?: string[] }): Record<string, number> => {
    const t = frame.t_ms / 1000;
    if (t < previous || t - previous > 10) seen.clear();
    previous = t;
    if (frame.precise && !precise) {
      for (const key of seen.keys()) if (key !== "speed") seen.delete(key);
    }
    precise = frame.precise === true;
    for (const key of frame.missing ?? []) seen.delete(key);
    const ages = sampleAges(frame);
    for (const [key, value] of Object.entries(frame.values)) {
      if (Number.isFinite(value)) seen.set(key, { t: (frame.t_ms - (ages[key] ?? 0)) / 1000, value });
      else seen.delete(key);
    }
    const out: Record<string, number> = {};
    for (const [key, sample] of seen) {
      if (t - sample.t > valueMaxAge(key)) seen.delete(key);
      else out[key] = sample.value;
    }
    return out;
  };
}
