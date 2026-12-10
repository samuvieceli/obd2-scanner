// Ready-made dashboard layouts. Each entry lists parameters in order of
// preference; a group in brackets means "the first one this car supports".
// Fuel consumption itself is shown by the trip computer, which needs fuel
// rate, or air flow (MAF), or manifold pressure + intake temperature.
// "Full" shows everything the car supports; clicking the active preset again
// goes back to it.

export type PresetId = "full" | "daily" | "engine" | "idle" | "misfire" | "purge" | "airflow" | "warmup" | "injection" | "turbo" | "cooling" | "electrical" | "emissions" | "trip";

type Entry = string | readonly string[];

const CONSUMPTION: Entry[] = [["fuel_rate", "maf", "intake_map"], "intake_temp"];
const COOLANT = ["coolant_temp", "coolant_temp_1"];
const FUEL_PRESSURE = ["fuel_rail_pressure_abs", "fuel_rail_pressure", "fuel_rail_pressure_rel", "fuel_pressure"];
const FRONT_O2_B1 = ["lambda_b1s1", "wb_lambda_s1", "o2_b1s1"];
const REAR_O2_B1 = ["lambda_b1s2", "wb_lambda_s2", "o2_b1s2"];
const FUEL_SUPPLY = ["ethanol_percent", "fuel_pressure"];
// Boost and manifold pressure may come from sensors on opposite sides of the throttle.
const TURBO: Entry[] = [["boost_pressure_a", "mfr_onix_boost"], ["intake_map", "intake_map_a"], "intake_map_b", ["boost_pressure_cmd_a", "mfr_onix_intake_pressure_desired"], "baro_pressure",
  "wastegate_cmd_a", "wastegate_a", "wastegate_cmd_b", "wastegate_b"];

const OIL_TEMP = ["oil_temp", "mfr_onix_oil_temp"];
const MISFIRE_COUNTERS = ["mfr_onix_misfire_cyl1", "mfr_onix_misfire_cyl2", "mfr_onix_misfire_cyl3"];

export const PRESETS: Record<PresetId, Entry[]> = {
  full: [],
  daily: ["speed", "rpm", "coolant_temp", "battery_voltage", "fuel_level", ...CONSUMPTION],
  engine: ["rpm", "engine_load", "timing_advance", "throttle", ["accel_pedal_d", "relative_pedal"], COOLANT, "speed"],
  // Focused engine checks. Each one keeps few signals so they refresh more often.
  idle: ["rpm", "engine_load", "stft_b1", "ltft_b1", ["intake_map", "maf"], "timing_advance", "throttle", COOLANT],
  misfire: ["rpm", "engine_load", "timing_advance", ...MISFIRE_COUNTERS, "stft_b1", FRONT_O2_B1, "mfr_onix_injection_time"],
  purge: ["evap_purge", "stft_b1", "ltft_b1", FRONT_O2_B1, "rpm", "engine_load", "fuel_level"],
  airflow: [["maf", "maf_a"], ["intake_map", "intake_map_a"], "baro_pressure", "intake_temp", "throttle", "commanded_throttle", ["accel_pedal_d", "relative_pedal"], "rpm"],
  warmup: [COOLANT, OIL_TEMP, "intake_temp", "ambient_temp", "closed_loop_b1", "mfr_onix_time_since_start", "rpm", "stft_b1"],
  injection: ["stft_b1", "ltft_b1", "stft_b2", "ltft_b2", ...FUEL_SUPPLY, FUEL_PRESSURE, FRONT_O2_B1, ["maf", "intake_map"], "mfr_onix_injection_time", "rpm", "engine_load"],
  turbo: [...TURBO, "boost_pressure_b", "boost_pressure_cmd_b", ["maf", "maf_a"], ["intake_temp", "intake_temp_b1s1"], "throttle", "rpm", "engine_load"],
  cooling: [COOLANT, "coolant_temp_2", OIL_TEMP, "mfr_onix_trans_temp", "ambient_temp", "rpm", "speed"],
  electrical: ["battery_voltage", "module_voltage", "mfr_onix_ignition_voltage", "rpm"],
  emissions: [FRONT_O2_B1, REAR_O2_B1, "o2_b2s1", "o2_b2s2", "catalyst_temp_b1s1", "catalyst_temp_b2s1", "egr_commanded", "egr_error",
    "dpf_pressure_delta_b1", "dpf_pressure_delta_b2", "dpf_temp_in_b1", "dpf_temp_in_b2", "def_level"],
  trip: ["speed", "fuel_level", "engine_load", "coolant_temp", "rpm", ...CONSUMPTION],
};

function supportedKey(entry: Entry, supported: (key: string) => boolean): string | undefined {
  return typeof entry === "string" ? (supported(entry) ? entry : undefined) : entry.find(supported);
}

function supportedKeys(entries: readonly Entry[], supported: (key: string) => boolean): string[] {
  const keys = entries.map((entry) => supportedKey(entry, supported)).filter((key) => key !== undefined);
  return [...new Set(keys)];
}

/** The parameters of a preset this car supports (`all`: every known key, for "full"). */
export function presetKeys(id: PresetId, supported: (key: string) => boolean, all: string[] = []): string[] {
  if (id === "full") return all.filter(supported);
  const out = supportedKeys(PRESETS[id], supported);
  // Intake temperature only helps consumption when it is computed from MAP.
  if ((id === "daily" || id === "trip") && !out.includes("intake_map")) return out.filter((key) => key !== "intake_temp");
  return out;
}

