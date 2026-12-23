// Entry point: builds the window layout, the menu and wires backend events.
import "uplot/dist/uPlot.min.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./styles.css";
import { loadExportPrivacy } from "./privacy";

import { api, events, isTauri } from "./api";
import { getLang, LANGS, onLangChange, pidText, t, type Lang } from "./i18n";
import { emit, invalidateLiveReadings, isDemo, on, pushFrame, pushLog, readKeys, state } from "./store";
import { busy, button, clear, confirmSheet, fmtValue, h, installTooltips, reanchorToasts, toast, errorText, unitOf } from "./ui";
import { applyTheme, getTheme, type Theme } from "./theme";
import { enterDemoProfile, leaveDemoProfile, prefs, setActiveProfile } from "./prefs";
import { changeLanguage, languageLocked } from "./units";
import { activeAlerts, getActiveAlerts, getAlertHistory, initAlerts } from "./alerts";
import { initTrip } from "./trip";
import { tripPill, noticeResumedTrip } from "./trip-pill";
import { initEnginePrompt } from "./views/engine-settings";
import { initDriveSummary, renderSummaryNotice } from "./views/drive-summary";
import { initSearch, openSearch } from "./views/search";
import { initMini } from "./views/mini";
import { initKeepAwake } from "./awake";
import { initSafety } from "./views/safety";
import { SPEEDS, jumpToFault, seek, setSpeed, stopPlayback, togglePlay, type Playback } from "./playback";
import { eventLabel } from "./recording-events";
import { fmtNum } from "./i18n";
import { loadMaker } from "./maker";
import { listenLinkOptimization } from "./views/link-optimization";
import { debugOn, debugScreen, initDebug, onDebugChange, pauseDebugEvents, resumeDebugEvents, sendContext } from "./debuglog";

import * as connection from "./views/connection";
import * as dashboard from "./views/dashboard";
import { markEvent } from "./views/dashboard";
import * as charts from "./views/charts";
import * as journey from "./views/journey";
import { autoQuickCheck } from "./views/quick-check";
import { initUnhandledNotice } from "./unhandled";
import { active as activeJourney, initJourney, resumeJourneyAfterClose, saveJourneyBeforeClose } from "./journey-live";
import * as hud from "./views/hud";
import * as performance from "./views/performance";
import * as guided from "./views/guided";
import * as prepurchase from "./views/prepurchase";
import { initTrimCollector } from "./views/guided";
import * as diagnostics from "./views/diagnostics";
import * as vehicle from "./views/vehicle";
import * as terminal from "./views/terminal";
import * as sessions from "./views/sessions";
import * as glossary from "./views/glossary";
import * as docs from "./views/docs-route";
import * as settings from "./views/settings";
import { exampleReportButton, isExample } from "./views/example";
import { faultPanel } from "./views/playback-fault";
import { toggleDebugMode } from "./views/debug-mode";
import { alertVerifyButton } from "./views/verify";
import { readText, writeText } from "./storage";

type View = { mount: (root: HTMLElement) => (() => void) | void };

