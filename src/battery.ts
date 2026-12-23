// Guided battery and alternator test.
//
// Pure logic, no DOM: it receives voltage and RPM samples
// and moves through three steps on its own:
//
// 1. rest   – ignition off, engine off: the adapter measures the battery
//             alone through the OBD socket (ATRV). Waits for 3 s of steady
//             voltage and keeps the median (one odd reading does not decide).
//             When the adapter goes dark without the ignition, or the voltage
//             comes from the engine computer, it is read with the ignition on
//             and judged with limits 0.2 V lower (`restWithIgnitionOn`).
// 2. crank  – waits for the start. Cranking is a drop of more than 0.8 V
//             below the rest value; the lowest sample is the cranking voltage.
//             The step ends when the alternator is clearly charging
//             (≥ 13.0 V for 1 s), 10 s after the dip, or when the RPM shows
//             the engine running for 1 s. The RPM is only asked for after
//             5 s without a dip (`needsRpm`), so the dip keeps every sample:
//             a car with smart charging may never reach 13.0 V and a slow
//             adapter may miss the dip, which left the step waiting for "Skip".
// 3. charge – engine running: 5 s at idle, then 5 s at about 2000 rpm with
//             the headlights on (the driver adds the load; we cannot check it).
//
// Coming from an alternator problem with the engine already running, the test
// starts at `charge` and leaves rest and crank for later (`ALTERNATOR_FIRST`).
//
// Limits (plain 12 V lead-acid batteries; they are indications, not a load
// tester's verdict):
// - rest:   ≥ 12.4 V good, 12.0–12.4 low charge, < 12.0 discharged
//           (ignition on: 12.2 and 11.8).
//           Above 12.9 V the battery still holds "surface charge" from the
//           last drive and looks better than it is.
// - crank:  ≥ 10.0 V good, 9.6–10.0 worn, < 9.6 weak (the classic 9.6 V
//           load-test limit).
// - charge: 13.2–14.8 V normal. Many recent cars manage the alternator
//           ("smart charging") and sit at 12.6–13.2 V on purpose when the
//           battery is full, so that range is only "attention". Below 12.6 V
//           the battery is being drained; above 15.2 V the regulator lets
//           through too much voltage.
//
// The adapter's own reading (ATRV) is used: it is taken at pin 16 of the
// socket, which is wired straight to the battery, works on every car and is
// the fastest request. Cheap clones can be off by 0.2–0.3 V.

import { ENGINE_RUNNING_RPM, VOLTS } from "./limits";

export type BatteryStep = "rest" | "crank" | "charge" | "done";
type MeasuredStep = Exclude<BatteryStep, "done">;
export const NORMAL_ORDER: readonly MeasuredStep[] = ["rest", "crank", "charge"];
export const ALTERNATOR_FIRST: readonly MeasuredStep[] = ["charge", "rest", "crank"];
export type Grade = "ok" | "warn" | "bad";

export interface Reading {
  volts: number;
  grade: Grade;
  /** Extra remark key (under `battery.notes`), if any. */
  note?: string;
}

export interface CrankReading extends Reading {
  /** Samples taken during the dip: few samples may miss the lowest point. */
  samples: number;
}

export interface BatteryResult {
  rest?: Reading;
  /** The rest value was read with the ignition on (lower limits). */
  restIgnitionOn?: boolean;
  /** null = the start happened but its dip was not seen (see `crankMissed`). */
  crank?: CrankReading | null;
  /** Why the cranking voltage is missing: `missed`, `adapter_reset` or `skipped`. */
  crankMissed?: string;
  idle?: Reading;
  loaded?: Reading;
}

export interface BatteryStatus {
  step: BatteryStep;
  /** Sub-step of `charge`: waiting for idle or for ~2000 rpm. */
  charge?: "idle" | "loaded";
  /** 0..1 progress of the current measurement. */
  progress: number;
  /** The car is not where the step needs it (key under `battery.hold`). */
  hold?: string;
  interruption?: "sample_gap" | "connection_lost";
}

const REST_S = 3;
/** Maximum time between valid voltage readings during rest and charge. */
const MAX_VOLTAGE_GAP_S = 1.5;
const REST_SPREAD = 0.2;
const CRANK_DROP = 0.8;
const RUNNING_V = 13.0;
const RUNNING_S = 1;
const CRANK_TIMEOUT_S = 10;
/** Seconds in the crank step without a dip before the RPM is read too. */
const CRANK_RPM_AFTER_S = 5;
/** Engine running by its RPM (same limit as the live interpretation). */
const RUNNING_RPM = ENGINE_RUNNING_RPM;
const CHARGE_S = 5;
const IDLE_RPM: [number, number] = [500, 1200];
const LOADED_RPM: [number, number] = [1700, 2600];

