// One way to count trouble codes for every screen and report: each code once,
// even when the car lists it as stored and permanent, or in two reads.
import type { DtcInfo } from "./api";

export interface CodeCount {
  /** Codes the car confirmed (stored or permanent). */
  confirmed: number;
  /** Codes that are only pending. */
  pending: number;
}

type CodeLists = Record<"stored" | "pending" | "permanent", Pick<DtcInfo, "code">[]>;

export function countCodes(...reads: CodeLists[]): CodeCount {
  const codes = (list: Pick<DtcInfo, "code">[]) => list.map((d) => d.code.toUpperCase());
  const confirmed = new Set(reads.flatMap((r) => codes([...r.stored, ...r.permanent])));
  const pending = new Set(reads.flatMap((r) => codes(r.pending)).filter((c) => !confirmed.has(c)));
  return { confirmed: confirmed.size, pending: pending.size };
}

/** Different codes in one read, whatever their kind. */
export function totalCodes(read: CodeLists): number {
  const { confirmed, pending } = countCodes(read);
  return confirmed + pending;
}
