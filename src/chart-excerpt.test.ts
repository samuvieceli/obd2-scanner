// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { api, type Session } from "./api";
import type { HistoryEntry } from "./history";
import { t } from "./i18n";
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
  vi.spyOn(api, "exportLastExcerpt").mockResolvedValue(null);
  vi.spyOn(api, "historyExportExcerpt").mockResolvedValue(undefined);
  vi.spyOn(api, "pickExport").mockResolvedValue("out");
  dispose = mount(document.body);
  return Array.from(document.querySelectorAll("button")).find(b => b.textContent === t("charts.exportExcerpt"))!;
}

afterEach(() => {
  dispose?.();
  dispose = undefined;
  state.viewSession = null;
  state.recording.lastFrames = 0;
  document.body.replaceChildren();
  vi.restoreAllMocks();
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
  document.querySelector<HTMLSelectElement>(".chart-range select")!.value = format;
  button.click();
  await vi.waitFor(() => expect(button.disabled).toBe(false));
  expect(api.historyExportExcerpt).toHaveBeenCalledExactlyOnceWith(archive.id, format, "out", 0, 2000, true);
  expect(api.exportLastExcerpt).not.toHaveBeenCalled();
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
  expect(api.exportLastExcerpt).not.toHaveBeenCalled();
});

it("blocks an archived demo recording even after disconnect", () => {
  expect(open(archive, "Demo").disabled).toBe(true);
});
