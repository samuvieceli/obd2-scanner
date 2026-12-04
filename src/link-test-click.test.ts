import { afterEach, expect, it, vi } from "vitest";
import { api, events, type AdapterInfo, type LinkTestReport, type OptimizationUpdate } from "./api";
import { adapterKey, linkChoiceFor, profileFromTest, STANDARD_RULE, withLinkChoice } from "./linkprofile";
import { parsePrefs, prefs, profile, savePrefs } from "./prefs";
import { state } from "./store";
import { applyLinkProfile, linkStatus, listenLinkOptimization, openLinkTest } from "./views/link-optimization";

// A fake page: the test only needs to know how often the measuring starts.
const fake = () => ({
  children: [] as unknown[],
  disabled: false,
  hidden: false,
  textContent: "",
  append(...c: unknown[]) { this.children.push(...c); },
  showModal() {},
  close() {},
  remove() {},
  focus() {},
});
vi.mock("./ui", async (original) => ({
  ...await original<typeof import("./ui")>(),
  h: vi.fn(() => fake()),
  button: vi.fn(() => fake()),
  clear: vi.fn(),
  toast: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(async () => true) }));

const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Demo",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};
const short = { shortGroups: true, responseCount: false };
const update = (wanted: OptimizationUpdate["wanted"], order = 1): OptimizationUpdate => ({
  connectionId: state.connectionId, linkRevision: state.linkRevision, update: order,
  wanted, active: wanted, reason: null,
});
const report = {
  standard: { readingsPerS: 80 }, optimized: null, gainPercent: null, reason: null,
  recommended: { shortGroups: false, responseCount: false },
} as unknown as LinkTestReport;

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("a second click on Test my connection does not queue a second measurement", async () => {
  vi.stubGlobal("document", { body: fake() });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter };
  state.connectionId = 3;
  state.recording.recording = false;
  state.journeyActive = false;
  let finish!: (r: LinkTestReport) => void;
  const run = vi.spyOn(api, "testLinkSpeed").mockImplementation(() => new Promise((ok) => (finish = ok)));
  await openLinkTest();
  await openLinkTest();
  expect(run).toHaveBeenCalledTimes(1);
  finish(report);
  await new Promise((ok) => setTimeout(ok, 0));
  // After it ends, a new test is allowed again.
  await openLinkTest();
  expect(run).toHaveBeenCalledTimes(2);
  finish(report);
  await new Promise((ok) => setTimeout(ok, 0));
});

it("does not save a link test after the same connection reconnects", async () => {
  vi.stubGlobal("document", { body: fake() });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 4;
  state.linkRevision = 1;
  const before = prefs().linkProfiles;
  let finish!: (r: LinkTestReport) => void;
  vi.spyOn(api, "testLinkSpeed").mockImplementation(() => new Promise((ok) => (finish = ok)));
  await openLinkTest();
  state.linkRevision++;
  finish(report);
  await new Promise((ok) => setTimeout(ok, 0));
  expect(prefs().linkProfiles).toBe(before);
});

it("keeps the selected connection profile selected after retesting it", async () => {
  vi.stubGlobal("document", { body: fake() });
  vi.stubGlobal("localStorage", { setItem: vi.fn() });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 5;
  const tested = { ...report, recommended: short };
  const old = profileFromTest(tested, adapterKey(state.adapter), profile(), 1);
  savePrefs({ linkProfiles: [old], linkChoices: withLinkChoice([], old.carProfile, old.adapter, old.id) });
  vi.spyOn(api, "testLinkSpeed").mockResolvedValue(tested);
  vi.spyOn(api, "setLinkOptimization").mockResolvedValue(update(short));
  await openLinkTest();
  await new Promise((ok) => setTimeout(ok, 0));
  expect(prefs().linkProfiles).toHaveLength(1);
  const choice = linkChoiceFor(prefs().linkChoices, old.carProfile, old.adapter);
  expect(choice).toBe(prefs().linkProfiles[0].id);
  expect(choice).not.toBe(old.id);
});

