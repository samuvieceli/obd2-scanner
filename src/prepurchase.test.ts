import { describe, expect, it } from "vitest";
import type { DtcInfo, DtcReport, Readiness, TestResult } from "./api";
import {
  IdleCollector,
  compareChecks,
  deleteCheck,
  evaluate,
  loadChecks,
  mergeFindings,
  mergeDtcReports,
  missingKeyItems,
  normalizeVin,
  overall,
  saveCheck,
  summaryKey,
  type CheckData,
  type SavedCheck,
} from "./prepurchase";

const VIN = "9BWAB45UXRT000123";
const dtc = (code: string): DtcInfo => ({ code, description: "", system: "", generic: true, known: true, brand: null, translated: true });
const report = (stored: string[] = [], pending: string[] = [], permanent: string[] = []): DtcReport => ({
  stored: stored.map(dtc),
  pending: pending.map(dtc),
  permanent: permanent.map(dtc),
});
const ready = (incomplete: string[] = [], mil = false): Readiness => ({
  mil_on: mil,
  dtc_count: 0,
  compression_ignition: false,
  monitors: ["misfire", "fuel_system", "components", "catalyst", "evap_system", "o2_sensor", "o2_heater"].map((key) => ({
    key,
    state: incomplete.includes(key) ? "incomplete" : "complete",
  })).concat([{ key: "egr_vvt", state: "not_supported" }]) as Readiness["monitors"],
});

/** A healthy car where every read worked. */
function healthy(): CheckData {
  return {
    docVin: VIN,
    dashKm: 48_200,
    ecuVin: VIN,
    units: [
      { address: "7E8", role: "engine", vin: VIN },
      { address: "7E9", role: "transmission", vin: VIN },
    ],
    dtcs: report(),
    dtcsAfter: report(),
    readiness: ready(),
    counters: { distance_mil: 0, time_with_mil: 0, warmups_since_clear: 120, distance_since_clear: 9000, time_since_clear: 6000, odometer: 48_213 },
    restV: 12.6,
    startCoolant: 24,
    crank: { volts: 10.4, samples: 6 },
    idleV: 14.1,
    idle: { seconds: 180, trimB1: 3, trimSamples: 100, maxCoolant: 90, findings: [] },
    mode06: [],
    drive: { seconds: 900, findings: [] },
  };
}

const light = (d: CheckData, id: string) => evaluate(d).find((i) => i.id === id)!;

