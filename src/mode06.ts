import type { TestResult } from "./api";

export function mode06Result(test: TestResult): "notRun" | "passed" | "failed" {
  // Older recordings do not have the completed flag.
  if (test.completed === false) return "notRun";
  return test.passed ? "passed" : "failed";
}

export function summarizeMode06(tests: readonly TestResult[]) {
  const counts = { passed: 0, failed: 0, notRun: 0 };
  for (const test of tests) counts[mode06Result(test)]++;
  return counts;
}

/** Below this share of the allowed range (or of a one-sided limit), a passed test is "close to the limit". */
export const NEAR_LIMIT = 0.1;

/**
 * Where a completed test sits between its limits. `position` (0 = minimum,
 * 1 = maximum) is given when a scale can be drawn: both limits real, or only
 * the upper one with the value at or above zero (the bar then runs from 0).
 * `near` is true for a passed test closer to a real limit than
 * {@link NEAR_LIMIT} of the allowed range (both limits) or of the limit
 * itself (one limit), and for a pass exactly on a limit. Exactly 10% away is
 * not near, from either side. Older recordings do not say which limits are
 * open: they get the bar, never `near`.
 */
export function mode06Margin(test: TestResult): { position?: number; near: boolean } | null {
  if (mode06Result(test) === "notRun") return null;
  const { value, min, max } = test;
  const range = max - min;
  if (!Number.isFinite(range) || !(range > 0) || !Number.isFinite(value)) return null;
  const known = test.min_open !== undefined && test.max_open !== undefined;
  const minOpen = test.min_open === true;
  const maxOpen = test.max_open === true;
  if (minOpen && maxOpen) return null;
  const clamp = (x: number) => Math.min(1, Math.max(0, x));
  let position: number | undefined;
  let dist: number;
  let scale: number;
  if (maxOpen) {
    dist = value - min;
    scale = Math.abs(min);
  } else if (minOpen) {
    if (max > 0 && value >= 0) position = clamp(value / max);
    dist = max - value;
    scale = Math.abs(max);
  } else {
    position = clamp((value - min) / range);
    dist = Math.min(value - min, max - value);
    scale = range;
  }
  // The small allowance keeps "exactly 10%" the same on both sides despite rounding.
  const near = known && test.passed && (dist <= 0 || dist < NEAR_LIMIT * scale * (1 - 1e-9));
  return { position, near };
}

const resultOrder = { failed: 0, passed: 1, notRun: 2 };

export function compareMode06(a: TestResult, b: TestResult): number {
  return resultOrder[mode06Result(a)] - resultOrder[mode06Result(b)] || a.mid - b.mid || a.tid - b.tid;
}
