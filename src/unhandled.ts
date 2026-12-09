import { t } from "./i18n";
import { errorText, toast } from "./ui";

/** At most one notice in this window, so a failing loop does not flood the screen (I-2). */
export const NOTICE_GAP_MS = 5000;

// Browser noise that is not a failed action.
const IGNORED = [/ResizeObserver loop/i, /^Script error\.?$/i];

let last = -Infinity;

function text(reason: unknown): string {
  if (reason instanceof Error) return reason.message;
  return errorText(reason);
}

/**
 * Shows a short error when a button's action fails without its own handling,
 * so the button does not look like it "did nothing". The debug diary still
 * records the details (debuglog.ts). Returns whether a notice was shown.
 */
export function noticeUnhandled(reason: unknown, now = Date.now()): boolean {
  const message = text(reason).trim();
  if (!message || IGNORED.some((re) => re.test(message))) return false;
  if (now - last < NOTICE_GAP_MS) return false;
  last = now;
  toast(t("errors.unexpected", { message }), "error");
  return true;
}

let installed = false;

export function initUnhandledNotice() {
  if (installed) return;
  installed = true;
  window.addEventListener("error", (e) => void noticeUnhandled(e.error ?? e.message));
  window.addEventListener("unhandledrejection", (e) => void noticeUnhandled(e.reason));
}

/** Tests only. */
export function resetUnhandledNotice() {
  last = -Infinity;
}
