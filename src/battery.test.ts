import { describe, expect, it } from "vitest";
import { ALTERNATOR_FIRST, BatteryTest, gradeCharge, gradeRest, overall } from "./battery";

/** Feeds `volts` every `dt` seconds from `t0`; returns the next time. */
function feed(b: BatteryTest, t0: number, n: number, dt: number, volts: (i: number) => number, rpm = b.step === "rest" ? 0 : undefined): number {
  for (let i = 0; i < n; i++) b.push(t0 + i * dt, volts(i), rpm);
  return t0 + n * dt;
}

describe("battery test", () => {
  it("runs the three steps of a healthy car", () => {
    const b = new BatteryTest();
    let t = feed(b, 0, 40, 0.1, () => 12.55);
    expect(b.step).toBe("crank");
    expect(b.result.rest).toMatchObject({ grade: "ok" });
    // Cranking: 1 s at ~10.4 V, then the alternator takes over.
    t = feed(b, t, 10, 0.1, (i) => 10.3 + i * 0.02);
    t = feed(b, t, 15, 0.1, () => 14.1);
    expect(b.step).toBe("charge");
    expect(b.result.crank).toMatchObject({ grade: "ok", volts: 10.3 });
    t = feed(b, t, 60, 0.1, () => 14.2, 800);
    expect(b.status().charge).toBe("loaded");
    // Waits while the rpm is not near 2000.
    t = feed(b, t, 20, 0.1, () => 14.2, 1200);
    expect(b.status().hold).toBe("rpm_range");
    feed(b, t, 60, 0.1, () => 13.9, 2000);
    expect(b.step).toBe("done");
    expect(overall(b.result)).toBe("ok");
  });

  it("starts the rest measurement over when the voltage moves", () => {
    const b = new BatteryTest();
    const t = feed(b, 0, 20, 0.1, (i) => (i < 10 ? 12.6 : 12.2));
    expect(b.step).toBe("rest");
    feed(b, t, 31, 0.1, () => 12.2);
    expect(b.result.rest).toMatchObject({ grade: "warn" });
  });

  it("judges a rest read with the ignition on with limits 0.2 V lower", () => {
    expect(gradeRest(12.25).grade).toBe("warn");
    expect(gradeRest(12.25, true).grade).toBe("ok");
    expect(gradeRest(11.9, true).grade).toBe("warn");
    expect(gradeRest(11.7, true).grade).toBe("bad");
    expect(gradeRest(12.8, true).note).toBe("surface");

    const off = new BatteryTest();
    feed(off, 0, 40, 0.1, () => 12.25);
    expect(off.result).toMatchObject({ rest: { grade: "warn" }, restIgnitionOn: false });

    const on = new BatteryTest();
    feed(on, 0, 20, 0.1, () => 12.25);
    on.restWithIgnitionOn();
    // Starts the measurement over: the samples before the switch do not count.
    expect(on.status().progress).toBe(0);
    feed(on, 2, 40, 0.1, () => 12.25);
    expect(on.result).toMatchObject({ rest: { grade: "ok" }, restIgnitionOn: true });
    // Only during the rest step.
    on.restWithIgnitionOn();
    expect(on.step).toBe("crank");
  });

  it("refuses a rest value with the engine running", () => {
    const b = new BatteryTest();
    feed(b, 0, 50, 0.1, () => 14.1);
    expect(b.step).toBe("rest");
    expect(b.status().hold).toBe("engine_running");
  });

  it("requires a zero RPM reading or explicit confirmation of ignition-off rest", () => {
    const b = new BatteryTest();
    for (let t = 0; t <= 10; t++) b.push(t, 12.6);
    expect(b.result.rest).toBeUndefined();
    expect(b.status().hold).toBe("rest_unconfirmed");
    b.confirmRestEngineOff();
    for (let t = 11; t <= 14; t++) b.push(t, 12.6);
    expect(b.result.rest).toMatchObject({ volts: 12.6, grade: "ok" });
  });

  it("requires measured zero RPM during ignition-on rest", () => {
    const b = new BatteryTest();
    b.restWithIgnitionOn();
    for (let t = 0; t <= 10; t++) b.push(t, 12.6);
    expect(b.result.rest).toBeUndefined();
    expect(b.status().hold).toBe("rest_no_rpm");
    feed(b, 11, 4, 1, () => 12.6, 0);
    expect(b.result).toMatchObject({ rest: { grade: "ok" }, restIgnitionOn: true });
  });

  it("rejects a running engine even at rest voltage and after manual confirmation", () => {
    const b = new BatteryTest();
    b.push(0, 12.6);
    b.confirmRestEngineOff();
    b.push(1, 12.6);
    b.push(2, 12.6, 800);
    expect(b.status()).toMatchObject({ hold: "engine_running", progress: 0 });
    b.push(3, 12.6);
    expect(b.needsRestConfirmation()).toBe(true);
    expect(b.result.rest).toBeUndefined();
  });

  it("restarts rest after a voltage gap and accepts a slow, continuous run", () => {
    const b = new BatteryTest();
    b.push(0, 12.6, 0);
    b.push(17, 12.6, 0);
    expect(b.result.rest).toBeUndefined();
    expect(b.status()).toMatchObject({ progress: 0, interruption: "sample_gap" });
    feed(b, 18.5, 2, 1.5, () => 12.6, 0);
    expect(b.result.rest).toMatchObject({ grade: "ok" });
  });

  it("restarts both charge phases after sparse readings", () => {
    const b = new BatteryTest();
    b.skip();
    b.skip();
    b.push(0, 14, 800);
    b.push(30, 14, 800);
    expect(b.result.idle).toBeUndefined();
    expect(b.status()).toMatchObject({ progress: 0, interruption: "sample_gap" });
    feed(b, 31.5, 4, 1.5, () => 14, 800);
    expect(b.result.idle).toMatchObject({ grade: "ok" });
    b.push(37.5, 14, 2000);
    b.push(67.5, 14, 2000);
    expect(b.result.loaded).toBeUndefined();
    expect(b.status()).toMatchObject({ charge: "loaded", progress: 0, interruption: "sample_gap" });
    feed(b, 69, 4, 1.5, () => 14, 2000);
    expect(b.result.loaded).toMatchObject({ grade: "ok" });
    expect(b.step).toBe("done");
  });

  it("clears the window even when loss of voltage arrives before the next valid reading", () => {
    const b = new BatteryTest();
    feed(b, 0, 3, 1, () => 12.6, 0);
    b.push(4, undefined, 0);
    expect(b.status()).toMatchObject({ progress: 0, interruption: "sample_gap" });
    expect(b.result.rest).toBeUndefined();
  });

  it("clears a charge window on adapter reset even when the next sample arrives promptly", () => {
    const b = new BatteryTest();
    b.skip();
    b.skip();
    feed(b, 0, 5, 1, () => 14, 800);
    b.adapterReset();
    b.push(5, 14, 800);
    expect(b.status()).toMatchObject({ progress: 0, interruption: "connection_lost" });
    expect(b.result.idle).toBeUndefined();
    feed(b, 6, 5, 1, () => 14, 800);
    expect(b.result.idle).toMatchObject({ grade: "ok" });
  });

  it("says when the start was not seen", () => {
    const b = new BatteryTest();
    let t = feed(b, 0, 40, 0.1, () => 12.5);
    b.adapterReset();
    t = feed(b, t + 3, 20, 0.1, () => 14.0);
    expect(b.step).toBe("charge");
    expect(b.result.crank).toBeNull();
    expect(b.result.crankMissed).toBe("adapter_reset");
  });

  it("ends the start step by the RPM when the voltage stays low (smart charging, dip missed)", () => {
    const b = new BatteryTest();
    let t = feed(b, 0, 40, 0.1, () => 12.5);
    expect(b.step).toBe("crank");
    // Waiting for the start: only the voltage is read at first.
    t = feed(b, t, 30, 0.1, () => 12.5);
    expect(b.needsRpm()).toBe(false);
    t = feed(b, t, 30, 0.1, () => 12.5);
    expect(b.needsRpm()).toBe(true);
    // Engine off still: the RPM alone does not end the step.
    t = feed(b, t, 30, 0.1, () => 12.5, 0);
    expect(b.step).toBe("crank");
    // Running at 12.9 V (smart charging), the dip never seen.
    feed(b, t, 15, 0.1, () => 12.9, 850);
    expect(b.step).toBe("charge");
    expect(b.result.crank).toBeNull();
    expect(b.result.crankMissed).toBe("missed");
  });

  it("does not ask for the RPM while the dip is being measured", () => {
    const b = new BatteryTest();
    let t = feed(b, 0, 40, 0.1, () => 12.5);
    t = feed(b, t, 60, 0.1, () => 12.5);
    t = feed(b, t, 5, 0.1, () => 10.2);
    expect(b.needsRpm()).toBe(false);
    // Smart charging after the dip: the step still ends 10 s later.
    feed(b, t, 110, 0.1, () => 12.9);
    expect(b.step).toBe("charge");
    expect(b.result.crank).toMatchObject({ volts: 10.2 });
  });

  it("starts at the alternator when the problem was seen with the engine running", () => {
    const b = new BatteryTest(ALTERNATOR_FIRST);
    expect(b.step).toBe("charge");
    let t = feed(b, 0, 60, 0.1, () => 11.5, 850);
    expect(b.result.idle).toMatchObject({ grade: "bad", note: "not_charging" });
    t = feed(b, t, 60, 0.1, () => 11.6, 2000);
    expect(b.result.loaded).toMatchObject({ grade: "bad" });
    expect(b.step).toBe("rest");
    // The engine is still running: no rest value yet.
    t = feed(b, t, 40, 0.1, () => 11.6, 850);
    expect(b.result.rest).toBeUndefined();
    t = feed(b, t, 40, 0.1, () => 12.1, 0);
    expect(b.result.rest).toMatchObject({ grade: "warn" });
    expect(b.step).toBe("crank");
    b.skip();
    expect(b.step).toBe("done");
    expect(b.result.crankMissed).toBe("skipped");
  });

  it("keeps the ignition-on choice made during the alternator step for the rest step", () => {
    const b = new BatteryTest(ALTERNATOR_FIRST);
    b.restWithIgnitionOn();
    b.skip();
    feed(b, 0, 40, 0.1, () => 12.25, 0);
    expect(b.result).toMatchObject({ restIgnitionOn: true, rest: { grade: "ok" } });
  });

  it("grades charging with smart alternators in mind", () => {
    // Same table as every other screen (limits.ts): smart charging is green with a note.
    expect(gradeCharge(13.0)).toMatchObject({ grade: "ok", note: "smart" });
    expect(gradeCharge(12.5).grade).toBe("bad");
    expect(gradeCharge(15.1)).toMatchObject({ grade: "warn", note: "high" });
    expect(gradeCharge(15.5).grade).toBe("warn");
    expect(gradeCharge(15.6).grade).toBe("bad");
    expect(gradeRest(13.1).note).toBe("surface");
  });
});