const ROUTES: { id: string; icon: string; view: View }[] = [
  { id: "connection", icon: "M4 12h4l2-3 4 6 2-3h4", view: connection },
  { id: "dashboard", icon: "M4 14a8 8 0 1 1 16 0M12 14l4-4", view: dashboard },
  { id: "hud", icon: "M3 7h18v8H3zM8 19h8M7 11h2M11 11h6", view: hud },
  { id: "journey", icon: "M7 21l3-18M17 21l-3-18M12 6v2M12 11v2M12 16v3", view: journey },
  { id: "performance", icon: "M9 2h6M12 5a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 9v4l3 2", view: performance },
  { id: "guided", icon: "M9 11l3 3 8-8M20 12v7a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h11", view: guided },
  { id: "prepurchase", icon: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l5 5M8 11l2 2 4-4", view: prepurchase },
  { id: "charts", icon: "M4 19V5M4 19h16M7 15l3-4 3 2 5-6", view: charts },
  { id: "diagnostics", icon: "M12 3l9 16H3zM12 10v4M12 17v.01", view: diagnostics },
  { id: "vehicle", icon: "M5 16l1.5-5h11L19 16M5 16h14v3H5zM7.5 19v1M16.5 19v1", view: vehicle },
  { id: "terminal", icon: "M4 5h16v14H4zM7 9l3 3-3 3M12 15h5", view: terminal },
  { id: "sessions", icon: "M6 3h9l4 4v14H6zM9 12h7M9 16h7", view: sessions },
  { id: "glossary", icon: "M5 4h10a4 4 0 0 1 4 4v12H9a4 4 0 0 1-4-4zM9 8h6", view: glossary },
  { id: "docs", icon: "M4 5a2 2 0 0 1 2-2h5v18H6a2 2 0 0 1-2-2zM13 3h5a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-5M7 8h2M7 12h2M16 8h2M16 12h2", view: docs },
  { id: "settings", icon: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2", view: settings },
];

function icon(d: string): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", d);
  svg.append(path);
  return svg;
}

const app = document.getElementById("app")!;
const content = h("main", { class: "content", id: "content" });
const nav = h("nav", { class: "nav" });
const statusEl = h("div", { class: "status" });
const debugBtn = h("button", {
  type: "button",
  "data-debug-action": "debug-toggle",
  onclick: async () => {
    debugBtn.disabled = true;
    try {
      await toggleDebugMode();
    } finally {
      debugBtn.disabled = false;
    }
  },
});
const dayNightEl = h("div", { class: "seg daynight", role: "group" });
const faultEl = h("div", { hidden: true });
const playerEl = h("div", { class: "player", hidden: true });
const linkEl = h("div", { class: "link-banner", hidden: true, role: "status" });
const journeyStorageEl = h("div", { class: "link-banner", hidden: true, role: "status" });
const summaryEl = h("div", { class: "link-banner summary-banner", hidden: true, role: "status" });
let cleanup: (() => void) | void;

function renderJourneyStorage() {
  journeyStorageEl.hidden = !activeJourney?.saveFailed;
  journeyStorageEl.textContent = activeJourney?.saveFailed ? t("journey.checkpointFailed") : "";
}

function currentRoute(): string {
  const id = location.hash.replace(/^#\//, "");
  return ROUTES.some((r) => r.id === id) ? id : "connection";
}

/** Always visible at the foot of the menu, however low the window is. */
const NAV_PINNED = "settings";

/** Menu groups, in order: the screens of each group are kept together. */
const NAV_GROUPS: { id: string; routes: string[] }[] = [
  { id: "live", routes: ["connection", "dashboard", "hud"] },
  { id: "trips", routes: ["journey", "performance", "guided", "prepurchase", "charts"] },
  { id: "car", routes: ["diagnostics", "vehicle", "terminal"] },
  { id: "files", routes: ["sessions"] },
  { id: "help", routes: ["glossary", "docs"] },
];

function renderNav() {
  clear(nav);
  nav.setAttribute("aria-label", t("nav.label"));
  const active = currentRoute();
  const routeMap = new Map(ROUTES.map((r) => [r.id, r]));
  const link = (id: string) => {
    const r = routeMap.get(id)!;
    return h(
      "a",
      { href: `#/${r.id}`, class: r.id === active ? "active" : "", "aria-current": r.id === active ? "page" : false, "data-debug-action": `nav-${r.id}` },
      icon(r.icon),
      h("span", null, t(`nav.${r.id}`)),
    );
  };
  const list = h("div", { class: "nav-list" });
  for (const g of NAV_GROUPS) {
    const headingId = `nav-group-${g.id}`;
    list.append(
      h(
        "div",
        { role: "group", "aria-labelledby": headingId },
        h("div", { id: headingId, class: "nav-group" }, t(`navGroups.${g.id}`)),
        g.routes.map(link),
      ),
    );
  }
  nav.append(list, h("div", { class: "nav-pinned" }, link(NAV_PINNED)));
}

const announcement = h("span", { class: "sr-only", role: "status" });
const alertButton = h("button", { type: "button", class: "pill pill-rec", onclick: openAlertsSummary });
const statusPill = h("span");
function renderRate() {
  // A number for who measures the adapter: on hover, not on the bar.
  statusPill.title = state.polling && state.samplesPerSecond > 0 ? t("status.rate", { rate: state.samplesPerSecond }) : "";
}
function focusStatus() {
  if (document.querySelector("dialog[open]")) return;
  const target = alertButton.isConnected ? alertButton : document.querySelector<HTMLElement>(".topbar .search-btn");
  target?.focus({ preventScroll: true });
}

function renderStatus() {
  const trip = tripPill();
  const focused = document.activeElement;
  const restore = focused === alertButton;
  const restoreTrip = focused instanceof HTMLAnchorElement && statusEl.contains(focused);
  clear(statusEl);
  let label = t("status.disconnected");
  let cls = "off";
  if (state.playback) {
    label = t("playback.status");
    cls = "on";
  } else if (state.link) {
    label = t(state.link.state === "reconnecting" ? "status.reconnecting" : "status.recovering");
    cls = "wait";
  } else if (state.connection === "connecting") {
    label = t("status.connecting");
    cls = "wait";
  } else if (state.connection === "connected") {
    if (state.vehicleError) {
      label = t(state.polling ? "status.waitingVehicle" : "status.adapterOnly");
      cls = "warn";
    } else {
      label = state.polling ? t("status.polling") : t("status.connected");
      cls = "on";
    }
  }
  statusPill.className = `pill pill-${cls}`;
  statusPill.replaceChildren(h("span", { class: "dot" }), label);
  statusEl.append(statusPill);
  if (isDemo()) {
    statusEl.append(h("span", { class: "pill pill-warn" }, h("span", { class: "dot" }), t("status.demo")));
  }
  if (state.connection === "connected" && state.adapter) {
    statusEl.append(h("span", { class: "muted small" }, state.adapter.transport));
  }
  renderRate();
  if (state.recording.recording) {
    statusEl.append(h("span", { class: "pill pill-rec" }, h("span", { class: "dot" }), t("status.recording")));
  }
  if (trip) statusEl.append(trip);
  if (activeAlerts.size > 0) {
    const names = [...activeAlerts].map((k) => pidText(k).name).join(", ");
    alertButton.title = t("alerts.activeHelp", { names });
    alertButton.replaceChildren(h("span", { class: "dot", "aria-hidden": "true" }), t("alerts.activePill", { n: activeAlerts.size }));
    statusEl.append(alertButton);
  }
  const message = activeAlerts.size ? alertButton.title : "";
  if (announcement.textContent !== message) announcement.textContent = message;
  if (restoreTrip && trip) trip.focus({ preventScroll: true });
  else if (restore || restoreTrip) focusStatus();
}

function openAlertsSummary() {
  const fmtClock = (ms: number) => new Date(ms).toLocaleTimeString(getLang(), { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const fmtReading = (key: string, val: number) => `${fmtValue(key, val)} ${unitOf(key)}`.trim();
  const close = () => {
    off();
    reanchorToasts(dialog);
    dialog.close();
    dialog.remove();
    focusStatus();
  };
  const renderRow = (entry: { key: string; value: number; limit: number; triggeredAt: number; clearedAt?: number | null; ruleChanged?: boolean }, isActive: boolean) =>
    h(
      "div",
      { class: `alerts-sheet-item ${isActive ? "active" : ""}` },
      h(
        "div",
        null,
        h("strong", null, pidText(entry.key).name),
        h(
          "p",
          { class: "muted small" },
          entry.clearedAt
            ? t(entry.ruleChanged ? "alerts.summaryRuleChanged" : "alerts.summaryCleared", { time: fmtClock(entry.clearedAt) })
            : t("alerts.summarySince", { time: fmtClock(entry.triggeredAt) }),
        ),
      ),
      h(
        "span",
        { class: isActive ? "warn-text" : "muted small" },
        t("alerts.summaryValueLimit", { value: fmtReading(entry.key, entry.value), limit: fmtReading(entry.key, entry.limit) }),
      ),
      isActive ? alertVerifyButton(entry.key, close) : null,
    );
  const body = h("div", null);
  const refresh = () => {
    const active = getActiveAlerts();
    const activeKeys = new Set(active.map((a) => a.key));
    const resolved = getAlertHistory().filter((entry) => entry.clearedAt !== null && !activeKeys.has(entry.key)).reverse();
    body.replaceChildren(h("h3", null, t("alerts.summaryActive")),
      active.length
        ? h("div", { class: "alerts-sheet-list" }, active.map((a) => renderRow(a, true)))
        : h("p", { class: "muted small" }, t("alerts.summaryEmpty")),
    );
    if (resolved.length) body.append(h("h3", null, t("alerts.summaryHistory")),
      h("div", { class: "alerts-sheet-list" }, resolved.slice(0, 10).map((r) => renderRow(r, false))));
  };
  const off = on("alerts", refresh);
  refresh();
  const dialog = h(
    "dialog",
    {
      class: "card sheet",
      "aria-labelledby": "alerts-summary-title",
      oncancel: (e: Event) => {
        e.preventDefault();
        close();
      },
    },
    h("h2", { id: "alerts-summary-title" }, t("alerts.summaryTitle")),
    body,
    h(
      "div",
      { class: "actions" },
      button(t("alerts.goToDashboard"), () => {
        close();
        location.hash = "#/dashboard";
      }, "primary"),
      button(t("common.close"), close, "ghost"),
    ),
  ) as HTMLDialogElement;
  document.body.append(dialog);
  dialog.showModal();
}

/**
 * Quick day/night switch: high contrast for strong sun, deep red for night
 * driving. Pressing the active one again goes back to the theme chosen in
 * Settings.
 */
function renderDebugShortcut() {
  const visible = !isDemo() && prefs().developerMode;
  debugBtn.hidden = !visible;
  const active = debugOn();
  debugBtn.className = active ? "btn btn-sm pill pill-warn debug-shortcut" : "btn btn-ghost btn-sm debug-shortcut";
  debugBtn.textContent = t(active ? "debug.stopShortcut" : "debug.startShortcut");
  debugBtn.setAttribute("aria-pressed", String(active));
}

let demoThemeBeforeQuick: Theme | null = null;
const dayNightButtons = new Map<"contrast" | "night", { btn: HTMLButtonElement; text: HTMLSpanElement }>();

function renderDayNight() {
  dayNightEl.setAttribute("aria-label", t("daynight.label"));
  const current = getTheme();
  const pick = (target: Theme) => {
    const active = getTheme();
    let next = target;
    if (active === target) {
      next = isDemo() ? (demoThemeBeforeQuick ?? (readText("themeBeforeQuick") as Theme | null) ?? "dark") : ((readText("themeBeforeQuick") as Theme | null) ?? "dark");
    } else if (active !== "contrast" && active !== "night") {
      if (isDemo()) demoThemeBeforeQuick = active;
      else writeText("themeBeforeQuick", active);
    }
    applyTheme(next, !isDemo());
  };
  for (const [target, icon] of [
    ["contrast", "☀"],
    ["night", "☾"],
  ] as const) {
    let entry = dayNightButtons.get(target);
    if (!entry) {
      const text = h("span", { class: "daynight-text" });
      const btn = h("button", { type: "button", "data-daynight": target, onclick: () => pick(target) }, h("span", { "aria-hidden": "true" }, icon), text);
      entry = { btn, text };
      dayNightButtons.set(target, entry);
    }
    if (!dayNightEl.contains(entry.btn)) dayNightEl.append(entry.btn);
    entry.btn.setAttribute("aria-pressed", String(current === target));
    entry.btn.title = t(`daynight.${target}`);
    entry.text.textContent = t(`daynight.${target}Short`);
  }
}

/** Banner shown while a frozen adapter is reset or a lost link is reopened. */
function renderLink() {
  const l = state.link;
  linkEl.hidden = !l;
  clear(linkEl);
  if (!l) return;
  const text =
    l.state === "reconnecting"
      ? t("link.reconnectingBanner", { attempt: l.attempt, s: l.nextInS })
      : t(l.state === "reconnected" ? "link.recheckingBanner" : "link.recoveringBanner");
  linkEl.append(
    h("span", { class: "spinner", "aria-hidden": "true" }),
    h("div", { class: "grow" }, h("strong", null, text), h("p", { class: "small muted" }, t(`link.${l.state}Help`))),
    h(
      "button",
      {
        type: "button",
        class: "btn btn-ghost btn-sm",
        onclick: async () => {
          await connection.disconnectCurrent().catch((error) => toast(errorText(error), "error"));
        },
      },
      t("link.stop"),
    ),
  );
}

function clock(ms: number, precise = false): string {
  const s = Math.floor(ms / 1000);
  const hours = Math.floor(s / 3600);
  const fraction = precise ? fmtNum(Math.floor((ms % 1000) / 100) / 10, 1).slice(1) : "";
  if (hours) return `${hours}:${String(Math.floor(s / 60) % 60).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}${fraction}`;
}

let slider: HTMLInputElement | null = null;
let posLabel: HTMLElement | null = null;
let playBtn: HTMLButtonElement | null = null;
let dragging = false;
let playerSession: Playback | null = null;
let shownFault: number | null = null;

function renderFault(p: Playback | null) {
  const index = p?.faultIndex ?? null;
  if (p === playerSession && index === shownFault) return;
  shownFault = index;
  faultEl.hidden = index === null;
  clear(faultEl);
  if (p && index !== null) faultEl.append(faultPanel(p, index));
}

/** Bar with play/pause, speed and position while a recording is replayed. */
function renderPlayer() {
  const p = state.playback;
  playerEl.hidden = !p;
  renderFault(p);
  if (!p) {
    clear(playerEl);
    slider = posLabel = playBtn = null;
    dragging = false;
    playerSession = null;
    return;
  }
  if (!slider || playerSession !== p) {
    playerSession = p;
    dragging = false;
    clear(playerEl);
    playBtn = h("button", { type: "button", class: "btn btn-primary btn-sm", onclick: () => togglePlay() });
    slider = h("input", {
      type: "range",
      min: "0",
      step: "1",
      class: "grow",
      "aria-label": t("playback.position"),
      oninput: () => {
        dragging = true;
        renderPlayer();
      },
      onpointercancel: () => {
        dragging = false;
        renderPlayer();
      },
      onkeydown: (event: KeyboardEvent) => {
        const offset = event.key === "ArrowLeft" || event.key === "ArrowDown" ? -1000
          : event.key === "ArrowRight" || event.key === "ArrowUp" ? 1000 : 0;
        if (!offset) return;
        event.preventDefault();
        if (!dragging) seek(p.posMs + offset);
      },
      onchange: (e: Event) => {
        dragging = false;
        seek(Number((e.target as HTMLInputElement).value));
      },
    });
    posLabel = h("span", { class: "muted small mono" });
    const speedSel = h(
      "select",
      { "aria-label": t("playback.speed"), onchange: (e: Event) => setSpeed(Number((e.target as HTMLSelectElement).value)) },
      SPEEDS.map((v) => h("option", { value: String(v), selected: v === p.speed }, `${fmtNum(v, v < 1 ? 1 : 0)}×`)),
    );
    const precisePins = p.durationMs < 10_000;
    const pct = (ms: number) => (p.durationMs > 0 ? Math.max(0, Math.min(100, (ms / p.durationMs) * 100)) : 0);
    const faultTimes = new Set(p.faults.map((f) => f.t_ms));
    const markTimes = [...new Set((p.session.marks ?? []).filter((ms) => Number.isFinite(ms) && ms >= 0 && !faultTimes.has(ms)))].sort((a, b) => a - b);
    const pinEls: HTMLElement[] = [
      ...markTimes.map((ms, i) => {
        const label = `${t("marks.jump", { n: i + 1 })} · ${clock(ms, precisePins)}`;
        return h("button", {
          type: "button",
          class: "player-pin player-pin-mark",
          style: `left:${pct(ms)}%`,
          title: label,
          "aria-label": label,
          onclick: () => seek(ms),
        });
      }),
      ...p.faults.map((fault, faultIndex) => {
        const label = `${eventLabel(fault)} · ${clock(fault.t_ms, precisePins)}`;
        return h("button", {
          type: "button",
          class: `player-pin ${fault.kind === "alert" ? "player-pin-alert" : "player-pin-fault"}`,
          style: `left:${pct(fault.t_ms)}%`,
          title: label,
          "aria-label": label,
          onclick: () => jumpToFault(faultIndex),
        });
      }),
    ];
    const timeline = h("div", { class: "player-timeline grow" }, slider, pinEls.length ? h("div", { class: "player-pins" }, ...pinEls) : null);
    playerEl.append(
      h("span", { class: "player-name", title: p.name }, t("playback.title", { name: p.name })),
      playBtn,
      timeline,
      posLabel,
      speedSel,
      p.faults.length
        ? h("button", {
            type: "button", class: "btn btn-ghost btn-sm",
            onclick: () => {
              const cur = state.playback;
              if (!cur) return;
              const next = cur.faultIndex === null ? cur.nextFault : cur.faultIndex + 1;
              jumpToFault(next % cur.faults.length);
            },
          }, t("playback.nextFault"))
        : p.session.marks?.length
        ? h(
            "button",
            {
              type: "button",
              class: "btn btn-ghost btn-sm",
              title: t("marks.nextHelp"),
              onclick: () => {
                const cur = state.playback;
                if (!cur) return;
                const marks = (cur.session.marks ?? []).filter(ms => Number.isFinite(ms) && ms >= 0).sort((a, b) => a - b);
                if (!marks.length) return;
                // A few seconds before the mark, to see what led to it.
                const next = marks.find((m) => m - 5000 > cur.posMs + 500) ?? marks[0];
                seek(next - 5000);
              },
            },
            t("marks.next", { n: p.session.marks.length }),
          )
        : "",
      isExample(p.session) ? exampleReportButton("btn btn-ghost btn-sm") : "",
      h("button", { type: "button", class: "btn btn-ghost btn-sm", onclick: () => stopPlayback() }, t("playback.close")),
    );
  }
  slider.max = String(p.durationMs);
  if (!dragging) slider.value = String(p.posMs);
  const precise = p.durationMs < 10_000;
  const position = clock(dragging ? Number(slider.value) : p.posMs, precise);
  const total = clock(p.durationMs, precise);
  posLabel!.textContent = `${position} / ${total}`;
  slider.setAttribute("aria-valuetext", t("playback.positionValue", { position, total }));
  playBtn!.textContent = p.playing ? t("playback.pause") : t("playback.play");
}

const CONNECTION_DEPENDENT_VIEWS = new Set(["dashboard", "diagnostics", "vehicle", "terminal", "hud", "guided", "performance", "prepurchase"]);
let viewRenderSeq = 0;
let renderedProfileId = prefs().activeProfile;
let renderedDemo = isDemo();

function syncProfileSelect() {
  const picker = document.getElementById("side-profile") as HTMLSelectElement | null;
  if (!picker) return;
  const p = prefs();
  const focused = document.activeElement === picker;
  clear(picker);
  picker.append(...p.profiles.map((x) => h("option", { value: x.id, selected: x.id === p.activeProfile }, x.name)));
  picker.value = p.activeProfile;
  picker.disabled = state.connection !== "disconnected";
  if (focused) picker.focus({ preventScroll: true });
}

function renderView() {
  ++viewRenderSeq;
  if (cleanup) cleanup();
  clear(content);
  renderNav();
  const route = ROUTES.find((r) => r.id === currentRoute())!;
  debugScreen(route.id);
  // A new screen starts at its top, not where the last one was scrolled to
  // (layout() restores the position itself after a language change).
  content.scrollTop = 0;
  cleanup = route.view.mount(content);
  content.focus({ preventScroll: true });
}

function layout() {
  // Rebuilt on a language or profile change: stay where the user was.
  renderedProfileId = prefs().activeProfile;
  renderedDemo = isDemo();
  const scroll = content.scrollTop;
  clear(app);
  const p = prefs();
  const profileSelect = h(
    "select",
    {
      id: "side-profile",
      class: "lang-select",
      "aria-label": t("profiles.active"),
      title: t("profiles.active"),
      // Fixed while a car (or the demo) is connected: see views/settings.ts.
      disabled: state.connection !== "disconnected",
      onchange: (e: Event) => setActiveProfile((e.target as HTMLSelectElement).value),
    },
    p.profiles.map((x) => h("option", { value: x.id, selected: x.id === p.activeProfile }, x.name)),
  );
  const langSelect = h(
    "select",
    {
      id: "side-lang",
      class: "lang-select",
      "aria-label": t("settings.language"),
      disabled: languageLocked(),
      title: t("settings.languageHelp"),
      onchange: (e: Event) => {
        const sel = e.target as HTMLSelectElement;
        if (!changeLanguage(sel.value as Lang)) sel.value = getLang();
      },
    },
    LANGS.map((l) => h("option", { value: l.id, selected: l.id === getLang(), title: l.label }, l.short)),
  );
  app.append(
    h(
      "aside",
      { class: "sidebar" },
      h(
        "div",
        { class: "brand" },
        h("img", { src: "/icon.png", alt: "" }),
        h("div", null, h("strong", null, t("app.name")), h("span", null, t("app.tagline"))),
      ),
      nav,
      h("div", { class: "sidebar-foot" }, profileSelect, langSelect, h("span", { class: "muted small" }, state.appVersion ? `v${state.appVersion}${state.portableData ? ` · ${t("settings.portableShort")}` : ""}` : "")),
    ),
    h(
      "div",
      { class: "main" },
      h(
        "header",
        { class: "topbar" },
        statusEl,
        announcement,
        debugBtn,
        h(
          "button",
          { type: "button", class: "btn btn-ghost search-btn", title: t("search.button"), onclick: () => openSearch() },
          icon("M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4.5-4.5"),
          h("span", null, t("search.short")),
          h("kbd", null, "Ctrl+F"),
        ),
        dayNightEl,
      ),
      linkEl,
      journeyStorageEl,
      summaryEl,
      playerEl,
      faultEl,
      content,
    ),
  );
  content.tabIndex = -1;
  slider = null;
  playerSession = null;
  renderPlayer();
  renderSummaryNotice(summaryEl);
  renderStatus();
  renderDebugShortcut();
  renderDayNight();
  renderLink();
  renderJourneyStorage();
  renderView();
  content.scrollTop = scroll;
}

async function boot() {
  document.documentElement.lang = getLang();
  applyTheme();
  installTooltips();
  if (!isTauri()) {
    app.append(h("div", { class: "empty" }, h("p", null, t("errors.noTauri"))));
    return;
  }
  try {
    state.catalog = await api.pidCatalog();
    await loadMaker();
    const info = await api.appInfo();
    state.appVersion = info.version;
    state.portableData = info.portableData;
    await loadExportPrivacy();
  } catch (e) {
    toast(errorText(e), "error");
  }
  // The demo works on its own "Padrão" profile; the car's profile comes back
  // when it closes. Registered first so every other screen sees the right one.
  let wasDemo = false;
  let lastConnected = state.connection === "connected";
  on("connection", () => {
    const demoNow = state.connection === "connected" && isDemo();
    const seq = viewRenderSeq;
    if (demoNow) enterDemoProfile();
    else {
      leaveDemoProfile();
      if (wasDemo) {
        demoThemeBeforeQuick = null;
        applyTheme();
      }
    }
    wasDemo = demoNow;
    const picker = document.getElementById("side-profile") as HTMLSelectElement | null;
    if (picker) picker.disabled = state.connection !== "disconnected";
    const langSel = document.getElementById("side-lang") as HTMLSelectElement | null;
    if (langSel) langSel.disabled = languageLocked();
    const nowConnected = state.connection === "connected";
    if (nowConnected !== lastConnected) {
      lastConnected = nowConnected;
      if (!state.playback && CONNECTION_DEPENDENT_VIEWS.has(currentRoute())) {
        queueMicrotask(() => {
          if (seq === viewRenderSeq && !state.playback && CONNECTION_DEPENDENT_VIEWS.has(currentRoute())) renderView();
        });
      }
    }
  });
  const syncLangSelect = () => {
    const langSel = document.getElementById("side-lang") as HTMLSelectElement | null;
    if (langSel) {
      langSel.disabled = languageLocked();
      langSel.value = getLang();
    }
  };
  on("recording", syncLangSelect);
  on("test-state", syncLangSelect);
  on("car-save", syncLangSelect);
  await events.liveFrame((f) => {
    if (state.playback || state.connection !== "connected" || f.connection_id !== state.connectionId || state.recheckingVehicle || state.link) return;
    pushFrame(f);
  });
  await events.findings(({ connectionId, list }) => {
    if (state.playback || state.connection !== "connected" || connectionId !== state.connectionId || state.recheckingVehicle || state.link) return;
    state.findings = list;
    emit("findings");
  });
  // Reading paused or link lost: the findings would be about old values
  // (an overheat from minutes ago shown as if current). They come back with
  // the next readings.
  on("connection", () => {
    if (state.playback || (state.connection === "connected" && state.polling && !state.link && !state.vehicleError) || !state.findings.length) return;
    state.findings = [];
    emit("findings");
  });
  await events.log(pushLog);
  await listenLinkOptimization();
  let linkSeq = 0;
  await events.linkStatus(async (s) => {
    if (state.connection !== "connected" || s.connectionId !== state.connectionId) return;
    const seq = ++linkSeq;
    state.linkRevision = s.linkRevision;
    invalidateLiveReadings();
    if (s.state === "reconnected") {
      state.answeredLiveKeys.clear();
    }
    if (s.state === "recovered" || s.state === "reconnected") {
      const hadSupportList = (state.adapter?.supported_pids.length ?? 0) > 0;
      if (!isDemo()) {
        state.link = s;
        emit("link");
        emit("connection");
        if (connection.awaitingIdentification()) {
          if (s.adapter) state.adapter = s.adapter;
        } else {
          const identified = await connection.recheckVehicle(s.adapter);
          if (!identified) {
            if (seq === linkSeq && state.link === s) {
              state.link = null;
              emit("link");
              emit("connection");
            }
            return;
          }
        }
        if (seq !== linkSeq || state.connection !== "connected" || state.connectionId !== s.connectionId || state.link !== s) return;
      } else if (s.adapter) {
        state.adapter = s.adapter;
      }
      state.link = null;
      state.vehicleError = null;
      if (connection.awaitingIdentification()) void connection.identifyVehicleAfterConnect();
      if ((!hadSupportList || state.problemPanel) && state.polling) {
        void api.setLive(readKeys(), true, undefined, state.connectionId).catch((error) => toast(errorText(error), "error"));
      }
      toast(t(`link.${s.state}`), "ok");
    } else if (s.state === "vehicle_silent") {
      state.link = null;
      state.vehicleError = s.error;
      connection.suspendCarForLinkChange();
      toast(t("link.vehicle_silent"), "info");
    } else {
      state.link = s;
      connection.suspendCarForLinkChange();
    }
    if (seq === linkSeq) {
      emit("link");
      emit("connection");
    }
  });
  await events.connectStage(({ connectionId }) => connection.noteConnectStage(connectionId));
  await events.connectionLost(({ connectionId, error }) => {
    if (connectionId !== state.connectionId) return;
    ++state.connectionId;
    const why = connection.reconnectOffText();
    connection.markDisconnected();
    toast(`${errorText(error)} ${t("link.lostHelp")}${why ? ` ${why}` : ""}`, "error");
  });
  await events.recordingStatus((recording) => {
    state.recording = recording;
    emit("recording");
    emit("history");
    if (recording.historyError) toast(errorText(recording.historyError), "error");
  });
  await events.sessionProcessing((ev) => {
    if (ev.ready || ev.failed) emit("history");
  });
  await events.history(() => emit("history"));
  let requestingClose = false;
  let closeOpener: HTMLElement | null = null;
  const closeMsg = h("p", { role: "status" });
  const closeTitle = h("h2", { id: "close-progress-title" });
  const closeAction = (label: string, action: Parameters<typeof api.resolveClose>[0]) => {
    const btn = button(t(label), () => busy(btn, async () => {
      if (action === "discard" && !await confirmSheet(t("analysis.discardQuestion"), { kind: "warning" })) return;
      await api.resolveClose(action);
      if (action === "keepOpen") {
        resumeDebugEvents();
        resumeJourneyAfterClose();
        requestingClose = false;
        reanchorToasts(closeDialog);
        closeDialog.close();
        const target = closeOpener;
        closeOpener = null;
        if (target?.isConnected) target.focus({ preventScroll: true });
      }
    }), "secondary");
    return btn;
  };
  const closeSkip = closeAction("analysis.exitNow", "exit");
  const closeRetry = closeAction("analysis.retrySave", "retry");
  const closeKeep = closeAction("analysis.keepOpen", "keepOpen");
  const closeDiscard = closeAction("analysis.discardRecording", "discard");
  const closeDialog = h(
    "dialog",
    { class: "card sheet close-progress-dialog", "aria-labelledby": closeTitle.id },
    closeTitle,
    closeMsg,
    h("div", { class: "row wrap" }, closeSkip, closeRetry, closeKeep, closeDiscard),
  );
  closeDialog.addEventListener("cancel", (e) => e.preventDefault());
  document.body.append(closeDialog);
  await events.closeProgress(({ step, total, canSkip, error }) => {
    closeMsg.textContent = error
      ? t("analysis.closingFailed", { reason: errorText(error) })
      : t("analysis.closingStep", { step, total });
    closeSkip.hidden = !canSkip;
    for (const btn of [closeRetry, closeKeep, closeDiscard]) {
      btn.hidden = !error;
    }
    if (!closeDialog.open) {
      closeOpener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      closeTitle.textContent = t("analysis.closingTitle");
      closeSkip.textContent = t("analysis.exitNow");
      closeRetry.textContent = t("analysis.retrySave");
      closeKeep.textContent = t("analysis.keepOpen");
      closeDiscard.textContent = t("analysis.discardRecording");
      closeDialog.showModal();
    }
  });

  initTrip();
  initEnginePrompt();
  initDriveSummary();
  await initJourney();
  initSearch(ROUTES.map((r) => r.id));
  initMini();
  initTrimCollector();
  initAlerts();
  initKeepAwake();
  on("connection", renderStatus);
  on("connection", noticeResumedTrip);
  // Every sample of the trip emits "journey"; the bar changes only when it starts or ends.
  let tripShown = state.journeyActive;
  on("journey", () => {
    if (tripShown === state.journeyActive) return;
    tripShown = state.journeyActive;
    renderStatus();
  });
  on("journey-storage", renderJourneyStorage);
  on("drive-summary", () => renderSummaryNotice(summaryEl));
  on("link", renderLink);
  // Another car: screens show its settings, alerts and results.
  on("profile", () => {
    const nextId = prefs().activeProfile;
    const demoNow = isDemo();
    const route = currentRoute();
    if (nextId === renderedProfileId && demoNow === renderedDemo && (route === "settings" || route === "dashboard")) {
      syncProfileSelect();
      renderStatus();
      return;
    }
    renderedProfileId = nextId;
    renderedDemo = demoNow;
    layout();
  });
  let renderedPlayback: Playback | null = null;
  on("playback", () => {
    renderPlayer();
    // Entering or leaving playback changes what every screen can show.
    if (renderedPlayback !== state.playback) {
      renderedPlayback = state.playback;
      renderStatus();
      renderView();
    }
  });
  on("recording", renderStatus);
  on("alerts", renderStatus);
  // Settings of the new profile or language for the debug diary.
  sendContext();
  let lastRate = 0;
  on("frame", () => {
    if (lastRate !== state.samplesPerSecond) {
      lastRate = state.samplesPerSecond;
      renderRate();
    }
  });
  window.addEventListener("themechange", renderDayNight);
  // Space marks an event while recording (not while typing or on a button).
  // The record button keeps the focus after a click: there Space must mark
  // too, or the first mark would stop the recording.
  document.addEventListener("keydown", (e) => {
    if (e.code !== "Space" || e.repeat || state.playback || !state.recording.recording) return;
    if (document.querySelector("dialog:modal, [role='dialog'][aria-modal='true']")) return;
    const el = e.target as HTMLElement | null;
    if (el && el.closest("input, textarea, select, [contenteditable]")) return;
    if (el?.closest("button, a") && !el.closest("[data-rec]")) return;
    e.preventDefault();
    void markEvent();
  });
  onLangChange(() => {
    layout();
    void diagnostics.relocalizeDtcs();
  });
  window.addEventListener("hashchange", renderView);
  onDebugChange(renderDebugShortcut);
  on("prefs", renderDebugShortcut);
  on("connection", renderDebugShortcut);
  // A car that connects gets the quick check by itself (once per connection).
  on("connection", autoQuickCheck);
  on("car-save", autoQuickCheck);
  debugScreen(currentRoute());
  initUnhandledNotice();
  const recoveryError = await initDebug();
  if (recoveryError) toast(errorText(recoveryError), "error");
  await getCurrentWindow().onCloseRequested(async (event) => {
    event.preventDefault();
    if (requestingClose || closeDialog.open || state.deletingProfile) return;
    requestingClose = true;
    try {
      // Commit the focused field before closing the edit queue.
      const field = document.activeElement;
      if (field instanceof HTMLElement && field.hasAttribute("data-journey-edit")) field.blur();
      while (!(await saveJourneyBeforeClose())) {
        resumeJourneyAfterClose();
        const retry = await confirmSheet(t("journey.closingFailed"), {
          title: t("analysis.closingTitle"),
          okLabel: t("analysis.retrySave"),
          cancelLabel: t("analysis.keepOpen"),
        });
        if (!retry) {
          requestingClose = false;
          return;
        }
      }
      await pauseDebugEvents();
      await api.requestClose();
    } catch (error) {
      resumeDebugEvents();
      resumeJourneyAfterClose();
      requestingClose = false;
      toast(errorText(error), "error");
    }
  });
  layout();
  // Safety notice on top of everything until the user confirms it.
  initSafety();
  connection.connectOnStart();
}

// A failure while starting must not leave a blank window.
boot().catch((e) => {
  console.error(e);
  app.append(h("div", { class: "empty", role: "alert" }, h("p", null, t("errors.bootFailed", { message: errorText(e) }))));
});