/** Engine off. `ignitionOn`: read with the ignition on (units drawing
 * current), judged with limits `VOLTS.restIgnitionDrop` lower. */
export function gradeRest(v: number, ignitionOn = false): Reading {
  // Rounded to 0.01 V: 12.4 - 0.2 must be 12.2, not 12.200000000000001.
  const limit = (x: number) => Math.round((x - (ignitionOn ? VOLTS.restIgnitionDrop : 0)) * 100) / 100;
  if (v > limit(VOLTS.restSurface)) return { volts: v, grade: "ok", note: "surface" };
  if (v >= limit(VOLTS.restGood)) return { volts: v, grade: "ok" };
  if (v >= limit(VOLTS.restLow)) return { volts: v, grade: "warn" };
  return { volts: v, grade: "bad" };
}

export function gradeCrank(v: number, samples: number): CrankReading {
  const grade: Grade = v >= VOLTS.crankGood ? "ok" : v >= VOLTS.crankLow ? "warn" : "bad";
  return { volts: v, grade, samples, note: samples < 3 ? "few_samples" : undefined };
}

/** Engine running. Smart charging (on purpose in many recent cars) is green with a note. */
export function gradeCharge(v: number): Reading {
  if (v > VOLTS.chargeOver) return { volts: v, grade: "bad", note: "overcharge" };
  if (v > VOLTS.chargeHigh) return { volts: v, grade: "warn", note: "high" };
  if (v >= VOLTS.chargeGood) return { volts: v, grade: "ok" };
  if (v >= VOLTS.chargeLow) return { volts: v, grade: "ok", note: "smart" };
  return { volts: v, grade: "bad", note: "not_charging" };
}

export function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

export class BatteryTest {
  step: BatteryStep;
  charge: "idle" | "loaded" = "idle";
  /** Rest measured with the ignition on: the adapter goes dark without it,
   * or the voltage comes from the engine computer. */
  ignitionOn = false;
  result: BatteryResult = {};
  /** Samples of the measurement in progress: [t, volts]. */
  private window: [number, number][] = [];
  private dip: number[] = [];
  private dipEndT: number | undefined;
  private runningSince: number | undefined;
  private rpmRunningSince: number | undefined;
  private crankSince: number | undefined;
  private lastT: number | undefined;
  private resetDuringCrank = false;
  private hold: string | undefined;
  private interruption: BatteryStatus["interruption"];
  private restConfirmed = false;

  constructor(readonly order: readonly MeasuredStep[] = NORMAL_ORDER) {
    this.step = order[0];
  }

  private advance() {
    this.step = this.order[this.order.indexOf(this.step as MeasuredStep) + 1] ?? "done";
    this.window = [];
  }

  /** Feeds one frame, including frames with no fresh voltage reading. */
  push(t: number, volts?: number, rpm?: number) {
    if (!Number.isFinite(t) || this.step === "done") return;
    this.hold = undefined;
    const lastVoltage = this.window.at(-1);
    if (lastVoltage && (t <= lastVoltage[0] || t - lastVoltage[0] > MAX_VOLTAGE_GAP_S)) {
      this.window = [];
      this.interruption = "sample_gap";
    }
    this.lastT = t;
    const validVolts = Number.isFinite(volts) ? volts : undefined;
    const validRpm = rpm !== undefined && Number.isFinite(rpm) && rpm >= 0 ? rpm : undefined;
    if (this.step === "rest") this.pushRest(t, validVolts, validRpm);
    else if (this.step === "charge") this.pushCharge(t, validVolts, validRpm);
    else if (validVolts !== undefined) this.pushCrank(t, validVolts, validRpm);
  }

  /** The adapter restarted (typical during cranking: its supply dips too). */
  adapterReset() {
    if (this.step === "rest" || this.step === "charge") {
      this.window = [];
      this.restConfirmed = false;
      this.interruption = "connection_lost";
      return;
    }
    if (this.step === "crank") this.resetDuringCrank = true;
  }

  needsRestConfirmation(): boolean {
    return this.step === "rest" && !this.ignitionOn && !this.restConfirmed && this.hold === "rest_unconfirmed";
  }

  /** With the ignition off, the ECU may be unable to report RPM. */
  confirmRestEngineOff() {
    if (!this.needsRestConfirmation()) return;
    this.restConfirmed = true;
    this.window = [];
    this.hold = undefined;
  }

  /** Measures the rest with the ignition on (lower limits) from now on. */
  restWithIgnitionOn() {
    // Starting at the alternator, the choice waits for the rest step.
    if (this.result.rest || this.step === "crank" || this.step === "done") return;
    this.ignitionOn = true;
    if (this.step !== "rest") return;
    this.window = [];
    this.interruption = undefined;
  }

