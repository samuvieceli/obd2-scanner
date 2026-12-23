// One way to count trouble codes for every screen and report: each code once,
// even when the car lists it as stored and permanent, or in two reads.
import type { DtcInfo } from "./api";
import { getLang, t } from "./i18n";

export interface CodeCount {
  /** Codes the car lists as confirmed (stored). */
  confirmed: number;
  /** Codes that are permanent and not in the confirmed list. */
  permanent: number;
  /** Codes that are only pending. */
  pending: number;
}

type CodeLists = Record<"stored" | "pending" | "permanent", Pick<DtcInfo, "code">[]>;

export function countCodes(...reads: CodeLists[]): CodeCount {
  const codes = (list: Pick<DtcInfo, "code">[]) => list.map((d) => d.code.toUpperCase());
  const confirmed = new Set(reads.flatMap((r) => codes(r.stored)));
  const permanent = new Set(reads.flatMap((r) => codes(r.permanent)).filter((c) => !confirmed.has(c)));
  const pending = new Set(reads.flatMap((r) => codes(r.pending)).filter((c) => !confirmed.has(c) && !permanent.has(c)));
  return { confirmed: confirmed.size, permanent: permanent.size, pending: pending.size };
}

/** Different codes in one read, whatever their kind. */
export function totalCodes(read: CodeLists): number {
  const { confirmed, permanent, pending } = countCodes(read);
  return confirmed + permanent + pending;
}

/** "3 confirmados, 1 permanente e 1 pendente": the names of the lists on the Trouble codes screen. */
export function codeCountText(count: CodeCount): string {
  const parts = (["confirmed", "permanent", "pending"] as const).filter((k) => count[k] > 0).map((k) => t(`dtc.count.${k}`, { n: count[k] }));
  return new Intl.ListFormat(getLang(), { type: "conjunction" }).format(parts);
}
