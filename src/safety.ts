import { readText, writeText } from "./storage";

// Safety notice shown when the program opens. The user confirms it once;
// it comes back only when its text changes in an important way (raise
// SAFETY_VERSION then). Kept in the window storage, like the preferences.

/** Raise when the notice gains or changes an important point. */
export const SAFETY_VERSION = 1;

/** The points of the notice, in order (texts in locales, under safety.items). */
export const SAFETY_ITEMS = ["driving", "tests", "hints", "readOnly", "cables", "warranty"] as const;

const KEY = "safetyAccepted";

/** True when the notice must be shown: never confirmed, or confirmed an older text. */
export function needsSafetyNotice(accepted: string | null): boolean {
  const v = Number(accepted);
  return !Number.isInteger(v) || v < SAFETY_VERSION;
}

export function safetyPending(): boolean {
  // No storage: readText gives null and the notice shows every time rather than never.
  return needsSafetyNotice(readText(KEY));
}

export function acceptSafety() {
  writeText(KEY, String(SAFETY_VERSION)); // if it fails, shown again next time
}
