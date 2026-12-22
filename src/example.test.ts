// @vitest-environment happy-dom
import { beforeEach, expect, it, vi } from "vitest";
import type { Session } from "./api";

const EXAMPLE = {
  format_version: 3, app_version: "1", started_at_unix_ms: 1, adapter: "Example (Demo)", protocol: "",
  vehicle: { vin: null, calibration_id: null, ecu_name: null }, pids: [],
  frames: [{ t_ms: 0, values: { rpm: 800 } }, { t_ms: 1000, values: { rpm: 900 } }],
} as Session;

const calls = vi.hoisted(() => [] as string[]);
vi.mock("./api", () => ({
  isTauri: () => false,
  api: new Proxy({}, {
    get: (_t, name: string) => (...args: unknown[]) => {
      calls.push(name);
      if (name === "exampleRecording") return Promise.resolve(EXAMPLE);
      if (name === "exampleReport") {
        expect(args).toEqual(["pt-BR"]);
        return Promise.resolve({ ...EXAMPLE, duration_s: 1, frames: 2, marks: [], events: [], diagnostics: [], stats: [], findings: [], charts: [] });
      }
      return Promise.resolve([]);
    },
  }),
}));

import { setLang } from "./i18n";
import { stopPlayback } from "./playback";
import { recordingIsDemo } from "./recording-owner";
import { state } from "./store";
import { exampleButton, exampleReportButton, isExample } from "./views/example";

beforeEach(() => {
  setLang("pt-BR");
  stopPlayback();
  calls.length = 0;
  document.body.replaceChildren();
});

it("replays the example, which can never be exported or imported", async () => {
  const btn = exampleButton();
  document.body.append(btn);
  btn.click();
  await vi.waitFor(() => expect(state.playback).not.toBeNull());
  expect(isExample(state.playback!.session)).toBe(true);
  expect(recordingIsDemo(state.playback!.session)).toBe(true);
  expect(isExample({ adapter: "ELM327 v1.5 (Demo)" })).toBe(false);
  expect(calls.filter((name) => /save|export|import|record(?!ing$)/i.test(name))).toEqual([]);
});

it("shows the example report only for reading, saying it is a made-up car", async () => {
  const btn = exampleReportButton("btn");
  document.body.append(btn);
  btn.click();
  await vi.waitFor(() => expect(document.querySelector(".report-frame")).not.toBeNull());
  const frame = document.querySelector<HTMLIFrameElement>(".report-frame")!;
  expect(frame.getAttribute("srcdoc") ?? frame.srcdoc).toContain("carro fictício");
  expect([...document.querySelectorAll(".report-bar button")].filter((b) => !(b as HTMLElement).hidden).map((b) => b.textContent)).toEqual(["Fechar"]);
});
