// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "./i18n";
import { profile } from "./prefs";
import { addDrive } from "./drives";
import { saveCheck } from "./prepurchase";
import { state } from "./store";

const mocks = vi.hoisted(() => ({
  setLive: vi.fn(),
  listJourneys: vi.fn(),
  deleteJourney: vi.fn(),
  historyList: vi.fn(),
  setPrivacy: vi.fn(),
  debugStatus: vi.fn(),
  debugDelete: vi.fn(),
  dataInfo: vi.fn(),
}));

vi.mock("./api", () => ({
  isTauri: () => false,
  api: {
    setLive: mocks.setLive,
    historyList: mocks.historyList,
    setPrivacy: mocks.setPrivacy,
    getPrivacy: async () => ({ persisted: "full", effective: "full", pending: false, diaryConfirmed: true }),
    debugStatus: mocks.debugStatus,
    debugDelete: mocks.debugDelete,
    dataInfo: mocks.dataInfo,
  },
}));
vi.mock("./journey-store", () => ({
  listJourneys: mocks.listJourneys,
  deleteJourney: mocks.deleteJourney,
  loadLog: vi.fn().mockResolvedValue(null),
  saveJourney: vi.fn().mockResolvedValue(true),
  storeJourney: vi.fn().mockResolvedValue(true),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("uplot", () => ({
  default: class FakeUPlot {
    static sync = () => ({ sub() {}, unsub() {} });
    root = document.createElement("div");
    over = document.createElement("div");
    data: unknown[] = [[], []];
    constructor(_opts: unknown, data: unknown, el: HTMLElement) {
      if (Array.isArray(data)) this.data = data;
      el.append(this.root);
    }
    setData(d: unknown) { if (Array.isArray(d)) this.data = d; }
    setSize() {}
    destroy() { this.root.remove(); }
  },
}));

import { h, preserveFocus } from "./ui";
import { mount as mountHud } from "./views/hud";
import { mount as mountDocs } from "./views/docs";
import { driveHistorySection } from "./views/drive-history";
import { mount as mountJourney } from "./views/journey";
import { mount as mountPrepurchase } from "./views/prepurchase";
import { mount as mountCharts } from "./views/charts";
import { debugSection } from "./views/debug-mode";

const realAdapter = {
  transport: "Serial COM3", version: "ELM327 v1.5", protocol: "ISO 15765-4 CAN",
  protocol_number: "6", battery_v: 12.6, supported_pids: [0x0c, 0x0d, 0x05], unsupported_at: [], likely_clone: false,
} as NonNullable<typeof state.adapter>;
const flush = async () => { await Promise.resolve(); await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };
const withContent = () => {
  const scroller = h("main", { id: "content" });
  document.body.append(scroller);
  return scroller;
};

beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  setLang("pt-BR");
  document.body.innerHTML = "";
  state.connection = "connected";
  state.connectionId = 1;
  state.linkRevision = 1;
  state.adapter = realAdapter;
  state.carSave = "saving";
  state.playback = null;
  state.polling = false;
  state.catalog = [
    { pid: 0x0c, key: "rpm", unit: "rpm", min: 0, max: 8000, category: "engine" },
    { pid: 0x0d, key: "speed", unit: "km/h", min: 0, max: 250, category: "vehicle" },
    { pid: 0x05, key: "coolant_temp", unit: "°C", min: -40, max: 140, category: "engine" },
  ] as unknown as typeof state.catalog;
  state.liveKeys = ["rpm", "speed", "coolant_temp"];
  state.chartKeys = ["rpm", "speed"];
  mocks.setLive.mockResolvedValue(undefined);
  mocks.listJourneys.mockResolvedValue([]);
  mocks.deleteJourney.mockResolvedValue(true);
  mocks.dataInfo.mockRejectedValue(new Error("offline"));
  mocks.debugStatus.mockResolvedValue({
    enabled: true, sinceUnixMs: 1_764_000_000_000, autoOffUnixMs: 1_764_604_800_000,
    folder: "C:/debug", privacy: "private", totalBytes: 2048,
    writer: { failed: false, session: "s-cur" },
    sessions: [
      { id: "s-cur", started_at_unix_ms: 1_764_000_000_000, bytes: 1024, app_version: "0.9.0" },
      { id: "s-old", started_at_unix_ms: 1_763_900_000_000, bytes: 1024, app_version: "0.9.0" },
    ],
  });
});

afterEach(() => {
  state.connection = "disconnected";
  state.adapter = null;
  document.body.innerHTML = "";
});

describe("foco de teclado e rolagem nos fluxos de interface (2B2)", () => {
  it("preserveFocus mantém elemento ativo, fallback e rolagem do contêiner e da página", () => {
    const content = withContent();
    const box = h("div");
    content.append(box);
    const btnA = h("button", { type: "button", "data-focus-id": "a" }, "A");
    const btnB = h("button", { type: "button", "data-focus-id": "b" }, "B");
    box.append(btnA, btnB);
    box.scrollTop = 42;
    content.scrollTop = 180;
    btnA.focus();

    preserveFocus(box, () => {
      box.replaceChildren(
        h("button", { type: "button", "data-focus-id": "a" }, "A2"),
        h("button", { type: "button", "data-focus-id": "b" }, "B2"),
      );
    }, "b");
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("a");
    expect(box.scrollTop).toBe(42);
    expect(content.scrollTop).toBe(180);

    preserveFocus(box, () => {
      box.replaceChildren(h("button", { type: "button", "data-focus-id": "b" }, "B3"));
    }, "b");
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("b");
  });

  it("HUD preserva foco e rolagem ao alternar chips de parâmetros", () => {
    const content = withContent();
    const unmount = mountHud(content);
    const chips = content.querySelector<HTMLElement>(".chips")!;
    chips.scrollLeft = 24;
    const chip = content.querySelector<HTMLButtonElement>('[data-focus-id="hud-chip:rpm"]')!;
    chip.focus();
    chip.click();
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("hud-chip:rpm");
    expect(chips.scrollLeft).toBe(24);
    unmount?.();
  });

  it("Documentação mantém o mesmo botão focado ao navegar pela lista lateral", () => {
    const content = withContent();
    const unmount = mountDocs(content);
    const buttons = [...content.querySelectorAll<HTMLButtonElement>(".docs-list button")];
    const target = buttons[1];
    target.focus();
    target.click();
    expect(document.activeElement).toBe(target);
    expect(target.getAttribute("aria-current")).toBe("page");
    unmount();
  });

  it("Histórico de viagens preserva foco no primeiro clique de exclusão e rola na posição", () => {
    const content = withContent();
    addDrive({
      profileId: profile().id,
      endedAt: 1_764_000_600_000,
      distanceKm: 12.5, runningS: 600, movingS: 540, idleS: 60, fuelL: 1.0, fuelKm: 12.5,
      fuel: "gasoline", fuelRegion: "br", alerts: [], reason: "engine_off",
    } as Parameters<typeof addDrive>[0]);
    const offs: (() => void)[] = [];
    const sec = driveHistorySection(offs);
    content.append(sec);
    content.scrollTop = 140;
    const delBtn = sec.querySelector<HTMLButtonElement>('[data-focus-id="drive-del:1764000600000"]')!;
    delBtn.focus();
    delBtn.click();
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("drive-del:1764000600000");
    expect(document.activeElement?.textContent).toBe(t("history.deleteConfirm"));
    expect(content.scrollTop).toBe(140);
    (document.activeElement as HTMLButtonElement).click();
    expect(sec.querySelector('[data-focus-id="drive-del:1764000600000"]')).toBeNull();
    offs.forEach((f) => f());
  });

  it("Viagem preserva foco no checkbox de comparação e no 1º clique de exclusão", async () => {
    const content = withContent();
    mocks.listJourneys.mockResolvedValue([
      { id: "j1", profileId: profile().id, active: false, name: "Trecho 1", note: "", startedAt: 1000, endedAt: 2000, distanceKm: 10, runningS: 300 },
      { id: "j2", profileId: profile().id, active: false, name: "Trecho 2", note: "", startedAt: 3000, endedAt: 4000, distanceKm: 15, runningS: 400 },
    ]);
    const unmount = mountJourney(content);
    await flush();
    content.scrollTop = 95;
    const pick = content.querySelector<HTMLInputElement>('[data-focus-id="journey-pick:j1"]')!;
    pick.focus();
    pick.checked = true;
    pick.dispatchEvent(new Event("change"));
    await flush();
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("journey-pick:j1");
    expect(content.scrollTop).toBe(95);

    const delBtn = content.querySelector<HTMLButtonElement>('[data-focus-id="journey-del:j1"]')!;
    delBtn.focus();
    delBtn.click();
    await flush();
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("journey-del:j1");
    expect(document.activeElement?.textContent).toBe(t("history.deleteConfirm"));
    unmount();
  });

  it("Pré-compra mantém foco e rolagem ao marcar checagens para comparação", () => {
    const content = withContent();
    saveCheck({ id: "c1", at: 1_764_000_000_000, name: "Carro 1", vin: "", light: "ok", data: {}, items: [] } as Parameters<typeof saveCheck>[0]);
    saveCheck({ id: "c2", at: 1_764_000_100_000, name: "Carro 2", vin: "", light: "ok", data: {}, items: [] } as Parameters<typeof saveCheck>[0]);
    const unmount = mountPrepurchase(content);
    content.scrollTop = 210;
    const cb = content.querySelector<HTMLInputElement>('[data-focus-id="pp-cmp:c1"]')!;
    cb.focus();
    cb.checked = true;
    cb.dispatchEvent(new Event("change"));
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("pp-cmp:c1");
    expect(content.scrollTop).toBe(210);
    unmount();
  });

  it("Gráficos preserva foco/rolagem no seletor e devolve foco ao botão com Escape", () => {
    const content = withContent();
    const unmount = mountCharts(content);
    const toggle = content.querySelector<HTMLButtonElement>('[data-focus-id="chart-toggle"]')!;
    toggle.click();
    const list = content.querySelector<HTMLElement>(".pid-picker-list")!;
    list.scrollTop = 55;
    const cb = list.querySelector<HTMLInputElement>('[data-focus-id="chart-param:coolant_temp"]')!;
    cb.focus();
    cb.checked = true;
    cb.dispatchEvent(new Event("change"));
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("chart-param:coolant_temp");
    expect(list.scrollTop).toBe(55);

    list.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("chart-toggle");
    unmount?.();
  });

  it("blocks direct diary export while private mode is unconfirmed", async () => {
    const { changeExportPrivacy, setExportPrivacy } = await import("./privacy");
    const offs: (() => void)[] = [];
    const sec = debugSection(offs);
    withContent().append(sec);
    try {
      await flush();
      mocks.setPrivacy.mockRejectedValueOnce(new Error("ipc"));
      await expect(changeExportPrivacy("private")).rejects.toThrow("ipc");
      const btn = [...sec.querySelectorAll("button")].find(b => b.textContent === t("debug.export"))!;
      expect(btn.disabled).toBe(false);
      btn.click();
      await flush();
      expect(mocks.historyList).not.toHaveBeenCalled();
    } finally {
      setExportPrivacy("private");
      offs.forEach(f => f());
    }
  });

  it("Modo desenvolvedor seleciona só uma sessão e mantém o foco", async () => {
    const content = withContent();
    const offs: (() => void)[] = [];
    const sec = debugSection(offs);
    content.append(sec);
    await flush();
    const cb = sec.querySelector<HTMLInputElement>('[data-focus-id="debug-session:s-old"]')!;
    expect(cb.type).toBe("radio");
    cb.focus();
    cb.click();
    expect([...sec.querySelectorAll('input[name="debug-session"]:checked')]).toEqual([cb]);
    expect((document.activeElement as HTMLElement)?.dataset.focusId).toBe("debug-session:s-old");
    offs.forEach((f) => f());
  });
});
