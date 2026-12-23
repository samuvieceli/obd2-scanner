// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { api, type Session } from "./api";
import type { HistoryEntry } from "./history";
import { t } from "./i18n";
import { saveUnits } from "./units";
import { state } from "./store";
import { mount } from "./views/charts";

vi.mock("./plot-size", () => ({
  responsivePlot: (_slot: HTMLElement, _opts: unknown, data: unknown) => ({
    data, over: document.createElement("div"), destroy() {}, setData() {}, redraw() {}, setScale() {},
  }),
}));

const archive: HistoryEntry = {
  id: "session:11111111-1111-4111-8111-111111111111", kind: "session",
  vehicle: { vin: null, profileId: "car", profileName: "A", timeZone: null, demo: false },
  startedAtUnixMs: 0, endedAtUnixMs: 2000, durationMs: 2000,
  saved: false, revision: 1, derivedReady: true, markdownSizes: { direct: 0 },
};

function session(end: number, adapter = "test"): Session {
  return {
    format_version: 2, app_version: "test", started_at_unix_ms: 0, adapter, protocol: "",
    vehicle: { vin: null, calibration_id: null, ecu_name: null }, pids: [],
    frames: [0, end].map((t_ms) => ({ t_ms, values: { speed: t_ms / 100 } })),
  };
}

let dispose: (() => void) | undefined;
function open(item?: HistoryEntry, adapter?: string) {
  state.viewSession = { name: item ? "A" : "B.json", session: session(item ? 2000 : 1000, adapter), archive: item };
  vi.spyOn(api, "historyExportExcerpt").mockResolvedValue(undefined);
  vi.spyOn(api, "pickExport").mockResolvedValue("out");
  dispose = mount(document.body);
  return Array.from(document.querySelectorAll("button")).find(b => b.textContent === t("charts.exportExcerpt"))!;
}

afterEach(() => {
  dispose?.();
  dispose = undefined;
  saveUnits({ consumption: "km/L" });
  state.viewSession = null;
  state.recording.lastFrames = 0;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

it.each([true, false])("converts individual samples before aggregating, archived=%s", async archived => {
  saveUnits({ consumption: "km/L" });
  const data = session(2000);
  data.frames = [40, 44].map((speed, i) => ({ t_ms: i * 2000, values: { speed, fuel_rate: 4 } }));
  state.viewSession = { name: "trip", session: data, archive: archived ? archive : undefined };
  let finish!: () => void;
  const gate = new Promise<void>(resolve => { finish = resolve; });
  vi.spyOn(api, "historyReadReport").mockImplementation(async () => {
    await gate;
    return { ...data, frames: 2, marks: [], duration_s: 2, events: [], diagnostics: [], charts: [], findings: [],
      stats: [{ key: "calc_economy", unit: "km/L", count: 2, min: 10, max: 11, avg: 10.5, median: 10.5, std_dev: 0.5, p05: 10.05, p95: 10.95 }] };
  });
  dispose = mount(document.body);
  const card = () => [...document.querySelectorAll(".chart-card")].find(e => e.querySelector(".chart-title")?.textContent?.includes("km/L") || e.querySelector(".chart-title")?.textContent?.includes("L/100 km"));
  const row = (i: number) => [...(card()?.querySelectorAll("tbody tr")[i]?.querySelectorAll("td") ?? [])].map(cell => cell.textContent?.replace(".", ","));
  await vi.waitFor(() => expect(card()).toBeDefined());
  saveUnits({ consumption: "L/100km" });
  finish();
  const expected = ["2", "9,09", "10,00", "9,55", "9,55", "0,45", "9,14", "9,95"];
  await vi.waitFor(() => expect(row(1)).toEqual(expected));
  expect(row(0)).toEqual(expected);
  document.querySelector<HTMLButtonElement>(`button[aria-label="${t("charts.zoomIn")}"]`)!.click();
  await vi.waitFor(() => expect(row(0)[0]).toBe("1"));
  expect(row(0)[5]).toBe("0,00");
  expect(row(1)).toEqual(expected);
  saveUnits({ consumption: "km/L" });
  await vi.waitFor(() => expect(row(1)[3]).toBe("10,50"));
});

it.each([0, 10])("never substitutes the last %i frames for the external recording", lastFrames => {
  state.recording.lastFrames = lastFrames;
  const button = open();
  expect(button.disabled).toBe(true);
  button.click();
  expect(api.pickExport).not.toHaveBeenCalled();
});

it.each(["csv", "csv_br", "json", "md"])("exports only the displayed archive range as %s", async format => {
  const button = open(archive);
  document.querySelector<HTMLSelectElement>(".chart-tools select")!.value = format;
  button.click();
  await vi.waitFor(() => expect(button.disabled).toBe(false));
  expect(api.historyExportExcerpt).toHaveBeenCalledExactlyOnceWith(archive.id, format, "out", 0, 2000, true);
});

it.each(["replace", "leave", "cancel"])("abandons the pending export on %s", async action => {
  const button = open(archive);
  vi.mocked(api.pickExport).mockImplementationOnce(async () => {
    if (action === "replace") state.viewSession = { name: "B", session: session(1000) };
    if (action === "leave") { dispose?.(); dispose = undefined; }
    return action === "cancel" ? null : "out";
  });
  button.click();
  expect(api.pickExport).toHaveBeenCalledOnce();
  await vi.waitFor(() => expect(button.classList.contains("busy")).toBe(false));
  expect(api.historyExportExcerpt).not.toHaveBeenCalled();
});

it("blocks an archived demo recording even after disconnect", () => {
  expect(open(archive, "Demo").disabled).toBe(true);
});

it("keeps the marking and export tools folded, with the zoom always in view", () => {
  const button = open(archive);
  const tools = document.querySelector<HTMLDetailsElement>("details.chart-tools")!;
  expect(tools.open).toBe(false);
  expect(tools.contains(button)).toBe(true);
  expect(tools.textContent).toContain(t("charts.addMarker"));
  expect(tools.querySelector(".chart-range")).toBeNull();
  expect(document.querySelector(".chart-range")!.textContent).toContain(t("charts.fullRecording"));
});

it("offers no marker for a file from outside the history", () => {
  open();
  expect(document.querySelector("details.chart-tools")!.textContent).not.toContain(t("charts.addMarker"));
});
