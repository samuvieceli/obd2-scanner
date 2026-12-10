import { describe, expect, it } from "vitest";
import { MAX_GAP_S, O2Test, WINDOW_S, trace, type O2Sample } from "./o2test";

/** Square-ish switching between 0.1 and 0.9 V at `hz`. */
const swing = (t: number, hz: number): number => (Math.sin(2 * Math.PI * hz * t) > 0 ? 0.85 : 0.12);

function run(
  overrides: (t: number, i: number) => Partial<O2Sample> = () => ({}),
  rate = 10,
  wide = false,
  hasPost = true,
) {
  const o = new O2Test(wide, hasPost);
  for (let i = 0; i <= WINDOW_S * rate; i++) {
    const t = i / rate;
    o.push(t, { rpm: 2500, coolant: 90, pre: swing(t, 1), post: 0.68, ...overrides(t, i) });
  }
  return o;
}

describe("o2 and catalyst test", () => {
  it("counts crossings with a dead band", () => {
    const tr = trace([0.1, 0.5, 0.1, 0.9, 0.1, 0.9], 10, true);
    expect(tr.crossPer10s).toBe(3);
  });

  it("waits for a warm engine and the rpm range", () => {
    const o = new O2Test(false, true);
    o.push(0, { rpm: 2500, coolant: 60, pre: 0.5, post: 0.6 });
    expect(o.phase).toBe("warmup");
    o.push(1, { rpm: 900, coolant: 85, pre: 0.5, post: 0.6 });
    expect(o.phase).toBe("hold");
  });

  it("lost rpm reading stops the measurement", () => {
    const o = new O2Test(false, true);
    for (let t = 0; t <= 10; t += 0.1) o.push(t, { rpm: 2500, coolant: 90, pre: swing(t, 1), post: 0.68 });
    expect(o.phase).toBe("measuring");
    o.push(10.1, { coolant: 90, pre: 0.5, post: 0.6 });
    expect(o.phase).toBe("hold");
  });

  it("starts the window again after the adapter stalls", () => {
    const o = new O2Test(false, true);
    const push = (t: number) => o.push(t, { rpm: 2500, coolant: 90, pre: swing(t, 1), post: 0.68 });
    for (let t = 0; t <= 12; t += 0.1) push(t);
    // The adapter freezes for a few seconds: no readings at all.
    const resume = 12 + MAX_GAP_S + 1;
    push(resume);
    expect(o.phase).toBe("measuring");
    expect(o.progress()).toBe(0);
    for (let t = resume; t < resume + WINDOW_S - 1; t += 0.1) push(t);
    expect(o.phase).toBe("measuring");
    for (let t = resume + WINDOW_S - 1; t <= resume + WINDOW_S + 0.2; t += 0.1) push(t);
    expect(o.phase).toBe("done");
    // Judged only on the clean window: a healthy sensor, not a "slow" one.
    expect(o.result!.sensor!.id).toBe("pre_ok");
  });

  it("good converter: steady downstream sensor", () => {
    const o = run((t) => ({ post: 0.68 + 0.03 * Math.sin(t) }));
    expect(o.phase).toBe("done");
    expect(o.result!.sensor!.id).toBe("pre_ok");
    expect(o.result!.catalyst!.id).toBe("cat_ok");
    expect(o.result!.post).toMatchObject({ samples: 201, rateHz: 10.05, trace: { crossPer10s: 0 } });
  });

  it("worn converter: downstream copies upstream", () => {
    const o = run((t) => ({ post: swing(t, 1) * 0.8 + 0.05 }));
    expect(o.result!.catalyst).toMatchObject({ grade: "bad", id: "cat_weak" });
  });

  it("stuck upstream sensor makes the converter result unknown", () => {
    const o = run(() => ({ pre: 0.44 }));
    expect(o.result!.sensor!.id).toBe("pre_stuck_mid");
    expect(o.result!.catalyst!.id).toBe("cat_unknown");
  });

  it("slow switching is only unclear when the adapter is slow", () => {
    const slowSwitching = (t: number) => ({ pre: swing(t, 0.1) });
    expect(run(slowSwitching).result!.sensor!.id).toBe("pre_slow");
    const slowAdapter = run(slowSwitching, 2).result!;
    expect(slowAdapter.sensor!.id).toBe("pre_unclear_rate");
    expect(slowAdapter.catalyst!.id).toBe("cat_no_pre");
  });

  it("wideband upstream: judges only the downstream sensor, even with slower lambda readings", () => {
    const o = run((t, i) => ({ pre: i % 5 === 0 ? 1 + 0.02 * Math.sin(t) : undefined }), 10, true);
    expect(o.result!.sensor).toBeUndefined();
    expect(o.result!.pre.rateHz).toBeLessThan(4);
    expect(o.result!.catalyst!.id).toBe("cat_ok");
  });

  it("reports missing front readings and an inconclusive catalyst", () => {
    const result = run(() => ({ pre: undefined })).result!;
    expect(result.sensor).toEqual({ grade: "warn", id: "pre_no_data" });
    expect(result.catalyst).toEqual({ grade: "warn", id: "cat_no_pre" });
    expect(result.pre).toEqual({ samples: 0, rateHz: 0, trace: undefined });
  });

  it("reports a rear sensor that is flat at its bias voltage", () => {
    expect(run(() => ({ post: 0.45 })).result!.catalyst!.id).toBe("post_flat");
  });

  it("does not infer a working catalyst from one rear reading", () => {
    const result = run((t) => ({ post: t === 0 ? 0.68 : undefined }), 5).result!;
    expect(result.pre.samples).toBe(101);
    expect(result.sensor!.id).toBe("pre_ok");
    expect(result.post).toMatchObject({ samples: 1, trace: undefined });
    expect(result.catalyst).toEqual({ grade: "warn", id: "post_no_data" });
  });

  it.each(["pre", "post"] as const)("rejects a gap in %s despite a sufficient average rate", (key) => {
    const result = run((t) => t > 7 && t < 12 ? { [key]: undefined } : {}).result!;
    expect(result[key]!.rateHz).toBeGreaterThan(4);
    expect(result.catalyst!.id).toBe(key === "pre" ? "cat_no_pre" : "post_no_data");
  });

  it("does not mistake bursts of rear readings for continuous fast sampling", () => {
    const result = run((t) => ({ post: t % 2 < 0.9 ? 0.68 : undefined })).result!;
    expect(result.post!.rateHz).toBeGreaterThan(4);
    expect(result.sensor!.id).toBe("pre_ok");
    expect(result.catalyst).toEqual({ grade: "warn", id: "post_unclear_rate" });
  });

  it("does not use a slow but continuous rear sensor to conclude the catalyst test", () => {
    const result = run((_t, i) => ({ post: i % 5 === 0 ? 0.68 : undefined })).result!;
    expect(result.sensor!.id).toBe("pre_ok");
    expect(result.catalyst).toEqual({ grade: "warn", id: "post_unclear_rate" });
  });

  it.each([false, true])("requires temperature through the window (one initial reading: %s)", (initialReading) => {
    const result = run((t) => ({ coolant: initialReading && t === 0 ? 90 : undefined }), 5).result!;
    expect(result.temperatureConfirmed).toBe(false);
    expect(result.sensor).toBeUndefined();
    expect(result.catalyst).toBeUndefined();
  });

  it("restarts the measuring window when a cold reading arrives", () => {
    const o = run((t) => ({ coolant: t === WINDOW_S / 2 ? 75 : 90 }));
    expect(o.phase).toBe("measuring");
    expect(o.progress()).toBeLessThan(0.5);
    expect(o.result).toBeUndefined();
  });

  it("accepts distributed temperature readings at a slower cadence than the sensors", () => {
    const result = run((_t, i) => ({ coolant: i % 10 === 0 ? 80 : undefined })).result!;
    expect(result.temperatureConfirmed).toBe(true);
    expect(result.catalyst!.id).toBe("cat_ok");
  });

  it("still evaluates a narrowband front sensor on a car without a rear sensor", () => {
    const result = run(() => ({}), 10, false, false).result!;
    expect(result.sensor!.id).toBe("pre_ok");
    expect(result.catalyst).toBeUndefined();
    expect(result.post).toBeUndefined();
  });
});

