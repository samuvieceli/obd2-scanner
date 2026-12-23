// The quick check of the car ("Checagem rápida"): trouble codes, the warning
// light, the battery or alternator and the engine temperature, graded by
// precheck.ts with the same limits as every screen (limits.ts). One check
// for the whole program: it runs by itself when a car connects (the
// Connection screen shows it) and from "Checagem antes da estrada" on the
// Trip screen, and both show the same result. Reads only.
import { diagnosticRequest, readingContext, type ReadingContext } from "../reading-context";
import { api } from "../api";
import { codeCountText, countCodes, type CodeCount } from "../dtc-count";
import { readFreezeWithCodes } from "../freeze";
import { getLang, t } from "../i18n";
import { ENGINE_RUNNING_RPM, evaluate, overall, type CheckItem } from "../precheck";
import { emit, hasActiveTest, isSupported, readKeys, recentValues, setTestActive, state } from "../store";
import { button, errorText, h, toast } from "../ui";
import { ALTERNATOR, openVerify, type VerifyTarget } from "./verify";

export interface QuickCheck {
  at: number;
  items: CheckItem[];
  context: ReadingContext;
}

/** Result of the last check, until the program closes. */
let lastCheck: QuickCheck | null = null;
/** The check is running (reading changes meanwhile: keep the screens still). */
let checking = false;
/** Connection whose automatic check already ran (or was skipped). */
let autoDoneFor: ReadingContext | undefined;

/** The last result, only while that car is still connected. */
export function quickCheckResult(): QuickCheck | null {
  return lastCheck?.context.current() ? lastCheck : null;
}

export function quickCheckRunning(): boolean {
  return checking;
}

/** Runs the check (once at a time) and tells the screens ("quick-check" topic). */
export async function startQuickCheck(): Promise<void> {
  const context = readingContext();
  if (checking || !context.current()) return;
  lastCheck = null;
  checking = true;
  autoDoneFor = context;
  setTestActive("journey-check", true);
  emit("quick-check");
  try {
    const items = await runCheck(context);
    if (items && context.current()) lastCheck = { at: Date.now(), items, context };
  } catch (e) {
    if (context.current()) toast(errorText(e), "error");
  } finally {
    checking = false;
    setTestActive("journey-check", false);
    emit("quick-check");
    if (!context.current()) autoQuickCheck();
  }
}

/**
 * The automatic check when a car connects: once per connection, after the
 * car answered (not in a replay, not while a test or trip needs the reading).
 */
export function autoQuickCheck(): void {
  if (autoDoneFor?.current() || checking) return;
  if (state.connection !== "connected" || !state.adapter || state.vehicleError || state.link || state.playback) return;
  if (state.identifyingVehicle || state.recheckingVehicle) return;
  // Busy with a trip, a recording or a test: no check for this connection
  // (it would not be "on connecting" any more by the time they end).
  if (state.journeyActive || state.recording.recording || hasActiveTest()) {
    autoDoneFor = readingContext();
    return;
  }
  void startQuickCheck();
}

/** Seconds to wait for fresh values during the pre-trip check. */
const CHECK_WAIT_MS = 4000;

/**
 * Reads trouble codes, the warning light, engine speed, battery voltage and
 * coolant temperature. With the reading on, the three values join it for a
 * few seconds; with it stopped, each is read once (reading stays stopped).
 */
