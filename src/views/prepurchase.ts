// Pre-purchase check screen: a five-step assistant for looking at a used car
// before buying it, ending in a traffic light and a printable report.
//
// 1. Car data   – name, VIN from the document, dashboard distance (typed).
// 2. Engine off – VIN, codes, readiness, "since codes were cleared"
//                 counters, odometer, battery at rest, ECU scan.
// 3. Start/idle – cranking voltage, then 3 minutes of idle: charging, fuel
//                 trims, live findings; Mode 06 and the codes again after.
// 4. Test drive – optional recording, analysed like any recording.
// 5. Result     – lights per item (prepurchase.ts), history, report.
//
// Only reads: nothing is written to the car. The grading rules live in
// ../prepurchase.ts; this file gathers the reads and draws the screen.
import { diagnosticRequest } from "../reading-context";
import { api, type DtcInfo, type FreezeFrame } from "../api";
import { fmtNum, getLang, pidText, t } from "../i18n";
import { freshValue, recentValue, isDemo, isSupported, notSaving, on, setTestActive, state } from "../store";
import { addProfileForVin, prefs, profile, STANDARD_PROFILE } from "../prefs";
import { canImportVehicleData } from "../recording-owner";
import { BatteryTest } from "../battery";
import {
  IdleCollector,
  SECTIONS,
  compareChecks,
  deleteCheck,
  evaluate,
  loadChecks,
  mergeDtcReports,
  missingKeyItems,
  summaryKey,
  normalizeVin,
  overall,
  saveCheck,
  type CheckData,
  type CheckItem,
  type Light,
  type SavedCheck,
} from "../prepurchase";
import { fromDisplay, displayUnit } from "../units";
import { diagnosticsSaved } from "../recording-diagnostics";
import { busy, button, clear, confirmSheet, errorText, fmtValue, h, infoTip, notConnected, preserveFocus, toast, unitOf } from "../ui";
import { focusPolling } from "./guided";
import { totalCodes } from "../dtc-count";
import { toggleRecording } from "./dashboard";
import { openReport } from "./sessions";
import { buildPrepurchaseHtml, itemDetails, itemText } from "./prepurchase-report";
import { engineFacts } from "./engine-settings";
import { validEngineFacts } from "../engine-settings";

/** Yes/no question in the program's own dialog (a browser confirm() would block the window). */
const confirmAsk = (message: string) =>
  confirmSheet(message, { title: t("prepurchase.title"), kind: "warning", okLabel: t("common.yes"), cancelLabel: t("common.no") });

type Step = "info" | "off" | "idle" | "drive" | "result";
const STEPS: Step[] = ["info", "off", "idle", "drive", "result"];

/** Seconds of idle the check waits for, and the least before "finish now". */
export const IDLE_S = 180;
const IDLE_MIN_S = 60;

const COUNTERS = ["distance_mil", "time_with_mil", "warmups_since_clear", "distance_since_clear", "time_since_clear", "odometer"];
const IDLE_KEYS = ["rpm", "speed", "coolant_temp", "stft_b1", "ltft_b1", "stft_b2", "ltft_b2", "closed_loop_b1"];

interface Run {
  id: string;
  name: string;
  step: Step;
  data: CheckData;
  /** Code descriptions for the report, by code. */
  dtcText: Record<string, string>;
  freeze?: FreezeFrame;
  /** Steps already done (or skipped). */
  done: Set<Step>;
  origin?: { connectionId: number; linkRevision: number; demo: boolean; unsaved: boolean; vin?: string | null; profileId?: string };
  driveId?: string;
  vehicleChanged?: boolean;
  /** Something of this car was already read: only the same VIN goes on after a drop. */
  read?: boolean;
  result?: { check: SavedCheck; stored: boolean };
}

/** The check in progress survives leaving the screen (not closing the app). */
let run: Run | null = null;
/** A saved check opened from the history. */
let viewing: SavedCheck | null = null;

const newRun = (): Run => ({ id: String(Date.now()), name: "", step: "info", data: {}, dtcText: {}, done: new Set() });

const vehicleReady = () =>
  state.connection === "connected" && !state.link && !state.vehicleError && !state.identifyingVehicle && !state.playback;

const matchesOrigin = (r: Run) =>
  !r.vehicleChanged && vehicleReady() && r.origin?.connectionId === state.connectionId && r.origin.linkRevision === state.linkRevision;

const sameVehicle = (r: Run): boolean => {
  if (!r.origin || state.connection !== "connected" || state.connectionId !== r.origin.connectionId) return false;
  if (r.origin.demo !== isDemo()) return false;
  if (!r.origin.unsaved && (notSaving() || (r.origin.profileId && profile().id !== r.origin.profileId))) return false;
  const nowVin = normalizeVin(state.vehicle?.identity.vin);
  if (r.origin.vin && nowVin !== r.origin.vin) return false;
  return true;
};

/** The test drive is in a recording of its own: finishing it needs no connection. */
const driveRecorded = (r: Run) => r.step === "drive" && !!r.driveId && !r.vehicleChanged;

/** The link of this check fell and may come back by itself (or the car is silent). */
const waitingLink = (r: Run) =>
  !r.vehicleChanged && !vehicleReady() && !state.playback && state.connection === "connected" && state.connectionId === r.origin?.connectionId;

