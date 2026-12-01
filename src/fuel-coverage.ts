// How much of a trip the fuel flow was actually read.
//
// Litres and cost are added up only over the seconds with a flow reading. If
// the trip computer was switched on halfway, or the car stopped answering for
// a while, those totals cover just part of the trip and must not be shown as
// the whole. Coverage is measured in TIME with the engine possibly running
// (not in distance): a gap while the car is stopped with the engine idling
// adds no distance, but burns fuel all the same.
//
// A flow of 0 L/h is a valid reading (engine off, fuel cut-off) and counts as
// read. Only a missing reading (no value at all) counts as a gap.

/** From this share of the time with a reading, litres and cost count as the whole trip. */
export const COMPLETE_SHARE = 0.95;
/** Below this share the litres say too little about the trip: they are not shown. */
export const MIN_SHARE = 0.25;
/** Less engine-on time than this (seconds) is too short to judge. */
const MIN_DUE_S = 10;

/**
 * - `complete`: the whole trip has a fuel reading (or it is too short to tell).
 * - `partial`: part of it has; litres and cost are a lower bound.
 * - `none`: almost none has; litres and cost are not shown.
 * - `unknown`: an older record that did not keep the time; shown as it always was.
 */
export type FuelCoverage = "complete" | "partial" | "none" | "unknown";

/** Time (s) with a fuel reading and time (s) when one was due, to a verdict. */
export function fuelCoverage(readS: number | undefined, dueS: number | undefined): FuelCoverage {
  if (readS === undefined || dueS === undefined || !Number.isFinite(readS) || !Number.isFinite(dueS)) return "unknown";
  if (dueS < MIN_DUE_S) return "complete";
  const share = Math.min(1, Math.max(0, readS / dueS));
  return share >= COMPLETE_SHARE ? "complete" : share >= MIN_SHARE ? "partial" : "none";
}

/** Share (0–1) of the due time that has a reading, or undefined when unknown. */
export function fuelCoverageShare(readS: number | undefined, dueS: number | undefined): number | undefined {
  if (readS === undefined || dueS === undefined || !(dueS > 0)) return undefined;
  return Math.min(1, Math.max(0, readS / dueS));
}

/** Litres and cost can be shown (as the whole or as a partial value). */
export const fuelTotalsShown = (c: FuelCoverage) => c !== "none";
