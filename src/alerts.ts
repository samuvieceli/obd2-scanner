// Threshold alerts: warn once when a value leaves its safe range, with an
// optional beep, and again only after it has come back (hysteresis).
import { api } from "./api";
import { pidText, t } from "./i18n";
import { emit, notSaving, on, recentValues, state } from "./store";
import { prefs, profile } from "./prefs";
import { fmtValue, toast, unitOf } from "./ui";
import { checkpointState, isSeeking, playbackTimeMs } from "./playback";
import { debugEvent } from "./debuglog";

export const ALERT_COOLDOWN_MS = 10 * 60_000;
const lastAlert = new Map<string, number>();

function recordAlert(key: string, now = Date.now()) {
  if (!state.recording.recording || !state.recording.activeId || state.connection !== "connected" || state.playback || notSaving()) return;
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
      alertHistory[i].clearedAt = playbackTimeMs();
      if (ruleChanged) alertHistory[i].ruleChanged = true;
      break;
    }
  }
}
/** One uninterrupted run on one side of a rule. */
let runs = new Map<string, { limit: number; since: number; count: number }>();
let countedAt = new Map<string, number | undefined>();
const CONFIRM = 2;

// The return point must be representable in the sensor's original units.
// For other sensors use the precision of values decoded by the scanner.
function returnPoint(key: string, below: number, above: number) {
  const step = /^(coolant_temp|intake_temp|oil_temp|ambient_temp|speed|intake_map|baro_pressure)(_|$)/.test(key) ? 1
    : key === "rpm" ? 0.25 : key === "battery_voltage" ? 0.1
    : /^(sec_)?[sl]tft_b/.test(key) ? 100 / 128
    : ["engine_load", "throttle", "fuel_level", "ethanol_percent", "hybrid_battery_life"].includes(key) ? 100 / 255
    : key === "fuel_rate" ? 0.05 : key === "maf" ? 0.01 : 0.001;
  return Math.round(Math.round((above + below) / (2 * step)) * step * 1000) / 1000;
}

export function validAlertRange(key: string, below: number | null, above: number | null) {
  if (below === null || above === null) return true;
  const point = returnPoint(key, below, above);
  return below < point && point < above;
}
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
  runs.clear();
  countedAt.clear();
  if (!activeAlerts.size && !activeDetails.size) return;
  for (const key of activeAlerts) closeOpenAlertHistory(key);
  activeDetails.clear();
  if (!activeAlerts.size) return;
  activeAlerts.clear();
  emit("alerts");
}

// Align confirmation with rate.rs. A cached reading is counted only once.
const counters = new Set(["odometer", "distance_mil", "distance_since_clear", "warmups_since_clear", "time_with_mil", "time_since_clear", "hybrid_battery_life", "torque_reference", "def_level", "def_concentration"]);
const alertAge = (key: string) => key === "ethanol_percent" ? 12 : counters.has(key) ? 65 : 3;
function check() {
  const p = prefs();
  if (!p.alertsEnabled) {
    clearAlertsState();
    return;
  }
  let changed = false;
  const now = recentValues(alertAge);
  for (const rule of profile().alerts) {
    if (!rule.enabled) continue;
    const { key, below, above } = rule;
    const v = now[key];
    const readAt = state.sampleTimes[key];
    const previous = countedAt.get(key);
    const gap = previous !== undefined && readAt !== undefined && (readAt - previous > alertAge(key) || readAt < previous);
    const cranking = key === "battery_voltage" && below !== null && v < below && now.rpm < 500;
    if (v === undefined || cranking || gap) {
      if (activeAlerts.delete(key)) {
        activeDetails.delete(key);
        closeOpenAlertHistory(key);
        changed = true;
      }
      runs.delete(key);
      countedAt.delete(key);
      if (v === undefined || cranking) continue;
    }
    if (readAt === undefined || countedAt.get(key) === readAt) continue;
    countedAt.set(key, readAt);
    const limit = above !== null && v > above ? above : below !== null && v < below ? below : null;
    const active = activeDetails.get(key);
    if (active) {
      // A narrow band still has at least one reachable recovery value.
      const mid = above !== null && below !== null ? returnPoint(key, below, above) : undefined;
      const margin = Math.max(Math.abs(active.limit) * 0.02, 0.1);
      const recovered = active.limit === above
        ? v <= Math.max(above - margin, mid ?? -Infinity)
        : v >= Math.min(active.limit + margin, mid ?? Infinity);
      if (!recovered) {
        active.value = v;
        continue;
      }
      activeAlerts.delete(key);
      activeDetails.delete(key);
      closeOpenAlertHistory(key);
      noteAlert("alert cleared", { key, value: v, below, above });
      changed = true;
    }
    if (limit === null) {
      runs.delete(key);
      continue;
    }
    let run = runs.get(key);
    if (!run || run.limit !== limit) {
      run = { limit, count: 0, since: readAt };
      runs.set(key, run);
    }
    if (++run.count >= CONFIRM && readAt - run.since >= (SUSTAIN_S[key] ?? 0)) {
      runs.delete(key);
      const nowMs = playbackTimeMs(readAt);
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
  const invalidatePlayback = () => {
    if (!state.playback?.checkpoints) return;
    for (const cp of state.playback.checkpoints) cp.restore = undefined;
    state.playback.rebuild = true;
  };
  const reconcileRules = () => {
    const next = enabledRules();
    let changed = false;
    for (const key of new Set([...previous.keys(), ...next.keys()])) {
      if (previous.get(key) === next.get(key)) continue;
      runs.delete(key);
      // A slow sensor may still be present in the next frame.
      countedAt.set(key, state.sampleTimes[key]);
      if (activeAlerts.delete(key)) {
        activeDetails.delete(key);
        closeOpenAlertHistory(key, true);
        changed = true;
      }
    }
    if (next.size !== previous.size || [...next].some(([k,v]) => previous.get(k) !== v)) invalidatePlayback();
    previous = next;
    if (changed) emit("alerts");
  };
  const resetSessionHistory = () => {
    previous = enabledRules();
    alertHistory.length = 0;
    clearAlertsState();
    emit("alerts");
  };
  let replaying = state.playback;
  let lastRecordingId: string | null = state.recording.recording ? state.recording.activeId : null;
  const offs = [
    on("frame", check),
    on("alert-rules", reconcileRules),
    on("profile", () => { invalidatePlayback(); resetSessionHistory(); }),
    on("car-save", resetSessionHistory),
    on("seek", resetSessionHistory),
    checkpointState(() => {
      const saved = structuredClone({ runs, countedAt, activeDetails, alertHistory });
      const rules = previous;
      return () => {
        if (rules.size !== previous.size || [...rules].some(([k, v]) => previous.get(k) !== v)) return;
        const snapshot = structuredClone(saved);
        runs = snapshot.runs;
        countedAt = snapshot.countedAt;
        for (const [key, detail] of snapshot.activeDetails) {
          activeAlerts.add(key);
          activeDetails.set(key, detail);
        }
        alertHistory.push(...snapshot.alertHistory);
        emit("alerts");
      };
    }),
    on("playback", () => {
      if (state.playback !== replaying) {
        replaying = state.playback;
        resetSessionHistory();
      }
    }),
    on("recording", () => {
      const nextId = state.recording.recording ? state.recording.activeId : null;
      if (nextId !== lastRecordingId) {
        if (nextId) lastAlert.clear();
        lastRecordingId = nextId;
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