/** After a drop, the check goes on with the new link when the car is known to be the same. */
function followLink(r: Run) {
  if (!r.origin || r.vehicleChanged || matchesOrigin(r) || !vehicleReady() || !sameVehicle(r)) return;
  const vin = normalizeVin(state.vehicle?.identity.vin);
  if (r.read && (!vin || vin !== r.origin.vin)) return;
  r.origin.vin ??= vin;
  r.origin.linkRevision = state.linkRevision;
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  let cleanup: (() => void) | void;
  const currentLink = () => run && driveRecorded(run) ? (state.playback ? null : "recorded") : vehicleReady() ? `${state.connectionId}:${state.linkRevision}` : null;
  let renderedLink = currentLink();
  const draw = () => preserveFocus(page, () => {
    cleanup?.();
    cleanup = undefined;
    clear(page);
    renderedLink = currentLink();
    setTestActive("prepurchase", !!run && run.step !== "info" && run.step !== "result" && !viewing);
    page.append(h("h1", null, t("prepurchase.title")));
    if (viewing) cleanup = savedView(page, viewing, draw);
    else if (!run) cleanup = startView(page, draw);
    else cleanup = stepView(page, run, draw);
  });
  draw();
  const offConn = on("connection", () => {
    if (!run || run.step === "info" || run.step === "result") return;
    if (renderedLink !== null && run.step === "idle" && run.origin && state.connection === "connected" && state.connectionId === run.origin.connectionId && !state.playback) {
      if (state.link || state.recheckingVehicle || state.identifyingVehicle) return;
      if (!state.vehicleError && sameVehicle(run)) {
        run.origin.linkRevision = state.linkRevision;
        renderedLink = currentLink();
        return;
      }
    }
    if (renderedLink !== currentLink()) draw();
  });
  return () => {
    offConn();
    cleanup?.();
    setTestActive("prepurchase", false);
  };
}

// ---------------------------------------------------------------------------
// Shared pieces

const LIGHT_CLASS: Record<Light, string> = { ok: "badge-ok", warn: "badge-warn", bad: "badge-danger", unknown: "" };

function lightBadge(l: Light | "partial"): HTMLElement {
  return h("span", { class: `badge ${l === "partial" ? "" : LIGHT_CLASS[l]}` }, t(`prepurchase.light.${l}`));
}

/** Overall light of a saved check, "partial" when green but much was not checked (as on screen and in the report). */
function savedBadge(c: SavedCheck): HTMLElement {
  return lightBadge(c.light === "ok" ? summaryKey(c.items) : c.light);
}

function stepper(current: Step, done: Set<Step>): HTMLElement {
  return h(
    "ol",
    { class: "pp-stepper", "aria-label": t("prepurchase.stepsLabel") },
    STEPS.map((s) =>
      h(
        "li",
        { class: s === current ? "current" : done.has(s) ? "done" : "todo", "aria-current": s === current ? "step" : undefined },
        t(`prepurchase.steps.${s}.short`),
      ),
    ),
  );
}

const needsLook = (i: CheckItem) => i.light === "bad" || i.light === "warn";

/** Every item by section: problems and points of attention open, the rest
 * (green and not checked) folded under one line per section. */
export function itemList(items: CheckItem[], dtcText: Record<string, string>): HTMLElement {
  const box = h("div", { class: "pp-sections" });
  const entry = (i: CheckItem) => {
    const details = itemDetails(i, dtcText);
    return h(
      "li",
      { class: `pp-item pp-${i.light}` },
      h("div", { class: "pp-item-head" }, lightBadge(i.light), " ", h("strong", null, t(`prepurchase.items.${i.id}.title`)), " ", infoTip(t(`prepurchase.items.${i.id}.help`))),
      h("p", null, itemText(i)),
      details.length ? h("ul", { class: "muted small" }, details.map((d) => h("li", null, d))) : null,
    );
  };
  for (const sec of SECTIONS) {
    const list = items.filter((i) => i.section === sec);
    if (!list.length) continue;
    const open = list.filter(needsLook);
    const rest = list.filter((i) => !needsLook(i));
    const restCount = (l: Light) => rest.filter((i) => i.light === l).length;
    const restLabel = (["ok", "unknown"] as Light[]).filter((l) => restCount(l)).map((l) => `${t(`prepurchase.light.${l}`)}: ${restCount(l)}`).join(" · ");
    box.append(
      h(
        "section",
        { class: "card" },
        h("h2", null, t(`prepurchase.sections.${sec}`)),
        open.length ? h("ul", { class: "pp-items" }, open.map(entry)) : null,
        rest.length
          ? h(
              "details",
              { class: "pp-rest" },
              h("summary", null, t(open.length ? "prepurchase.result.otherItems" : "prepurchase.result.allItems", { n: rest.length }), " ", h("span", { class: "muted small" }, `(${restLabel})`)),
              h("ul", { class: "pp-items" }, rest.map(entry)),
            )
          : null,
      ),
    );
  }
  return box;
}

/** The top of the result: what to ask the seller and what to do next. */
export function nextSteps(items: CheckItem[]): HTMLElement {
  const l = summaryKey(items);
  const look = [...items.filter((i) => i.light === "bad"), ...items.filter((i) => i.light === "warn")].slice(0, 5);
  return h(
    "section",
    { class: "card pp-next" },
    look.length
      ? [
          h("h2", null, t("prepurchase.result.askSeller")),
          h("ul", null, look.map((i) => h("li", null, h("strong", null, t(`prepurchase.items.${i.id}.title`)), ": ", itemText(i)))),
        ]
      : null,
    h("h2", null, t("prepurchase.result.decisionTitle")),
    h("p", null, t(`prepurchase.result.decision.${l}`)),
  );
}

function summaryCard(items: CheckItem[]): HTMLElement {
  const l = summaryKey(items);
  const missing = missingKeyItems(items);
  const counts = (["bad", "warn", "ok", "unknown"] as Light[]).map((x) => [x, items.filter((i) => i.light === x).length] as const);
  return h(
    "section",
    { class: `card pp-summary pp-${l === "partial" ? "unknown" : l}` },
    h("div", { class: "pp-light", "aria-hidden": "true" }, h("span", { class: "red" }), h("span", { class: "yellow" }), h("span", { class: "green" })),
    h(
      "div",
      null,
      h("h2", null, t(`prepurchase.overall.${l}.title`)),
      h("p", null, t(`prepurchase.overall.${l}.text`)),
      h("p", { class: "muted small" }, counts.filter(([, n]) => n).map(([x, n]) => `${t(`prepurchase.light.${x}`)}: ${n}`).join(" · ")),
      missing.length ? h("p", { class: "warn-text small" }, t("prepurchase.missing", { items: missing.map((id) => t(`prepurchase.items.${id}.title`)).join(", ") })) : null,
    ),
  );
}

