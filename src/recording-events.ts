// Plain-language formatting and stop-time notices for recording events
// (trouble codes, check-engine light, threshold alerts, manual marks).
import type { AutoEvent } from "./api";
import { pidText, t } from "./i18n";
import { toast } from "./ui";

/** Plain-language name of an event: "Code P0301 (confirmed)", "Check-engine light turned on"... */
export function eventLabel(e: AutoEvent): string {
  switch (e.kind) {
    case "dtc_stored":
      return t("recording.event.stored", { code: e.code ?? "" });
    case "dtc_pending":
      return t("recording.event.pending", { code: e.code ?? "" });
    case "mil":
      return e.code ? t("recording.event.milCode", { code: e.code }) : t("recording.event.mil");
    case "alert":
      return t("recording.event.alert", { name: e.code ? pidText(e.code).name : "" });
    default:
      return t("recording.event.manual");
  }
}

/** Short list of the reasons, for a toast or a list row. */
export function eventsText(list: AutoEvent[]): string {
  return [...new Set(list.map(eventLabel))].join(" · ");
}

/** After the user stops a recording in which faults were noticed. */
export function recordingStoppedNotice(list: AutoEvent[]) {
  const faults = list.filter((e) => e.kind !== "manual");
  if (faults.length) toast(t("recording.stoppedWithFaults", { what: eventsText(faults) }), "info");
}
