// "Checagem antes da estrada" (Viagem screen): a quick look at what the
// OBD2 port can tell before a long drive. Pure logic, no DOM: it grades the
// trouble codes, the warning light, the battery or alternator voltage and the
// engine temperature, each as ok / attention / problem / not read.
//
// Battery limits (12 V lead-acid): engine off with the ignition on (the
// control units draw current), 12.2 V or more is charged, 11.8–12.2 V low,
// below 11.8 V discharged (0.2 V below a battery at true rest). Engine running, the alternator
// should give 13.2–14.8 V; 12.8–13.2 V can be "smart charging" (cars that
// charge the battery only when needed) but is worth a look; below that the
// battery is not charging; above 15 V it overcharges.

import type { CodeCount } from "./dtc-count";
import { gradeCharge, gradeRest } from "./battery";
import { CHARGE_SETTLE_S, COOLANT, ENGINE_RUNNING_RPM } from "./limits";

export type CheckStatus = "ok" | "warn" | "bad" | "unknown";

export interface CheckItem {
  id: "codes" | "mil" | "battery" | "alternator" | "coolant";
  status: CheckStatus;
  params: Record<string, number>;
  /** Text variant (e.g. "pending" for codes that are only pending). */
  variant?: string;
}

export interface CheckInput {
  /** Trouble codes, when they could be read. */
  codes?: CodeCount & { complete?: boolean };
  /** Check engine light on (from readiness), when read. */
  mil?: boolean;
  rpm?: number;
  voltage?: number;
  coolant?: number;
  /** Seconds since the engine was last seen starting, when it was seen. */
  runningS?: number;
}

export { ENGINE_RUNNING_RPM };

export function evaluate(x: CheckInput): CheckItem[] {
  const items: CheckItem[] = [];
  const c = x.codes;
  if (!c) items.push({ id: "codes", status: "unknown", params: {} });
  else if (c.confirmed + c.permanent > 0) items.push({ id: "codes", status: "bad", params: { confirmed: c.confirmed, permanent: c.permanent, pending: c.pending }, variant: "found" });
  else if (c.pending > 0) items.push({ id: "codes", status: "warn", params: { n: c.pending }, variant: "pending" });
  else items.push({ id: "codes", status: c.complete === false ? "unknown" : "ok", params: {} });

  if (x.mil !== undefined) items.push({ id: "mil", status: x.mil ? "bad" : "ok", params: {} });

  const running = x.rpm !== undefined && Number.isFinite(x.rpm) && x.rpm >= ENGINE_RUNNING_RPM;
  const engineUnknown = x.rpm !== 0 && !running;
  const v = x.voltage !== undefined && Number.isFinite(x.voltage) ? x.voltage : undefined;
  if (engineUnknown) {
    items.push(v === undefined
      ? { id: "battery", status: "unknown", params: {}, variant: "engineUnknownNoReading" }
      : { id: "battery", status: "unknown", params: { v }, variant: "engineUnknown" });
  } else if (v === undefined) items.push({ id: running ? "alternator" : "battery", status: "unknown", params: {} });
  else if (running && x.runningS !== undefined && x.runningS < CHARGE_SETTLE_S) {
    // Just started: the alternator is still refilling what the starter used.
    items.push({ id: "alternator", status: "unknown", params: { v }, variant: "settling" });
  } else if (running) {
    const r = gradeCharge(v);
    const variant = { overcharge: "over", high: "high", smart: "smart", not_charging: "low" } as const;
    items.push({ id: "alternator", status: r.grade, params: { v }, variant: r.note ? variant[r.note as keyof typeof variant] : undefined });
  } else {
    // Connected, engine off: the ignition is on (lower limits).
    items.push({ id: "battery", status: gradeRest(v, true).grade, params: { v } });
  }

  const temp = x.coolant !== undefined && Number.isFinite(x.coolant) ? x.coolant : undefined;
  if (temp === undefined) items.push({ id: "coolant", status: "unknown", params: {} });
  else if (engineUnknown) items.push({ id: "coolant", status: "unknown", params: { c: Math.round(temp) }, variant: "engineUnknown" });
  // With the engine off the coolant climbs by itself for a while (heat soak): never a problem.
  else if (temp >= COOLANT.overheat && running) items.push({ id: "coolant", status: "bad", params: { c: Math.round(temp) }, variant: "hot" });
  else if (temp >= COOLANT.hot && running) items.push({ id: "coolant", status: "warn", params: { c: Math.round(temp) }, variant: "warm" });
  else items.push({ id: "coolant", status: "ok", params: { c: Math.round(temp) }, variant: running ? undefined : "off" });
  return items;
}

/**
 * The worst status, with attention when missing codes or an unconfirmed
 * engine state prevents a reliable overall result.
 */
export function overall(items: CheckItem[]): CheckStatus {
  const order: CheckStatus[] = ["bad", "warn", "ok"];
  for (const s of order) {
    if (!items.some((i) => i.status === s)) continue;
    const incomplete = items.some((i) => i.status === "unknown");
    return s === "ok" && incomplete ? "warn" : s;
  }
  return "unknown";
}