function limitsCard(): HTMLElement {
  return h(
    "section",
    { class: "card" },
    h("h2", null, t("prepurchase.limits.title")),
    h("ul", null, ["odometer", "systems", "history", "notAll", "prepared"].map((k) => h("li", null, t(`prepurchase.limits.${k}`)))),
    h("p", null, h("strong", null, t("prepurchase.limits.next"))),
  );
}

const fmtDate = (ms: number) => new Date(ms).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });

// ---------------------------------------------------------------------------
// Start: what the check does, its limits and the saved checks

function startView(page: HTMLElement, draw: () => void) {
  page.append(
    h("p", { class: "lead" }, t("prepurchase.intro")),
    h(
      "section",
      { class: "card" },
      h("h2", null, t("prepurchase.howTitle")),
      h("ol", null, STEPS.map((s) => h("li", null, h("strong", null, t(`prepurchase.steps.${s}.short`)), " — ", t(`prepurchase.steps.${s}.summary`)))),
      h("p", { class: "muted small" }, t("prepurchase.needs")),
      h(
        "div",
        { class: "actions" },
        button(t("prepurchase.start"), () => {
          run = newRun();
          draw();
        }, "primary"),
      ),
    ),
    limitsCard(),
    historyCard(draw),
  );
}

let compareIds: string[] = [];

function historyCard(draw: () => void): HTMLElement {
  const checks = loadChecks().reverse();
  const card = h("section", { class: "card" }, h("h2", null, t("prepurchase.history.title")));
  if (!checks.length) {
    card.append(h("p", { class: "muted" }, t("prepurchase.history.empty")));
    return card;
  }
  compareIds = compareIds.filter((id) => checks.some((c) => c.id === id));
  const compareBox = h("div");
  const renderCompare = () => {
    clear(compareBox);
    const chosen = compareIds.map((id) => checks.find((c) => c.id === id)!).filter(Boolean);
    if (chosen.length < 2) {
      compareBox.append(h("p", { class: "muted small" }, t("prepurchase.history.compareHint")));
      return;
    }
    compareBox.append(
      h("h3", null, t("prepurchase.history.compareTitle")),
      h(
        "div",
        { class: "table-wrap" },
        h(
          "table",
          { class: "table" },
          h("thead", null, h("tr", null, h("th", null, t("prepurchase.history.item")), chosen.map((c) => h("th", null, c.name || fmtDate(c.at))))),
          h(
            "tbody",
            null,
            h("tr", null, h("th", { scope: "row" }, t("prepurchase.history.overall")), chosen.map((c) => h("td", null, savedBadge(c)))),
            compareChecks(chosen).map((r) =>
              h("tr", null, h("th", { scope: "row" }, t(`prepurchase.items.${r.id}.title`)), r.lights.map((l) => h("td", null, lightBadge(l)))),
            ),
          ),
        ),
      ),
    );
  };
  card.append(
    h("p", { class: "muted small" }, t("prepurchase.history.intro")),
    h(
      "div",
      { class: "table-wrap" },
      h(
        "table",
        { class: "table" },
        h(
          "thead",
          null,
          h("tr", null, [t("prepurchase.history.compare"), t("prepurchase.history.date"), t("prepurchase.history.name"), t("prepurchase.history.overall"), ""].map((c) => h("th", null, c))),
        ),
        h(
          "tbody",
          null,
          checks.map((c) =>
            h(
              "tr",
              null,
              h(
                "td",
                null,
                h("input", {
                  type: "checkbox",
                  "data-focus-id": `pp-cmp:${c.id}`,
                  "aria-label": `${t("prepurchase.history.compare")}: ${c.name || fmtDate(c.at)}`,
                  checked: compareIds.includes(c.id),
                  onchange: (ev: Event) => {
                    const on_ = (ev.target as HTMLInputElement).checked;
                    compareIds = on_ ? [...compareIds, c.id].slice(-3) : compareIds.filter((x) => x !== c.id);
                    draw();
                  },
                }),
              ),
              h("td", null, fmtDate(c.at)),
              h("td", null, h("strong", null, c.name || "—"), c.vin ? h("div", { class: "muted small mono" }, c.vin) : null),
              h("td", null, savedBadge(c)),
              h(
                "td",
                { class: "actions" },
                button(t("prepurchase.history.open"), () => {
                  viewing = c;
                  draw();
                }, "ghost"),
                boughtButton(c, draw),
                button(t("prepurchase.history.delete"), async () => {
                  if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
                  if (!(await confirmAsk(t("prepurchase.history.deleteConfirm", { name: c.name || fmtDate(c.at) })))) return;
                  if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
                  if (!deleteCheck(c.id)) return toast(t("prepurchase.writeFailed"), "error");
                  draw();
                }, "ghost", { "data-focus-id": `pp-del:${c.id}`, disabled: !canImportVehicleData(), title: canImportVehicleData() ? undefined : t("carSave.importBlocked") }),
              ),
            ),
          ),
        ),
      ),
    ),
    compareBox,
  );
  renderCompare();
  return card;
}

/**
 * "Comprei este carro": the evaluated car (known by the VIN read or typed)
 * becomes one of your vehicles. Its checks stay tied to that VIN, so they
 * belong to the new profile; the next connection opens it by itself.
 */
function boughtButton(c: SavedCheck, draw: () => void): HTMLElement | null {
  const vin = normalizeVin(c.vin);
  if (!vin || !canImportVehicleData()) return null;
  const owner = prefs().profiles.find((p) => normalizeVin(p.vin) === vin);
  if (owner) return h("span", { class: "muted small" }, t("prepurchase.history.isProfile", { name: owner.name }));
  return button(t("prepurchase.history.bought"), () => {
    if (!canImportVehicleData()) {
      toast(t("carSave.importBlocked"), "info");
      return;
    }
    try {
      const created = addProfileForVin(vin, c.name.trim().slice(0, 40), false);
      toast(t("prepurchase.history.boughtDone", { name: created.name }), "ok");
      draw();
    } catch (error) {
      toast(errorText(error), "error");
    }
  }, "ghost", { title: t("prepurchase.history.boughtHelp") });
}

