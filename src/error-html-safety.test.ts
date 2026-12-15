// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fmtNum, setLang, type Lang } from "./i18n";
import { h } from "./ui";
import { seriesSvg, seriesSvgNode } from "./views/report";
import { distanceText, economyText, moneyText, volumeText } from "./views/drive-history";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

import { debugDeliveryFailures, debugEvent, flushDebugEvents, setDebugOn } from "./debuglog";
import { state } from "./store";

beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  setLang("pt-BR");
  document.body.innerHTML = "";
  setDebugOn(false);
  state.connection = "disconnected";
  state.carSave = "saving";
  mocks.listen.mockResolvedValue(() => {});
});

afterEach(() => {
  setDebugOn(false);
  state.connection = "disconnected";
  document.body.innerHTML = "";
});

describe("segurança de HTML, falhas silenciosas do diário e formatação (4A2a)", () => {
  it("h() nunca interpreta html nem injeta elementos a partir de strings reservadas", () => {
    const payload = '<img src=x onerror="alert(1)"> & "aspas" \'simples\'';
    const el = h("div", { html: payload }, payload);
    expect(el.querySelector("img")).toBeNull();
    expect(el.textContent).toBe(payload);
  });

  it("seriesSvgNode e seriesSvg preservam caracteres reservados como texto puro", () => {
    const hostile = '<script>x</script><img src=x> & "km/h" \'ok\'';
    const fig = seriesSvgNode(hostile, [0, 10, 20], [0, 50, 80], 20, [5000], true, [{ from: 2, to: 8, kind: "cut" }]);
    expect(fig.querySelector("script")).toBeNull();
    expect(fig.querySelector("img")).toBeNull();
    expect(fig.querySelector("figcaption")?.textContent).toBe(hostile);
    expect(fig.querySelector("svg")?.getAttribute("aria-label")).toBe(hostile);
    expect(fig.querySelectorAll("polyline").length).toBe(1);
    expect(fig.querySelectorAll("circle").length).toBe(3);

    const html = seriesSvg(hostile, [0, 10], [0, 50], 10);
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;x&lt;/script&gt;");
  });

  it("indisponibilidade do diário não causa recursão nem falha não tratada e recupera ao voltar", async () => {
    state.connection = "connected";
    state.connectionId = 1;
    state.linkRevision = 1;
    state.carSave = "saving";
    mocks.invoke.mockRejectedValue(new Error("disk full"));

    setDebugOn(true, "sess-1");
    debugEvent("ui", "click button");
    await flushDebugEvents();
    expect(debugDeliveryFailures()).toBeGreaterThanOrEqual(1);

    // Calling console.error while diary is failing must never recurse infinitely.
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      console.error("erro de teste sem recursão");
    } finally {
      spy.mockRestore();
    }
    await flushDebugEvents();
    expect(debugDeliveryFailures()).toBeGreaterThanOrEqual(2);

    // Once native diary recovers, consecutive failure counter resets.
    mocks.invoke.mockResolvedValue(undefined);
    debugEvent("ui", "recuperado");
    await flushDebugEvents();
    expect(debugDeliveryFailures()).toBe(0);
  });

  it("formatadores numéricos e de viagem funcionam de forma coerente nos 3 idiomas", () => {
    const cases: [Lang, string][] = [
      ["pt-BR", "12,3"],
      ["en-US", "12.3"],
      ["en-GB", "12.3"],
    ];
    for (const [lang, expected] of cases) {
      setLang(lang);
      expect(fmtNum(12.34, 1)).toBe(expected);
      for (const text of [distanceText(15.4), volumeText(2.5), economyText(12.5), moneyText(42.5, "br")]) {
        expect(text).not.toMatch(/NaN|undefined/);
        expect(text.trim().length).toBeGreaterThan(0);
      }
    }
  });
});
