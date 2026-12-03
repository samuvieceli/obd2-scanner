// One plain sentence about the readiness monitors: "is the car ready for an
// emissions inspection?". An indication only; each inspection has its own rules.
import type { Readiness } from "./api";

export type ReadyVerdict = "ready" | "wait" | "fault" | "unknown";

export interface ReadinessSummary {
  verdict: ReadyVerdict;
  /** Monitors the car supports. */
  total: number;
  /** Supported monitors that are complete. */
  done: number;
  /** Keys of the supported monitors still incomplete. */
  incomplete: string[];
}

export function readinessSummary(r: Readiness): ReadinessSummary {
  const supported = r.monitors.filter((m) => m.state !== "not_supported");
  const incomplete = supported.filter((m) => m.state === "incomplete").map((m) => m.key);
  const done = supported.length - incomplete.length;
  // A lit warning light or stored codes come first: they fail an inspection by themselves.
  const verdict: ReadyVerdict = r.mil_on || r.dtc_count > 0 ? "fault" : !supported.length ? "unknown" : incomplete.length ? "wait" : "ready";
  return { verdict, total: supported.length, done, incomplete };
}
