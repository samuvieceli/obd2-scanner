// Post-trip summary: what happened between engine start and engine stop.
//
// Pure logic, no DOM. It is fed every live frame (time step + values) and
// keeps totals for the current drive: time moving and time stopped with the
// engine running (idle), distance, fuel, peaks, and which alerts fired. When
// the engine stops (RPM below 400 for a few seconds) or the connection ends,
// `finish()` returns the summary if the drive was long enough to matter.

import { SpeedFilter } from "./speedcheck";
import { fuelInterval, movingAverage, MOVING_KMH } from "./fuel-calculation";
import { CHARGE_SETTLE_S } from "./limits";

/** Engine counts as running above this RPM. */
export const RUNNING_RPM = 400;
/** Moving above this speed (km/h); below it the car is stopped. */
export { MOVING_KMH };
/**
 * Seconds the engine must stay below RUNNING_RPM to count as stopped. Long
 * enough that start-stop and hybrid cars, which shut the engine at every
 * traffic light, keep one drive instead of many.
 */
export const STOP_HOLD_S = 60;
/** A longer gap between frames means data was missing (same as the trip log). */
export const MAX_STEP_S = 10;
/** A drive shorter than this (seconds of running engine) is not summarized. */
export const MIN_DRIVE_S = 120;

export interface DriveSummary {
  /** Wall-clock time the drive ended (ms since 1970). */
  endedAt: number;
  runningS: number;
  movingS: number;
  idleS: number;
  distanceKm: number;
  fuelL: number;
  fuelKm?: number;
  economyFuelL?: number;
  fuelTimeS?: number;
  /** Mean speed while moving. */
  avgMovingKmh?: number;
  maxSpeed?: number;
  maxRpm?: number;
  maxCoolant?: number;
  /**
   * Lowest 10-second average of the battery voltage with the engine running
   * (alternator charging), after the voltage settled from the start. One
   * low reading alone (a fan or the glow plugs switching on) does not count.
   */
  minBatteryRunning?: number;
  /** Parameter keys whose alert fired during the drive, in order. */
  alerts: string[];
  /** Why the drive ended. */
  reason: "engine_off" | "disconnected";
}

const max = (a: number | undefined, b: number | undefined) => (b === undefined || !Number.isFinite(b) ? a : a === undefined || !Number.isFinite(a) ? b : Math.max(a, b));
const min = (a: number | undefined, b: number | undefined) => (b === undefined || !Number.isFinite(b) ? a : a === undefined || !Number.isFinite(a) ? b : Math.min(a, b));

/** Battery voltage averaged over the last 10 s of the timeline. */
export class VoltageAverage {
  static readonly WINDOW_S = 10;
  private samples: [number, number][] = [];

  reset() {
    this.samples = [];
  }

  /** Adds a reading at time `t` (s); the average once 10 s are covered, else undefined. */
  push(t: number, volts: number | undefined): number | undefined {
    if (volts === undefined || !Number.isFinite(volts)) return undefined;
    const last = this.samples.at(-1)?.[0];
    if (last === t) return undefined;
    if (last !== undefined && (t < last || t - last > VoltageAverage.WINDOW_S / 2)) this.reset();
    this.samples.push([t, volts]);
    while (this.samples.length > 1 && t - this.samples[1][0] >= VoltageAverage.WINDOW_S) this.samples.shift();
    if (t - this.samples[0][0] < VoltageAverage.WINDOW_S) return undefined;
    return this.samples.reduce((a, [, v]) => a + v, 0) / this.samples.length;
  }
}

export class Drive {
  private s = Drive.empty();
  private stoppedFor = 0;
  private movingKm = 0;
  /** Counted seconds since the start (for the speed check). */
  private t = 0;
  private speed = new SpeedFilter();
  private voltage = new VoltageAverage();
  /** The engine was seen running in this drive. */
  started = false;

