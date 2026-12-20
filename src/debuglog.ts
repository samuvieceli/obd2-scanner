// Debug mode, screen side (the diary itself is written in Rust, see
// src-tauri/src/debug.rs and crates/obd-ai/src/debug).
//
// While debug mode is on, the screens add to the diary: which screen was
// opened, which controls were used, errors of the screens and failed
// commands, and a snapshot of the
// settings. Events are sent in groups about once a second. Profile names
// and chassis numbers are sent apart as "secrets", so the Rust privacy
// filter hides them wherever they show up.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getLang, msgs } from "./i18n";
import { prefs, type Prefs } from "./prefs";
import { notSaving, on as observe, state } from "./store";
import { readText, storedKeys } from "./storage";

export type DebugCat = "ui" | "error" | "config" | "perf";

interface DebugEvent {
  cat: DebugCat;
  text: string;
  data?: unknown;
}

/** Most events waiting to be sent (a burst of errors must not fill memory). */
const MAX_QUEUE = 2000;
const MAX_BATCH = 500; // Same limit as debug_events in Rust.
const SEND_EVERY_MS = 1000;
/** Longest label of a button kept. */
const MAX_LABEL = 60;

let on = false;
let accepting = false;
let queue: DebugEvent[] = [];
let timer: ReturnType<typeof setInterval> | null = null;
let hooked = false;
let sending: Promise<void> | undefined;
let context = Promise.resolve();
let session: string | null = null;
let expired: string | null = null;
let screen = "connection";
let scopeGeneration = 0;
let currentScope = "";
let deliveryFailures = 0;
let inErrorHook = false;
const listeners = new Set<() => void>();

/** Number of consecutive native diary write failures (non-recursive health signal). */
export function debugDeliveryFailures(): number {
  return deliveryFailures;
}

function debugScope() {
  if (state.connection !== "connected" || notSaving()) return null;
  return { connectionId: state.connectionId, linkRevision: state.linkRevision };
}

function syncScope() {
  const scope = debugScope();
  const key = scope ? `${scope.connectionId}:${scope.linkRevision}:${prefs().activeProfile}` : "";
  if (currentScope === key) return;
  currentScope = key;
  scopeGeneration++;
  queue = [];
  if (scope) sendContext();
}

/** Whether the diary is being written. */
export function debugOn(): boolean {
  return on;
}