function savedView(page: HTMLElement, c: SavedCheck, draw: () => void) {
  page.append(
    h("p", { class: "lead" }, t("prepurchase.savedLead", { name: c.name || "—", date: fmtDate(c.at) })),
    h(
      "div",
      { class: "actions" },
      button(t("prepurchase.reportButton"), () => {
        const html = buildPrepurchaseHtml(c, state.appVersion);
        if (canImportVehicleData()) openReport(html, "obd2-pre-compra");
        else openReport(html, "obd2-pre-compra", undefined, false, true);
      }, "primary"),
      button(t("prepurchase.back"), () => {
        viewing = null;
        draw();
      }, "ghost"),
    ),
    summaryCard(c.items),
    nextSteps(c.items),
    engineCard(c) ?? "",
    itemList(c.items, c.dtcText ?? {}),
    limitsCard(),
  );
}

// ---------------------------------------------------------------------------
// Steps

function stepView(page: HTMLElement, r: Run, draw: () => void): (() => void) | void {
  page.append(stepper(r.step, r.done));
  const box = h("div");
  const footer = h(
    "div",
    { class: "actions pp-cancel" },
    button(t("prepurchase.cancel"), async () => {
      if (r.step !== "result" && !(await confirmAsk(t("prepurchase.cancelConfirm")))) return;
      run = null;
      draw();
    }, "ghost"),
  );
  page.append(box);
  if (r.step !== "result") page.append(footer);
  const go = (next: Step, finished: Step = r.step) => {
    if (run !== r || !box.isConnected) return;
    r.done.add(finished);
    r.step = next;
    draw();
  };
  const needsCar = r.step === "off" || r.step === "idle" || r.step === "drive";
  if (needsCar && state.playback) {
    box.append(h("div", { class: "alert" }, h("p", null, t("guided.needsLive"))));
    return;
  }
  const recorded = driveRecorded(r);
  if (needsCar && !recorded) followLink(r);
  if (needsCar && !recorded && waitingLink(r)) return waitView(box, go);
  if (needsCar && !recorded && r.origin && !matchesOrigin(r)) {
    box.append(
      h("p", { class: "alert alert-warning", role: "status" }, t("prepurchase.vehicleChanged")),
      h("div", { class: "actions" }, button(t("prepurchase.toResult"), () => go("result"), "ghost"),
        button(t("prepurchase.result.newCheck"), () => { run = newRun(); draw(); }, "primary")),
    );
    return;
  }
  if (needsCar && !recorded && !vehicleReady()) {
    box.append(
      notConnected(),
      h("div", { class: "actions" }, button(t("prepurchase.toResult"), () => go("result"), "ghost")),
    );
    return;
  }
  if (needsCar) {
    r.origin ??= {
      connectionId: state.connectionId,
      linkRevision: state.linkRevision,
      demo: isDemo(),
      unsaved: notSaving(),
      vin: normalizeVin(r.data.ecuVin ?? state.vehicle?.identity.vin),
      profileId: notSaving() ? undefined : profile().id,
    };
  }
  switch (r.step) {
    case "info":
      return infoStep(box, r, go);
    case "off":
      return offStep(box, r, go, draw);
    case "idle":
      return idleStep(box, r, go);
    case "drive":
      return driveStep(box, r, go, draw);
    case "result":
      return resultStep(box, r, draw);
  }
}

type Go = (next: Step, finished?: Step) => void;

/** The adapter or the car stopped answering: the step comes back with it. */
function waitView(box: HTMLElement, go: Go): () => void {
  const text = h("p", { class: "alert alert-warning", role: "status" });
  const render = () => {
    text.textContent = !state.link ? t(state.vehicleError ? "link.vehicle_silent" : "link.recheckingBanner")
      : state.link.state === "reconnecting" ? t("link.reconnectingBanner", { attempt: state.link.attempt, s: state.link.nextInS })
      : t(state.link.state === "reconnected" ? "link.recheckingBanner" : "link.recoveringBanner");
  };
  render();
  box.append(text, h("div", { class: "actions" }, button(t("prepurchase.toResult"), () => go("result"), "ghost")));
  return on("connection", render);
}

function stepHeader(step: Step): HTMLElement[] {
  return [h("h2", null, t(`prepurchase.steps.${step}.title`)), h("p", { class: "muted" }, t(`prepurchase.steps.${step}.intro`))];
}

// 1. Car data --------------------------------------------------------------

function infoStep(box: HTMLElement, r: Run, go: Go) {
  const nameIn = h("input", { type: "text", value: r.name, maxlength: 60, placeholder: t("prepurchase.info.namePlaceholder") });
  const vinIn = h("input", { type: "text", value: r.data.docVin ?? "", maxlength: 25, class: "mono", autocomplete: "off", spellcheck: false, placeholder: "9BW…" });
  const dashUnit = displayUnit("km");
  const kmIn = h("input", { type: "number", min: 0, step: 1, inputmode: "numeric", value: r.data.dashKm === undefined ? "" : String(Math.round(r.data.dashKm * (dashUnit === "km" ? 1 : 0.621371))) });
  const vinMsg = h("p", { class: "small", "aria-live": "polite" });
  const checkVin = () => {
    const raw = vinIn.value.trim();
    if (!raw) {
      vinMsg.className = "muted small";
      vinMsg.textContent = t("prepurchase.info.vinOptional");
      return true;
    }
    const v = normalizeVin(raw);
    vinMsg.className = v ? "ok-text small" : "warn-text small";
    vinMsg.textContent = v ? t("prepurchase.info.vinOk", { vin: v }) : t("prepurchase.info.vinBad", { n: raw.replace(/[\s-]/g, "").length });
    return !!v;
  };
  vinIn.addEventListener("input", checkVin);
  checkVin();
  const field = (label: string, input: HTMLElement, help: string, extra?: HTMLElement) =>
    h("label", { class: "pp-field" }, h("span", null, label, " ", infoTip(help)), input, extra ?? null);
  box.append(
    h(
      "section",
      { class: "card" },
      ...stepHeader("info"),
      h(
        "div",
        { class: "pp-form" },
        field(t("prepurchase.info.name"), nameIn, t("prepurchase.info.nameHelp")),
        field(t("prepurchase.info.vin"), vinIn, t("prepurchase.info.vinHelp"), vinMsg),
        field(t("prepurchase.info.km", { unit: dashUnit }), kmIn, t("prepurchase.info.kmHelp")),
      ),
      h(
        "div",
        { class: "actions" },
        button(t("prepurchase.next"), () => {
          if (!checkVin()) {
            vinIn.focus();
            return;
          }
          r.name = nameIn.value.trim();
          r.data.docVin = normalizeVin(vinIn.value) ?? undefined;
          const km = Number(kmIn.value);
          r.data.dashKm = kmIn.value.trim() && Number.isFinite(km) && km >= 0 ? fromDisplay("km", km) : undefined;
          go("off");
        }, "primary"),
      ),
    ),
  );
}

