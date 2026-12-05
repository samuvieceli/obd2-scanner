// What trouble codes say together.
//
// Pure logic, no DOM. A single code already has its description; some
// combinations say more than each code alone, and are well known to
// mechanics. Like the live interpretation, each pattern is an indication with
// its possible causes, most likely first (texts `findings.<id>`,
// `causes.<id>`, `clues.<id>`), never a verdict:
//
// - Lean (or rich) on both banks: something both sides share.
// - Lean mixture with misfires: the mixture can cause the misfires.
// - Misfires on several cylinders or random (P0300): something shared; one
//   cylinder only: that cylinder's parts.
// - Catalyst code with misfire, mixture or O2 sensor codes: those can cause
//   or imitate a bad catalyst, so they come first.
// - Several sensors with "circuit low/high" at once: they share the 5 V
//   supply and the ground; sensors rarely fail together.
// - Several network (U) codes, or a system voltage code with others: power
//   or wiring, rather than every module being faulty.
// - Both camshafts out of step with the crankshaft: chain or belt.
// - "Engine does not warm up" (P0128) with a coolant sensor code: the sensor
//   may be the cause, not the thermostat.
// - Heaters of several O2 sensors at once: their shared fuse or relay.
import type { DtcReport, Finding, Severity } from "./api";

const MISFIRE = /^P03(0[1-9]|1[0-2])$/;
const LEAN = ["P0171", "P0174"];
const RICH = ["P0172", "P0175"];
const CATALYST = ["P0420", "P0421", "P0430", "P0431"];
/** Upstream/downstream O2 sensor circuits and response (not heaters). */
const O2 = /^(?:P01(3[0-4]|3[6-9]|40|5[0-4]|5[6-9]|60)|P209[6-9]|P219[5-8])$/;
/** Sensors fed by the computer's 5 V supply: circuit low / high codes. */
const REFERENCED: Record<string, string[]> = {
  maf: ["P0102", "P0103"],
  map: ["P0107", "P0108"],
  iat: ["P0112", "P0113"],
  ect: ["P0117", "P0118"],
  tps: ["P0122", "P0123", "P0222", "P0223"],
  rail: ["P0192", "P0193"],
  evap: ["P0452", "P0453"],
  pedal: ["P2122", "P2123", "P2127", "P2128"],
};
/** The 5 V supply ("sensor reference voltage") codes themselves. */
const REFERENCE = ["P0641", "P0642", "P0643", "P0651", "P0652", "P0653"];
const VOLTAGE = ["P0562", "P0563"];
const CAM_CRANK = ["P0016", "P0017", "P0018", "P0019"];
const TIMING_RELATED = [...CAM_CRANK, "P0335", "P0340", "P0341", "P0345"];
const COOLANT_SENSOR = ["P0115", "P0116", "P0117", "P0118", "P0119", "P0125"];
const MAF_CODES = ["P0100", "P0101", "P0102", "P0103"];
/** O2 sensor heater codes, per sensor (bank 1 sensor 1, ...). */
const O2_HEATERS: Record<string, string[]> = {
  b1s1: ["P0030", "P0031", "P0032", "P0135"],
  b1s2: ["P0036", "P0037", "P0038", "P0141"],
  b2s1: ["P0050", "P0051", "P0052", "P0155"],
  b2s2: ["P0056", "P0057", "P0058", "P0161"],
};

function pattern(id: string, severity: Severity, codes: string[], causes: string[], extra: Partial<Finding> = {}): Finding {
  return { id: `dtc_${id}`, severity, values: {}, codes: [...new Set(codes)].sort(), causes, ...extra };
}

/** Moves `first` to the top of `causes` and adds a clue. */
function clue(f: Finding, id: string, first: string[]): Finding {
  const rest = (f.causes ?? []).filter((c) => !first.includes(c));
  return { ...f, causes: [...first, ...rest], clues: [...(f.clues ?? []), id] };
}

