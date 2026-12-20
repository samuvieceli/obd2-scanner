// Plain-language hints from the computer's own test results (Mode 06).
//
// Pure logic, no DOM. The table of Mode 06 results is hard to read; these
// rules pick out the few patterns that are well known and safe to point at.
// Like the live interpretation, each hint is an indication with a check to
// make, never a verdict:
//
// - Misfire counters per cylinder (MID $A2–$AD): TID $0B is the average of
//   the last 10 driving cycles, TID $0C the current or last cycle. One
//   cylinder counting far more than the others points to that cylinder's
//   spark plug, coil or injector; several cylinders together point to
//   something they share (fuel, air leak, coil pack).
// - Catalyst (MID $21/$22): a failed test is the early version of code P0420
//   (P0430 bank 2). A pass very close to the upper limit means it is ageing.
//   Only limits starting at 0 are judged for "near the limit", because with
//   other limits we cannot tell which side is the bad one.
// - Front O2 sensor or its heater with a failed test.
//
// Each hint lists its possible causes, most likely first (see
// views/findings.ts): a misfire counted together with a failed catalyst
// test moves "misfire" to the top of the catalyst's causes, because misfires
// damage the catalyst and must be fixed first.
import type { Finding, TestResult } from "./api";
import { mode06Margin, mode06Result, NEAR_LIMIT } from "./mode06";
export { NEAR_LIMIT };

/** Misfire counts that start to matter (average of 10 cycles / last cycle). */
export const MISFIRE_AVG = 5;
export const MISFIRE_RECENT = 10;
/** A cylinder stands out when it counts this many times the others' mean. */
export const STANDOUT = 3;

interface Counts {
  avg?: number;
  recent?: number;
  failed?: boolean;
}

const COUNT_UAS = new Set([0x01, 0x24]);
const CYL_CAUSES = ["spark_plug", "ignition_coil", "injector_cyl", "compression_cyl"];
const SHARED_CAUSES = ["fuel_quality", "vacuum_leak", "coil_pack", "timing_off"];

function misfireHints(list: TestResult[]): Finding[] {
  const cyl = new Map<number, Counts>();
  let generalFailed = false;
  for (const r of list) {
    if (!r.scaled) continue;
    if (r.group === "misfire_general") {
      if (!r.passed) generalFailed = true;
      continue;
    }
    if (r.group !== "misfire_cyl") continue;
    if (!COUNT_UAS.has(r.uas_id) && r.passed) continue;
    const c = cyl.get(r.index) ?? {};
    if (COUNT_UAS.has(r.uas_id)) {
      if (r.tid === 0x0b) c.avg = r.value;
      if (r.tid === 0x0c) c.recent = r.value;
    }
    if (!r.passed) c.failed = true;
    cyl.set(r.index, c);
  }
  const values = (n: number, c: Counts) => ({ cyl: n, avg: c.avg ?? 0, recent: c.recent ?? 0 });
  const score = (c: Counts) => Math.max((c.avg ?? 0) / MISFIRE_AVG, (c.recent ?? 0) / MISFIRE_RECENT);

  // Explicit ECU failure (!r.passed) takes priority over count heuristics.
  const failed = [...cyl].filter(([, c]) => c.failed);
  if (failed.length === 1) {
    const [n, c] = failed[0];
    return [{ id: "misfire_cylinder", severity: "warning", values: values(n, c), causes: CYL_CAUSES }];
  }
  if (failed.length > 1) {
    return [{ id: "misfire_multiple", severity: "warning", values: { count: failed.length }, causes: SHARED_CAUSES }];
  }

  if (cyl.size >= 2) {
    const bad = [...cyl].filter(([, c]) => score(c) >= 1);
    if (bad.length) {
      if (bad.length === 1) {
        const [n, c] = bad[0];
        const others = [...cyl].filter(([k]) => k !== n).map(([, o]) => score(o));
        const mean = others.reduce((a, b) => a + b, 0) / others.length;
        if (score(c) >= STANDOUT * mean)
          return [{ id: "misfire_cylinder", severity: "warning", values: values(n, c), causes: CYL_CAUSES }];
      }
      // Several cylinders (or one barely ahead of the others).
      const count = [...cyl.values()].filter((c) => score(c) >= 0.5).length;
      if (count < 2) {
        // Only one cylinder is really bad: report it alone, not "1 cylinders".
        const [n, c] = bad.reduce((a, b) => (score(b[1]) > score(a[1]) ? b : a));
        return [{ id: "misfire_cylinder", severity: "warning", values: values(n, c), causes: CYL_CAUSES }];
      }
      return [{ id: "misfire_multiple", severity: "warning", values: { count }, causes: SHARED_CAUSES }];
    }
  }

  if (generalFailed) {
    return [{ id: "misfire_general", severity: "warning", values: {}, causes: SHARED_CAUSES }];
  }
  return [];
}

function catalystHints(list: TestResult[], misfires: boolean): Finding[] {
  const out: Finding[] = [];
  for (const bank of [1, 2, 3, 4]) {
    const tests = list.filter((r) => r.group === "catalyst" && r.index === bank && r.scaled);
    if (tests.some((r) => !r.passed)) {
      const causes = ["catalyst_worn", "misfire", "rich_mixture", "exhaust_leak_rear", "rear_o2"];
      out.push({
        id: `catalyst_test_failed_b${bank}`,
        severity: "warning",
        values: {},
        ...(misfires ? { causes: ["misfire", ...causes.filter((c) => c !== "misfire")], clues: ["misfire_damage"] } : { causes }),
      });
    } else if (tests.some((r) =>
      r.min_open !== undefined && r.max_open !== undefined
        ? mode06Margin(r)?.near === true
        : r.min === 0 && r.max > 0 && (r.max - r.value) / r.max < NEAR_LIMIT,
    )) {
      out.push({ id: `catalyst_near_limit_b${bank}`, severity: "info", values: {} });
    }
  }
  return out;
}

function o2Hints(list: TestResult[]): Finding[] {
  const out: Finding[] = [];
  for (const group of ["o2_sensor", "o2_heater"]) {
    const failed = new Set(list.filter((r) => r.group === group && r.scaled && !r.passed).map((r) => r.index));
    for (const index of [...failed].sort((a, b) => a - b)) {
      const idx = Math.max(1, index);
      out.push({
        id: group === "o2_sensor" ? "o2_test_failed" : "o2_heater_test_failed",
        severity: "warning",
        values: { bank: Math.floor((idx - 1) / 4) + 1, sensor: ((idx - 1) % 4) + 1 },
        causes: group === "o2_sensor" ? ["o2_worn", "exhaust_leak_o2", "sensor_wiring"] : ["o2_heater", "heater_fuse", "sensor_wiring"],
      });
    }
  }
  return out;
}

/** Hints for a list of Mode 06 results, most important first. */
export function mode06Hints(list: TestResult[]): Finding[] {
  const completed = list.filter((r) => mode06Result(r) !== "notRun");
  const misfires = misfireHints(completed);
  return [...misfires, ...catalystHints(completed, misfires.length > 0), ...o2Hints(completed)];
}
