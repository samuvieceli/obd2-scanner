import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveFrame } from "./api";

function localSettings() {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
  });
}

async function setup() {
  localSettings();
  vi.doMock("./ui", () => ({ toast: vi.fn(), fmtValue: (_k: string, v: number) => String(v), unitOf: () => "" }));
  vi.doMock("./blackbox", () => ({ alertTriggered: vi.fn() }));
  const store = await import("./store");
  const alerts = await import("./alerts");
  alerts.initAlerts();
  let t = 0;
  const send = (values: Record<string, number>, step = 1000) => {
    t += step;
    store.pushFrame({ t_ms: t, values, missing: [], deferred: [], rate_hz: 1 } as unknown as LiveFrame);
  };
  return { alerts, send };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  vi.doUnmock("./ui");
  vi.doUnmock("./blackbox");
});

describe("low battery alert", () => {
  it("is ignored while the engine is off or cranking (RPM known and below 500)", async () => {
    const { alerts, send } = await setup();
    send({ battery_voltage: 10.5, rpm: 0 });
    send({ battery_voltage: 10.5, rpm: 0 });
    expect(alerts.activeAlerts.has("battery_voltage")).toBe(false);
  });

  it("fires when the engine runs", async () => {
    const { alerts, send } = await setup();
    send({ battery_voltage: 10.5, rpm: 800 });
    send({ battery_voltage: 10.5, rpm: 800 });
    expect(alerts.activeAlerts.has("battery_voltage")).toBe(true);
  });

  it("still fires when RPM is not being read", async () => {
    const { alerts, send } = await setup();
    send({ battery_voltage: 10.5 });
    send({ battery_voltage: 10.5 });
    expect(alerts.activeAlerts.has("battery_voltage")).toBe(true);
  });
});

describe("confirmation", () => {
  it("needs two readings in a row: a gap in between starts the count again", async () => {
    const { alerts, send } = await setup();
    send({ rpm: 7000 });
    send({ speed: 10 }, 5000); // RPM not read for a while
    send({ rpm: 7000 });
    expect(alerts.activeAlerts.has("rpm")).toBe(false);
  });

  it("counts a slow parameter's single reading once, not once per frame", async () => {
    const { alerts, send } = await setup();
    send({ coolant_temp: 130, rpm: 900 }, 300);
    send({ rpm: 900 }, 300); // coolant still recent, but not read again
    send({ rpm: 900 }, 300);
    expect(alerts.activeAlerts.has("coolant_temp")).toBe(false);
    send({ coolant_temp: 130, rpm: 900 }, 300);
    expect(alerts.activeAlerts.has("coolant_temp")).toBe(true);
  });
});

describe("low battery alert after the engine stops", () => {
  it("clears instead of staying on with the engine off", async () => {
    const { alerts, send } = await setup();
    send({ battery_voltage: 10.5, rpm: 800 });
    send({ battery_voltage: 10.5, rpm: 800 });
    expect(alerts.activeAlerts.has("battery_voltage")).toBe(true);
    send({ battery_voltage: 11.5, rpm: 0 }); // normal while the starter turns
    expect(alerts.activeAlerts.has("battery_voltage")).toBe(false);
  });
});
