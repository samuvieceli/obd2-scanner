// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.hoisted(() => vi.fn());
vi.mock("./api", () => ({
  api: new Proxy({}, { get: (_, key) => key === "connect" ? connect : () => Promise.resolve(undefined) }),
  events: {}, isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

import { setLang, t } from "./i18n";
import { savePrefs } from "./prefs";
import { acceptSafety } from "./safety";
import { state } from "./store";
import { connectOnStart, markDisconnected, mount } from "./views/connection";

const WIFI = { kind: "tcp", host: "192.168.0.10", tcpPort: 35000 };
const settle = () => new Promise((r) => setTimeout(r, 0));

/** Everything in place for the automatic start; each test takes one thing away. */
beforeEach(() => {
  localStorage.clear();
  document.body.replaceChildren();
  setLang("pt-BR");
  markDisconnected();
  state.playback = null;
  connect.mockReset().mockRejectedValue({ code: "wifi_unreachable", message: "x" });
  acceptSafety();
  savePrefs({ autoConnect: true });
  localStorage.setItem("connectionForm", JSON.stringify(WIFI));
  localStorage.setItem("lastConnected", "tcp:192.168.0.10:35000");
});

describe("connecting when the program opens", () => {
  it("tries once the adapter that worked, and a failure leaves the person in charge", async () => {
    connectOnStart();
    expect(state.connection).toBe("connecting");
    await settle();
    expect(connect).toHaveBeenCalledTimes(1);
    expect(connect.mock.calls[0][0]).toEqual({ kind: "tcp", host: "192.168.0.10", port: 35000 });
    expect(state.connection).toBe("disconnected");
  });

  it.each([
    ["the option is off", () => savePrefs({ autoConnect: false })],
    ["the safety notice was not accepted", () => localStorage.removeItem("safetyAccepted")],
    ["the adapter never worked", () => localStorage.removeItem("lastConnected")],
    ["the saved adapter is another one", () => localStorage.setItem("lastConnected", "serial:COM3")],
    ["there is no saved adapter (demo is never opened by itself)", () => localStorage.removeItem("connectionForm")],
    ["a connection is already open", () => { state.connection = "connected"; }],
    ["a recording is playing", () => { state.playback = {} as typeof state.playback; }],
  ])("does nothing when %s", async (_, without) => {
    without();
    connectOnStart();
    await settle();
    expect(connect).not.toHaveBeenCalled();
  });

  it("offers the option, off, only for a real adapter", () => {
    savePrefs({ autoConnect: false });
    const box = () => {
      const root = document.createElement("div");
      document.body.replaceChildren(root);
      const stop = mount(root);
      const label = [...root.querySelectorAll("label.check")].find((l) => l.textContent?.includes(t("link.autoConnect")));
      stop();
      return label?.querySelector("input");
    };
    expect(box()?.checked).toBe(false);
    localStorage.removeItem("connectionForm");
    expect(box()).toBeUndefined();
  });
});