describe("pre-purchase check", () => {
  it("a healthy car is green (apart from what the car does not report)", () => {
    const items = evaluate(healthy());
    const notGreen = items.filter((i) => i.light !== "ok" && i.light !== "unknown");
    expect(notGreen).toEqual([]);
    expect(overall(items)).toBe("ok");
    // Mode 06 empty: those items are "not checked", not green.
    expect(light(healthy(), "misfire").light).toBe("unknown");
  });

  it("normalizes VINs typed with spaces, dashes or lower case", () => {
    expect(normalizeVin(" 9bw ab45u-xrt000123 ")).toBe(VIN);
    expect(normalizeVin("9BWAB45UXRT00012")).toBeNull();
    // I, O and Q are never used in a VIN.
    expect(normalizeVin("9BWAB45UXRT00012O")).toBeNull();
  });

  it("VIN: match, mismatch and what could not be compared", () => {
    expect(light(healthy(), "vin_match").light).toBe("ok");
    expect(light({ ...healthy(), docVin: "9BWAB45UXRT000999" }, "vin_match").light).toBe("bad");
    expect(light({ ...healthy(), docVin: undefined }, "vin_match").text).toBe("noDoc");
    expect(light({ ...healthy(), ecuVin: null }, "vin_match").text).toBe("noEcu");
  });

  it("an empty ECU VIN does not flag every unit as foreign", () => {
    const d = { ...healthy(), ecuVin: "" };
    d.units = [{ address: "7E8", role: "engine", vin: VIN }, { address: "7E9", role: "abs", vin: VIN }];
    expect(light(d, "unit_vins").light).not.toBe("warn");
  });

  it("a control unit with another car's VIN is a warning", () => {
    const d = healthy();
    d.units = [...d.units!, { address: "7EA", role: "other", vin: "9BWZZZ377VT004251" }];
    const i = light(d, "unit_vins");
    expect(i.light).toBe("warn");
    expect(i.codes).toEqual(["7EA: 9BWZZZ377VT004251"]);
    expect(light({ ...healthy(), units: [{ address: "7E8", role: "engine", vin: VIN }] }, "unit_vins").light).toBe("unknown");
    expect(light({ ...healthy(), units: undefined }, "unit_vins").text).toBe("notScanned");
  });

  it("odometer: compared with the dashboard only when the car reports it", () => {
    expect(light(healthy(), "odometer").light).toBe("ok");
    expect(light({ ...healthy(), dashKm: 28_000 }, "odometer").light).toBe("bad");
    const noOdo = healthy();
    delete noOdo.counters!.odometer;
    expect(light(noOdo, "odometer").text).toBe("notSupported");
    expect(light({ ...healthy(), dashKm: undefined }, "odometer").text).toBe("noDash");
  });

  it("codes cleared recently: any counter below its limit", () => {
    const d = healthy();
    expect(light(d, "recent_clear").light).toBe("ok");
    d.counters!.distance_since_clear = 40;
    expect(light(d, "recent_clear").light).toBe("warn");
    const w = healthy();
    w.counters!.warmups_since_clear = 3;
    expect(light(w, "recent_clear").light).toBe("warn");
    expect(light({ ...healthy(), counters: {} }, "recent_clear").light).toBe("unknown");
  });

  it("readiness: one unfinished self-test is common, two are a warning", () => {
    expect(light({ ...healthy(), readiness: ready(["evap_system"]) }, "readiness")).toMatchObject({ light: "ok", text: "one" });
    const two = light({ ...healthy(), readiness: ready(["evap_system", "catalyst"]) }, "readiness");
    expect(two.light).toBe("warn");
    expect(two.codes).toEqual(["catalyst", "evap_system"]);
  });

  it("distance with the check engine light on", () => {
    const d = healthy();
    d.counters!.distance_mil = 128;
    expect(light(d, "mil_distance")).toMatchObject({ light: "warn", values: { km: 128, hours: 0 } });
    delete d.counters!.time_with_mil;
    expect(light(d, "mil_distance")).toMatchObject({ light: "warn", text: "warnKm" });
  });

  it("a permanent code without the stored code means it was erased, not repaired", () => {
    expect(light({ ...healthy(), dtcs: report([], [], ["P0420"]) }, "permanent")).toMatchObject({ light: "bad", text: "erased", codes: ["P0420"] });
    expect(light({ ...healthy(), dtcs: report(["P0420"], [], ["P0420"]) }, "permanent").light).toBe("warn");
  });

  it("stored, pending and new codes", () => {
    const d = { ...healthy(), dtcs: report(["P0301"], ["P0171"]), dtcsAfter: report(["P0301", "P0300"], ["P0171"]) };
    expect(light(d, "stored")).toMatchObject({ light: "bad", codes: ["P0301", "P0300"] });
    expect(light(d, "pending").light).toBe("warn");
    expect(light(d, "new_codes")).toMatchObject({ light: "bad", codes: ["P0300"] });
    expect(light({ ...healthy(), dtcsAfter: report([], ["P0300"]) }, "new_codes").light).toBe("warn");
    expect(light({ ...healthy(), dtcsAfter: undefined }, "new_codes").light).toBe("unknown");
    expect(light({ ...healthy(), readiness: ready([], true) }, "stored").text).toBe("milOnly");
  });

  it("battery, cranking and charging follow the battery test", () => {
    // Read with the ignition on: limits 0.2 V lower than a battery at true rest.
    expect(light({ ...healthy(), restV: 11.7 }, "battery_rest").light).toBe("bad");
    expect(light({ ...healthy(), restV: 12.0 }, "battery_rest").light).toBe("warn");
    expect(light({ ...healthy(), restV: 12.25 }, "battery_rest").light).toBe("ok");
    expect(light({ ...healthy(), restV: 12.6, engineWasRunning: true }, "battery_rest").light).toBe("unknown");
    expect(light({ ...healthy(), crank: { volts: 9.2, samples: 5 } }, "crank").light).toBe("bad");
    expect(light({ ...healthy(), crank: null }, "crank").text).toBe("missed");
    expect(light({ ...healthy(), idleV: 12.4 }, "charging")).toMatchObject({ light: "bad", text: "not_charging" });
    // Smart charging: green with its own note, so a modern car is not yellow overall.
    expect(light({ ...healthy(), idleV: 13.0 }, "charging")).toMatchObject({ light: "ok", text: "smart" });
  });

  it("cold start: an engine warmed before the visit is a warning", () => {
    expect(light(healthy(), "cold_start")).toMatchObject({ light: "ok", values: { temp: 24 } });
    expect(light({ ...healthy(), startCoolant: 50 }, "cold_start").light).toBe("ok");
    expect(light({ ...healthy(), startCoolant: 78.4 }, "cold_start")).toMatchObject({ light: "warn", text: "warn", values: { temp: 78 } });
    expect(light({ ...healthy(), startCoolant: undefined }, "cold_start")).toMatchObject({ light: "unknown", text: "notRead" });
  });

  it("fuel trims at idle: the bank furthest from zero decides", () => {
    const idle = (trimB1: number, trimB2?: number, trimSamples = 100) => ({ ...healthy(), idle: { seconds: 180, trimB1, trimB2, trimSamples, findings: [] } });
    expect(light(idle(14), "trims")).toMatchObject({ light: "warn", text: "lean" });
    expect(light(idle(2, -25), "trims")).toMatchObject({ light: "bad", text: "rich" });
    expect(light(idle(30, undefined, 5), "trims").text).toBe("notWarm");
  });

  it("Mode 06: misfire, catalyst and O2 hints", () => {
    const r = (mid: number, tid: number, value: number, min: number, max: number, group: string, index: number, uas_id = 0x24): TestResult => ({
      mid, tid, uas_id, value, min, max, unit: "", scaled: true, passed: value >= min && value <= max, group, index, test: null,
    });
    const mode06 = [
      r(0xa2, 0x0b, 40, 0, 65535, "misfire_cyl", 1),
      r(0xa2, 0x0c, 41, 0, 65535, "misfire_cyl", 1),
      r(0xa3, 0x0b, 0, 0, 65535, "misfire_cyl", 2),
      r(0xa3, 0x0c, 0, 0, 65535, "misfire_cyl", 2),
      r(0x21, 0x80, 0.82, 0, 0.75, "catalyst", 1),
    ];
    const d = { ...healthy(), mode06 };
    expect(light(d, "misfire")).toMatchObject({ light: "warn", text: "misfire_cylinder", values: { cyl: 1 } });
    expect(light(d, "catalyst")).toMatchObject({ light: "warn", text: "catalyst_test_failed" });
    expect(light(d, "o2").light).toBe("unknown");

    // Failed uas_id 0x01 misfire test
    const failed01 = { ...healthy(), mode06: [r(0xa2, 0x0c, 3, 0, 2, "misfire_cyl", 1, 0x01)] };
    expect(light(failed01, "misfire")).toMatchObject({ light: "warn", text: "misfire_cylinder", values: { cyl: 1 } });

    // Failed vs passing high-threshold misfire_general test
    const genFail = { ...healthy(), mode06: [r(0xa1, 0x0c, 12, 0, 10, "misfire_general", 0, 0x01)] };
    expect(light(genFail, "misfire")).toMatchObject({ light: "warn", text: "misfire_general" });
    const genPass = { ...healthy(), mode06: [r(0xa1, 0x0c, 30, 0, 65535, "misfire_general", 0, 0x24)] };
    expect(light(genPass, "misfire").light).toBe("ok");
  });

  it("idle alerts with a cold engine are not checked, not green", () => {
    const cold = { ...healthy(), idle: { seconds: 180, trimSamples: 0, maxCoolant: 45, findings: [{ id: "engine_warming_up", severity: "info" as const, values: { value: 45 } }] } };
    expect(light(cold, "idle_findings")).toMatchObject({ light: "unknown", text: "notWarm" });
    // A real alert still shows, warm or not.
    cold.idle.findings.push({ id: "coolant_hot", severity: "critical" as never, values: { value: 116 } });
    expect(light(cold, "idle_findings").light).toBe("bad");
    expect(light(healthy(), "idle_findings").light).toBe("ok");
  });

  it("findings during idle and the test drive", () => {
    const d = healthy();
    d.drive = { seconds: 600, findings: [{ id: "coolant_hot", severity: "critical", values: { value: 116 } }, { id: "x", severity: "info", values: {} }] };
    const i = light(d, "drive_findings");
    expect(i.light).toBe("bad");
    expect(i.findings?.map((f) => f.id)).toEqual(["coolant_hot", "x"]);
    expect(light({ ...healthy(), drive: undefined }, "drive_findings").text).toBe("skipped");
    expect(overall(evaluate(d))).toBe("bad");
  });

  it("overall is the worst item and key items not checked are listed", () => {
    expect(overall([])).toBe("unknown");
    const items = evaluate({});
    expect(overall(items)).toBe("unknown");
    expect(missingKeyItems(items)).toEqual(["vin_match", "recent_clear", "readiness", "permanent", "stored", "pending", "idle_findings"]);
  });

  it("merging findings keeps the strongest of each", () => {
    const merged = mergeFindings(
      [{ id: "a", severity: "warning", values: { v: 1 } }],
      [
        { id: "a", severity: "info", values: { v: 2 } },
        { id: "b", severity: "info", values: {} },
        { id: "a", severity: "critical", values: { v: 3 } },
      ],
    );
    expect(merged).toEqual([
      { id: "a", severity: "critical", values: { v: 3 } },
      { id: "b", severity: "info", values: {} },
    ]);
  });
});

