// Threshold alerts: warn once when a value leaves its safe range, with an
// optional beep, and again only after it has come back (hysteresis).
import { api } from "./api";
import { pidText, t } from "./i18n";
import { emit, notSaving, on, recentValues, state } from "./store";
import { prefs, profile } from "./prefs";
import { fmtValue, toast, unitOf } from "./ui";
import { isSeeking } from "./playback";
import { debugEvent } from "./debuglog";

export const ALERT_COOLDOWN_MS = 10 * 60_000;
const lastAlert = new Map<string, number>();

function recordAlert(key: string, now = Date.now()) {
  if (!state.recording.recording || state.connection !== "connected" || state.playback || notSaving()) return;
  const last = lastAlert.get(key);
  if (last !== undefined && now - last < ALERT_COOLDOWN_MS) return;
  lastAlert.set(key, now);
  void api
    .recordAlertEvent(key, state.connectionId, state.linkRevision, state.recording.activeId)
    .then((recorded) => {
      if (!recorded && lastAlert.get(key) === now) lastAlert.delete(key);
    })
    .catch(() => {
      if (lastAlert.get(key) === now) lastAlert.delete(key);
    });
}

/** Keys currently outside their limits. */
export const activeAlerts = new Set<string>();

export interface ActiveAlertDetail {
  key: string;
  value: number;
  limit: number;
  triggeredAt: number;
}

export interface AlertHistoryEntry {
  key: string;
  value: number;
  limit: number;
  triggeredAt: number;
  clearedAt: number | null;
  ruleChanged?: boolean;
}

const MAX_ALERT_HISTORY = 40;
const activeDetails = new Map<string, ActiveAlertDetail>();
const alertHistory: AlertHistoryEntry[] = [];

export function getActiveAlerts(): ActiveAlertDetail[] {
  return [...activeDetails.values()];
}

export function getAlertHistory(): AlertHistoryEntry[] {
  return [...alertHistory];
}

function closeOpenAlertHistory(key: string, ruleChanged = false) {
  for (let i = alertHistory.length - 1; i >= 0; i--) {
    if (alertHistory[i].key === key && alertHistory[i].clearedAt === null) {
      alertHistory[i].clearedAt = Date.now();
      if (ruleChanged) alertHistory[i].ruleChanged = true;
      break;
    }
  }
}
/** Consecutive readings outside the limits, per key: one odd reading is not an alert. */
const outCount = new Map<string, number>();
/** Time of the last reading counted, per key: slow parameters stay in several frames. */
const countedAt = new Map<string, number | undefined>();
/** Readings in a row that must be outside the limits. */
const CONFIRM = 2;
/** Time of the first reading of the current run outside the limits, per key (s). */
const outSince = new Map<string, number>();
/**
 * Long-term fuel trims only matter when they stay off: some engines (GM) report
 * the learned value of the current load cell, which jumps for a second or two
 * on a healthy car. These need this many seconds outside the limits.
 */
const SUSTAIN_S: Record<string, number> = { ltft_b1: 5, ltft_b2: 5 };

let audio: AudioContext | null = null;

function beep() {
  try {
    audio ??= new AudioContext();
    const osc = audio.createOscillator();
    const gain = audio.createGain();
    osc.frequency.value = 880;
    gain.gain.setValueAtTime(0.15, audio.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, audio.currentTime + 0.35);
    osc.connect(gain).connect(audio.destination);
    osc.start();
    osc.stop(audio.currentTime + 0.35);
    return audio.state === "running" ? "scheduled" : "suspended";
  } catch {
    return "unavailable";
  }
}

function noteAlert(text: string, data: { key: string; value: number; limit?: number; below?: number | null; above?: number | null; audio?: string }) {
  if (state.connection !== "connected" || state.playback || notSaving()) return;
  debugEvent("ui", text, { ...data, at_unix_ms: Date.now() });
}

function clearAlertsState() {
  outCount.clear();
  countedAt.clear();
  outSince.clear();
  if (!activeAlerts.size && !activeDetails.size) return;
  for (const key of activeAlerts) closeOpenAlertHistory(key);
  activeDetails.clear();
  if (!activeAlerts.size) return;
  activeAlerts.clear();
  emit("alerts");
}

