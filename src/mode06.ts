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
 * the upper one (the open minimum is then the floor of the scale). `near` is
 * true for a passed test within {@link NEAR_LIMIT} of a real limit. Older
 * recordings do not say which limits are open: they get the bar, never `near`.
 */
export function mode06Margin(test: TestResult): { position?: number; near: boolean } | null {
  if (mode06Result(test) === "notRun") return null;
  const { value, min, max } = test;
  const range = max - min;
  if (!(range > 0) || !Number.isFinite(value)) return null;
  const known = test.min_open !== undefined && test.max_open !== undefined;
  const minOpen = test.min_open === true;
  const maxOpen = test.max_open === true;
  if (minOpen && maxOpen) return null;
  const position = maxOpen ? undefined : Math.min(1, Math.max(0, (value - min) / range));
  let near = false;
  if (known && test.passed) {
    if (maxOpen) near = value - min < NEAR_LIMIT * Math.abs(min);
    else if (minOpen) near = (position ?? 0) > 1 - NEAR_LIMIT;
    else near = Math.min(position ?? 0, 1 - (position ?? 0)) < NEAR_LIMIT;
  }
  return { position, near };
}

const resultOrder = { failed: 0, passed: 1, notRun: 2 };

export function compareMode06(a: TestResult, b: TestResult): number {
  return resultOrder[mode06Result(a)] - resultOrder[mode06Result(b)] || a.mid - b.mid || a.tid - b.tid;
}
