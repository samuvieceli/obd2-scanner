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
  const recordAlertEvent = vi.fn(async () => true);
  vi.doMock("./api", async (original) => {
    const mod = await original<typeof import("./api")>();
    return { ...mod, api: { ...mod.api, recordAlertEvent } };
  });
  const debugEvent = vi.fn();
  vi.doMock("./debuglog", async (original) => ({
    ...await original<typeof import("./debuglog")>(),
    debugEvent,
  }));
  const store = await import("./store");
  const alerts = await import("./alerts");
  alerts.initAlerts();
  let t = 0;
  const send = (values: Record<string, number>, step = 1000) => {
    t += step;
    store.pushFrame({ t_ms: t, values, missing: [], deferred: [], rate_hz: 1 } as unknown as LiveFrame);
  };
  return { alerts, send, state: store.state, debugEvent, recordAlertEvent };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  vi.doUnmock("./ui");
  vi.doUnmock("./api");
  vi.doUnmock("./debuglog");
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

describe("alert diary", () => {
  it("records a live alert and its recovery once, without logging readings in between", async () => {
    const { send, state, debugEvent } = await setup();
    state.connection = "connected";
    state.carSave = "saving";
    send({ rpm: 7000 });
    expect(debugEvent).not.toHaveBeenCalled();
    send({ rpm: 7100 });
    send({ rpm: 7200 });
    send({ rpm: 6450 }); // Within hysteresis, still active.
    send({ rpm: 6200 });
    send({ rpm: 6100 });
    expect(debugEvent.mock.calls).toEqual([
      ["ui", "alert triggered", { key: "rpm", value: 7100, limit: 6500, audio: "unavailable", at_unix_ms: expect.any(Number) }],
      ["ui", "alert cleared", { key: "rpm", value: 6200, below: null, above: 6500, at_unix_ms: expect.any(Number) }],
    ]);
  });

  it("does not record alerts from the demonstration or replay", async () => {
    const { send, state, debugEvent } = await setup();
    state.connection = "connected";
    state.carSave = "saving";
    state.adapter = { transport: "Demo" } as typeof state.adapter;
    send({ rpm: 7000 });
    send({ rpm: 7100 });
    send({ rpm: 6000 });
    state.adapter = null;
    state.playback = {} as typeof state.playback;
    send({ rpm: 7000 });
    send({ rpm: 7100 });
    send({ rpm: 6000 });
    expect(debugEvent).not.toHaveBeenCalled();
  });

  it.each(["pending", "off"] as const)("does not log an alert when saving is %s", async (choice) => {
    const { alerts, send, state, debugEvent } = await setup();
    state.connection = "connected";
    state.carSave = choice;
    send({ rpm: 7000 });
    send({ rpm: 7100 });
    expect(alerts.activeAlerts.has("rpm")).toBe(true);
    expect(debugEvent).not.toHaveBeenCalled();
  });

  it("sends link context and does not consume cooldown when backend rejects a suspended alert", async () => {
    const { send, state, recordAlertEvent } = await setup();
    state.connection = "connected";
    state.connectionId = 7;
    state.linkRevision = 2;
    state.carSave = "saving";
    state.recording = { ...state.recording, recording: true, activeId: "rec-7" };
    recordAlertEvent.mockResolvedValueOnce(false).mockResolvedValueOnce(true);

    send({ rpm: 7000 });
    send({ rpm: 7100 });
    await Promise.resolve();
    expect(recordAlertEvent).toHaveBeenNthCalledWith(1, "rpm", 7, 2, "rec-7");

    // Clear and trigger again immediately: because the first attempt was rejected,
    // cooldown was NOT marked and the second attempt is sent with the new revision.
    send({ rpm: 5000 });
    send({ rpm: 5000 });
    state.linkRevision = 3;
    send({ rpm: 7000 });
    send({ rpm: 7100 });
    await Promise.resolve();
    expect(recordAlertEvent).toHaveBeenNthCalledWith(2, "rpm", 7, 3, "rec-7");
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

describe("long-term fuel trim", () => {
  it("ignores a dip of a second or two (GM reports the trim of the current load cell)", async () => {
    const { alerts, send } = await setup();
    for (let i = 0; i < 26; i++) send({ ltft_b1: -16.4, rpm: 1700 }, 80); // about 2 s, as in a real Onix drive
    send({ ltft_b1: -5.5, rpm: 1700 }, 80);
    expect(alerts.activeAlerts.has("ltft_b1")).toBe(false);
  });

  it("fires when it stays outside the limits for 5 s", async () => {
    const { alerts, send } = await setup();
    for (let i = 0; i < 60; i++) send({ ltft_b1: -18, rpm: 1700 }, 80);
    expect(alerts.activeAlerts.has("ltft_b1")).toBe(false);
    for (let i = 0; i < 6; i++) send({ ltft_b1: -18, rpm: 1700 }, 80);
    expect(alerts.activeAlerts.has("ltft_b1")).toBe(true);
  });

  it("starts the 5 s again after coming back inside the limits", async () => {
    const { alerts, send } = await setup();
    for (let i = 0; i < 50; i++) send({ ltft_b1: -18, rpm: 1700 }, 80);
    send({ ltft_b1: -5, rpm: 1700 }, 80);
    for (let i = 0; i < 50; i++) send({ ltft_b1: -18, rpm: 1700 }, 80);
    expect(alerts.activeAlerts.has("ltft_b1")).toBe(false);
  });

  it("tracks active details and resolved session history", async () => {
    const { alerts, send } = await setup();
    send({ coolant_temp: 118, rpm: 1200 });
    send({ coolant_temp: 120, rpm: 1200 });
    expect(alerts.getActiveAlerts()).toMatchObject([{ key: "coolant_temp", value: 120, limit: 110 }]);
    expect(alerts.getAlertHistory()).toHaveLength(1);
    expect(alerts.getAlertHistory()[0].clearedAt).toBeNull();
    send({ coolant_temp: 95, rpm: 1200 });
    expect(alerts.getActiveAlerts()).toEqual([]);
    expect(alerts.getAlertHistory()[0].clearedAt).not.toBeNull();
  });

  it("uses independent hysteresis margins for above vs below bounds, resets on seek, and clears state when disabled", async () => {
    const { saveProfile } = await import("./prefs");
    const prefsMod = await import("./prefs");
    const { emit } = await import("./store");
    const { alerts, send } = await setup();

    saveProfile({
      alerts: [{ key: "coolant_temp", enabled: true, above: 100, below: 10 }],
    });
    // Low limit is 10 -> 2% margin is 0.2 (belowMargin), NOT 2.0 (aboveMargin from 100).
    send({ coolant_temp: 8, rpm: 1200 });
    send({ coolant_temp: 8, rpm: 1200 });
    expect(alerts.activeAlerts.has("coolant_temp")).toBe(true);
    send({ coolant_temp: 10.5, rpm: 1200 }); // 10.5 > 10.2 -> should clear immediately!
    expect(alerts.activeAlerts.has("coolant_temp")).toBe(false);

    // Seek resets counters/active alerts cleanly.
    send({ coolant_temp: 120, rpm: 1200 });
    send({ coolant_temp: 120, rpm: 1200 });
    expect(alerts.activeAlerts.has("coolant_temp")).toBe(true);
    emit("seek");
    expect(alerts.activeAlerts.size).toBe(0);
    expect(alerts.getActiveAlerts()).toEqual([]);

    // Disabling alerts clears active details & closes open history entries.
    send({ coolant_temp: 120, rpm: 1200 });
    send({ coolant_temp: 120, rpm: 1200 });
    expect(alerts.getActiveAlerts()).toHaveLength(1);
    prefsMod.savePrefs({ alertsEnabled: false });
    send({ coolant_temp: 120, rpm: 1200 });
    expect(alerts.activeAlerts.size).toBe(0);
    expect(alerts.getActiveAlerts()).toEqual([]);
    expect(alerts.getAlertHistory().every((e) => e.clearedAt !== null)).toBe(true);
  });
});

it("invalidates only changed rules and requires two fresh measurements", async () => {
  const { send, alerts } = await setup();
  const { saveProfile, savePrefs } = await import("./prefs");
  const setLimit = (above: number) => saveProfile({ alerts: [
    { key: "rpm", above, below: null, enabled: true },
    { key: "battery_voltage", above: null, below: 12, enabled: true },
  ] });
  setLimit(6500);
  send({ rpm: 7200, battery_voltage: 10 });
  send({ rpm: 7200, battery_voltage: 10 });
  expect(alerts.activeAlerts.size).toBe(2);
  setLimit(6000);
  expect([...alerts.activeAlerts]).toEqual(["battery_voltage"]);
  expect(alerts.getAlertHistory()[0].ruleChanged).toBe(true);
  send({ battery_voltage: 10 });
  send({ rpm: 7200 });
  expect(alerts.activeAlerts.has("rpm")).toBe(false);
  send({ rpm: 7200 });
  expect(alerts.getActiveAlerts().find((a) => a.key === "rpm")?.limit).toBe(6000);
  savePrefs({ alertsEnabled: false });
  expect(alerts.activeAlerts.size).toBe(0);
  savePrefs({ alertsEnabled: true });
  send({ rpm: 7200 });
  expect(alerts.activeAlerts.has("rpm")).toBe(false);
  send({ rpm: 7200 });
  expect(alerts.activeAlerts.has("rpm")).toBe(true);
  saveProfile({ alerts: [] });
  expect(alerts.activeAlerts.size).toBe(0);
});

it("leaves a measurable return point for narrow rules", async () => {
  const { send, alerts } = await setup();
  const { saveProfile } = await import("./prefs");
  saveProfile({ alerts: [{ key: "coolant_temp", enabled: true, below: 90, above: 92 }] });
  for (const coolant_temp of [93, 93, 91, 91, 91, 93, 93]) send({ coolant_temp });
  expect(alerts.getAlertHistory()).toHaveLength(2);
  expect(alerts.validAlertRange("coolant_temp", 90, 91)).toBe(false);
  expect(alerts.validAlertRange("coolant_temp", 90, 92)).toBe(true);
  expect(alerts.validAlertRange("coolant_temp", null, 91)).toBe(true);
});

it("requires a new sustained run after a sign change or a long gap", async () => {
  const { send, alerts } = await setup();
  for (let i = 0; i < 6; i++) send({ ltft_b1: 24 });
  expect(alerts.getActiveAlerts()[0]?.limit).toBe(15);
  send({ ltft_b1: -24 });
  expect(alerts.getActiveAlerts()).toEqual([]);
  send({ ltft_b1: -24 }, 8000);
  expect(alerts.getActiveAlerts()).toEqual([]);
  for (let i = 0; i < 5; i++) send({ ltft_b1: -24 });
  expect(alerts.getActiveAlerts()[0]).toMatchObject({ limit: -15, value: -24 });
  expect(alerts.getAlertHistory()).toHaveLength(2);
});

it("counts distinct ethanol readings at the normal five-second cadence", async () => {
  const { send, alerts } = await setup();
  const { saveProfile } = await import("./prefs");
  saveProfile({ alerts: [{key:"ethanol_percent",above:60,below:null,enabled:true}] });
  send({ethanol_percent:80});
  for (let i=0;i<4;i++) send({rpm:900});
  expect(alerts.getActiveAlerts()).toHaveLength(0);
  send({ethanol_percent:81});
  expect(alerts.getActiveAlerts()).toHaveLength(1);
  send({ethanol_percent:82}, 20000);
  expect(alerts.getActiveAlerts()).toHaveLength(0);
  expect(alerts.validAlertRange("fuel_level",49.9,50.1)).toBe(false);
  expect(alerts.validAlertRange("baro_pressure",90,91)).toBe(false);
});
