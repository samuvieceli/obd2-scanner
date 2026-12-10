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

const resultOrder = { failed: 0, passed: 1, notRun: 2 };

export function compareMode06(a: TestResult, b: TestResult): number {
  return resultOrder[mode06Result(a)] - resultOrder[mode06Result(b)] || a.mid - b.mid || a.tid - b.tid;
}