// 2. Engine off --------------------------------------------------------------

async function demoCommand(cmd: "ATSIMOFF" | "ATSIMON" | "ATSIMIDLE" | "ATSIMDRIVE") {
  const connectionId = state.connectionId;
  try {
    await api.sendRaw(cmd, 1000);
    if (state.connectionId !== connectionId || !isDemo()) return;
    if (cmd === "ATSIMOFF" || cmd === "ATSIMON") state.demoEngineOff = cmd === "ATSIMOFF";
  } catch (e) {
    toast(errorText(e), "error");
  }
}

function offStep(box: HTMLElement, r: Run, go: Go, draw: () => void) {
  const lang = getLang();
  const progress = h("ul", { class: "pp-reads" });
  const resultEl = h("div");
  const current = () => box.isConnected && matchesOrigin(r) && sameVehicle(r);
  const line = (key: string) => {
    const li = h("li", { class: "pending" }, t(`prepurchase.off.reads.${key}`));
    progress.append(li);
    return (ok: boolean | "skip", note?: string) => {
      li.className = ok === true ? "done" : ok === "skip" ? "skip" : "failed";
      if (note) li.append(h("span", { class: "muted small" }, ` — ${note}`));
    };
  };
  const attempt = async <T>(key: string, read: () => Promise<T>, note?: (v: T) => string | undefined): Promise<T | undefined> => {
    if (!current()) return undefined;
    const end = line(key);
    try {
      const v = await read();
      if (!current()) return undefined;
      end(true, note?.(v));
      return v;
    } catch (e) {
      if (current()) end(false, errorText(e));
      return undefined;
    }
  };

  const readAll = async () => {
    clear(progress);
    clear(resultEl);
    r.read = true;
    const d = r.data;
    const extra = ["rpm", "coolant_temp"];
    const counters = await attempt("counters", () => api.readPids([...COUNTERS, ...extra]), (v) => t("prepurchase.off.countersFound", { n: Object.keys(v).filter((k) => !extra.includes(k)).length }));
    if (!current()) return;
    const vehicle = await attempt("vehicle", api.readVehicleInfo, (v) => v.identity.vin ?? t("prepurchase.off.noVin"));
    if (!current()) return;
    if (vehicle) {
      const vin = normalizeVin(vehicle.identity.vin);
      const expected = r.origin?.vin ?? normalizeVin(state.vehicle?.identity.vin);
      if (expected && vin && expected !== vin) {
        r.vehicleChanged = true;
        draw();
        return;
      }
      if (r.origin && vin) r.origin.vin = vin;
      if (vin || !expected) state.vehicle = vehicle;
      d.ecuVin = vin ?? d.ecuVin;
      d.restV = vehicle.batteryVoltage ?? undefined;
    }
    d.counters = counters ? Object.fromEntries(Object.entries(counters).filter(([k]) => !extra.includes(k))) : d.counters;
    if (counters?.coolant_temp !== undefined) d.startCoolant = counters.coolant_temp;
    d.engineWasRunning = (counters?.rpm ?? 0) > 300;
    const latestCodes = diagnosticRequest("dtcs");
    const dtcs = await attempt("dtcs", () => api.readDtcs(lang), (v) => v.storedAvailable === false || v.pendingAvailable === false ? t("report.codesPartialRead") : t("prepurchase.off.codesFound", { n: totalCodes(v) }));
    if (!current()) return;
    if (dtcs) {
      if (latestCodes()) state.dtcs = dtcs;
      d.dtcs = dtcs;
      rememberCodes(r, [...dtcs.stored, ...dtcs.pending, ...dtcs.permanent]);
    }
    if (dtcs?.stored.length) {
      const latestFreeze = diagnosticRequest("freeze");
      const freeze = await attempt("freeze", () => api.readFreezeFrame(lang));
      if (!current()) return;
      if (freeze) {
        r.freeze = freeze;
        if (latestFreeze()) state.freeze = freeze;
      }
    }
    const latestReadiness = diagnosticRequest("readiness");
    const readiness = await attempt("readiness", api.readReadiness);
    if (!current()) return;
    if (readiness) {
      if (latestReadiness()) state.readiness = readiness;
      d.readiness = readiness;
    }
    const latestUnits = diagnosticRequest("ecus");
    const units = await attempt("units", api.scanEcus, (v) => t("prepurchase.off.unitsFound", { n: v.length }));
    if (!current()) return;
    if (units) {
      if (latestUnits()) state.ecus = units;
      d.units = units.map((u) => ({ address: u.address, role: u.role, vin: u.vin, alternateVin: u.ids.find((i) => i.key === "vin")?.value }));
    }
    showResult();
  };

  const showResult = () => {
    clear(resultEl);
    const d = r.data;
    if (!d.counters && !d.dtcs && !d.readiness) return;
    if (d.engineWasRunning) resultEl.append(h("div", { class: "alert alert-warning" }, h("p", null, t("prepurchase.off.engineRunning"))));
    const quick = evaluate(d).filter((i) => ["vin_match", "odometer", "recent_clear", "readiness", "mil_distance", "permanent", "stored", "pending", "battery_rest", "cold_start"].includes(i.id));
    resultEl.append(
      h("h3", null, t("prepurchase.off.firstLook")),
      h("ul", { class: "pp-items compact" }, quick.map((i) => h("li", { class: `pp-item pp-${i.light}` }, lightBadge(i.light), " ", h("strong", null, t(`prepurchase.items.${i.id}.title`)), ": ", itemText(i)))),
      h("p", { class: "muted small" }, t("prepurchase.off.afterLook")),
    );
  };

  const readBtn: HTMLButtonElement = button(t(r.data.dtcs ? "prepurchase.off.readAgain" : "prepurchase.off.read"), () => busy(readBtn, readAll), "primary");
  const demoEl = h("div", { class: "actions" });
  if (isDemo() && !state.demoEngineOff) {
    const b: HTMLButtonElement = button(t("battery.demo.stop"), async () => {
      await demoCommand("ATSIMOFF");
      b.remove();
    }, "ghost");
    demoEl.append(b);
  }
  box.append(
    h(
      "section",
      { class: "card" },
      ...stepHeader("off"),
      h("ol", null, ["a", "b", "c"].map((k) => h("li", null, t(`prepurchase.off.do.${k}`)))),
      demoEl,
      h("div", { class: "actions" }, readBtn),
      progress,
      resultEl,
      h(
        "div",
        { class: "actions" },
        button(t("prepurchase.back"), () => go("info", "off"), "ghost"),
        button(t("prepurchase.next"), async () => {
          if (!r.data.dtcs && !r.data.counters && !(await confirmAsk(t("prepurchase.off.skipConfirm")))) return;
          go("idle");
        }, "primary"),
      ),
    ),
  );
  showResult();
}

