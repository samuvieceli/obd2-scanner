// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ readPids: vi.fn(), setLinkOptimization: vi.fn() }));
vi.mock("./api", () => ({ api: mocks, events: {}, isTauri: () => false }));

import { setLang, t } from "./i18n";
import { FIRST_PROFILE, STANDARD_PROFILE, newProfile, profile, savePrefs } from "./prefs";
import { isMoving } from "./stopped";
import { pushFrame, state } from "./store";
import { carIdentified } from "./views/link-optimization";

const previous = { ...state };
let at = 0;
let connection = state.connectionId;
const drive = (speed: number) => pushFrame({ t_ms: at += 1000, values: { speed }, missing: [], deferred: [], rate_hz: 1 });
const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  vi.resetAllMocks();
  setLang("pt-BR");
  document.body.replaceChildren();
  savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE)], activeProfile: FIRST_PROFILE, linkChoices: [], linkProfiles: [] });
  Object.assign(state, {
    connection: "connected", connectionId: connection += 10, carSave: "saving", polling: false, playback: null, link: null, vehicleError: null,
    identifyingVehicle: false, recheckingVehicle: false, journeyActive: false,
    adapter: { version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial", likely_clone: false, supported_pids: [0x0d], unsupported_at: [] },
    catalog: [{ key: "speed", pid: 0x0d, min: 0, max: 255, unit: "km/h", category: "vehicle" }],
  });
});
afterEach(() => { Object.assign(state, previous); });

it("knows a moving car; one that does not report its speed counts as stopped", async () => {
  mocks.readPids.mockResolvedValueOnce({ speed: 60 });
  expect(await isMoving()).toBe(true);
  mocks.readPids.mockResolvedValueOnce({ speed: 0 });
  expect(await isMoving()).toBe(false);
  mocks.readPids.mockRejectedValueOnce(new Error("NO DATA"));
  expect(await isMoving()).toBe(false);
});

it("connecting while moving shows only the notice, and a traffic light does not open the window", async () => {
  mocks.readPids.mockResolvedValue({ speed: 60 });
  carIdentified();
  await settle();
  expect(document.body.textContent).toContain(t("linkOpt.ask.notice"));
  drive(0);
  drive(0);
  await settle();
  expect(document.querySelector("dialog")).toBeNull();
});

it("a trip in progress also gets only the notice, even with the car stopped", async () => {
  mocks.readPids.mockResolvedValue({ speed: 0 });
  state.journeyActive = true;
  carIdentified();
  await settle();
  expect(document.querySelector("dialog")).toBeNull();
  expect(document.body.textContent).toContain(t("linkOpt.ask.notice"));
});

it("shows only a notice after \"Decide later\", which still opens the question", async () => {
  expect(profile().id).not.toBe(STANDARD_PROFILE);
  mocks.readPids.mockResolvedValue({ speed: 0 });
  const press = (label: string) => [...document.querySelectorAll("button")].reverse().find((b) => b.textContent === label)!.click();
  carIdentified();
  await settle();
  expect(document.querySelector("dialog")).not.toBeNull();
  press(t("linkOpt.ask.later"));
  expect(document.querySelector("dialog")).toBeNull();

  state.connectionId += 1;
  carIdentified();
  await settle();
  expect(document.querySelector("dialog")).toBeNull();
  expect(document.body.textContent).toContain(t("linkOpt.ask.notice"));
  press(t("linkOpt.ask.options"));
  expect(document.querySelector("dialog")).not.toBeNull();
});