function check() {
  const p = prefs();
  if (!p.alertsEnabled) {
    clearAlertsState();
    return;
  }
  let changed = false;
  const now = recentValues();
  for (const rule of profile().alerts) {
    if (!rule.enabled) continue;
    const v = now[rule.key];
    if (v === undefined) {
      // No longer read: its alert cannot be confirmed any more.
      if (activeAlerts.delete(rule.key)) {
        activeDetails.delete(rule.key);
        closeOpenAlertHistory(rule.key);
        changed = true;
      }
      outCount.delete(rule.key);
      countedAt.delete(rule.key);
      outSince.delete(rule.key);
      continue;
    }
    // Battery below the limit is normal while cranking: ignore when the
    // engine is off or the starter is turning.
    // A low-battery alert from before does not stay on, nor count, with the engine off.
    if (rule.key === "battery_voltage" && rule.below !== null && v < rule.below && now.rpm !== undefined && now.rpm < 500) {
      if (activeAlerts.delete(rule.key)) {
        activeDetails.delete(rule.key);
        closeOpenAlertHistory(rule.key);
        changed = true;
      }
      outCount.delete(rule.key);
      outSince.delete(rule.key);
      continue;
    }
    const out = (rule.above !== null && v > rule.above) || (rule.below !== null && v < rule.below);
    // Hysteresis: leave each limit 2% back inside its own safe bound (or 0.1 minimum).
    const aboveMargin = rule.above !== null ? Math.max(Math.abs(rule.above) * 0.02, 0.1) : 0;
    const belowMargin = rule.below !== null ? Math.max(Math.abs(rule.below) * 0.02, 0.1) : 0;
    const back =
      (rule.above === null || v < rule.above - aboveMargin) && (rule.below === null || v > rule.below + belowMargin);
    // Count a new reading only once, not every frame it is still recent in.
    const readAt = state.history.get(rule.key)?.t.at(-1);
    const fresh = !countedAt.has(rule.key) || countedAt.get(rule.key) !== readAt;
    countedAt.set(rule.key, readAt);
    const seen = out ? (outCount.get(rule.key) ?? 0) + (fresh ? 1 : 0) : 0;
    outCount.set(rule.key, seen);
    if (!out) outSince.delete(rule.key);
    else if (fresh && !outSince.has(rule.key) && readAt !== undefined) outSince.set(rule.key, readAt);
    const since = outSince.get(rule.key);
    const sustained = !SUSTAIN_S[rule.key] || (since !== undefined && readAt !== undefined && readAt - since >= SUSTAIN_S[rule.key]);
    if (out && seen >= CONFIRM && sustained && !activeAlerts.has(rule.key)) {
      const limit = rule.above !== null && v > rule.above ? rule.above : rule.below!;
      const nowMs = Date.now();
      activeAlerts.add(rule.key);
      activeDetails.set(rule.key, { key: rule.key, value: v, limit, triggeredAt: nowMs });
      alertHistory.push({ key: rule.key, value: v, limit, triggeredAt: nowMs, clearedAt: null });
      if (alertHistory.length > MAX_ALERT_HISTORY) alertHistory.shift();
      changed = true;
      // A jump in a replay passes over old values: no toast or beep for them.
      if (isSeeking()) continue;
      toast(
        t("alerts.toast", { name: pidText(rule.key).name, value: `${fmtValue(rule.key, v)} ${unitOf(rule.key)}`, limit: `${fmtValue(rule.key, limit)} ${unitOf(rule.key)}` }),
        "error",
      );
      const audio = p.alertSound ? beep() : "disabled";
      noteAlert("alert triggered", { key: rule.key, value: v, limit, audio });
      recordAlert(rule.key);
    } else if (activeAlerts.has(rule.key)) {
      const existing = activeDetails.get(rule.key);
      if (existing) existing.value = v;
      if (back) {
        activeAlerts.delete(rule.key);
        activeDetails.delete(rule.key);
        closeOpenAlertHistory(rule.key);
        noteAlert("alert cleared", { key: rule.key, value: v, below: rule.below, above: rule.above });
        changed = true;
      }
    }
  }
  if (changed) emit("alerts");
}

export function initAlerts(): () => void {
  const enabledRules = () => new Map(
    profile().alerts.filter((rule) => prefs().alertsEnabled && rule.enabled)
      .map(({ key, above, below }) => [key, JSON.stringify([above, below])] as const),
  );
  let previous = enabledRules();
  const reconcileRules = () => {
    const next = enabledRules();
    let changed = false;
    for (const key of new Set([...previous.keys(), ...next.keys()])) {
      if (previous.get(key) === next.get(key)) continue;
      outCount.delete(key);
      outSince.delete(key);
      // A slow sensor may still be present in the next frame.
      countedAt.set(key, state.history.get(key)?.t.at(-1));
      if (activeAlerts.delete(key)) {
        activeDetails.delete(key);
        closeOpenAlertHistory(key, true);
        changed = true;
      }
    }
    previous = next;
    if (changed) emit("alerts");
  };
  const resetSessionHistory = () => {
    previous = enabledRules();
    alertHistory.length = 0;
    clearAlertsState();
  };
  let replaying = !!state.playback;
  const offs = [
    on("frame", check),
    on("alert-rules", reconcileRules),
    on("profile", resetSessionHistory),
    on("car-save", resetSessionHistory),
    on("seek", clearAlertsState),
    on("playback", () => {
      if (!!state.playback !== replaying) {
        replaying = !!state.playback;
        clearAlertsState();
      }
    }),
    on("connection", () => {
      if (state.connection !== "connected") {
        lastAlert.clear();
        resetSessionHistory();
      }
    }),
  ];
  return () => {
    offs.forEach((f) => f());
    clearAlertsState();
  };
}
