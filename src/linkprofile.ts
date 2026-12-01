// Connection profiles: the fastest way to read live data that "Test my
// connection" measured for one adapter + car pair (see
// crates/obd-core/src/optimize.rs). Saved in the preferences, never with the
// vehicle identification number. Without a profile the program reads
// exactly as before (standard mode).
import type { AdapterInfo, LinkOptimization, LinkTestReport } from "./api";

export interface LinkProfile {
  id: string;
  /** Shown to the person, e.g. "ELM327 v2.3 (COM3) - Onix 2022". */
  name: string;
  /** Adapter as identified when tested (see `adapterKey`). */
  adapter: string;
  /** Vehicle profile it was measured with (its id, not the VIN). */
  carProfile: string;
  rule: LinkOptimization;
  /** When the test ran (ms since 1970). */
  testedAt: number;
  /** Readings per second measured in the standard and optimized ways. */
  standardRate: number;
  optimizedRate: number | null;
}

/** "auto": the profile of this adapter and car, if any. "standard": never. Or a profile id. */
export type LinkChoice = string;

export const STANDARD_RULE: LinkOptimization = { shortGroups: false, responseCount: false };

export const isStandardRule = (r: LinkOptimization) => !r.shortGroups && !r.responseCount;

/**
 * The adapter as one text: its version and the port or Bluetooth name,
 * without the port speed (it can be detected differently next time).
 */
export function adapterKey(a: Pick<AdapterInfo, "version" | "transport">): string {
  const place = a.transport.replace(/\s*@\s*\d+\s*(baud)?\s*$/i, "").trim();
  return `${a.version || "ELM327"} (${place})`;
}

/** The profile to use now, or null for the standard mode. */
export function chosenProfile(list: LinkProfile[], choice: LinkChoice, carProfile: string, adapter: string): LinkProfile | null {
  if (choice === "standard") return null;
  if (choice !== "auto") return list.find((p) => p.id === choice) ?? null;
  return list.find((p) => p.carProfile === carProfile && p.adapter === adapter) ?? null;
}

/** A profile filled from a test (replaces the one of the same adapter and car). */
export function profileFromTest(report: LinkTestReport, adapter: string, car: { id: string; name: string }, now = Date.now()): LinkProfile {
  return {
    id: `l${now.toString(36)}`,
    name: `${adapter} - ${car.name}`,
    adapter,
    carProfile: car.id,
    rule: { ...report.recommended },
    testedAt: now,
    standardRate: report.standard.readingsPerS,
    optimizedRate: report.optimized?.readingsPerS ?? null,
  };
}

export function withProfile(list: LinkProfile[], p: LinkProfile): LinkProfile[] {
  return [...list.filter((x) => !(x.carProfile === p.carProfile && x.adapter === p.adapter)), p];
}

function isRule(v: unknown): v is LinkOptimization {
  const r = v as LinkOptimization;
  return !!r && typeof r === "object" && typeof r.shortGroups === "boolean" && typeof r.responseCount === "boolean";
}

/** Keeps only well-formed saved profiles (a damaged one must not break a screen). */
export function validProfiles(v: unknown): LinkProfile[] {
  if (!Array.isArray(v)) return [];
  return v.filter((p): p is LinkProfile => {
    const x = p as LinkProfile;
    return !!x && typeof x === "object" && typeof x.id === "string" && typeof x.name === "string" && typeof x.adapter === "string"
      && typeof x.carProfile === "string" && isRule(x.rule) && Number.isFinite(x.testedAt) && Number.isFinite(x.standardRate)
      && (x.optimizedRate === null || Number.isFinite(x.optimizedRate));
  });
}

/**
 * Whether to ask "optimize the connection?" for this car: a real CAN car with
 * its own vehicle profile, no answer given for it yet and no saved profile
 * of this adapter and car. "Decide later" leaves the answer empty, so the
 * question comes back on the next connection.
 */
export function shouldAskToOptimize(o: { demo: boolean; can: boolean; standardCar: boolean; decision: "optimize" | "standard" | undefined; hasProfile: boolean }): boolean {
  return !o.demo && o.can && !o.standardCar && o.decision === undefined && !o.hasProfile;
}

/** CAN protocols 6 to 9 ("A6" = found automatically), like AdapterInfo::is_can in Rust. */
export function isCanProtocol(n: string): boolean {
  return /^A?[6-9]$/i.test(n.trim());
}
