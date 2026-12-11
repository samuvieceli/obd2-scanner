// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { t } from "./i18n";
import { saveNamedPanel } from "./prefs";
import { emit, setChartKeys, setDashboardPanel, state } from "./store";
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
  expect(api.setLive).toHaveBeenLastCalledWith(keys, state.polling);
});

function mount(mountView: typeof mountDashboard) {
  const root = document.createElement("main");
  document.body.append(root);
  dispose = mountView(root);
  return (id: string) => root.querySelector<HTMLButtonElement>(`button[data-preset="${id}"]`)!;
}

it("keeps the selected dashboard preset and keyboard focus when presets share all their signals", () => {
  const button = mount(mountDashboard);
  expect(button("purge").textContent).toBe(t("dashboard.preset.purge.name"));
  button("purge").focus();
  button("purge").click();
  expect(button("purge").getAttribute("aria-pressed")).toBe("true");
  expect(button("misfire").getAttribute("aria-pressed")).toBe("false");
  expect(document.activeElement).toBe(button("purge"));
  expect(state.liveKeys).toEqual(["rpm", "engine_load"]);

  (document.activeElement as HTMLButtonElement).click();
  expect(button("full").getAttribute("aria-pressed")).toBe("true");
  expect(button("purge").getAttribute("aria-pressed")).toBe("false");
  expect(document.activeElement).toBe(button("purge"));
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
