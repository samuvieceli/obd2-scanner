// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { t } from "./i18n";
import { saveNamedPanel } from "./prefs";
import { emit, readKeys, setChartKeys, setDashboardPanel, state } from "./store";
import { openModal } from "./ui";
import { focusPolling } from "./views/guided";
import { mount as mountCharts } from "./views/charts";
import { mount as mountDashboard } from "./views/dashboard";

vi.mock("./plot-size", () => ({
  responsivePlot: (_slot: HTMLElement, _options: unknown, data: unknown) => ({
    over: document.createElement("div"),
    data,
    destroy() {},
  }),
}));

let dispose: (() => void) | undefined;

beforeEach(() => {
  state.adapter = {
    version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "test", likely_clone: false,
    supported_pids: [0x0c, 0x04], unsupported_at: [],
  };
  state.catalog = [
    { key: "rpm", pid: 0x0c },
    { key: "engine_load", pid: 0x04 },
  ].map((signal) => ({ ...signal, unit: "", min: 0, max: 100, category: "engine" as const }));
  state.connection = "connected";
  state.readingPaused = true;
  setDashboardPanel(["rpm", "engine_load"], false, null, "full");
  setChartKeys(null);
  vi.spyOn(api, "setLive").mockResolvedValue(undefined);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  state.adapter = null;
  state.maker.clear();
  state.catalog = [];
  state.connection = "disconnected";
  state.readingPaused = false;
  setDashboardPanel([], false);
  setChartKeys(null);
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

it("exits guided mode explicitly and restores the previous polling state", async () => {
  const previous = state.polling;
  const polling = focusPolling();
  await polling.set(["rpm"]);
  expect(api.setLive).toHaveBeenLastCalledWith(["rpm"], true, "guided", state.connectionId, state.linkRevision);
  polling.restore();
  expect(api.setLive).toHaveBeenLastCalledWith(expect.any(Array), previous, "normal", state.connectionId, state.linkRevision);
  expect(state.polling).toBe(previous);
});

it("keeps the test's readings when another part asks for the list again", async () => {
  const polling = focusPolling();
  await polling.set(["engine_load"]);
  expect(readKeys()).toEqual(["engine_load"]);
  polling.restore();
  expect(readKeys()).toContain("rpm");
});

it("a test made while driving keeps the trip's readings; a parked one says the trip stops", async () => {
  const supported = state.adapter!.supported_pids;
  state.adapter!.supported_pids = [...supported, 0x0d];
  state.catalog.push({ ...state.catalog[0], key: "speed", pid: 0x0d, unit: "km/h" });
  state.journeyActive = true;
  try {
    const driving = focusPolling(true);
    await driving.set(["rpm"]);
    expect(vi.mocked(api.setLive).mock.lastCall![0]).toEqual(expect.arrayContaining(["rpm", "speed"]));
    expect(document.body.textContent).not.toContain(t("guided.tripNote"));
    driving.restore();
    const parked = focusPolling();
    await parked.set(["rpm"]);
    expect(vi.mocked(api.setLive).mock.lastCall![0]).toEqual(["rpm"]);
    expect(document.body.textContent).toContain(t("guided.tripNote"));
    parked.restore();
  } finally {
    state.journeyActive = false;
    state.adapter!.supported_pids = supported;
  }
});

it("does not restore a guided test on a replacement connection", async () => {
  const previous = state.polling;
  const connectionId = state.connectionId;
  try {
    const polling = focusPolling();
    await polling.set(["rpm"]);
    state.connectionId++;
    polling.restore();
    expect(api.setLive).toHaveBeenCalledOnce();
    expect(api.setLive).toHaveBeenCalledWith(["rpm"], true, "guided", connectionId, state.linkRevision);
  } finally {
    state.connectionId = connectionId;
    state.polling = previous;
  }
});

it("opens a saved panel with only unconfirmed manufacturer readings and requests its cards", () => {
  const keys = ["mfr_onix_boost", "mfr_onix_intake_pressure_desired", "mfr_onix_injection_time"];
  state.maker = new Map(keys.map((key, index) => [key, {
    key, name: key, service: 34, identifier: ["20E3", "328A", "12C3"][index], header: "18DA11F1",
    request_group: index, bit: 0, group: "Engine", unit: "", min: 0, max: 100, verified: true,
  }]));
  expect(saveNamedPanel("Turbo e injeção", keys)).toBe("saved");
  mount(mountDashboard);

  const panel = document.querySelector<HTMLButtonElement>(".saved-panel")!;
  expect(panel.disabled).toBe(false);
  panel.click();

  expect(document.querySelector(".saved-panel")?.getAttribute("aria-pressed")).toBe("true");
  expect(document.querySelectorAll(".value-card")).toHaveLength(keys.length);
  expect(api.setLive).toHaveBeenLastCalledWith(keys, state.polling, undefined, state.connectionId);
});

function mount(mountView: typeof mountDashboard) {
  const root = document.createElement("main");
  document.body.append(root);
  dispose = mountView(root);
  return (id: string) => root.querySelector<HTMLButtonElement>(`button[data-preset="${id}"]`)!;
}

it("opens the panel list, applies the chosen panel and gives the focus back to the button", () => {
  const button = mount(mountDashboard);
  const open = document.querySelector<HTMLButtonElement>('[data-debug-action="switch-dashboard-panel"]')!;
  const list = document.getElementById(open.getAttribute("aria-controls")!)!;
  expect(list.hidden).toBe(true);
  open.click();
  expect(list.hidden).toBe(false);
  expect(open.getAttribute("aria-expanded")).toBe("true");
  // Each panel says what it is for, in the list and beside the name of the one in use.
  expect(button("purge").textContent).toBe(t("dashboard.preset.purge.name") + t("dashboard.preset.purge.help"));

  button("purge").click();
  expect(list.hidden).toBe(true);
  expect(document.activeElement).toBe(open);
  expect(document.querySelector(".panel-now")!.textContent).toContain(t("dashboard.preset.purge.help"));
  expect(button("purge").getAttribute("aria-pressed")).toBe("true");
  expect(button("misfire").getAttribute("aria-pressed")).toBe("false");
  expect(state.liveKeys).toEqual(["rpm", "engine_load"]);

  // The panel in use: only closes the list, nothing is asked of the car.
  open.click();
  expect(document.activeElement).toBe(button("purge"));
  const calls = vi.mocked(api.setLive).mock.calls.length;
  button("purge").click();
  expect(list.hidden).toBe(true);
  expect(button("purge").getAttribute("aria-pressed")).toBe("true");
  expect(vi.mocked(api.setLive).mock.calls).toHaveLength(calls);

  open.click();
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  expect(list.hidden).toBe(true);
  expect(document.activeElement).toBe(open);
});

it("says next to the panel why a recording cannot start", () => {
  const note = () => document.querySelector<HTMLElement>("#dashboard-record-note")!;
  const record = () => document.querySelector<HTMLButtonElement>("[data-rec]")!;
  state.carSave = "saving";
  mount(mountDashboard);
  expect([record().disabled, note().hidden]).toEqual([false, true]);
  for (const [save, text] of [["pending", "carSave.pending"], ["off", "carSave.unsaved"]] as const) {
    state.carSave = save;
    emit("car-save");
    expect(record().disabled).toBe(true);
    expect([note().hidden, note().textContent]).toEqual([false, t(text)]);
  }
  state.adapter = { ...state.adapter!, transport: "Demo" };
  emit("car-save");
  expect(note().textContent).toBe(t("dashboard.demoNoRecord"));
  expect(record().getAttribute("aria-describedby")).toBe(note().id);
  state.carSave = "saving";
});

it("collapses the dashboard parameter picker on Escape after any open dialog", () => {
  mount(mountDashboard);
  const button = document.querySelector<HTMLButtonElement>('[data-debug-action="choose-dashboard-parameters"]')!;
  const picker = document.getElementById(button.getAttribute("aria-controls")!)!;
  expect(button.getAttribute("aria-expanded")).toBe("false");
  button.click();
  const input = picker.querySelector<HTMLInputElement>('input[type="search"]')!;
  expect(document.activeElement).toBe(input);
  expect(button.getAttribute("aria-expanded")).toBe("true");

  const rpm = picker.querySelector<HTMLInputElement>('[data-debug-action="dashboard-parameter-rpm"]')!;
  rpm.click();
  expect(state.liveKeys).not.toContain("rpm");

  const escape = () => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", {
    key: "Escape", bubbles: true, cancelable: true,
  }));
  const inner = document.createElement("button");
  inner.textContent = "Dialog action";
  const dialog = openModal([inner], { label: "Test dialog" });
  inner.focus();
  escape();
  // Native modal cancellation is handled by the browser. A key event from
  // this dialog must leave the inline picker open either way.
  expect(picker.hidden).toBe(false);
  dialog.close();
  picker.querySelector<HTMLInputElement>('input[type="search"]')!.focus();
  escape();
  expect(picker.hidden).toBe(true);
  expect(button.getAttribute("aria-expanded")).toBe("false");
  expect(document.activeElement).toBe(button);

  button.click();
  expect(picker.querySelector<HTMLInputElement>('[data-debug-action="dashboard-parameter-rpm"]')?.checked).toBe(false);
});

it("keeps the chosen chart preset and focus through a refresh and returns to Dashboard on a second activation", () => {
  const button = mount(mountCharts);
  expect(button("acceleration").textContent).toBe(t("charts.preset.acceleration.name"));
  button("acceleration").focus();
  button("acceleration").click();
  expect(state.chartKeys).toEqual(["rpm", "engine_load"]);
  expect(button("acceleration").getAttribute("aria-pressed")).toBe("true");
  expect(button("consumption").getAttribute("aria-pressed")).toBe("false");
  emit("live-keys");
  expect(document.activeElement).toBe(button("acceleration"));

  (document.activeElement as HTMLButtonElement).click();
  expect(state.chartKeys).toBeNull();
  expect(button("dashboard").getAttribute("aria-pressed")).toBe("true");
  expect(document.activeElement).toBe(button("acceleration"));
});
