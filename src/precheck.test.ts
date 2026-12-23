import { describe, expect, it } from "vitest";
import { evaluate, overall } from "./precheck";

const byId = (items: ReturnType<typeof evaluate>) => Object.fromEntries(items.map((i) => [i.id, i]));

describe("pre-trip check", () => {
  it("all good with no codes, light off, charged battery and normal temperature", () => {
    const items = evaluate({ codes: { confirmed: 0, permanent: 0, pending: 0 }, mil: false, rpm: 0, voltage: 12.6, coolant: 30 });
    expect(overall(items)).toBe("ok");
    expect(byId(items).coolant.variant).toBe("off");
  });

  it("grades trouble codes: stored or permanent is a problem, pending is attention", () => {
    expect(byId(evaluate({ codes: { confirmed: 1, permanent: 0, pending: 0 } })).codes).toMatchObject({ status: "bad", variant: "found", params: { confirmed: 1 } });
    expect(byId(evaluate({ codes: { confirmed: 0, permanent: 1, pending: 1 } })).codes).toMatchObject({ status: "bad", variant: "found", params: { permanent: 1, pending: 1 } });
    expect(byId(evaluate({ codes: { confirmed: 0, permanent: 0, pending: 2 } })).codes).toMatchObject({ status: "warn", variant: "pending" });
    expect(byId(evaluate({ codes: { confirmed: 2, permanent: 0, pending: 1 } })).codes).toMatchObject({ status: "bad", variant: "found", params: { confirmed: 2, pending: 1 } });
    expect(byId(evaluate({})).codes.status).toBe("unknown");
    expect(byId(evaluate({ mil: true })).mil.status).toBe("bad");
  });

  it("checks the battery with the engine off and the alternator with it running", () => {
    // Connected means ignition on: rest limits 0.2 V lower (12.2 / 11.8 V).
    expect(byId(evaluate({ rpm: 0, voltage: 12.2 })).battery.status).toBe("ok");
    expect(byId(evaluate({ rpm: 0, voltage: 12.1 })).battery.status).toBe("warn");
    expect(byId(evaluate({ rpm: 0, voltage: 11.7 })).battery.status).toBe("bad");
    expect(byId(evaluate({ rpm: 850, voltage: 14.1 })).alternator.status).toBe("ok");
    expect(byId(evaluate({ rpm: 850, voltage: 13.0 })).alternator).toMatchObject({ status: "ok", variant: "smart" });
    expect(byId(evaluate({ rpm: 850, voltage: 12.4 })).alternator).toMatchObject({ status: "bad", variant: "low" });
    expect(byId(evaluate({ rpm: 850, voltage: 15.1 })).alternator).toMatchObject({ status: "warn", variant: "high" });
    expect(byId(evaluate({ rpm: 850, voltage: 15.7 })).alternator).toMatchObject({ status: "bad", variant: "over" });
  });

  it("gives no charging verdict right after a start", () => {
    // The alternator refills what the starter used: about 15 V for a while.
    expect(byId(evaluate({ rpm: 850, voltage: 15.3, runningS: 5 })).alternator).toMatchObject({ status: "unknown", variant: "settling" });
    expect(byId(evaluate({ rpm: 850, voltage: 15.3, runningS: 40 })).alternator.status).toBe("warn");
  });

  it("does not call a warm engine a problem on one reading, nor a hot engine that is off", () => {
    const codes = { confirmed: 0, permanent: 0, pending: 0 };
    expect(byId(evaluate({ codes, rpm: 900, voltage: 14, coolant: 106 })).coolant.status).toBe("ok");
    expect(byId(evaluate({ codes, rpm: 0, voltage: 12.6, coolant: 112 })).coolant).toMatchObject({ status: "ok", variant: "off" });
    expect(byId(evaluate({ codes, rpm: 900, voltage: 14, coolant: 108 })).coolant).toMatchObject({ status: "warn", variant: "warm" });
  });

  it("does not infer a stopped engine from absent or inconclusive RPM", () => {
    const input = { codes: { confirmed: 0, permanent: 0, pending: 0 }, mil: false, voltage: 12.3, coolant: 118 };
    for (const rpm of [undefined, 120]) {
      const items = evaluate({ ...input, rpm });
      expect(byId(items).battery).toMatchObject({ status: "unknown", variant: "engineUnknown", params: { v: 12.3 } });
      expect(byId(items).coolant).toMatchObject({ status: "unknown", variant: "engineUnknown", params: { c: 118 } });
      expect(overall(items)).toBe("warn");
    }
    expect(overall(evaluate({ ...input, rpm: 0 }))).toBe("ok");
    expect(overall(evaluate({ ...input, rpm: 800 }))).toBe("bad");
  });

  it("flags an overheating engine and warns when the engine state is unknown", () => {
    const items = evaluate({ codes: { confirmed: 0, permanent: 0, pending: 0 }, rpm: 900, voltage: 14, coolant: 116 });
    expect(byId(items).coolant).toMatchObject({ status: "bad", variant: "hot", params: { c: 116 } });
    expect(overall(items)).toBe("bad");
    expect(overall(evaluate({ codes: { confirmed: 0, permanent: 0, pending: 0 } }))).toBe("warn");
    expect(overall([])).toBe("unknown");
    // Codes unreadable: never "all fine".
    expect(overall(evaluate({ rpm: 900, voltage: 14, coolant: 90 }))).toBe("warn");
  });
});
