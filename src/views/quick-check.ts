// The quick check of the car ("Checagem rápida"): trouble codes, the warning
// light, the battery or alternator and the engine temperature, graded by
// precheck.ts with the same limits as every screen (limits.ts). One check
// for the whole program: it runs by itself when a car connects (the
// Connection screen shows it) and from "Checagem antes da estrada" on the
// Trip screen, and both show the same result. Reads only.
import { api } from "../api";
import { getLang, t } from "../i18n";
import { ENGINE_RUNNING_RPM, evaluate, overall, type CheckItem } from "../precheck";
import { emit, hasActiveTest, isSupported, readKeys, recentValues, setTestActive, state } from "../store";
import { errorText, h, toast } from "../ui";

export interface QuickCheck {
  at: number;
  items: CheckItem[];
  /** Connection it was read on: a new car does not show the old result. */
  connectionId: number;
}

/** Result of the last check, until the program closes. */
let lastCheck: QuickCheck | null = null;
/** The check is running (reading changes meanwhile: keep the screens still). */
let checking = false;
/** Connection whose automatic check already ran (or was skipped). */
let autoDoneFor = -1;

/** The last result, only while that car is still connected. */
export function quickCheckResult(): QuickCheck | null {
  return lastCheck && lastCheck.connectionId === state.connectionId && state.connection === "connected" ? lastCheck : null;
}

export function quickCheckRunning(): boolean {
  return checking;
}

/** Runs the check (once at a time) and tells the screens ("quick-check" topic). */
export async function startQuickCheck(): Promise<void> {
  if (checking || state.connection !== "connected" || state.playback) return;
  checking = true;
  autoDoneFor = state.connectionId;
  setTestActive("journey-check", true);
  emit("quick-check");
  try {
    const connectionId = state.connectionId;
    const items = await runCheck();
    if (items) lastCheck = { at: Date.now(), items, connectionId };
  } catch (e) {
    toast(errorText(e), "error");
  } finally {
    checking = false;
    setTestActive("journey-check", false);
    emit("quick-check");
  }
}

/**
 * The automatic check when a car connects: once per connection, after the
 * car answered (not in a replay, not while a test or trip needs the reading).
 */
export function autoQuickCheck(): void {
  if (autoDoneFor === state.connectionId || checking) return;
  if (state.connection !== "connected" || !state.adapter || state.vehicleError || state.link || state.playback) return;
  if (state.identifyingVehicle || state.recheckingVehicle) return;
  // Busy with a trip, a recording or a test: no check for this connection
  // (it would not be "on connecting" any more by the time they end).
  if (state.journeyActive || state.recording.recording || hasActiveTest()) {
    autoDoneFor = state.connectionId;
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
async function runCheck(): Promise<CheckItem[] | null> {
  const { connectionId, linkRevision } = state;
  const sameLink = () => state.connection === "connected" && state.connectionId === connectionId && state.linkRevision === linkRevision;
  // Reading stopped: one read of each value, without starting the live
  // reading (a screen that starts it meanwhile keeps it on).
  if (!state.polling) {
    const values = await readOnce();
    if (!sameLink()) return null;
    return finish(values, sameLink);
  }
  state.extraKeys = ["rpm", "coolant_temp", "battery_voltage"];
  let values: Record<string, number> = {};
  try {
    // Reading is on: the three values join it for a moment.
    await api.setLive(readKeys(), true);
    if (!sameLink()) return null;
    const since = state.lastFrameT;
    const until = Date.now() + CHECK_WAIT_MS;
    // Wait for a frame newer than the ones before the check (or give up).
    while (sameLink() && Date.now() < until && (state.lastFrameT === since || recentValues().battery_voltage === undefined)) {
      await new Promise((r) => setTimeout(r, 250));
    }
    if (!sameLink()) return null;
    values = recentValues();
  } finally {
    if (state.connectionId === connectionId) state.extraKeys = [];
    if (sameLink()) await api.setLive(readKeys(), state.polling).catch(() => undefined);
  }
  return finish(values, sameLink);
}

/** Matches the adapter's answer to ATRV ("12.6V"). */
const ATRV_ANSWER = /(\d{1,2}(?:[.,]\d+)?)\s*V/i;

/** One read of the engine speed, the coolant and the battery (ATRV, read
 * only; the engine computer's voltage when the adapter cannot measure). */
async function readOnce(): Promise<Record<string, number>> {
  const out: Record<string, number> = await api.readPids(["rpm", "coolant_temp", "module_voltage"]).catch(() => ({}));
  const answer = await api.sendRaw("ATRV", 1000).catch(() => "");
  const m = ATRV_ANSWER.exec(answer);
  const volts = m ? Number(m[1].replace(",", ".")) : NaN;
  if (Number.isFinite(volts) && volts > 3) out.battery_voltage = volts;
  else if (out.module_voltage !== undefined) out.battery_voltage = out.module_voltage;
  return out;
}

/** Codes and warning light, then the grades. */
async function finish(values: Record<string, number>, sameLink: () => boolean): Promise<CheckItem[] | null> {
  const dtcs = await api.readDtcs(getLang()).catch(() => null);
  if (!sameLink()) return null;
  if (dtcs) {
    state.dtcs = dtcs;
    emit("dtcs");
  }
  const readiness = await api.readReadiness().catch(() => null);
  if (!sameLink()) return null;
  return evaluate({
    codes: dtcs ? { stored: dtcs.stored.length, pending: dtcs.pending.length, permanent: dtcs.permanent.length, complete: dtcs.storedAvailable !== false && dtcs.pendingAvailable !== false } : undefined,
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
        h("li", { class: `check-item check-${i.status}` }, h("span", { class: "check-icon", "aria-hidden": "true" }, CHECK_ICON[i.status]), t(`journey.check.items.${i.id}.${i.variant ?? i.status}`, i.params)),
      ),
    ),
    h("p", { class: "muted small" }, t("journey.check.note")),
  );
}