  /** Goes to the next step without a measurement for this one. */
  skip() {
    if (this.step === "crank") this.endCrank(true);
    else this.advance();
    this.interruption = undefined;
  }

  /**
   * Check engine state during rest and charge. During cranking, keep all
   * voltage samples and request RPM only if the dip has not appeared.
   */
  needsRpm(): boolean {
    if (this.step === "rest" || this.step === "charge") return true;
    if (this.step !== "crank" || this.dip.length || this.crankSince === undefined || this.lastT === undefined) return false;
    return this.lastT - this.crankSince >= CRANK_RPM_AFTER_S;
  }

  status(): BatteryStatus {
    const need = this.step === "rest" ? REST_S : CHARGE_S;
    const span = this.window.length ? this.window[this.window.length - 1][0] - this.window[0][0] : 0;
    const progress = this.step === "crank" || this.step === "done" ? 0 : Math.min(1, span / need);
    return {
      step: this.step, charge: this.step === "charge" ? this.charge : undefined,
      progress, hold: this.hold, interruption: this.interruption,
    };
  }

  private pushRest(t: number, v?: number, rpm?: number) {
    // Voltage alone can disqualify a reading but cannot establish engine-off.
    if ((rpm !== undefined && rpm > 0) || (v !== undefined && v >= RUNNING_V)) {
      this.restConfirmed = false;
      this.hold = "engine_running";
      this.window = [];
      return;
    }
    if (rpm === undefined && (this.ignitionOn || !this.restConfirmed)) {
      this.hold = this.ignitionOn ? "rest_no_rpm" : "rest_unconfirmed";
      this.window = [];
      return;
    }
    if (v === undefined) return;
    this.window.push([t, v]);
    const vs = this.window.map((w) => w[1]);
    if (Math.max(...vs) - Math.min(...vs) > REST_SPREAD) {
      // Not steady yet (a fan, the fuel pump priming…): start over from here.
      this.window = [[t, v]];
      return;
    }
    if (t - this.window[0][0] >= REST_S) {
      this.result.rest = gradeRest(median(vs), this.ignitionOn);
      this.result.restIgnitionOn = this.ignitionOn;
      this.interruption = undefined;
      this.advance();
    }
  }

  private pushCrank(t: number, v: number, rpm?: number) {
    this.crankSince ??= t;
    const rest = this.result.rest?.volts ?? 12.6;
    if (v < rest - CRANK_DROP) {
      this.dip.push(v);
      this.dipEndT = t;
    }
    if (v >= RUNNING_V) {
      this.runningSince ??= t;
      if (t - this.runningSince >= RUNNING_S) this.endCrank(false);
    } else {
      this.runningSince = undefined;
    }
    if (this.step === "crank" && rpm !== undefined && rpm >= RUNNING_RPM) {
      this.rpmRunningSince ??= t;
      if (t - this.rpmRunningSince >= RUNNING_S) this.endCrank(false);
    } else {
      this.rpmRunningSince = undefined;
    }
    if (this.dipEndT !== undefined && this.step === "crank" && t - this.dipEndT >= CRANK_TIMEOUT_S) this.endCrank(false);
  }

  private endCrank(skipped: boolean) {
    if (this.dip.length) {
      this.result.crank = gradeCrank(Math.min(...this.dip), this.dip.length);
    } else {
      this.result.crank = null;
      this.result.crankMissed = skipped ? "skipped" : this.resetDuringCrank ? "adapter_reset" : "missed";
    }
    this.advance();
  }

  private pushCharge(t: number, v?: number, rpm?: number) {
    const [lo, hi] = this.charge === "idle" ? IDLE_RPM : LOADED_RPM;
    if (rpm === undefined || rpm < lo || rpm > hi) {
      this.hold = rpm === undefined ? "charge_no_rpm" : rpm < 300 ? "engine_off" : this.charge === "idle" ? "not_idle" : "rpm_range";
      this.window = [];
      return;
    }
    if (v === undefined) return;
    this.window.push([t, v]);
    if (t - this.window[0][0] < CHARGE_S) return;
    const reading = gradeCharge(median(this.window.map((w) => w[1])));
    this.window = [];
    this.interruption = undefined;
    if (this.charge === "idle") {
      this.result.idle = reading;
      this.charge = "loaded";
    } else {
      this.result.loaded = reading;
      this.advance();
    }
  }
}

/** Worst grade of the results (for the summary line). */
export function overall(r: BatteryResult): Grade | undefined {
  const grades = [r.rest, r.crank ?? undefined, r.idle, r.loaded].filter((x): x is Reading => !!x).map((x) => x.grade);
  if (!grades.length) return undefined;
  return grades.includes("bad") ? "bad" : grades.includes("warn") ? "warn" : "ok";
}
