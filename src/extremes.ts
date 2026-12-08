/**
 * Minimum and maximum of each parameter on the live cards and charts.
 * Readings taken with the engine stopped (key on, rpm below 400) are kept
 * apart, so a stop with the ignition on does not pull the extremes of a
 * running engine (manifold pressure at the outside air, oxygen sensor at
 * zero...). The stopped readings only show when the engine never ran.
 */
export const RUNNING_RPM = 400;

type Range = [number, number];
export interface Extremes {
  running: Record<string, Range>;
  stopped: Record<string, Range>;
}

export function emptyExtremes(): Extremes {
  return { running: {}, stopped: {} };
}

/** `rpm` is the engine speed at that moment; unknown counts as running. */
export function addExtreme(x: Extremes, key: string, value: number, rpm: number | undefined) {
  const map = rpm !== undefined && rpm < RUNNING_RPM ? x.stopped : x.running;
  const mm = map[key];
  map[key] = mm ? [Math.min(mm[0], value), Math.max(mm[1], value)] : [value, value];
}

export function extremeOf(x: Extremes, key: string): Range | undefined {
  return x.running[key] ?? x.stopped[key];
}

export function copyExtremes(x: Extremes): Extremes {
  const copy = (m: Record<string, Range>) =>
    Object.fromEntries(Object.entries(m).map(([k, mm]) => [k, [mm[0], mm[1]] as Range]));
  return { running: copy(x.running), stopped: copy(x.stopped) };
}