async function runCheck({ connectionId, linkRevision, current }: ReadingContext): Promise<CheckItem[] | null> {
  if (!state.polling) {
    const values = await readOnce(current);
    return current() ? finish(values, current) : null;
  }

  const keys = ["rpm", "coolant_temp", "battery_voltage"].filter(isSupported);
  const previous = state.extraKeys;
  const requested = [...new Set([...previous, ...keys])];
  state.extraKeys = requested;
  let values: Record<string, number> = {};
  try {
    const since = state.lastFrameT ?? -Infinity;
    await api.setLive(readKeys(), true, undefined, connectionId, linkRevision);
    const until = performance.now() + CHECK_WAIT_MS;
    while (current() && state.polling) {
      // An unrelated frame cannot refresh cached readings.
      values = recentValues(3, since);
      if (keys.every((key) => values[key] !== undefined) || performance.now() >= until) break;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  } finally {
    if (state.extraKeys === requested) {
      state.extraKeys = previous;
      if (current()) await api.setLive(readKeys(), state.polling, undefined, connectionId, linkRevision).catch(() => undefined);
    }
  }
  return current() && state.polling ? finish(values, current) : null;
}

/** Matches the adapter's answer to ATRV ("12.6V"). */
const ATRV_ANSWER = /(\d{1,2}(?:[.,]\d+)?)\s*V/i;

/** One read of the engine speed, the coolant and the battery (ATRV, read
 * only; the engine computer's voltage when the adapter cannot measure). */
async function readOnce(current: () => boolean): Promise<Record<string, number>> {
  const out: Record<string, number> = await api.readPids(["rpm", "coolant_temp", "module_voltage"]).catch(() => ({}));
  if (!current()) return {};
  const answer = await api.sendRaw("ATRV", 1000).catch(() => "");
  const m = ATRV_ANSWER.exec(answer);
  const volts = m ? Number(m[1].replace(",", ".")) : NaN;
  if (Number.isFinite(volts) && volts > 3) out.battery_voltage = volts;
  else if (out.module_voltage !== undefined) out.battery_voltage = out.module_voltage;
  return out;
}

/** Codes and warning light, then the grades. */
async function finish(values: Record<string, number>, sameLink: () => boolean): Promise<CheckItem[] | null> {
  const latest = diagnosticRequest("dtcs");
  const dtcs = await api.readDtcs(getLang()).catch(() => null);
  if (!sameLink() || !latest()) return null;
  if (dtcs) {
    state.dtcs = dtcs;
    emit("dtcs");
  }
  await readFreezeWithCodes(dtcs);
  if (!sameLink() || !latest()) return null;
  const readiness = await api.readReadiness().catch(() => null);
  if (!sameLink() || !latest()) return null;
  return evaluate({
    codes: dtcs ? { ...countCodes(dtcs), complete: dtcs.storedAvailable !== false && dtcs.pendingAvailable !== false } : undefined,
    mil: readiness?.mil_on,
    rpm: isSupported("rpm") ? values.rpm : undefined,
    voltage: values.battery_voltage,
    coolant: isSupported("coolant_temp") ? values.coolant_temp : undefined,
    runningS: secondsSinceStart(),
  });
}

/**
 * Seconds since the RPM was last seen below "running" (a start), from the
 * readings already on screen. Unknown when no stop was seen: an engine
 * running before the readings began is not taken as just started.
 */
function secondsSinceStart(): number | undefined {
  const s = state.history.get("rpm");
  const now = state.lastFrameT;
  if (!s || now === undefined) return undefined;
  for (let i = s.t.length - 1; i >= 0; i--) {
    const v = s.v[i];
    if (v !== null && v < ENGINE_RUNNING_RPM) return now - s.t[i];
  }
  return undefined;
}

const CHECK_ICON = { ok: "✓", warn: "!", bad: "✗", unknown: "?" } as const;

const VERIFY: Partial<Record<CheckItem["id"], VerifyTarget>> = {
  battery: { test: "battery" },
  alternator: ALTERNATOR,
  coolant: { panel: "cooling" },
};

/** Each problem leads to where it is explained or confirmed. */
function checkAction(item: CheckItem, items: CheckItem[]): HTMLElement | null {
  if (item.status !== "bad" && item.status !== "warn") return null;
  const target = VERIFY[item.id];
  if (target) {
    return button(t(`journey.check.actions.${"test" in target ? "battery" : "coolant"}`), () => openVerify(target), "ghost", { class: "btn btn-ghost btn-sm" });
  }
  // The light is on because of the codes: one button for both.
  if (item.id === "mil" && items.some((i) => i.id === "codes" && (i.status === "bad" || i.status === "warn"))) return null;
  return h("a", { class: "btn btn-ghost btn-sm", href: "#/diagnostics" }, t("journey.check.actions.codes"));
}

function itemText(i: CheckItem): string {
  const list = i.variant === "found" ? codeCountText(i.params as unknown as CodeCount) : "";
  return t(`journey.check.items.${i.id}.${i.variant ?? i.status}`, { ...i.params, list });
}

export function checkView(c: { at: number; items: CheckItem[] }): HTMLElement {
  const all = overall(c.items);
  return h(
    "div",
    { class: `journey-check check-${all}` },
    h("p", null, h("strong", null, t(`journey.check.overall.${all}`)), " ", h("span", { class: "muted small" }, new Date(c.at).toLocaleTimeString(getLang(), { hour: "2-digit", minute: "2-digit" }))),
    h(
      "ul",
      { class: "plain-list" },
      c.items.map((i) =>
        h("li", { class: `check-item check-${i.status}` }, h("span", { class: "check-icon", "aria-hidden": "true" }, CHECK_ICON[i.status]), h("span", null, itemText(i)), checkAction(i, c.items)),
      ),
    ),
    h("p", { class: "muted small" }, t("journey.check.note")),
  );
}