/** Called when debug mode is turned on or off (status bar badge). */
export function onDebugChange(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

/** Notes one event (nothing when debug mode is off). */
export function debugEvent(cat: DebugCat, text: string, data?: unknown) {
  if (!accepting || !debugScope()) return;
  if (queue.length >= MAX_QUEUE) queue.shift();
  queue.push(data === undefined ? { cat, text } : { cat, text, data });
}

/** Waits for in-flight commands and sends every remaining batch in order. */
export function flushDebugEvents(): Promise<void> {
  sending ??= (async () => {
    while (queue.length) {
      const activeSession = session;
      const scope = debugScope();
      const generation = scopeGeneration;
      const events = queue.splice(0, MAX_BATCH);
      await context;
      if (!on || !scope || !debugScope() || session !== activeSession || generation !== scopeGeneration) continue;
      await invoke("debug_events", { events, ...scope }).then(
        () => { deliveryFailures = 0; },
        () => { deliveryFailures++; /* best effort: never recurse via console.error */ },
      );
    }
    await context;
  })().finally(() => { sending = undefined; });
  return sending.then(() => queue.length ? flushDebugEvents() : undefined);
}

/**
 * The settings worth knowing when debugging, without names or chassis
 * numbers: profiles keep only what changes how the car is read.
 */
export function settingsSnapshot(p: Prefs, extra: Record<string, unknown> = {}): Record<string, unknown> {
  const { profiles, activeProfile: _active, fuelPrices: _prices, savedPanels: _panels, linkProfiles, linkLibrary, linkChoices: _linkChoices, protocolMemory, ...rest } = p;
  return {
    ...rest,
    // Connection profiles without their names (they carry the car's name).
    linkProfiles: linkProfiles.filter((x) => x.carProfile === p.activeProfile).map((x) => ({ adapter: x.adapter, trust: x.trust, from: x.from ?? null, rule: x.rule, testedAt: x.testedAt, standardRate: x.standardRate, optimizedRate: x.optimizedRate })),
    // Imported ready-made profiles: what they were measured with, not who sent them.
    linkLibrary: linkLibrary.map((x) => ({ fit: x.fit, rule: x.rule, testedAt: x.testedAt })),
    // Remembered protocols without the port, Bluetooth id or address of the adapter.
    rememberedProtocols: Object.entries(protocolMemory).filter(([key]) => key.startsWith(`${p.activeProfile}\n`)).map(([, protocol]) => protocol),
    vehicles: profiles.filter((x) => x.id === p.activeProfile).map((x) => ({
      active: true,
      fuel: x.fuel,
      displacementL: x.displacementL,
      volumetricEff: x.volumetricEff,
      turbo: x.turbo,
      mapCalibrated: x.volumetricEff !== null && x.fills.some((f) => f.used && f.method === "map"),
      fuelMethod: x.fuelMethod,
      mafFactor: x.mafFactor,
      calibrations: x.fills.length,
      alerts: x.alerts.filter((a) => a.enabled).map(({ key, below, above }) => ({ key, below, above })),
      makerModel: x.makerModel ?? null,
      makerExperimental: !!x.makerExperimental,
      hasVin: !!x.vin,
      linkDecision: x.linkDecision ?? null,
    })),
    ...extra,
  };
}

/** Names and chassis numbers the diary must hide. */
export function secretsOf(p: Prefs): string[] {
  return p.profiles.flatMap((x) => [x.name, x.vin ?? ""]).filter((s) => s.trim().length > 0);
}

/** Sends the settings snapshot (at start and after a change of settings). */
export function sendContext() {
  const scope = debugScope();
  if (!accepting || !scope) return;
  const p = prefs();
  const theme = readText("theme");
  const storageKeys = storedKeys();
  const settings = settingsSnapshot(p, {
    lang: getLang(),
    theme,
    screen: { width: window.innerWidth, height: window.innerHeight, scale: window.devicePixelRatio },
    userAgent: navigator.userAgent,
    storageKeys,
  });
  const secrets = secretsOf(p);
  const activeSession = session;
  const generation = scopeGeneration;
  context = context.then(() => on && debugScope() && session === activeSession && generation === scopeGeneration
    ? invoke<void>("debug_context", { settings, secrets, ...scope }).then(
        () => { deliveryFailures = 0; },
        () => { deliveryFailures++; },
      )
    : undefined,
  );
}

type TextNode = { textContent: string | null; childNodes?: ArrayLike<TextNode> };

/** Text of a node with a space between its parts ("Name" + "PID 0x04", not "NamePID 0x04"). */
function spacedText(node: TextNode | undefined): string {
  if (!node) return "";
  const parts = node.childNodes && node.childNodes.length ? Array.from(node.childNodes, spacedText) : [node.textContent ?? ""];
  return parts.join(" ");
}

/** What the person read on the control: a checkbox has its text in its `<label>`. */
export function controlLabel(el: Pick<HTMLElement, "getAttribute" | "textContent"> & { labels?: ArrayLike<TextNode> | null }): string {
  if (el.getAttribute("data-debug-private") === "true") return "[oculto]";
  const own = el.getAttribute("aria-label") || el.textContent || spacedText(el.labels?.[0]) || el.getAttribute("title") || "";
  const text = own.replace(/\s+/g, " ").trim();
  return text.length > MAX_LABEL ? `${text.slice(0, MAX_LABEL)}…` : text;
}

/** The router passes the ID of the screen it actually opened. */
export function debugScreen(id: string) {
  if (screen === id) return;
  screen = id;
  debugEvent("ui", `screen ${screen}`, { at_unix_ms: Date.now() });
}

const CLICK_CONTROLS = 'button, a[href], [role="button"], [role="tab"], summary, input[type="button"], input[type="submit"]';
const CHANGE_CONTROLS = "input, select, textarea";

let labelLanguage: ReturnType<typeof getLang> | undefined;
const fixedLabels = new Set<string>();

function publicControlLabel(label: string): string | undefined {
  const lang = getLang();
  if (labelLanguage !== lang) {
    labelLanguage = lang;
    fixedLabels.clear();
    const add = (value: unknown) => {
      if (typeof value === "string") fixedLabels.add(value);
      else if (value && typeof value === "object") Object.values(value).forEach(add);
    };
    add(msgs());
  }
  // An exact match carries only text shipped with the app, even in private exports.
  return fixedLabels.has(label) && label !== "[oculto]" ? label : undefined;
}

function traceControl(event: Event, selector: string) {
  if (!accepting || !(event.target instanceof Element)) return;
  const control = event.target.closest<HTMLElement>(selector);
  if (!control) return;
  const dialog = control.closest('dialog, [role="dialog"]');
  const within = dialog ?? control.closest("main, nav, header") ?? document;
  const kind = control.tagName.toLowerCase();
  const action = control.getAttribute("data-debug-action");
  const data = {
    screen,
    at_unix_ms: Date.now(),
    action: action ?? undefined, // Assigned by the application, never from a field or user title.
    scope: dialog ? "dialog" : within instanceof Element ? within.tagName.toLowerCase() : "window",
    position: [...within.querySelectorAll(selector)].indexOf(control) + 1,
    control: kind,
  };
  if (event.type === "click") {
    // Private exports mask this legacy label, retaining the structured control location.
    const label = control.closest('[data-debug-private="true"]') ? "[oculto]" : controlLabel(control);
    debugEvent("ui", `click ${kind}: ${label || "?"}`, { ...data, app_label: publicControlLabel(label) });
  } else if (event.type === "change") {
    const input = control instanceof HTMLInputElement ? control : null;
    const toggle = input && (input.type === "radio" || input.type === "checkbox");
    debugEvent("ui", `change ${kind}`, {
      ...data,
      input_type: input?.type,
      checked: toggle ? input.checked : undefined,
      selected_index: control instanceof HTMLSelectElement ? control.selectedIndex : undefined,
    });
  } else {
    debugEvent("ui", `${event.type} ${kind}`, {
      ...data, open: event.type === "toggle" ? control.hasAttribute("open") : undefined,
    });
  }
}

export function debugNotice(kind: "info" | "ok" | "error") {
  if (!accepting) return;
  debugEvent("ui", "notice shown", { screen, kind, at_unix_ms: Date.now() });
}

/** Listens to screens, buttons and errors once (the hooks check `on`). */
function hook() {
  if (hooked) return;
  hooked = true;
  document.addEventListener("click", (e) => traceControl(e, CLICK_CONTROLS), true);
  document.addEventListener("change", (e) => traceControl(e, CHANGE_CONTROLS), true);
  document.addEventListener("submit", (e) => traceControl(e, "form"), true);
  document.addEventListener("toggle", (e) => traceControl(e, "dialog, details"), true);
  document.addEventListener("cancel", (e) => traceControl(e, "dialog"), true);
  window.addEventListener("error", (e) =>
    debugEvent("error", `screen error: ${e.message}`, { source: e.filename, line: e.lineno, column: e.colno, stack: e.error?.stack }),
  );
  window.addEventListener("unhandledrejection", (e) => {
    try {
      const r = e.reason as { message?: string; stack?: string; code?: string } | undefined;
      debugEvent("error", `unhandled promise: ${r?.message ?? r?.code ?? String(e.reason)}`, { reason: e.reason, stack: r?.stack });
    } catch {
      // A thrown object may itself throw on property access or conversion.
      debugEvent("error", "unhandled promise: unreadable reason");
    }
  });
  const original = console.error.bind(console);
  console.error = (...args: unknown[]) => {
    if (!inErrorHook) {
      inErrorHook = true;
      try {
        debugEvent("error", `console.error: ${args.map((a) => (a instanceof Error ? a.message : String(a))).join(" ")}`, {
          stack: args.find((a): a is Error => a instanceof Error)?.stack,
        });
      } catch {
        debugEvent("error", "console.error: unreadable arguments");
      } finally {
        inErrorHook = false;
      }
    }
    original(...args);
  };
}

/** Freezes input and drains existing events before the native diary stops. */
export function pauseDebugEvents(): Promise<void> {
  accepting = false;
  return flushDebugEvents();
}

export function resumeDebugEvents() {
  accepting = on;
}

/** Turns the screen side of the diary on or off. */
export function setDebugOn(value: boolean, sessionId: string | null = null) {
  if (value && sessionId !== null && sessionId === expired) return;
  session = value ? sessionId : null;
  if (value === on) return;
  on = accepting = value;
  if (on) {
    hook();
    timer ??= setInterval(() => void flushDebugEvents(), SEND_EVERY_MS);
    debugEvent("ui", `screen ${screen}`, { at_unix_ms: Date.now() });
    sendContext();
  } else {
    if (timer) clearInterval(timer);
    timer = null;
    queue = [];
    deliveryFailures = 0;
  }
  listeners.forEach((f) => f());
}

/** At start-up: is the diary already being written (debug mode left on)? */
export async function initDebug() {
  try {
    observe("connection", syncScope);
    observe("profile", syncScope);
    observe("car-save", syncScope);
    observe("link", syncScope);
    await listen<string>("debug-auto-off", ({ payload }) => {
      expired = payload;
      if (session === payload || session === null) setDebugOn(false);
    }).catch(() => undefined);
    const st = await invoke<import("./api").DebugStatus>("debug_status");
    setDebugOn(st.enabled, st.writer.session);
    return st.historyError;
  } catch {
    /* no data folder: debug mode unavailable */
  }
}
