import { beforeEach, describe, expect, it, vi } from "vitest";
import { emit, state } from "./store";
import { newProfile, type Prefs } from "./prefs";
import { controlLabel, debugEvent, debugNotice, debugOn, debugScreen, flushDebugEvents, initDebug, pauseDebugEvents, secretsOf, setDebugOn, settingsSnapshot } from "./debuglog";

const invoke = vi.hoisted(() => vi.fn());
const listen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));

beforeEach(() => {
  state.connection = "connected";
  state.carSave = "saving";
  state.connectionId = 12;
  state.linkRevision = 3;
});

function prefsWith(): Prefs {
  const a = { ...newProfile("Carro do Samuel", "p1"), vin: "9BWZZZ377VT004251",
    alerts: [{ key: "ltft_b1", enabled: true, below: -15, above: 15 }],
  };
  const b = newProfile("Moto", "p2");
  return {
    alertsEnabled: true,
    alertSound: false,
    autoConnect: false,
    autoReconnect: true,
    units: {} as Prefs["units"],
    profiles: [a, b],
    activeProfile: "p1",
    savedPanels: [{ title: "Apelido pessoal", keys: ["rpm"] }],
    fuelPrices: {} as Prefs["fuelPrices"],
    fuelRegion: "br",
    tripComputer: false,
    linkProfiles: [],
    linkChoices: [{ carProfile: "p1", adapter: "COM3", choice: "standard" }],
    linkLibrary: [],
    protocolMemory: { "p1\nserial:COM3": "7", "p2\nserial:COM4": "6" },
    developerMode: false,
  };
}

describe("debug diary settings", () => {
  it("keeps what changes how the car is read, never names or chassis numbers", () => {
    const snap = settingsSnapshot(prefsWith(), { lang: "pt-BR" });
    const text = JSON.stringify(snap);
    expect(text).not.toContain("Samuel");
    expect(text).not.toContain("Moto");
    expect(text).not.toContain("9BWZZZ");
    expect(text).not.toContain("Apelido pessoal");
    expect(text).not.toContain("COM3");
    expect(snap.rememberedProtocols).toEqual(["7"]);
    expect(snap).not.toHaveProperty("protocolMemory");
    expect(snap).not.toHaveProperty("linkChoices");
    expect(snap.autoReconnect).toBe(true);
    expect(snap.lang).toBe("pt-BR");
    const vehicles = snap.vehicles as { active: boolean; hasVin: boolean; alerts: unknown }[];
    expect(vehicles.map((v) => v.active)).toEqual([true]);
    expect(vehicles[0].hasVin).toBe(true);
    expect(vehicles[0].alerts).toEqual([{ key: "ltft_b1", below: -15, above: 15 }]);
  });

  it("hands the names and chassis numbers over as secrets to hide", () => {
    expect(secretsOf(prefsWith())).toEqual(["Carro do Samuel", "9BWZZZ377VT004251", "Moto"]);
  });
});

it("does not include the window label for clicks on user-named panels", () => {
  const getAttribute = (name: string) => name === "data-debug-private" ? "true" : null;
  expect(controlLabel({ getAttribute, textContent: "Apelido pessoal" })).toBe("[oculto]");
});

it("drains queued and in-flight UI events in accepted batches before stopping", async () => {
  const consoleError = console.error;
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("document", { addEventListener: vi.fn() });
  let release!: () => void;
  invoke.mockImplementation((command: string) =>
    command === "debug_events" && !release
      ? new Promise<void>((resolve) => { release = resolve; })
      : Promise.resolve(),
  );
  try {
    debugScreen("dashboard");
    setDebugOn(true);
    for (let i = 0; i < 550; i++) debugEvent("ui", `event ${i}`);
    const background = flushDebugEvents();
    debugEvent("ui", "stop clicked");
    const stopping = pauseDebugEvents();
    debugEvent("ui", "after stop");
    await vi.waitFor(() => expect(release).toBeTypeOf("function"));
    release();
    await Promise.all([background, stopping]);

    const batches = invoke.mock.calls
      .filter(([command]) => command === "debug_events")
      .map(([, batch]) => batch.events as { text: string }[]);
    expect(batches.map((batch) => batch.length)).toEqual([500, 52]);
    expect(batches[0][0].text).toBe("screen dashboard");
    expect(batches[1].at(-1)?.text).toBe("stop clicked");
    expect(invoke.mock.calls[0][0]).toBe("debug_context");
  } finally {
    setDebugOn(false);
    console.error = consoleError;
    vi.unstubAllGlobals();
  }
});