/** The preset whose parameters are exactly `keys`, if any. */
export function matchPreset(keys: string[], supported: (key: string) => boolean, all: string[] = [], preferred: PresetId | null = null): PresetId | undefined {
  const matches = (id: PresetId) => {
    const p = presetKeys(id, supported, all);
    return p.length > 0 && p.length === keys.length && p.every((k) => keys.includes(k));
  };
  return preferred && matches(preferred) ? preferred : (Object.keys(PRESETS) as PresetId[]).find(matches);
}

/** What a click on preset `id` selects: the active one again goes back to "full". */
export function presetAfterClick(id: PresetId, active: PresetId | undefined): PresetId {
  return id === active ? "full" : id;
}

interface ProblemPanel {
  required: readonly Entry[];
  context?: readonly Entry[];
}

// Keep each symptom to a short set of live signals. Offer a panel only when
// the car confirms every required signal or one of its listed alternatives.
export const PROBLEM_PANELS = {
  roughRunning: { required: ["rpm", ["engine_load", "intake_map"]], context: ["timing_advance", FRONT_O2_B1] },
  roughIdle: { required: ["rpm", ["stft_b1", "stft_b2"]], context: ["stft_b2", "ltft_b1", "ltft_b2", ["intake_map", "maf"]] },
  fuelMixture: { required: [["stft_b1", "stft_b2"]], context: ["ltft_b1", "stft_b2", "ltft_b2", FRONT_O2_B1, FUEL_PRESSURE, "rpm"] },
  powerLoss: { required: ["rpm", ["engine_load", "intake_map"]], context: ["throttle", ["boost_pressure_a", ...FUEL_PRESSURE, "maf", "intake_map"]] },
  overheating: { required: [COOLANT], context: ["oil_temp", "speed"] },
  charging: { required: [["battery_voltage", "module_voltage"]], context: ["module_voltage", "rpm"] },
  catalystB1: { required: [FRONT_O2_B1, REAR_O2_B1], context: [COOLANT, "rpm"] },
  catalystB2: { required: ["o2_b2s1", "o2_b2s2"], context: [COOLANT, "rpm"] },
  particulateFilter: { required: [["dpf_pressure_delta_b1", "dpf_pressure_delta_b2"]], context: ["dpf_pressure_delta_b2", "rpm", ["maf", "maf_a"]] },
} satisfies Record<string, ProblemPanel>;

export type ProblemId = keyof typeof PROBLEM_PANELS;
export const PROBLEM_IDS = Object.keys(PROBLEM_PANELS) as ProblemId[];

export function problemPanelKeys(id: ProblemId, supported: (key: string) => boolean): string[] {
  const { required, context }: ProblemPanel = PROBLEM_PANELS[id];
  const keys = supportedKeys(required, supported);
  return keys.length < required.length ? [] : [...new Set([...keys, ...supportedKeys(context ?? [], supported)])];
}

// --- Charts ------------------------------------------------------------------
// Ready-made groups for the Charts screen, by what is being checked. Same
// rules as above; "dashboard" follows the parameters of the live dashboard.

export type ChartPresetId = "dashboard" | "mixture" | "temperatures" | "electrical" | "consumption" | "acceleration" | "turbo";

export const CHART_PRESETS: Record<ChartPresetId, Entry[]> = {
  dashboard: [],
  mixture: ["stft_b1", "ltft_b1", ...FUEL_SUPPLY, ["o2_b1s1", "lambda_b1s1", "wb_lambda_s1"], "o2_b1s2", ["maf", "intake_map"], "mfr_onix_injection_time", "rpm"],
  temperatures: ["coolant_temp", "intake_temp", OIL_TEMP, "mfr_onix_trans_temp", "ambient_temp", "catalyst_temp_b1s1"],
  electrical: ["battery_voltage", "module_voltage", "mfr_onix_ignition_voltage", "rpm"],
  consumption: ["calc_fuel_flow", "calc_economy", "speed", "rpm", "engine_load"],
  acceleration: ["speed", "rpm", "throttle", ["accel_pedal_d", "relative_pedal"], "engine_load", "timing_advance"],
  turbo: [...TURBO, "intake_temp", "timing_advance", "throttle", "rpm"],
};

/** The parameters of chart preset `id` available here (`dashboard`: null = follow it). */
export function chartPresetKeys(id: ChartPresetId, available: (key: string) => boolean): string[] | null {
  if (id === "dashboard") return null;
  return supportedKeys(CHART_PRESETS[id], available);
}

/** The chart preset matching the chosen keys (null = following the dashboard). */
export function matchChartPreset(keys: string[] | null, available: (key: string) => boolean, preferred: ChartPresetId | null = null): ChartPresetId | undefined {
  if (keys === null) return "dashboard";
  const matches = (id: ChartPresetId) => {
    const p = chartPresetKeys(id, available);
    return !!p && p.length > 0 && p.length === keys.length && p.every((k) => keys.includes(k));
  };
  return preferred && matches(preferred) ? preferred : (Object.keys(CHART_PRESETS) as ChartPresetId[]).find(matches);
}