function rememberCodes(r: Run, list: DtcInfo[]) {
  for (const c of list) if (c.description) r.dtcText[c.code] = c.description;
}

// 3. Start and idle --------------------------------------------------------

function idleStep(box: HTMLElement, r: Run, go: Go): () => void {
  const polling = focusPolling();
  const battery = new BatteryTest();
  // The seller's car stays with the ignition on between steps 2 and 3.
  battery.restWithIgnitionOn();
  const idle = new IdleCollector();
  let vKey = "battery_voltage";
  /** "start": waiting for the engine to start; "idle": counting; "reading": Mode 06 and codes. */
  let phase: "start" | "idle" | "reading" | "done" = "start";
  let steadyHigh = 0;
  let finished = false;
  const current = () => box.isConnected && matchesOrigin(r);

  const linkBanner = h("div", { class: "alert alert-warning", role: "status", hidden: true });
  const statusEl = h("div");
  const liveEl = h("p", { class: "muted small" });
  const finishBtn: HTMLButtonElement = button(t("prepurchase.idle.finishNow"), () => void finish(), "secondary");
  const demoEl = h("div", { class: "actions" });
  const syncLinkBanner = () => {
    if (state.link) {
      linkBanner.hidden = false;
      linkBanner.textContent =
        state.link.state === "reconnecting"
          ? t("link.reconnectingBanner", { attempt: state.link.attempt, s: state.link.nextInS })
          : t(state.link.state === "reconnected" ? "link.recheckingBanner" : "link.recoveringBanner");
    } else if (state.recheckingVehicle) {
      linkBanner.hidden = false;
      linkBanner.textContent = t("link.recheckingBanner");
    } else {
      linkBanner.hidden = true;
      linkBanner.textContent = "";
    }
  };

  // While waiting for the start only the voltage is read (every sample helps
  // to see the dip), plus the RPM once the battery test asks for it.
  const keys = () => (phase === "start" ? (battery.needsRpm() ? [vKey, "rpm"] : [vKey]) : [vKey, ...IDLE_KEYS.filter((k) => k === "rpm" || isSupported(k))]);
  let rpmAsked = false;

  const render = () => {
    clear(statusEl);
    const st = battery.status();
    if (phase === "start") {
      statusEl.append(
        h("h3", null, t("prepurchase.idle.waitStart")),
        h("p", null, t(st.step === "rest" ? "prepurchase.idle.measuringRest" : "prepurchase.idle.startNow")),
        st.progress > 0 && st.step === "rest" ? h("progress", { max: 1, value: st.progress }) : "",
      );
    } else if (phase === "idle") {
      const s = idle.elapsed(state.lastFrameT);
      statusEl.append(
        h("h3", null, t("prepurchase.idle.idling")),
        h("p", null, t("prepurchase.idle.keepIdling", { s: Math.max(0, Math.round(IDLE_S - s)) })),
        h("progress", { max: 1, value: Math.min(1, s / IDLE_S) }),
      );
      finishBtn.disabled = !!state.link || state.recheckingVehicle || s < IDLE_MIN_S;
    } else {
      statusEl.append(h("h3", null, t("prepurchase.idle.reading")));
    }
    const crankR = battery.result.crank;
    if (crankR) statusEl.append(h("p", { class: "muted small" }, t("prepurchase.idle.crankSeen", { v: fmtNum(crankR.volts, 2) })));
    finishBtn.hidden = phase !== "idle";
    renderDemo();
  };

  let demoShown = "";
  const renderDemo = () => {
    const id = `${phase}:${battery.step}:${state.demoEngineOff}`;
    if (!isDemo() || id === demoShown) return;
    demoShown = id;
    clear(demoEl);
    if (phase === "start" && state.demoEngineOff && battery.step !== "rest")
      demoEl.append(button(t("battery.demo.start"), () => void demoCommand("ATSIMON").then(render), "ghost"));
    if (phase === "start" && !state.demoEngineOff) demoEl.append(button(t("battery.demo.stop"), () => void demoCommand("ATSIMOFF").then(render), "ghost"));
  };

  const startIdle = () => {
    phase = "idle";
    void polling.set(keys());
  };

  const finish = async () => {
    if (finished || !current()) return;
    finished = true;
    r.read = true;
    phase = "reading";
    render();
    const d = r.data;
    d.idle = idle.result(state.lastFrameT);
    d.idleV = battery.result.idle?.volts ?? battery.result.loaded?.volts ?? d.idleV;
    if (battery.result.rest && !d.engineWasRunning) d.restV = battery.result.rest.volts;
    const c = battery.result.crank;
    if (c !== undefined) d.crank = c && { volts: c.volts, samples: c.samples };
    polling.restore();
    const lang = getLang();
    try {
      const latestTests = diagnosticRequest("mode06");
      if (!r.origin || !current()) return;
      const mode06 = await api.readMode06(r.origin.connectionId, r.origin.linkRevision);
      if (!current()) return;
      d.mode06 = mode06;
      if (latestTests()) state.mode06 = mode06;
    } catch {
      /* not every car answers Mode 06 */
    }
    if (!current()) return;
    try {
      const dtcs = await api.readDtcs(lang);
      if (!current()) return;
      d.dtcsAfter = dtcs;
      rememberCodes(r, [...d.dtcsAfter.stored, ...d.dtcsAfter.pending, ...d.dtcsAfter.permanent]);
    } catch {
      /* kept from the first read */
    }
    if (!current()) return;
    phase = "done";
    go("drive", "idle");
  };

  const onFrame = () => {
    if (!current()) return;
    const tS = state.lastFrameT;
    const v = freshValue(vKey);
    const rpm = freshValue("rpm");
    liveEl.textContent = [
      v === undefined ? null : `${fmtNum(v, 2)} V`,
      rpm === undefined ? null : `${fmtNum(rpm, 0)} rpm`,
      state.latest.coolant_temp === undefined ? null : `${pidText("coolant_temp").short} ${fmtValue("coolant_temp", state.latest.coolant_temp)} ${unitOf("coolant_temp")}`,
      t("guided.rate", { rate: fmtNum(state.rateHz, 1) }),
    ]
      .filter(Boolean)
      .join(" · ");
    if (tS === undefined || phase === "reading" || phase === "done") return;
    if (v !== undefined) {
      if (phase === "start") {
        // Engine already running when the step opened: no start to measure.
        if (battery.step === "rest" && v >= 13.0) steadyHigh++;
        else steadyHigh = 0;
        if (steadyHigh >= 6) {
          // Past the rest and the start: straight to the idle measurement.
          battery.skip();
          battery.skip();
          startIdle();
        }
      }
      battery.push(tS, v, rpm);
      if (phase === "start" && battery.needsRpm() !== rpmAsked) {
        rpmAsked = battery.needsRpm();
        void polling.set(keys());
      }
    }
    if (phase === "start" && (battery.step === "charge" || battery.step === "done")) startIdle();
    if (phase === "idle") {
      idle.push(tS, {
        rpm,
        speed: freshValue("speed"),
        coolant: recentValue("coolant_temp"),
        stft1: freshValue("stft_b1"),
        ltft1: freshValue("ltft_b1"),
        stft2: freshValue("stft_b2"),
        ltft2: freshValue("ltft_b2"),
        closedLoop: recentValue("closed_loop_b1"),
      });
      if (idle.elapsed(tS) >= IDLE_S) void finish();
    }
    render();
  };
  const onDropped = () => {
    if (!current()) return;
    if (state.lastDeferred.includes(vKey) && vKey === "battery_voltage" && isSupported("module_voltage")) {
      vKey = "module_voltage";
      void polling.set(keys());
    }
  };
  const onFindings = () => {
    if (current() && phase === "idle") idle.addFindings(state.findings);
  };
  const onLink = () => {
    if (state.link?.state === "recovering" || state.link?.state === "reconnecting") battery.adapterReset();
    syncLinkBanner();
  };
  const onIdleConn = () => {
    if (!state.link && !state.recheckingVehicle && !state.identifyingVehicle && !state.vehicleError && sameVehicle(r)) {
      r.origin!.linkRevision = state.linkRevision;
    }
    syncLinkBanner();
    if (phase === "idle") finishBtn.disabled = !!state.link || state.recheckingVehicle || idle.elapsed(state.lastFrameT) < IDLE_MIN_S;
  };

  box.append(
    h(
      "section",
      { class: "card" },
      ...stepHeader("idle"),
      h("div", { class: "alert alert-warning" }, h("p", null, t("prepurchase.idle.safety"))),
      h("ol", null, ["a", "b", "c"].map((k) => h("li", null, t(`prepurchase.idle.do.${k}`, { min: IDLE_S / 60 })))),
      linkBanner,
      statusEl,
      liveEl,
      demoEl,
      h(
        "div",
        { class: "actions" },
        finishBtn,
        button(t("prepurchase.skipStep"), () => {
          finished = true;
          polling.restore();
          go("drive", "idle");
        }, "ghost"),
      ),
    ),
  );
  syncLinkBanner();
  render();
  void polling.set(keys());
  // Demo: the virtual car stops driving around and idles in the parking lot.
  if (isDemo()) void demoCommand("ATSIMIDLE");
  const offs = [on("frame", onFrame), on("frame", onDropped), on("findings", onFindings), on("link", onLink), on("connection", onIdleConn)];
  return () => {
    offs.forEach((f) => f());
    if (!finished) polling.restore();
    if (matchesOrigin(r) && r.origin?.demo) void demoCommand("ATSIMDRIVE");
  };
}

