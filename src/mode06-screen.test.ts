// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, type TestResult } from "./api";
import { setLang, t } from "./i18n";
import { state } from "./store";
import { mount } from "./views/diagnostics";
import { diagnosticParameterMode } from "./views/parameter-modes";

const passed: TestResult = {
  mid: 1, tid: 7, uas_id: 1, value: 5, min: 0, max: 10,
  unit: "", scaled: true, passed: true, group: "o2_sensor", index: 1, test: null,
};
const failed: TestResult = { ...passed, tid: 8, value: 11, passed: false, completed: true };
const pending: TestResult = { ...passed, tid: 9, value: 0, max: 0, completed: false };

beforeEach(() => {
  setLang("pt-BR");
  state.connection = "connected";
  state.adapter = {
    version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial",
    likely_clone: false, supported_pids: [], unsupported_at: [],
  };
});

afterEach(() => {
  state.connection = "disconnected";
  state.adapter = null;
  state.mode06 = null;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

function testsSection(tests: TestResult[]): HTMLElement {
  state.mode06 = tests;
  const root = document.createElement("div");
  const dispose = mount(root);
  dispose?.();
  return [...root.querySelectorAll("section")].find((section) => section.querySelector("h2")?.textContent === t("mode06.title"))!;
}

it("shows a neutral pending count when the central has only unfinished tests", () => {
  const section = testsSection([pending, { ...pending, tid: 10, passed: false }]);
  expect(section.textContent).toContain("2 testes não concluídos.");
  expect(section.querySelector(".ok-text, .warn-text, .row-fail")).toBeNull();
  expect([...section.querySelectorAll("tbody .badge")].map((badge) => badge.textContent)).toEqual([
    t("mode06.notRun"), t("mode06.notRun"),
  ]);
});

it("keeps a real failure and excludes unfinished tests from the total", () => {
  const section = testsSection([passed, pending, failed]);
  expect(section.querySelector(".warn-text")?.textContent).toBe("1 de 2 testes concluídos fora do limite.");
  expect(section.textContent).toContain("1 teste não concluído.");
  expect(section.querySelectorAll("tbody .row-fail")).toHaveLength(1);
  expect(section.querySelector("tbody .row-fail .badge")?.textContent).toBe(t("mode06.failed"));
});

it("counts completed tests and preserves legacy results without the completion field", () => {
  const section = testsSection([passed, { ...passed, tid: 8, completed: true }]);
  expect(section.querySelector(".ok-text")?.textContent).toBe("2 testes concluídos dentro do limite.");
  expect(section.textContent).not.toContain("não concluído");
});

it("uses the same status for tests read from the parameter picker", async () => {
  vi.spyOn(api, "readMode06").mockResolvedValue([pending, failed, passed]);
  const view = diagnosticParameterMode("tests");
  document.body.append(view);
  view.querySelector("button")?.click();
  await vi.waitFor(() => expect(view.querySelectorAll("tbody tr")).toHaveLength(3));
  expect([...view.querySelectorAll("tbody tr")].map((row) => row.lastElementChild?.textContent)).toEqual([
    t("mode06.notRun"), t("mode06.failed"), t("mode06.passed"),
  ]);
});

it("ignores late results when the transport id is reused by another vehicle", async () => {
  const root = document.createElement("div");
  document.body.append(root);
  const dispose = mount(root);
  let complete!: (tests: TestResult[]) => void;
  const pending = new Promise<TestResult[]>(resolve => { complete = resolve; });
  vi.spyOn(api, "readMode06").mockReturnValueOnce(pending).mockResolvedValue([passed]);
  const read = [...root.querySelectorAll("button")].find(b => b.textContent === t("mode06.read"))!;
  read.click();
  state.linkRevision++;
  state.mode06 = [passed];
  complete([failed]);
  await vi.waitFor(() => expect(read.disabled).toBe(false));
  expect(state.mode06).toEqual([passed]);
  state.mode06 = null;
  read.click();
  await vi.waitFor(() => expect(state.mode06).toEqual([passed]));
  dispose?.();
});

it("keeps only the latest request per diagnostic type and invalidates all on clearing", async () => {
  const { diagnosticRequest, invalidateDiagnostics } = await import("./reading-context");
  const tests = diagnosticRequest("mode06");
  const freeze = diagnosticRequest("freeze");
  const codes = diagnosticRequest("dtcs");
  const newer = diagnosticRequest("mode06");
  expect(tests()).toBe(false);
  expect([freeze(), codes(), newer()]).toEqual([true, true, true]);
  invalidateDiagnostics();
  expect([freeze(), codes(), newer()]).toEqual([false, false, false]);
});

it("clears rendered results on a vehicle change without remounting the screen", async () => {
  const { resetLiveData } = await import("./store");
  state.mode06 = [failed];
  const root = document.createElement("div");
  document.body.append(root);
  const dispose = mount(root);
  expect(root.querySelector(".row-fail")).toBeTruthy();
  resetLiveData();
  expect(root.querySelector(".row-fail")).toBeNull();
  dispose?.();
});

it("marks a passed test close to its limit and draws where each value sits", () => {
  const close: TestResult = { ...passed, tid: 11, value: 9.5, completed: true, min_open: false, max_open: false };
  const section = testsSection([passed, close]);
  expect(section.textContent).toContain("1 teste aprovado está perto do limite.");
  const badges = [...section.querySelectorAll("tbody .badge-warn")].map((badge) => badge.textContent);
  expect(badges).toEqual([t("mode06.nearLimit")]);
  const bars = [...section.querySelectorAll<HTMLElement>("tbody .m06-bar")];
  expect(bars.map((bar) => (bar.firstElementChild as HTMLElement).style.left)).toEqual(["50%", "95%"]);
  expect(bars[1].classList.contains("near")).toBe(true);
  expect(bars[1].getAttribute("aria-label")).toBe(t("mode06.marginBar", { pos: 95 }));
});
