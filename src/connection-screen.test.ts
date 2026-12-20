// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Every call to the program answers "nothing" (the page has no Tauri here).
const scanBle = vi.hoisted(() => vi.fn());
const listPorts = vi.hoisted(() => vi.fn());
vi.mock("./api", () => ({
  api: new Proxy({}, { get: (_, key) => key === "listPorts" ? listPorts : key === "scanBle" ? scanBle : () => Promise.resolve(undefined) }),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

beforeEach(() => {
  localStorage.clear();
  document.body.innerHTML = '<div id="app"></div>';
});
afterEach(() => {
  document.body.innerHTML = "";
});

describe("Connection screen on a real page", () => {
  it("updates connection stages in place and hides identification on Demo or a vehicle error", async () => {
    const { t } = await import("./i18n");
    const { state, emit } = await import("./store");
    const { mount, noteConnectStage, markDisconnected } = await import("./views/connection");
    const root = document.getElementById("app")!;
    state.connection = "connecting";
    const unmount = mount(root);
    try {
      const stage = () => root.querySelector('[role=status] strong');
      const first = stage();
      expect(first?.textContent).toBe(t("connection.stages.adapter"));
      noteConnectStage(state.connectionId);
      expect(stage()).toBe(first);
      expect(stage()?.textContent).toBe(t("connection.stages.vehicle"));
      state.connection = "connected";
      state.adapter = { transport: "serial", supported_pids: [], unsupported_at: [], likely_clone: false, version: "", protocol: "", protocol_number: "" };
      state.identifyingVehicle = true;
      emit("connection");
      expect(stage()?.textContent).toBe(t("connection.stages.identify"));
      const details = root.querySelector<HTMLDetailsElement>("details.help")!;
      details.open = true;
      state.identifyingVehicle = false;
      emit("connection");
      expect(stage()).toBeNull();
      expect(details.isConnected && details.open).toBe(true);
      state.identifyingVehicle = true;
      state.vehicleError = { code: "file", message: "offline" };
      emit("connection");
      expect(stage()).toBeNull();
      state.vehicleError = null;
      state.adapter = { ...state.adapter, transport: "Demo" };
      emit("connection");
      expect(stage()).toBeNull();
    } finally {
      unmount();
      markDisconnected();
    }
  });

  it("requires a nonblank TCP host and keeps the newest BLE scan busy", async () => {
    const { mount } = await import("./views/connection");
    const { t } = await import("./i18n");
    localStorage.setItem("connectionForm", JSON.stringify({ kind: "tcp", host: " " }));
    const root = document.getElementById("app")!;
    const waiting: ((items: unknown[]) => void)[] = [];
    scanBle.mockImplementation(() => new Promise(resolve => waiting.push(resolve)));
    const stop = mount(root);
    try {
      const host = root.querySelector<HTMLInputElement>('input[type=text]')!;
      const connect = [...root.querySelectorAll("button")].find(b => b.textContent === t("common.connect"))!;
      expect(connect.disabled).toBe(true);
      host.value = "192.168.0.10";
      host.dispatchEvent(new Event("input"));
      expect(connect.disabled).toBe(false);
      host.value = "   ";
      host.dispatchEvent(new Event("input"));
      expect(connect.disabled).toBe(true);
      const kinds = root.querySelectorAll<HTMLButtonElement>(".type-card");
      kinds[3].click();
      kinds[2].click();
      kinds[3].click();
      expect(waiting).toHaveLength(2);
      waiting[0]([{ id: "old", name: "Old device", likely_obd: true }]);
      await Promise.resolve();
      expect(root.textContent).not.toContain("Old device");
      expect(root.textContent).toContain(t("connection.bleScanning"));
      waiting[1]([{ id: "new", name: "New device", likely_obd: true }]);
      await vi.waitFor(() => expect(root.textContent).toContain("New device"));
    } finally {
      stop();
    }
  });

  it("ignores older serial port results and completions after unmount", async () => {
    const { mount } = await import("./views/connection");
    const { t } = await import("./i18n");
    localStorage.setItem("connectionForm", JSON.stringify({ kind: "serial" }));
    const root = document.getElementById("app")!;
    const waiting: ((items: unknown[]) => void)[] = [];
    listPorts.mockImplementation(() => new Promise(resolve => waiting.push(resolve)));
    const unmount = mount(root);
    const refresh = () => [...root.querySelectorAll("button")].find(b => b.textContent === t("common.refresh"))!.click();
    refresh();
    waiting[1]([{ name: "COM2", kind: "usb" }]);
    await vi.waitFor(() => expect(root.textContent).toContain("COM2"));
    waiting[0]([{ name: "COM1", kind: "usb" }]);
    await Promise.resolve();
    expect(root.textContent).not.toContain("COM1");
    refresh();
    unmount();
    waiting[2]([{ name: "COM3", kind: "usb" }]);
    await Promise.resolve();
    expect(root.textContent).toContain("COM2");
  });

  it("first steps lead straight to the three usual goals, connected or not", async () => {
    const { setLang } = await import("./i18n");
    setLang("pt-BR");
    const { mount } = await import("./views/connection");
    const root = document.getElementById("app")!;
    const unmount = mount(root);

    const goals = [...root.querySelectorAll<HTMLAnchorElement>(".first-steps .goals a")];
    expect(goals.map((a) => [a.textContent, a.getAttribute("href")])).toEqual([
      ["Ver se tem defeito", "#/diagnostics"],
      ["Ver consumo", "#/journey"],
      ["Checar carro usado", "#/prepurchase"],
    ]);

    if (typeof unmount === "function") unmount();
  });
});
