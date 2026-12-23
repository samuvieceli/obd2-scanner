// Renders interpretation findings (shared by dashboard, Mode 06, reports).
//
// A finding says what was seen. When the readings allow more than one
// explanation, it also lists the possible causes, most likely first, and
// says plainly that the cause cannot be pinned down; clues explain why the
// order is what it is ("only at idle", "both banks").
import type { Finding } from "../api";
import { activeAlerts } from "../alerts";
import { pidText, t } from "../i18n";
import { state } from "../store";
import { escapeHtml, h } from "../ui";

/** Texts shared by a finding and its causes: `mixture_lean_b1` -> bank 1. */
function split(f: Finding): { id: string; params: Record<string, string | number> } {
  const m = /^(.*)_b([1-4])$/.exec(f.id);
  const params: Record<string, string | number> = { ...f.values };
  if (m) params.bank = m[2];
  if (f.codes) params.codes = f.codes.join(", ");
  return { id: m ? m[1] : f.id, params };
}

/** `mixture_lean_b1` -> text of `findings.mixture_lean` with bank 1. */
export function findingText(f: Finding): string {
  const { id, params } = split(f);
  // "{value} °C", "{baro} kPa"... follow the chosen units (see units.ts).
  return t(`findings.${id}`, params);
}

export interface Cause {
  name: string;
  check: string;
}

export interface FindingCauses {
  /** "Cannot pin down the cause..." (several) or "Most likely cause:". */
  intro: string;
  clues: string[];
  causes: Cause[];
}

/** The possible causes of a finding, or `null` when it has none. */
export function findingCauses(f: Finding): FindingCauses | null {
  const ids = f.causes ?? [];
  if (!ids.length) return null;
  const { params } = split(f);
  return {
    intro: t(ids.length > 1 ? "findings.causesMany" : "findings.causesOne"),
    clues: (f.clues ?? []).map((c) => t(`clues.${c}`, params)),
    causes: ids.map((c) => ({ name: t(`causes.${c}.name`, params), check: t(`causes.${c}.check`, params) })),
  };
}

/** One line for short lists: the finding and the names of its causes. */
export function findingLine(f: Finding): string {
  const c = findingCauses(f);
  if (!c) return findingText(f);
  return `${findingText(f)} ${c.intro} ${c.causes.map((x, i) => `${i + 1}) ${x.name}`).join("; ")}.`;
}

/** The causes as HTML, for the printable reports. */
export function findingCausesHtml(f: Finding): string {
  const c = findingCauses(f);
  if (!c) return "";
  const e = escapeHtml;
  return `<div class="causes">${c.clues.map((x) => `<p class="muted">${e(x)}</p>`).join("")}<p>${e(c.intro)}</p><ol>${c.causes
    .map((x) => `<li><b>${e(x.name)}</b> — ${e(x.check)}</li>`)
    .join("")}</ol></div>`;
}

// Live findings are drawn again every second: remember which cause lists the
// user opened, so they stay open.
const opened = new Set<string>();

function causesBox(f: Finding): HTMLElement | null {
  const c = findingCauses(f);
  if (!c) return null;
  const summary = c.causes.length > 1 ? t("findings.causesToggle", { count: c.causes.length }) : t("findings.causesToggleOne");
  const box = h(
    "details",
    { class: "finding-causes" },
    h("summary", { "data-focus-id": `causes:${f.id}` }, summary),
    c.clues.map((x) => h("p", { class: "muted small" }, x)),
    h("p", { class: "small" }, c.intro),
    h(
      "ol",
      { class: "small" },
      c.causes.map((x) => h("li", null, h("strong", null, x.name), " — ", x.check)),
    ),
  );
  box.open = opened.has(f.id);
  box.addEventListener("toggle", () => (box.open ? opened.add(f.id) : opened.delete(f.id)));
  return box;
}

/** Seconds of readings most checks need before they can tell (see interpret.rs). */
export const SETTLE_S = 30;

/**
 * What to say beside the findings, so that the box never reads "all fine"
 * while an alert is on or while the checks still gather readings.
 */
export function findingsNote(list: Finding[]): string {
  const explained = list.some((f) => f.severity === "warning" || f.severity === "critical");
  if (activeAlerts.size && !explained) {
    return t("dashboard.findingsAlert", { names: [...activeAlerts].map((k) => pidText(k).name).join(", ") });
  }
  if (list.length) return "";
  if (!Object.keys(state.latest).length) return t("dashboard.findingsEmpty");
  let first = Infinity;
  for (const s of state.history.values()) first = Math.min(first, s.t[0] ?? Infinity);
  const settled = state.lastFrameT !== undefined && state.lastFrameT - first >= SETTLE_S;
  return t(settled ? "dashboard.findingsNormal" : "dashboard.findingsWaiting");
}

/** `action`: a button of each finding (the dashboard's "Conferir"). */
export function findingList(list: Finding[], action?: (f: Finding) => HTMLElement | null): HTMLElement {
  return h(
    "ul",
    { class: "findings" },
    list.map((f) =>
      h(
        "li",
        { class: `finding sev-${f.severity}` },
        h("span", { class: "sev-dot", "aria-hidden": "true" }),
        h("div", { class: "finding-body" }, h("span", null, findingText(f)), causesBox(f), action?.(f)),
      ),
    ),
  );
}