it("Mode 06 not read is not the same as a car that does not report it", () => {
  const texts = (mode06: CheckData["mode06"]) =>
    evaluate({ ...healthy(), mode06 }).filter((i) => ["misfire", "catalyst", "o2"].includes(i.id)).map((i) => i.text);
  expect(texts(undefined)).toEqual(["notRead", "notRead", "notRead"]);
  expect(texts([])).toEqual(["notSupported", "notSupported", "notSupported"]);
});

describe("idle collector", () => {
  it("ignores invalid coolant samples and never reports a negative duration", () => {
    const collector = new IdleCollector();
    for (const [i, coolant] of [NaN, 87, Infinity, 85].entries()) {
      collector.push(10 + i, { rpm: 800, coolant });
    }
    expect(collector.result(13)).toMatchObject({ seconds: 3, maxCoolant: 87 });
    expect(collector.elapsed(9)).toBe(0);
    expect(collector.elapsed(NaN)).toBe(0);
  });

  it("averages the trims only in closed loop with the engine running", () => {
    const c = new IdleCollector();
    c.push(0, { rpm: 0, stft1: 50, ltft1: 50 });
    expect(c.running).toBe(false);
    c.push(1, { rpm: 800, coolant: 40, stft1: 20, ltft1: 20, closedLoop: 0 });
    for (let t = 2; t < 12; t++) c.push(t, { rpm: 800, coolant: 88, stft1: 4, ltft1: 6, closedLoop: 1 });
    const r = c.result(11);
    expect(r.seconds).toBe(10);
    expect(r.trimB1).toBe(10);
    expect(r.trimB2).toBeUndefined();
    expect(r.trimSamples).toBe(10);
    expect(r.maxCoolant).toBe(88);
  });

  it("without closed-loop information it waits for a warm engine", () => {
    const c = new IdleCollector();
    c.push(0, { rpm: 800, coolant: 50, stft1: 10, ltft1: 10 });
    c.push(1, { rpm: 800, coolant: 85, stft1: 1, ltft1: 1 });
    expect(c.result(1).trimB1).toBe(2);
  });

  it("one reading out of condition at the end keeps the minutes measured before it", () => {
    const c = new IdleCollector();
    for (let t = 0; t <= 60; t++) c.push(t, { rpm: 800, speed: 0, coolant: 90, stft1: 1, ltft1: 2, closedLoop: 1 });
    c.push(61, { rpm: 1500, speed: 0, coolant: 90, stft1: 20, ltft1: 2, closedLoop: 0 });
    expect(c.result(61)).toMatchObject({ trimB1: 3, bankSeconds: [60, 0], bankSamples: [61, 0] });
    // A short stretch after it does not replace the long one.
    c.push(62, { rpm: 800, speed: 0, coolant: 90, stft1: 9, ltft1: 9, closedLoop: 1 });
    expect(c.result(62)).toMatchObject({ trimB1: 3, bankSeconds: [60, 0] });
    // A longer one does.
    for (let t = 63; t <= 140; t++) c.push(t, { rpm: 800, speed: 0, coolant: 90, stft1: 9, ltft1: 9, closedLoop: 1 });
    expect(c.result(140)).toMatchObject({ trimB1: 18, bankSeconds: [78, 0] });
  });

  it("leaves out the mixture while the car moves", () => {
    const c = new IdleCollector();
    c.push(0, { rpm: 2400, speed: 60, coolant: 90, stft1: 15, ltft1: 15, closedLoop: 1 });
    c.push(1, { rpm: 820, speed: 0, coolant: 90, stft1: 1, ltft1: 2, closedLoop: 1 });
    expect(c.result(1).trimB1).toBe(3);
    expect(c.result(1).trimSamples).toBe(1);
  });
});

