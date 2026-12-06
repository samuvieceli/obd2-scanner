// Plain-language formatting and stop-time notices for recording events
// (trouble codes, check-engine light, threshold alerts, manual marks).
import type { AutoEvent } from "./api";
import { pidText, t } from "./i18n";
import { toast } from "./ui";

/** Plain-language name of an event: "Code P0301 (confirmed)", "Check-engine light turned on"... */
export function eventLabel(e: AutoEvent): string {
  switch (e.kind) {
    case "dtc_stored":
      return t("blackbox.event.stored", { code: e.code ?? "" });
    case "dtc_pending":
      return t("blackbox.event.pending", { code: e.code ?? "" });
    case "mil":
      return e.code ? t("blackbox.event.milCode", { code: e.code }) : t("blackbox.event.mil");
    case "alert":
      return t("blackbox.event.alert", { name: e.code ? pidText(e.code).name : "" });
    default:
      return t("blackbox.event.manual");
  }
}

/** Short list of the reasons, for a toast or a list row. */
export function eventsText(list: AutoEvent[]): string {
  return [...new Set(list.map(eventLabel))].join(" · ");
}

/** After the user stops a recording in which faults were noticed. */
export function recordingStoppedNotice(list: AutoEvent[]) {
  const faults = list.filter((e) => e.kind !== "manual");
  if (faults.length) toast(t("blackbox.stoppedWithFaults", { what: eventsText(faults) }), "info");
}