// 4. Test drive ------------------------------------------------------------

function driveStep(box: HTMLElement, r: Run, go: Go, draw: () => void): () => void {
  const statusEl = h("div");
  const current = () => box.isConnected && run === r && (driveRecorded(r) || matchesOrigin(r));
  const ownRecording = () => state.recording.recording && !!r.driveId && state.recording.activeId === r.driveId;
  let working = false;

  const action = async (event: Event, task: () => Promise<void>) => {
    if (working || !current()) return;
    working = true;
    try {
      await busy(event.currentTarget as HTMLButtonElement, task);
    } finally {
      working = false;
      if (current()) render();
    }
  };

  const render = () => {
    clear(statusEl);
    if (r.origin?.demo) {
      statusEl.append(
        h("p", { class: "muted small" }, t("demoMode.note")),
        button(t("prepurchase.drive.skip"), () => go("result", "drive"), "secondary"),
      );
    } else if (ownRecording()) {
      const s = (Date.now() - (state.recording.startedAtUnixMs ?? Date.now())) / 1000;
      statusEl.append(
        h("p", null, h("span", { class: "pp-rec-dot", "aria-hidden": "true" }), " ", t("prepurchase.drive.recording", { min: fmtNum(s / 60, 0) })),
        button(t("prepurchase.drive.stop"), (ev) => void action(ev, stop), "primary", { disabled: working }),
      );
    } else if (!r.driveId && state.recording.recording) {
      statusEl.append(h("p", { class: "warn-text" }, t("prepurchase.drive.otherRecording")));
    } else {
      statusEl.append(
        h(
          "div",
          { class: "actions" },
          r.driveId
            ? button(t("prepurchase.drive.analyze"), (ev) => void action(ev, stop), "primary", { disabled: working })
            : button(t("prepurchase.drive.start"), (ev) => void action(ev, start), "primary", { disabled: working }),
          button(t("prepurchase.drive.skip"), () => {
            r.data.drive = undefined;
            go("result", "drive");
          }, "ghost", { disabled: working }),
        ),
      );
    }
  };

  const start = async () => {
    if (state.recording.recording) return;
    const status = await toggleRecording({ prompt: false, allowUnsaved: true });
    if (run !== r || r.step !== "drive" || !status?.recording || !status.activeId) return;
    r.driveId = status.activeId;
    // From here on the step follows its recording, not the connection.
    draw();
  };

  const stop = async () => {
    const id = r.driveId;
    if (!id) return;
    if (ownRecording()) await toggleRecording({ prompt: false });
    if (!current()) return;
    await diagnosticsSaved();
    if (!current()) return;
    const rep = await api.recordingReport(undefined, id);
    if (!current()) return;
    const end = [...rep.diagnostics].reverse().find((snap) => snap.moment === "end");
    const coolant = rep.stats.find((s) => s.key === "coolant_temp");
    r.data.drive = {
      seconds: Math.round(rep.duration_s),
      findings: rep.findings.map((f) => ({ id: f.id, severity: f.severity, values: f.values, causes: f.causes, clues: f.clues })),
      maxCoolant: coolant?.max,
    };
    if (end?.dtcs) {
      // Joined with the read after idling: a code seen then still counts.
      r.data.dtcsAfter = r.data.dtcsAfter ? mergeDtcReports(r.data.dtcsAfter, end.dtcs) : end.dtcs;
      rememberCodes(r, [...end.dtcs.stored, ...end.dtcs.pending, ...end.dtcs.permanent]);
    }
    // The engine-off monitors are the evidence of recently cleared codes:
    // a drive completes some of them, which must not hide that. Only the
    // light and the code count are taken from the new read.
    if (end?.readiness) {
      const first = r.data.readiness;
      r.data.readiness = first ? { ...first, mil_on: first.mil_on || end.readiness.mil_on, dtc_count: Math.max(first.dtc_count, end.readiness.dtc_count) } : end.readiness;
    }
    go("result", "drive");
  };

  box.append(
    h(
      "section",
      { class: "card" },
      ...stepHeader("drive"),
      h("div", { class: "alert alert-warning" }, h("p", null, t("prepurchase.drive.safety"))),
      h("ol", null, ["a", "b", "c", "d"].map((k) => h("li", null, t(`prepurchase.drive.do.${k}`)))),
      statusEl,
    ),
  );
  render();
  const tick = setInterval(render, 15_000);
  const offs = [on("recording", render)];
  return () => {
    clearInterval(tick);
    offs.forEach((f) => f());
  };
}

