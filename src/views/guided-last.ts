// The last result of each guided test, kept until the program closes: leaving
// the screen no longer throws a finished test away. In memory only, and shown
// only for the car it was measured on.
import { getLang, t } from "../i18n";
import { profile } from "../prefs";
import { copyCard, drawCard, type Line } from "../share";
import { canExportHistoryItem } from "../recording-owner";
import { isDemo, notSaving, state } from "../store";
import { button, h } from "../ui";
import type { GuidedTestId } from "./guided";

interface Kept {
  car: string;
  at: number;
  complete: boolean;
  /** Built when shown, in the language and units of that moment. */
  lines: () => Line[];
}

const kept = new Map<GuidedTestId, Kept>();

/** A car that is not being saved has no profile of its own: only the same connection counts. */
function carKey(): string {
  if (isDemo()) return "demo";
  return notSaving() ? `visit:${state.vehicleEpoch}` : profile().id;
}

/** Keeps a result. A test left halfway does not replace a complete one. */
export function keepResult(test: GuidedTestId, lines: () => Line[], complete: boolean) {
  const car = carKey();
  const previous = kept.get(test);
  if (!complete && previous?.complete && previous.car === car) return;
  kept.set(test, { car, at: Date.now(), complete, lines });
}

const cardTitle = (test: GuidedTestId) => t(`guided.tabs.${test}`);

/** "Copy image" of a result, for a mechanic. Off in the demo, like the other pictures. */
export function copyResultButton(test: GuidedTestId, lines: () => Line[], at = Date.now()): HTMLButtonElement {
  return button(t("share.copy"), () => {
    if (canExportHistoryItem()) void copyCard(drawCard(cardTitle(test), lines(), undefined, { started_at_unix_ms: at }), `obd2-teste-${test}`, canExportHistoryItem);
  }, "ghost", { title: t(isDemo() ? "share.demo" : "share.help"), disabled: isDemo() });
}

/** The kept result of this car, or null. */
export function lastResultCard(test: GuidedTestId): HTMLElement | null {
  const last = kept.get(test);
  if (!last || last.car !== carKey()) return null;
  const time = new Date(last.at).toLocaleTimeString(getLang(), { hour: "2-digit", minute: "2-digit" });
  return h(
    "section",
    { class: "card guided-last" },
    h("h2", null, t(last.complete ? "guided.last" : "guided.lastPartial", { time })),
    ...last.lines().map((l) => h("p", { class: l.muted ? "muted small" : "" }, l.bold ? h("strong", null, l.text) : l.text)),
    h("p", { class: "muted small" }, t("guided.lastNote")),
    h("div", { class: "actions" }, copyResultButton(test, last.lines, last.at)),
  );
}