  private static empty() {
    return {
      runningS: 0,
      movingS: 0,
      idleS: 0,
      distanceKm: 0,
      fuelL: 0,
      fuelKm: 0,
      economyFuelL: 0,
      fuelTimeS: 0,
      maxSpeed: undefined as number | undefined,
      maxRpm: undefined as number | undefined,
      maxCoolant: undefined as number | undefined,
      minBatteryRunning: undefined as number | undefined,
      alerts: [] as string[],
    };
  }

  reset() {
    this.s = Drive.empty();
    this.movingKm = 0;
    this.t = 0;
    this.voltage.reset();
    this.speed.reset();
    this.stoppedFor = 0;
    this.started = false;
  }

  /** Freeze mutable accumulators without sharing the arrays with a later seek. */
  checkpoint() {
    const saved = structuredClone(this);
    return () => {
      Object.assign(this, structuredClone(saved));
      this.voltage = Object.assign(new VoltageAverage(), this.voltage);
      this.speed = Object.assign(new SpeedFilter(), this.speed);
    };
  }

  resetVoltage() {
    this.voltage.reset();
  }

  /** An alert fired for `key` (counted once per drive). */
  noteAlert(key: string) {
    if (this.started && !this.s.alerts.includes(key)) this.s.alerts.push(key);
  }

  /**
   * Adds one frame. `dt` is the time since the previous frame in seconds
   * (0 for the first one), `lph` the fuel flow when known, `speedReadAt`
   * the time the speed was really read (a cached one is not judged twice). Returns the
   * summary when this frame shows the engine has stopped.
   */
  push(dt: number, v: Record<string, number>, lph?: number, now = Date.now(), speedReadAt?: number, voltageReadAt?: number): DriveSummary | undefined {
    const rpm = v.rpm;
    const running = rpm !== undefined && rpm >= RUNNING_RPM;
    const step = dt > 0 && dt <= MAX_STEP_S ? dt : 0;
    if (!running || dt > MAX_STEP_S || dt < 0) this.resetVoltage();
    this.t += step;
    const speed = this.speed.push(this.t, v.speed, speedReadAt);
    const moving = speed !== undefined && speed > MOVING_KMH;
    if (!running && !moving) {
      if (!this.started) return undefined;
      if (rpm !== undefined) this.stoppedFor += step;
      if (this.stoppedFor >= STOP_HOLD_S) return this.finish("engine_off", now);
      return undefined;
    }
    this.started = true;
    this.stoppedFor = 0;
    const s = this.s;
    if (running) s.runningS += step;
    if (moving) s.movingS += step;
    else if (running && speed !== undefined) s.idleS += step;
    const measured = fuelInterval(step, speed, running ? lph : rpm === 0 ? 0 : undefined);
    s.distanceKm += measured.distanceKm;
    if (moving) this.movingKm += measured.distanceKm;
    s.fuelKm += measured.fuelKm;
    s.economyFuelL += measured.economyFuelL;
    if (measured.fuelL !== undefined) {
      s.fuelL += measured.fuelL;
      if (running) s.fuelTimeS += step;
    }
    s.maxSpeed = max(s.maxSpeed, speed);
    s.maxRpm = max(s.maxRpm, rpm);
    s.maxCoolant = max(s.maxCoolant, v.coolant_temp);
    // Skip the first seconds: the alternator refills what the starter used.
    if (running && s.runningS > CHARGE_SETTLE_S) s.minBatteryRunning = min(s.minBatteryRunning, this.voltage.push(voltageReadAt ?? this.t, v.battery_voltage));
    else this.voltage.reset();
    return undefined;
  }

  /** Ends the drive; returns the summary when it was long enough. */
  finish(reason: DriveSummary["reason"], now = Date.now()): DriveSummary | undefined {
    const s = this.s;
    const out: DriveSummary | undefined =
      this.started && s.runningS >= MIN_DRIVE_S
        ? {
            ...s,
            alerts: [...s.alerts],
            endedAt: now,
            reason,
            avgMovingKmh: movingAverage(this.movingKm, s.movingS, s.maxSpeed),
          }
        : undefined;
    this.reset();
    return out;
  }
}
