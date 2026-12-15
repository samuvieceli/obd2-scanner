// @vitest-environment happy-dom
// The Performance screen with stored results of several cars and of older versions.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { setLang } from "./i18n";
import { loadPerfResults, savePerfResults, type PerfResult } from "./perf";
import { newProfile, savePrefs } from "./prefs";
import { pushFrame, state } from "./store";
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

it("opens with a result of an unknown test and keeps it stored", () => {
  savePerfResults([run("a", 20, "discontinued"), run("a", 21)]);
  const root = document.createElement("div");
  document.body.append(root);
  expect(() => (stop = mount(root))).not.toThrow();
  expect(loadPerfResults().some((r) => (r.test as string) === "discontinued")).toBe(true);
});
