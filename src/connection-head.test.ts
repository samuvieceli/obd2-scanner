// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const connect = vi.hoisted(() => vi.fn());
vi.mock("./api", () => ({
  api: new Proxy({}, { get: (_, key) => key === "connect" ? connect : () => Promise.resolve(undefined) }),
  events: {}, isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

import { setLang, t } from "./i18n";
import { FIRST_PROFILE, newProfile, savePrefs } from "./prefs";
import { emit, state } from "./store";
import { errorParts } from "./ui";
import { connectOnStart, markDisconnected, mount } from "./views/connection";
import { acceptSafety } from "./safety";

const settle = () => new Promise((r) => setTimeout(r, 0));
const adapter = { transport: "COM3", supported_pids: [], unsupported_at: [], likely_clone: false, version: "", protocol: "", protocol_number: "" };
let root: HTMLElement;

beforeEach(() => {
  localStorage.clear();
  document.body.replaceChildren(root = document.createElement("div"));
  setLang("pt-BR");
  markDisconnected();
  acceptSafety();
  savePrefs({ autoConnect: true, profiles: [newProfile("Onix da Ana", FIRST_PROFILE)], activeProfile: FIRST_PROFILE });
  localStorage.setItem("connectionForm", JSON.stringify({ kind: "tcp", host: "192.168.0.10", tcpPort: 35000 }));
  localStorage.setItem("lastConnected", "tcp:192.168.0.10:35000");
});
afterEach(() => markDisconnected());

it("asks for the adapter while disconnected and is about the car once connected", () => {
  const stop = mount(root);
  const title = () => root.querySelector("h1")!.textContent;
  expect(title()).toBe(t("connection.title"));
  expect(root.textContent).toContain(t("firstSteps.demo"));

  state.connection = "connected";
  state.adapter = adapter;
  state.carSave = "pending";
  emit("connection");
  expect(title()).toBe(t("connection.connectedCar"));
  expect(root.textContent).not.toContain(t("connection.intro"));
  expect(root.textContent).not.toContain(t("firstSteps.demo"));
  expect(root.textContent).not.toContain(t("firstSteps.example"));
  expect(root.textContent).toContain(t("firstSteps.codesCar"));

  state.carSave = "saving";
  emit("car-save");
  expect(title()).toBe("Onix da Ana");
  // A car the person chose not to save is not called by another car's name.
  state.carSave = "off";
  emit("car-save");
  expect(title()).toBe(t("connection.connectedCar"));
  stop();
});

it("splits the technical part from the message", () => {
  const wifi = errorParts({ code: "wifi_unreachable", message: "os error 10060" });
  expect(wifi.detail).toBe("os error 10060");
  expect(wifi.text).not.toContain("os error");
  expect(wifi.text).not.toMatch(/\(\s*\)/);
  expect(errorParts({ code: "connection", message: "refused" })).toEqual({ text: "Não foi possível conectar.", detail: "refused" });
  // Nothing technical inside: no empty detail to open.
  expect(errorParts({ code: "timeout", message: "x" })).toEqual({ text: t("errors.timeout"), detail: "" });
  expect(errorParts("solto")).toEqual({ text: "solto", detail: "" });
});

it("shows a failure once: on the screen when it is open, as a message elsewhere", async () => {
  connect.mockRejectedValue({ code: "wifi_unreachable", message: "os error 10060" });
  const text = errorParts({ code: "wifi_unreachable", message: "" }).text;
  const toasts = () => [...document.querySelectorAll(".toast")].filter((e) => e.textContent?.includes(text)).length;
  const stop = mount(root);
  connectOnStart();
  await settle();
  expect(root.querySelector("[role=alert]")?.textContent).toContain(text);
  expect(root.querySelector<HTMLDetailsElement>("[role=alert] details")?.open).toBe(false);
  expect(toasts()).toBe(0);
  stop();
  root.replaceChildren();
  connectOnStart();
  await settle();
  expect(toasts()).toBe(1);
});