describe("saved checks", () => {
  const memory = () => {
    const data = new Map<string, string>();
    return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v) };
  };
  const check = (id: string, light: SavedCheck["light"], items = evaluate(healthy())): SavedCheck => ({ id, at: 1, name: id, light, items });

  it("saves, replaces, deletes and compares", () => {
    const store = memory();
    saveCheck(check("a", "ok"), store);
    saveCheck(check("b", "bad", evaluate({ ...healthy(), dtcs: report(["P0301"]) })), store);
    saveCheck(check("a", "warn"), store);
    expect(loadChecks(store).map((c) => [c.id, c.light])).toEqual([
      ["b", "bad"],
      ["a", "warn"],
    ]);
    const rows = compareChecks(loadChecks(store));
    expect(rows.find((r) => r.id === "stored")?.lights).toEqual(["bad", "ok"]);
    deleteCheck("b", store);
    expect(loadChecks(store).map((c) => c.id)).toEqual(["a"]);
  });

  it("broken storage gives an empty list", () => {
    expect(loadChecks({ getItem: () => "{oops" })).toEqual([]);
  });

  it("review: does not call a car green on little data, and keeps the evidence", () => {
    const byId = (d: CheckData) => Object.fromEntries(evaluate(d).map((i) => [i.id, i]));
    // Old car: only codes and readiness read. Nothing wrong, but "partial".
    const old = evaluate({ dtcs: { ...report(), permanentSupported: false }, readiness: ready() });
    expect(overall(old)).toBe("ok");
    expect(summaryKey(old)).toBe("partial");
    expect(summaryKey(evaluate(healthy()))).toBe("ok");
    // Mode 0A not supported: permanent codes "not checked", never green.
    expect(byId({ dtcs: { ...report(), permanentSupported: false } }).permanent.light).toBe("unknown");
    // Cleared yesterday with monitors not done: red "prepared".
    const prepared = byId({ readiness: ready(["catalyst", "evap_system", "o2_sensor", "o2_heater"]), counters: { distance_since_clear: 12, warmups_since_clear: 2, time_since_clear: 25 } });
    expect(prepared.recent_clear).toMatchObject({ light: "bad", text: "prepared" });
    // First read failed, the later one found a code: it is shown.
    expect(byId({ dtcsAfter: report(["P0301"]) }).stored.light).toBe("bad");
    // The unit counts codes it could not list.
    expect(byId({ dtcs: report(), readiness: { ...ready(), dtc_count: 2 } }).stored).toMatchObject({ light: "warn", text: "countOnly" });
    // The list could not be read at all, but the light or the count still warn.
    expect(byId({ readiness: { ...ready(), dtc_count: 1 } }).stored).toMatchObject({ light: "warn", text: "countOnly" });
    expect(byId({ readiness: ready([], true) }).stored).toMatchObject({ light: "warn", text: "milOnly" });
    expect(byId({ readiness: ready() }).stored.light).toBe("unknown");
    // A start sampled twice proves little.
    expect(byId({ crank: { volts: 10.9, samples: 2 } }).crank).toMatchObject({ light: "unknown", text: "fewSamples" });
    // Odometer 0 = not reported; all-zero VIN = no VIN; case does not make a unit "swapped".
    expect(byId({ counters: { odometer: 0 }, dashKm: 80_000 }).odometer.light).toBe("unknown");
    expect(normalizeVin("00000000000000000")).toBeNull();
    expect(byId({ ecuVin: VIN, units: [{ address: "7E8", role: "engine", vin: VIN.toLowerCase() }, { address: "7E9", role: "gearbox", vin: `${VIN} ` }] }).unit_vins.light).toBe("ok");
    // Mode 06 results that could not be scaled say nothing.
    const unscaled = [{ group: "catalyst", index: 1, mid: 0x21, tid: 0x80, uas_id: 0xfe, value: 1, min: 0, max: 0, unit: "", scaled: false, passed: false, test: null }] as unknown as TestResult[];
    expect(byId({ mode06: unscaled }).catalyst.light).toBe("unknown");
    // Codes cleared before the visit: the ECU zeroed its tests, "0 within 0..0" is not a pass.
    const blank = [{ group: "catalyst", index: 1, mid: 0x21, tid: 0x80, uas_id: 0x01, value: 0, min: 0, max: 0, unit: "", scaled: true, passed: true, completed: false, test: null }] as unknown as TestResult[];
    expect(byId({ mode06: blank }).catalyst).toMatchObject({ light: "unknown", text: "notCompleted" });
  });

  it("keeps a partly completed Mode 06 check open and preserves real failures", () => {
    const pending: TestResult = {
      group: "catalyst", index: 1, mid: 0x21, tid: 0x80, uas_id: 1,
      value: 0, min: 0, max: 0, unit: "", scaled: true, passed: true, completed: false, test: null,
    };
    const passed = { ...pending, index: 2, mid: 0x22, value: 5, max: 10, completed: true };
    expect(light({ ...healthy(), mode06: [pending, passed] }, "catalyst")).toMatchObject({
      light: "unknown", text: "partiallyCompleted", values: { n: 1 },
    });
    const failed = { ...passed, value: 11, passed: false };
    expect(light({ ...healthy(), mode06: [pending, failed] }, "catalyst")).toMatchObject({
      light: "warn", text: "catalyst_test_failed",
    });
  });
});