it("keeps the route and notice type with the time that they actually occurred", async () => {
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("document", { addEventListener: vi.fn() });
  invoke.mockClear().mockResolvedValue(undefined);
  try {
    debugScreen("connection");
    setDebugOn(true, "trace");
    debugScreen("dashboard");
    debugScreen("dashboard");
    debugNotice("error");
    await pauseDebugEvents();
    const batch = invoke.mock.calls.find(([command]) => command === "debug_events")?.[1];
    expect(batch?.events).toEqual([
      { cat: "ui", text: "screen connection", data: { at_unix_ms: expect.any(Number) } },
      { cat: "ui", text: "screen dashboard", data: { at_unix_ms: expect.any(Number) } },
      { cat: "ui", text: "notice shown", data: { at_unix_ms: expect.any(Number), kind: "error", screen: "dashboard" } },
    ]);
  } finally {
    setDebugOn(false);
    vi.unstubAllGlobals();
  }
});

it("stops accepting UI events when the active diary expires", async () => {
  const consoleError = console.error;
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("document", { addEventListener: vi.fn() });
  vi.stubGlobal("location", { hash: "#/dashboard" });
  let expire!: (event: { payload: string }) => void;
  listen.mockImplementation(async (_event, callback) => { expire = callback; });
  invoke.mockReset().mockImplementation(async (command: string) =>
    command === "debug_status" ? { enabled: true, writer: { session: "new" }, historyError: { code: "history_io", message: "pending" } } : undefined,
  );
  try {
    expect(await initDebug()).toEqual({ code: "history_io", message: "pending" });
    expect(debugOn()).toBe(true);
    expire({ payload: "old" });
    expect(debugOn()).toBe(true);
    debugEvent("ui", "still queued");
    expire({ payload: "new" });
    debugEvent("ui", "after expiration");
    await flushDebugEvents();
    expect(debugOn()).toBe(false);
    expect(invoke.mock.calls.some(([command]) => command === "debug_events")).toBe(false);
  } finally {
    setDebugOn(false);
    console.error = consoleError;
    vi.unstubAllGlobals();
  }
});

it("drops queued events when the car becomes uncertain and sends only the new scope", async () => {
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("document", { addEventListener: vi.fn() });
  listen.mockResolvedValue(() => undefined);
  invoke.mockClear().mockImplementation(async (command: string) =>
    command === "debug_status" ? { enabled: true, writer: { session: "scoped" } } : undefined,
  );
  try {
    await initDebug();
    emit("connection");
    debugEvent("ui", "outgoing car");
    state.carSave = "pending";
    state.linkRevision++;
    emit("car-save");
    debugEvent("ui", "car still unknown");
    state.carSave = "saving";
    emit("car-save");
    debugEvent("ui", "confirmed car");
    await flushDebugEvents();
    const batches = invoke.mock.calls.filter(([command]) => command === "debug_events");
    expect(batches).toEqual([["debug_events", {
      connectionId: 12, linkRevision: 4, events: [{ cat: "ui", text: "confirmed car" }],
    }]]);
  } finally {
    setDebugOn(false);
    vi.unstubAllGlobals();
  }
});

describe("debug diary clicks", () => {
  const control = (attrs: Record<string, string>, text: string, label?: string) => ({
    getAttribute: (name: string) => attrs[name] ?? null,
    textContent: text,
    labels: label === undefined ? null : [{ textContent: label }],
  });

  it("names a checkbox by the text of its label", () => {
    expect(controlLabel(control({}, "", "  Rotação do motor\n "))).toBe("Rotação do motor");
  });

  it("keeps a space between the parts of the label", () => {
    const text = (s: string) => ({ textContent: s });
    const label = { textContent: "Carga calculada do motorPID 0x04 · %", childNodes: [text("Carga calculada do motor"), { textContent: "PID 0x04 · %", childNodes: [text("PID 0x04 · %")] }] };
    expect(controlLabel({ getAttribute: () => null, textContent: "", labels: [label] })).toBe("Carga calculada do motor PID 0x04 · %");
  });

  it("prefers the control's own name and falls back to its title", () => {
    expect(controlLabel(control({ "aria-label": "Fechar" }, "", "outro"))).toBe("Fechar");
    expect(controlLabel(control({ title: "Dica" }, ""))).toBe("Dica");
  });
});
