export interface EngineSettings {
  displacementL: number | null;
  volumetricEff: number | null;
  turbo: boolean | null;
}

export interface EngineFacts extends EngineSettings {
  mapCalibrated: boolean;
}

export function validEngineFacts(value: unknown): value is EngineFacts {
  if (!value || typeof value !== "object") return false;
  const e = value as EngineFacts;
  return (e.turbo === null || typeof e.turbo === "boolean")
    && (e.displacementL === null || validDisplacement(e.displacementL) !== null)
    && (e.volumetricEff === null || validEfficiency(e.volumetricEff, e.turbo) !== null)
    && typeof e.mapCalibrated === "boolean";
}

export const MAX_DISPLACEMENT = 8;
export const MIN_DISPLACEMENT = 0.6;
export const MIN_EFFICIENCY = 0.5;
export const maxEfficiency = (turbo: boolean | null) => turbo ? 1.8 : 1.2;

function bounded(value: unknown, min: number, max: number): number | null {
  return typeof value === "number" && value >= min && value <= max ? value : null;
}

export const validDisplacement = (value: unknown) => bounded(value, MIN_DISPLACEMENT, MAX_DISPLACEMENT);
export const validEfficiency = (value: unknown, turbo: boolean | null) => bounded(value, MIN_EFFICIENCY, maxEfficiency(turbo));

export function parseDecimal(text: string): number {
  const value = text.trim().replace(",", ".");
  return /^(\d+(\.\d*)?|\.\d+)$/.test(value) ? Number(value) : NaN;
}
