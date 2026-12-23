// "Conferir": from a problem on screen to the place that confirms it, a guided
// test or a dashboard panel with the readings that matter.
import { api, type Finding } from "../api";
import { presetKeys, type PresetId } from "../presets";
import { t } from "../i18n";
import { ENGINE_RUNNING_RPM } from "../limits";
import { isSupported, readKeys, recentValue, setDashboardPanel, state } from "../store";
import { button, errorText, toast } from "../ui";
import { openGuidedTest, type GuidedTestId } from "./guided";

export type VerifyTarget = { test: GuidedTestId; from?: "alternator" } | { panel: PresetId };

const BATTERY: VerifyTarget = { test: "battery" };
/** Seen with the engine running: the test starts there, instead of asking to stop it. */
export const ALTERNATOR: VerifyTarget = { test: "battery", from: "alternator" };
const COOLING: VerifyTarget = { panel: "cooling" };
const TRIMS: VerifyTarget = { test: "trims" };
const O2: VerifyTarget = { test: "o2" };
const IDLE: VerifyTarget = { panel: "idle" };
const AIR: VerifyTarget = { panel: "airflow" };

/** Findings that something on the screen can confirm. The others have no button. */
const TARGETS: Record<string, VerifyTarget> = {
  coolant_overheat: COOLING, coolant_high: COOLING, coolant_low_thermostat: COOLING, coolant_drops_driving: COOLING,
  coolant_sensor_open: COOLING, coolant_sensor_short: COOLING, coolant_sensor_implausible: COOLING,
  mixture_unverified: TRIMS, mixture_lean: TRIMS, mixture_very_lean: TRIMS, mixture_rich: TRIMS, mixture_very_rich: TRIMS,
  charging_low: ALTERNATOR, charging_smart: ALTERNATOR, charging_high: ALTERNATOR,
  battery_low: BATTERY, battery_partial: BATTERY, cranking_voltage_low: BATTERY,
  idle_high: IDLE, idle_low: IDLE, idle_unstable: IDLE, idle_vacuum_low: IDLE,
  map_baro_mismatch: AIR, maf_no_signal: AIR, intake_hot: AIR, intake_sensor_open: AIR, intake_sensor_implausible: AIR,
  o2_not_switching: O2, catalyst_efficiency_suspect: O2, o2_rear_stuck_lean: O2,
  catalyst_overheat: { panel: "emissions" },
};

/** Where the reading of an active alert is confirmed, or `null`. */
export function alertTarget(key: string): VerifyTarget | null {
  switch (key) {
    case "coolant_temp":
    case "oil_temp": return COOLING;
    // The same voltage means one thing with the engine running and another with it off.
    case "battery_voltage": return (recentValue("rpm") ?? 0) >= ENGINE_RUNNING_RPM ? ALTERNATOR : BATTERY;
    case "intake_temp": return AIR;
    case "ltft_b1": return TRIMS;
    default: return null;
  }
}

/** The "Conferir" button of an active alert; none when there is nowhere to confirm it. */
export function alertVerifyButton(key: string, before: () => void): HTMLButtonElement | null {
  const target = alertTarget(key);
  if (!target || state.playback || state.connection !== "connected") return null;
  if ("panel" in target && !panelKeys(target.panel).length) return null;
  const where = targetName(target);
  return button(t("findings.verify"), () => {
    before();
    openVerify(target);
  }, "ghost", { class: "btn btn-ghost btn-sm", "data-focus-id": `verify-alert:${key}`, title: t("findings.verifyWhere", { where }), "aria-label": `${t("findings.verify")}: ${where}` });
}

/** Where a finding is confirmed, or `null` when the program has no place for it. */
export function verifyTarget(id: string): VerifyTarget | null {
  const m = /^(.*)_b([1-4])$/.exec(id);
  const target = TARGETS[m ? m[1] : id] ?? null;
  // The fuel trim map only measures bank 1.
  return target === TRIMS && m && m[2] !== "1" ? { panel: "injection" } : target;
}

/** The readings of a ready-made panel in the connected car (every known one without a car). */
export const panelKeys = (id: PresetId) => presetKeys(id, (key) => !state.adapter || isSupported(key), state.catalog.map((m) => m.key));

/** Opens the Live dashboard on a ready-made panel. */
export function openPanel(id: PresetId) {
  const keys = panelKeys(id);
  if (keys.length) {
    setDashboardPanel(keys, false, null, id);
    if (state.connection === "connected") {
      void api.setLive(readKeys(), state.polling, undefined, state.connectionId).catch((e) => toast(errorText(e), "error"));
    }
  }
  location.hash = "#/dashboard";
}

const targetName = (target: VerifyTarget) => t("test" in target ? `guided.tabs.${target.test}` : `dashboard.preset.${target.panel}.name`);

export function openVerify(target: VerifyTarget) {
  if ("test" in target) openGuidedTest(target.test, target.from);
  else openPanel(target.panel);
}

/** The "Conferir" button of a finding; none when its panel is empty or already on screen. */
export function verifyButton(f: Finding): HTMLButtonElement | null {
  const target = verifyTarget(f.id);
  if (!target) return null;
  if ("panel" in target && (!panelKeys(target.panel).length || state.dashboardPreset === target.panel && !state.problemPanel)) return null;
  const where = targetName(target);
  return button(t("findings.verify"), () => openVerify(target), "ghost", {
    class: "btn btn-ghost btn-sm", "data-focus-id": `verify:${f.id}`, title: t("findings.verifyWhere", { where }), "aria-label": `${t("findings.verify")}: ${where}`,
  });
}