it("persists and applies the Complete winner even when Standard had been selected", async () => {
  vi.stubGlobal("document", { body: fake() });
  const setItem = vi.fn();
  vi.stubGlobal("localStorage", { setItem });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 6;
  const key = adapterKey(state.adapter);
  const car = profile().id;
  savePrefs({ linkProfiles: [], linkChoices: withLinkChoice([], car, key, "standard") });
  const recommended = { shortGroups: true, responseCount: false };
  const round = { readingsPerS: 125, medianMs: 12, p95Ms: 15, requests: 100, failures: 0 };
  const scenarios: LinkTestReport["scenarios"] = [{ name: "fast", pids: [0x0C, 0x0D], candidates: [
    { rule: { shortGroups: false, responseCount: false }, round, reason: null },
    { rule: recommended, round, reason: null },
    { rule: { shortGroups: false, responseCount: true }, round, reason: null },
    { rule: { shortGroups: true, responseCount: true }, round, reason: null },
  ] }];
  const test = vi.spyOn(api, "testLinkSpeed").mockResolvedValue({ ...report, recommended, scenarios });
  const apply = vi.spyOn(api, "setLinkOptimization").mockResolvedValue(update(recommended));
  await openLinkTest("complete");
  await vi.waitFor(() => expect(apply).toHaveBeenCalledWith(6, state.linkRevision, recommended));
  expect(test).toHaveBeenCalledWith(6, state.linkRevision, "complete");
  const saved = parsePrefs(JSON.parse(setItem.mock.calls.at(-1)![1]));
  expect(saved.linkProfiles[0].rule).toEqual(recommended);
  expect(saved.linkProfiles[0].scenarios).toEqual(scenarios);
  expect(linkChoiceFor(saved.linkChoices, car, key)).toBe("auto");
});

it("applies Standard last when an optimized validation is already in flight", async () => {
  vi.stubGlobal("localStorage", { setItem: vi.fn() });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 8;
  state.linkRevision = 1;
  const saved = profileFromTest({ ...report, recommended: short }, adapterKey(state.adapter), profile(), 1);
  savePrefs({ linkProfiles: [saved], linkChoices: [] });
  let finish!: (result: OptimizationUpdate) => void;
  const send = vi.spyOn(api, "setLinkOptimization")
    .mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }))
    .mockResolvedValueOnce(update(STANDARD_RULE, 2));
  const checking = applyLinkProfile();
  await vi.waitFor(() => expect(send).toHaveBeenCalledWith(8, 1, short));
  savePrefs({ linkChoices: withLinkChoice([], saved.carProfile, saved.adapter, "standard") });
  const standard = applyLinkProfile();
  finish(update(short));
  await Promise.all([checking, standard]);
  expect(send).toHaveBeenLastCalledWith(8, 1, STANDARD_RULE);
  expect(linkStatus()?.active).toEqual(STANDARD_RULE);
});

it("ignores an older result and events from the previous link revision", async () => {
  vi.stubGlobal("localStorage", { setItem: vi.fn() });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 9;
  state.linkRevision = 1;
  const saved = profileFromTest({ ...report, recommended: short }, adapterKey(state.adapter), profile(), 1);
  savePrefs({ linkProfiles: [saved], linkChoices: [] });
  let event!: (result: OptimizationUpdate) => void;
  vi.spyOn(events, "linkOptimization").mockImplementation(async (callback) => {
    event = callback;
    return () => {};
  });
  await listenLinkOptimization();
  let finish!: (result: OptimizationUpdate) => void;
  const send = vi.spyOn(api, "setLinkOptimization")
    .mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
  const checking = applyLinkProfile();
  await vi.waitFor(() => expect(send).toHaveBeenCalled());
  event({ ...update(short, 2), active: STANDARD_RULE, reason: "fallback" });
  finish(update(short));
  await checking;
  expect(linkStatus()?.active).toEqual(STANDARD_RULE);
  const stale = update(short, 3);
  state.linkRevision++;
  event(stale);
  expect(linkStatus()).toBeNull();
});

it("does not activate a winner if the preferences cannot be saved", async () => {
  vi.stubGlobal("document", { body: fake() });
  vi.stubGlobal("localStorage", { setItem: () => { throw new Error("full"); } });
  state.connection = "connected";
  state.carSave = "saving";
  state.adapter = { ...adapter, transport: "COM3" };
  state.connectionId = 7;
  const previous = prefs();
  vi.spyOn(api, "testLinkSpeed").mockResolvedValue({ ...report, recommended: { shortGroups: true, responseCount: false } });
  const apply = vi.spyOn(api, "setLinkOptimization");
  await openLinkTest("complete");
  await new Promise((ok) => setTimeout(ok, 0));
  expect(prefs()).toBe(previous);
  expect(apply).not.toHaveBeenCalled();
});
