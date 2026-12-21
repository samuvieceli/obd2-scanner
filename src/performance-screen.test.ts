// @vitest-environment happy-dom
// The Performance screen with stored results of several cars and of older versions.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { setLang, t } from "./i18n";
import { loadPerfResults, savePerfResults, type PerfResult } from "./perf";
import { newProfile, savePrefs } from "./prefs";
import { saveUnits } from "./units";
import { emit, hasActiveTest, pushFrame, state } from "./store";
import { mount } from "./views/performance";

const run = (profileId: string, at: number, test = "0-100") => ({ profileId, at, test, timeS: 8, distanceM: 100, sampleHz: 10, avgG: 0.3 }) as PerfResult;
let stop: (() => void) | undefined;
beforeEach(() => {
  setLang("pt-BR");
  localStorage.clear();
  const a = newProfile("A", "a");
  a.perfTest = "0-100";
  savePrefs({ profiles: [a, newProfile("B", "b")], activeProfile: "a" });
  Object.assign(state, { connection: "connected", carSave: "saving", polling: true, playback: null });
  vi.spyOn(api, "setLive").mockResolvedValue(undefined as never);
  vi.spyOn(api, "performanceEvent").mockResolvedValue(undefined as never);
});
afterEach(() => {
  stop?.();
  stop = undefined;
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

it.each(["link", "car-save"] as const)("rolls back a pending precision request after %s changes", async (event) => {
  stop = mount(document.body);
  await Promise.resolve();
  const precision = [...document.querySelectorAll("button")].find(b => b.textContent === t("perf.preciseOnce"))!;
  let finish!: () => void;
  vi.mocked(api.setLive).mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  precision.click();
  expect(precision.disabled).toBe(true);
  try {
    if (event === "link") state.link = { state: "recovering" } as NonNullable<typeof state.link>;
    emit(event);
    finish();
    await vi.waitFor(() => expect(precision.disabled).toBe(false));
    expect(precision.textContent).toBe(t("perf.preciseOnce"));
    expect(vi.mocked(api.setLive).mock.calls.at(-1)?.[2]).toBe("performance");
  } finally {
    state.link = null;
  }
});

it("a new result of one car drops the oldest stored result, not the newest of another car", async () => {
  savePerfResults([...Array.from({ length: 299 }, (_, i) => run("a", i + 1)), run("b", 300)]);
  const root = document.createElement("div");
  document.body.append(root);
  stop = mount(root);
  await Promise.resolve();
  for (let t_ms = 0; t_ms <= 16000; t_ms += 200) {
    pushFrame({ t_ms, values: { speed: Math.max(0, (t_ms - 3100) / 100) }, deferred: [], missing: [], rate_hz: 5 } as never);
  }
  const after = loadPerfResults();
  expect(after).toHaveLength(300);
  expect(after.some((r) => r.profileId === "b")).toBe(true);
  expect(after.some((r) => r.at === 1)).toBe(false);
  expect(after.at(-1)?.profileId).toBe("a");
});

it("keeps a run on rename, switches history and test on car change, and updates units", () => {
  const a = newProfile("Car A", "a");
  const b = newProfile("Car B", "b");
  b.perfTest = "40-80";
  savePrefs({ profiles: [a, b] });
  savePerfResults([run("a", 1), run("b", 2, "40-80")]);
  stop = mount(document.body);
  for (let t_ms = 0; t_ms <= 5000; t_ms += 200) {
    pushFrame({ t_ms, values: { speed: Math.max(0, (t_ms - 3100) / 100) }, deferred: [], missing: [], rate_hz: 5 } as never);
  }
  expect(hasActiveTest()).toBe(true);
  savePrefs({ profiles: [{ ...a, name: "Renamed" }, b] });
  emit("profile");
  expect(document.body.textContent).toContain("Renamed");
  expect(hasActiveTest()).toBe(true);
  savePrefs({ activeProfile: "b" });
  emit("profile");
  expect(hasActiveTest()).toBe(false);
  expect(document.body.textContent).toContain("Car B");
  expect(document.querySelector("tbody")?.textContent).toContain("40–80");
  expect(document.querySelectorAll<HTMLInputElement>("[name=perf-test]")[2].checked).toBe(true);
  saveUnits({ speed: "mph" });
  expect(document.querySelector(".perf-live .unit")?.textContent).toContain("mph");
  expect(document.querySelector(".perf-card h2")?.textContent).toContain("mph");
  expect(document.querySelector("tbody")?.textContent).toContain("mph");
  saveUnits({ speed: "km/h" });
});

it("opens with a result of an unknown test and keeps it stored", () => {
  savePerfResults([run("a", 20, "discontinued"), run("a", 21)]);
  const root = document.createElement("div");
  document.body.append(root);
  expect(() => (stop = mount(root))).not.toThrow();
  expect(loadPerfResults().some((r) => (r.test as string) === "discontinued")).toBe(true);
});
