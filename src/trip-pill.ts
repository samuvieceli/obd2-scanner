// The trip in progress, visible from any screen: a pill in the top bar and a
// notice when a trip left open by an earlier run goes on counting.
import { getLang, t } from "./i18n";
import { takeResumedTrip } from "./journey-live";
import { state } from "./store";
import { h, toastAction } from "./ui";

const pill = h("a", { class: "pill pill-on", href: "#/journey" });

/** The pill, or null without a trip. Always the same element, so focus on it can be kept. */
export function tripPill(): HTMLElement | null {
  if (!state.journeyActive) return null;
  pill.title = t("status.tripHelp");
  pill.replaceChildren(h("span", { class: "dot", "aria-hidden": "true" }), t("status.trip"));
  return pill;
}

/** Says once that an old trip is counting again, with the way to it. */
export function noticeResumedTrip() {
  const startedAt = takeResumedTrip();
  if (startedAt === null) return;
  const when = new Date(startedAt).toLocaleString(getLang(), { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
  toastAction(t("journey.resumed", { when }), t("journey.resumedOpen"), () => { location.hash = "#/journey"; });
}
