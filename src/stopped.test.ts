// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ readPids: vi.fn(), setLinkOptimization: vi.fn() }));
vi.mock("./api", () => ({ api: mocks, events: {}, isTauri: () => false }));

import { setLang, t } from "./i18n";
import { FIRST_PROFILE, STANDARD_PROFILE, newProfile, profile, savePrefs } from "./prefs";
import { whenStopped } from "./stopped";
import { pushFrame, state } from "./store";
import { carIdentified } from "./views/link-optimization";

const previous = { ...state };
let at = 0;
const drive = (speed: number) => pushFrame({ t_ms: at += 1000, values: { speed }, missing: [], deferred: [], rate_hz: 1 });
const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  vi.resetAllMocks();
  setLang("pt-BR");
  document.body.replaceChildren();
  savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE)], activeProfile: FIRST_PROFILE, linkChoices: [], linkProfiles: [] });
  Object.assign(state, {
    connection: "connected", connectionId: state.connectionId + 1, carSave: "saving", polling: false, playback: null, link: null, vehicleError: null,
    identifyingVehicle: false, recheckingVehicle: false,
    adapter: { version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial", likely_clone: false, supported_pids: [0x0d], unsupported_at: [] },
    catalog: [{ key: "speed", pid: 0x0d, min: 0, max: 255, unit: "km/h", category: "vehicle" }],
  });
});
afterEach(() => { Object.assign(state, previous); });

it("asks a stopped car right away and also one that does not report its speed", async () => {
  const ask = vi.fn();
  mocks.readPids.mockResolvedValueOnce({ speed: 0 });
  await whenStopped(() => true, ask);
  mocks.readPids.mockRejectedValueOnce(new Error("NO DATA"));
  await whenStopped(() => true, ask);
  expect(ask).toHaveBeenCalledTimes(2);
});

it("waits for a moving car to stop, and gives up when the car changes", async () => {
  const ask = vi.fn();
  let same = true;
  mocks.readPids.mockResolvedValue({ speed: 60 });
  await whenStopped(() => same, ask);
  drive(40);
  expect(ask).not.toHaveBeenCalled();
  drive(0);
  drive(0);
  expect(ask).toHaveBeenCalledTimes(1);

  await whenStopped(() => same, ask);
  same = false;
  drive(0);
  expect(ask).toHaveBeenCalledTimes(1);
});

it("shows only a notice after \"Decide later\", which still opens the question", async () => {
  expect(profile().id).not.toBe(STANDARD_PROFILE);
  mocks.readPids.mockResolvedValue({ speed: 0 });
  const press = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!.click();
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
