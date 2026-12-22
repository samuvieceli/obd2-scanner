// "Ver um exemplo": replays a drive of a made-up car (src-tauri/src/example.rs)
// and shows its report, to get to know the program without a car. Its adapter
// text carries the demo marker, so nothing of it can be saved or exported.
import { api, type Session } from "../api";
import { getLang, t } from "../i18n";
import { button, busy, errorText, toast } from "../ui";
import { buildReportHtml } from "./report";
import { openReport, replay } from "./sessions";

/** Mirrored in src-tauri/src/example.rs. */
const ADAPTER = "Example (Demo)";

export function isExample(session: Pick<Session, "adapter">): boolean {
  return session.adapter === ADAPTER;
}

export function exampleButton(cls = "btn btn-secondary"): HTMLButtonElement {
  const btn: HTMLButtonElement = button(t("example.open"), () => busy(btn, async () => {
    try {
      replay(t("example.name"), await api.exampleRecording(getLang()));
    } catch (e) {
      toast(errorText(e), "error");
    }
  }), "secondary", { class: cls });
  return btn;
}

/** Only for reading: the report window comes without save and print. */
export function exampleReportButton(cls: string): HTMLButtonElement {
  const btn: HTMLButtonElement = button(t("example.report"), () => busy(btn, async () => {
    try {
      const report = await api.exampleReport(getLang());
      openReport(buildReportHtml(report, undefined, { notice: t("example.notice") }), undefined, undefined, false, true);
    } catch (e) {
      toast(errorText(e), "error");
    }
  }), "ghost", { class: cls });
  return btn;
}