/** Patterns in the codes of a report (stored, pending and permanent). */
export function dtcPatterns(r: DtcReport | null | undefined): Finding[] {
  if (!r) return [];
  const all = [...new Set([...r.stored, ...r.pending, ...r.permanent].map((d) => d.code.toUpperCase()))];
  const has = (codes: string[]) => codes.filter((c) => all.includes(c));
  const out: Finding[] = [];

  const lean = has(LEAN);
  const rich = has(RICH);
  const misfires = all.filter((c) => MISFIRE.test(c));
  const random = has(["P0300"]);
  const anyMisfire = [...random, ...misfires];
  const timing = has(TIMING_RELATED);
  const mafCodes = has(MAF_CODES);

  // Mixture on both banks.
  if (lean.length === 2) {
    let f = pattern("lean_both", "warning", lean, ["vacuum_leak", "air_meter", "fuel_pressure_low", "flex_fuel"]);
    if (mafCodes.length) f = clue({ ...f, codes: [...f.codes!, ...mafCodes].sort() }, "maf_code", ["maf_dirty"]);
    out.push(f);
  }
  if (rich.length === 2) {
    out.push(pattern("rich_both", "warning", rich, ["fuel_pressure_high", "injector_leaking", "evap_purge", "oil_dilution", "air_sensor_high"]));
  }

  // Misfires.
  if (lean.length && anyMisfire.length) {
    const causes =
      misfires.length === 1 && !random.length
        ? ["vacuum_leak", "fuel_pressure_low", "injector_cyl", "injectors_clogged", "fuel_quality", "spark_plug", "ignition_coil"]
        : ["vacuum_leak", "fuel_pressure_low", "injectors_clogged", "fuel_quality"];
    out.push(pattern("lean_misfire", "warning", [...lean, ...anyMisfire], causes));
  } else if (random.length || misfires.length >= 2) {
    let f = pattern("misfire_multiple", "warning", anyMisfire, ["fuel_quality", "vacuum_leak", "coil_pack", "timing_off", "compression_low"]);
    if (timing.length) f = clue({ ...f, codes: [...f.codes!, ...timing].sort() }, "timing_codes", ["timing_off"]);
    out.push(f);
  } else if (misfires.length === 1) {
    const cyl = Number(misfires[0].slice(3));
    out.push(pattern("misfire_single", "warning", misfires, ["spark_plug", "ignition_coil", "injector_cyl", "compression_cyl"], { values: { cyl } }));
  }

  // Catalyst code with something that causes or imitates it.
  const cat = has(CATALYST);
  const o2 = all.filter((c) => O2.test(c));
  if (cat.length && (anyMisfire.length || lean.length || rich.length || o2.length)) {
    const causes = [
      ...(anyMisfire.length ? ["misfire"] : []),
      ...(rich.length ? ["rich_mixture"] : []),
      ...(lean.length ? ["lean_mixture"] : []),
      ...(o2.length ? ["o2_worn"] : []),
      "catalyst_worn",
    ];
    const f = pattern("catalyst_first", "info", [...cat, ...anyMisfire, ...lean, ...rich, ...o2], causes);
    out.push(anyMisfire.length ? { ...f, clues: ["misfire_damage"] } : f);
  }

  // Several 5 V sensors at once, or the supply code itself.
  const sensors = Object.entries(REFERENCED).filter(([, codes]) => has(codes).length);
  const reference = has(REFERENCE);
  // The air temperature sensor is often built into the MAF (one part, one plug,
  // and the MAF is usually fed 12 V): that pair alone is not several sensors.
  const parts = new Set(sensors.map(([k]) => (k === "maf" ? "iat" : k)));
  if (parts.size >= 2 || (reference.length && sensors.length)) {
    out.push(
      pattern("sensor_reference", "warning", [...reference, ...sensors.flatMap(([, c]) => has(c))], ["shared_reference", "ground_fault", "harness_damage", "ecu_fault"]),
    );
  }

  // Power and network.
  const voltage = has(VOLTAGE);
  const network = all.filter((c) => /^U0/.test(c));
  if (network.length >= 2) {
    let f = pattern("network", "info", network, ["low_voltage", "recent_battery_work", "can_wiring", "module_power"]);
    if (voltage.length) f = clue({ ...f, codes: [...f.codes!, ...voltage].sort() }, "voltage_code", ["low_voltage"]);
    out.push(f);
  } else if (voltage.length && all.length - voltage.length >= 2) {
    const causes = voltage.includes("P0563") ? ["regulator", "cables_ground", "battery_worn"] : ["alternator", "battery_worn", "cables_ground", "belt"];
    out.push(pattern("voltage", "info", voltage, causes));
  }

  // Both camshafts (or both banks) out of step: something they share.
  const cams = has(CAM_CRANK);
  if (cams.length >= 2) {
    out.push(pattern("timing", "warning", cams, ["timing_chain", "engine_oil", "vvt_solenoid", "cam_crank_sensor"]));
  }

  // "Does not warm up" with a coolant sensor code.
  const coolant = has(COOLANT_SENSOR);
  if (all.includes("P0128") && coolant.length) {
    out.push(pattern("coolant_sensor", "info", ["P0128", ...coolant], ["sensor_faulty", "sensor_wiring", "cool_thermostat_open"]));
  }

  // Heaters of different O2 sensors at once.
  const heaters = Object.values(O2_HEATERS).map(has).filter((c) => c.length);
  if (heaters.length >= 2) {
    out.push(pattern("o2_heaters", "info", heaters.flat(), ["heater_fuse", "sensor_wiring", "o2_heater"]));
  }

  return out;
}