// 5. Result ----------------------------------------------------------------

function engineCard(check: SavedCheck, demo = false) {
  if (!validEngineFacts(check.engine)) return null;
  const facts = engineFacts(check.engine, check.engine.mapCalibrated, demo);
  return facts.length ? h("dl", { class: "kv" }, facts.flatMap(([label, value]) => [h("dt", null, label), h("dd", null, value)])) : null;
}

function finishCheck(r: Run) {
  const items = evaluate(r.data);
  const demo = isDemo() || r.origin?.demo === true;
  const vin = normalizeVin(r.data.ecuVin) ?? normalizeVin(r.data.docVin);
  const car = demo ? (profile().id === STANDARD_PROFILE ? profile() : undefined)
    : r.origin?.unsaved || !vin ? undefined : prefs().profiles.find((p) => normalizeVin(p.vin) === vin);
  const engine = car && {
    displacementL: car.displacementL,
    volumetricEff: car.volumetricEff,
    turbo: car.turbo,
    mapCalibrated: car.fills.some((f) => f.used && f.method === "map"),
  };
  const saved: SavedCheck = {
    id: r.id,
    at: Date.now(),
    name: r.name,
    vin: normalizeVin(r.data.docVin) ?? vin ?? undefined,
    dashKm: r.data.dashKm,
    light: overall(items),
    items,
    dtcText: r.dtcText,
    engine,
  };
  // The virtual car's result is shown but never enters the history.
  const canSave = !demo && !r.origin?.unsaved && !!saved.vin && canImportVehicleData();
  const stored = canSave && saveCheck(saved);
  if (canSave && !stored) toast(t("prepurchase.writeFailed"), "error");
  return { check: saved, stored };
}

function resultStep(box: HTMLElement, r: Run, draw: () => void) {
  // Remounts must not rewrite history, even after the user deleted the check.
  const { check: saved, stored } = r.result ??= finishCheck(r);
  const { items } = saved;
  const demo = isDemo() || r.origin?.demo === true;
  r.done.add("result");
  box.append(
    h("p", { class: "muted small" }, t(demo ? "demoMode.prepurchase" : stored ? "prepurchase.result.saved" : "prepurchase.result.previewOnly")),
    h(
      "div",
      { class: "actions" },
      demo ? null : button(t("prepurchase.reportButton"), () => openReport(buildPrepurchaseHtml(saved, state.appVersion), "obd2-pre-compra", undefined, false, !stored), "primary"),
      button(t("prepurchase.result.newCheck"), () => {
        run = newRun();
        draw();
      }, "secondary"),
      button(t("prepurchase.result.backStart"), () => {
        run = null;
        draw();
      }, "ghost"),
    ),
    summaryCard(items),
    nextSteps(items),
    engineCard(saved, demo) ?? "",
    itemList(items, r.dtcText),
    limitsCard(),
  );
}