describe("evidence per service, unit and bank", () => {
  const read = (d: CheckData,id: string) => evaluate(d).find(i=>i.id===id)!;
  it("distinguishes promotion from a previously unseen code",()=>{
    const d={dtcs:report([],["P0301"]),dtcsAfter:report(["P0301"])};
    expect(read(d,"stored")).toMatchObject({light:"bad",text:"promoted",codes:["P0301"]});
    expect(read(d,"new_codes").text).toBe("promoted");
    const older={dtcs:report(["P0420"],["P0301"]),dtcsAfter:report(["P0420","P0301"])};
    expect(read(older,"stored")).toMatchObject({light:"bad",text:"bad",values:{n:2},codes:["P0420","P0301"]});
    expect(read(older,"new_codes")).toMatchObject({text:"promoted",codes:["P0301"]});
    expect(read({...d,dtcs:{...d.dtcs,storedAvailable:false}},"new_codes").light).toBe("unknown");
    expect(read({dtcs:{...report([],[],["P0420"]),storedAvailable:false}},"permanent").text).toBe("unverified");
  });
  it("never compares placeholder VINs or certifies unsupported monitors",()=>{
    const unit={address:"7E8",role:"engine",vin:"0".repeat(17)};
    expect(read({units:[unit,{...unit,address:"7E9"}]},"unit_vins").light).toBe("unknown");
    expect(read({units:[unit,{...unit,address:"7E9",vin:VIN}]},"unit_vins").light).toBe("unknown");
    expect(read({readiness:{...ready(),monitors:[]}},"readiness").light).toBe("unknown");
  });
  it("ranks failed catalyst monitors ahead of marginal results in every order",()=>{
    for(const bank of [2,3,4]){
      const test=(index:number,value:number)=>({mid:32+index,tid:128,unit:"",group:"catalyst",index,value,min:0,max:100,passed:value<=100,completed:true,scaled:true} as TestResult);
      const list=[test(1,95),test(bank,110)];
      for(const mode06 of [list,[...list].reverse()]){
        expect(read({mode06},"catalyst")).toMatchObject({light:"warn",text:"catalyst_test_failed",values:{bank}});
      }
    }
  });
  it("shows later confirmed codes when the initial pending read failed", () => {
    const d = { dtcs: { ...report(), pendingAvailable: false }, dtcsAfter: report(["P0301"]) };
    expect(read(d, "stored")).toMatchObject({ light: "bad", codes: ["P0301"] });
    expect(read(d, "new_codes").light).toBe("unknown");
  });
  it("preserves incomplete services and positive codes across both reads", () => {
    const partial: DtcReport = { ...report(["P0300"]), storedAvailable: false, quality: ["partial", "complete", "complete"] };
    for (const merged of [mergeDtcReports(report(), partial), mergeDtcReports(partial, report())]) {
      expect(merged.storedAvailable).toBe(false);
      expect(merged.quality?.[0]).toBe("partial");
      expect(merged.stored.map(d => d.code)).toEqual(["P0300"]);
    }
  });
  it("rejects bursts and discontinuous trim samples", () => {
    for (const step of [0.1, 4]) {
      const c = new IdleCollector();
      for (let i = 0; i < 20; i++) c.push(step * i, { rpm: 800, closedLoop: 1, stft1: 20, ltft1: 5 });
      expect(read({ idle: c.result(step * 20) }, "trims").light).toBe("unknown");
    }
  });
  it("requires each trim bank to qualify independently",()=>{
    for(const n of [0,1,19,20]){
      const c=new IdleCollector();
      for(let t=0;t<20;t++)c.push(t,{rpm:800,closedLoop:1,stft1:0,ltft1:0,stft2:t<n?20:undefined,ltft2:5});
      const result=read({idle:c.result(20)},"trims");
      expect(result.light).toBe(n===20?"bad":n===0?"ok":"unknown");
    }
  });
  it("does not replace the collection after a failed read",()=>{
    let writes=0;
    const store={getItem:()=>{throw Error("read")},setItem:()=>{writes++}};
    expect(saveCheck({id:"C",at:1,name:"",light:"ok",items:[]},store)).toBe(false);
    expect(deleteCheck("A",store)).toBe(false);
    expect(writes).toBe(0);
  });
});
