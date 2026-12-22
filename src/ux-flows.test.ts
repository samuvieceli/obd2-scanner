// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const apiMock = {
  sendRaw: vi.fn(),
  restoreAdapter: vi.fn().mockResolvedValue(false),
  setLive: vi.fn().mockResolvedValue(undefined),
  historyList: vi.fn().mockResolvedValue([]),
  historyOverview: vi.fn().mockResolvedValue({ items: [], quota: null }),
  historySave: vi.fn().mockResolvedValue({}),
  historyUnsave: vi.fn().mockResolvedValue({}),
  historyDelete: vi.fn().mockResolvedValue(undefined),
  makerModels: vi.fn().mockResolvedValue([]),
  makerParams: vi.fn().mockResolvedValue([]),
  getPrivacy: vi.fn().mockResolvedValue({ effective: "private", persisted: "private", pending: false, diaryConfirmed: true }),
};

vi.mock("./api", () => ({
  api: new Proxy(apiMock, {
    get(target, prop) {
      if (prop in target) return target[prop as keyof typeof target];
      return () => Promise.resolve(undefined);
    },
  }),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    unmaximize: () => Promise.resolve(),
    innerSize: () => Promise.resolve({ width: 1000, height: 700 }),
    outerPosition: () => Promise.resolve({ x: 0, y: 0 }),
    setMinSize: () => Promise.resolve(),
    setSize: () => Promise.resolve(),
    setPosition: () => Promise.resolve(),
    setAlwaysOnTop: () => Promise.resolve(),
    maximize: () => Promise.resolve(),
    close: () => Promise.resolve(),
  }),
  LogicalSize: class {
    constructor(public width: number, public height: number) {}
  },
  PhysicalPosition: class {},
  PhysicalSize: class {},
}));

function lum(hex: string) {
  const [r, g, b] = [1, 3, 5]
    .map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.722 * b;
}
const contrast = (a: string, b: string) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

beforeEach(() => {
  localStorage.clear();
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

afterEach(async () => {
  const { state } = await import("./store");
  state.connection = "disconnected";
  state.adapter = null;
  state.carSave = "pending";
  state.playback = null;
  state.logs.length = 0;
  state.recording = { ...state.recording, recording: false };
  document.body.innerHTML = "";
  document.body.className = "";
});

describe("CSS theme contrast, night-mode safety, and cleanup", () => {
  const loadCss = async () => {
    const mod = "node:fs";
    const { readFileSync } = (await import(/* @vite-ignore */ mod)) as { readFileSync: (path: string, encoding: string) => string };
    return readFileSync("src/styles.css", "utf8");
  };
  const parseVars = (block: string) =>
    Object.fromEntries([...block.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/gi)].map((m) => [m[1], m[2]]));

  it("meets WCAG AA >= 4.5:1 in night, light (.pill-rec), and paper (.badge-ok)", async () => {
    const css = await loadCss();
    const night = parseVars(css.match(/:root\[data-theme="night"\]\s*\{([^}]*)\}/)![1]);
    expect(contrast(night.muted, night.surface)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(night.muted, night["surface-2"])).toBeGreaterThanOrEqual(4.5);

    const light = parseVars(css.match(/:root\[data-theme="light"\]\s*\{([^}]*)\}/)![1]);
    expect(contrast(light.danger, light["surface-2"])).toBeGreaterThanOrEqual(4.5);

    const paper = parseVars(css.match(/:root\[data-theme="paper"\]\s*\{([^}]*)\}/)![1]);
    expect(contrast(paper.ok, paper["surface-2"])).toBeGreaterThanOrEqual(4.5);
  });

  it("themes dialogs, alerts, terminal, HUD labels, and traffic lights without night-mode leaks or duplicate rules", async () => {
    const css = await loadCss();
    expect(css).toContain(".post-recording-dialog");
    expect(css).toContain(".close-progress-dialog");
    expect(css).toContain("dialog.card.sheet");
    expect(css).toContain(".alert-danger");
    expect(css).toContain(".alert-info");
    expect(css).not.toContain("@keyframes pp-blink");
    // Only the global [hidden] rule should exist
    expect(css.match(/\[hidden\]\s*\{/g)?.length).toBe(1);
    const night = parseVars(css.match(/:root\[data-theme="night"\]\s*\{([^}]*)\}/)![1]);
    expect(night["term-bg"]).toBe("#000000");
    expect(night["term-text"]).toBe("#ff6b5e");
    expect(night["hud-label"]).toBeDefined();
    expect(night["pp-light-bg"]).toBeDefined();
  });
});

describe("Demo theme in-memory tracking", () => {
  it("keeps temporary Demo theme in getTheme() without writing localStorage and restores saved theme on applyTheme()", async () => {
    const { applyTheme, getTheme } = await import("./theme");
    applyTheme("amber", true);
    expect(localStorage.getItem("theme")).toBe("amber");
    expect(getTheme()).toBe("amber");

    // In Demo mode: remember = false
    applyTheme("night", false);
    expect(getTheme()).toBe("night");
    expect(document.documentElement.getAttribute("data-theme")).toBe("night");
    expect(localStorage.getItem("theme")).toBe("amber");

    // Leaving Demo mode restores saved theme
    applyTheme();
    expect(getTheme()).toBe("amber");
    expect(document.documentElement.getAttribute("data-theme")).toBe("amber");
  });
});

describe("Terminal cleanup across cars and showAll copy", () => {
  it("clears output on disconnect/car switch and copies displayed logs when showAll is checked", async () => {
    const { emit, pushLog, resetLiveData, state } = await import("./store");
    const { setLang, t } = await import("./i18n");
    const { mount } = await import("./views/terminal");
    setLang("pt-BR");

    const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    apiMock.sendRaw.mockResolvedValue("49 02 01 9BWAB45UXRT000123");

    state.connection = "connected";
    state.connectionId = 1;
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "USB",
      supported_pids: [0x0c], unsupported_at: [], likely_clone: false,
    };

    const root = document.createElement("div");
    document.body.append(root);
    const unmount = mount(root)!;

    const input = root.querySelector<HTMLInputElement>("input[type='text']")!;
    const sendBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === t("terminal.send"))!;
    input.value = "0902";
    input.dispatchEvent(new Event("input"));
    sendBtn.click();
    await vi.waitFor(() => expect(root.querySelector("pre.terminal")?.textContent).toContain("9BWAB45UXRT000123"));

    const { setExportPrivacy } = await import("./privacy");
    setExportPrivacy("private");
    const copyBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === t("terminal.copy"))!;
    copyBtn.click();
    expect(write).toHaveBeenLastCalledWith(expect.stringContaining("[oculto]"));
    expect(write.mock.calls.at(-1)?.[0]).not.toContain("9BWAB45UXRT000123");
    setExportPrivacy("full");
    copyBtn.click();
    expect(write).toHaveBeenLastCalledWith(expect.stringContaining("9BWAB45UXRT000123"));
    setExportPrivacy("private");

    // Enable showAll: copy copies state.logs instead of terminal output
    const first = { connectionId: state.connectionId, linkRevision: state.linkRevision, dir: "rx" as const, text: "LIVE_TRAFFIC_LINE" };
    pushLog(first);
    const showAllCheck = root.querySelector<HTMLInputElement>("input[type='checkbox']")!;
    showAllCheck.checked = true;
    showAllCheck.dispatchEvent(new Event("change"));
    copyBtn.click();
    expect(write).toHaveBeenLastCalledWith(expect.stringContaining("LIVE_TRAFFIC_LINE"));

    pushLog({ ...first, text: "SEARCHING...\n7E8 10 14 49 02 01 39 42 57" });
    copyBtn.click();
    expect(write.mock.calls.at(-1)?.[0]).not.toContain("7E8");
    pushLog({ ...first, dir: "tx", text: "09 02" });
    pushLog({ ...first, text: "7E8 10 14 49 02 01 39 42 57" });
    pushLog({ ...first, text: "7E8 21 41 42 34 35 55 58 52" });
    pushLog({ ...first, dir: "tx", text: "010C" });
    pushLog({ ...first, text: "41 0C 1A F8" });
    copyBtn.click();
    expect(write.mock.calls.at(-1)?.[0]).not.toContain("7E8");
    expect(write.mock.calls.at(-1)?.[0]).toContain("41 0C 1A F8");

    resetLiveData();
    expect(state.logs).toHaveLength(0);
    showAllCheck.checked = false;
    showAllCheck.dispatchEvent(new Event("change"));
    copyBtn.click();
    expect(write).toHaveBeenLastCalledWith("");
    unmount();

    // Switching to another real car clears previous car's output (no VIN leak!)
    state.connectionId = 2;
    emit("connection");

    root.innerHTML = "";
    const unmount2 = mount(root)!;
    expect(root.querySelector("pre.terminal")?.textContent).not.toContain("9BWAB45UXRT000123");
    const traffic = root.querySelector<HTMLInputElement>("input[type=checkbox]")!;
    traffic.checked = true;
    traffic.dispatchEvent(new Event("change"));
    pushLog(first);
    pushLog({ ...first, connectionId: 2, text: "B" });
    const click = (key: string) => [...root.querySelectorAll("button")].find(b => b.textContent === t(key))!.click();
    click("terminal.copy");
    expect(write).toHaveBeenLastCalledWith("B");
    click("terminal.clear");
    click("terminal.copy");
    expect(write).toHaveBeenLastCalledWith("");
    expect(state.logs).toHaveLength(0);
    pushLog({ ...first, connectionId: 2, text: "B2" });
    click("terminal.copy");
    expect(write).toHaveBeenLastCalledWith("B2");
    unmount2();
  });
});

describe("Mini mode focus, Escape with open dialog, and disconnect auto-exit", () => {
  it("focuses .mini, ignores Escape while a dialog is open, exits on Escape or disconnect, and restores focus", async () => {
    const { emit, state } = await import("./store");
    const { enterMini, exitMini, initMini } = await import("./views/mini");
    state.connection = "connected";
    state.polling = true;
    state.adapter = {
      version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "USB",
      supported_pids: [0x0c, 0x0d], unsupported_at: [], likely_clone: false,
    };
    const trigger = document.createElement("button");
    trigger.textContent = "Mini";
    document.body.append(trigger);
    trigger.focus();

    initMini();
    await enterMini();
    const miniEl = document.querySelector<HTMLElement>(".mini");
    expect(miniEl).not.toBeNull();
    expect(document.activeElement).toBe(miniEl);

    // Negative case: Escape while a dialog is open must NOT exit Mini
    const dlg = document.createElement("dialog");
    dlg.setAttribute("open", "");
    document.body.append(dlg);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".mini")).not.toBeNull();
    dlg.remove();

    // Positive case: disconnect auto-exits Mini and restores focus to trigger
    state.connection = "disconnected";
    emit("connection");
    await vi.waitFor(() => expect(document.querySelector(".mini")).toBeNull());
    expect(document.activeElement).toBe(trigger);

    // Clean re-enter + Escape without dialog exits Mini
    state.connection = "connected";
    await enterMini();
    expect(document.querySelector(".mini")).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await vi.waitFor(() => expect(document.querySelector(".mini")).toBeNull());
    await exitMini();
  });
});

describe("Safety notice language lock and focus restoration", () => {
  it("disables language select when blocked (Demo/recording/notSaving) and restores focus on close", async () => {
    const { state, emit } = await import("./store");
    const { openSafetyNotice } = await import("./views/safety");
    const trigger = document.createElement("button");
    trigger.textContent = "Review";
    document.body.append(trigger);
    trigger.focus();

    // Blocked while Demo is connected
    state.connection = "connected";
    state.adapter = {
      version: "Demo", protocol: "CAN", protocol_number: "6", transport: "Demo",
      supported_pids: [], unsupported_at: [], likely_clone: false,
    };
    openSafetyNotice(true);
    const select = document.querySelector<HTMLSelectElement>("dialog.safety-sheet select")!;
    expect(select.disabled).toBe(true);

    // Unblocked after disconnect
    state.connection = "disconnected";
    state.adapter = null;
    emit("connection");
    expect(select.disabled).toBe(false);

    // Close button restores focus to trigger
    const closeBtn = document.querySelector<HTMLButtonElement>("dialog.safety-sheet .safety-actions button")!;
    closeBtn.click();
    expect(document.querySelector("dialog.safety-sheet")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });
});

describe("History view translated badges, notSaving lock, and post-recording dialog ARIA/focus", () => {
  it("keeps first and last history actions reachable without building every button", async () => {
    const { historySection } = await import("./views/history");
    const { currentHistoryVehicle } = await import("./history");
    const vehicle = currentHistoryVehicle();
    const items = Array.from({ length: 300 }, (_, id) => ({
      id: "session:" + id, kind: "session", vehicle,
      startedAtUnixMs: 1700000000000, endedAtUnixMs: 1700000060000, durationMs: 60000,
    }));
    apiMock.historyOverview.mockResolvedValueOnce({ items, quota: { quotaBytes: 100, totalBytes: 99, pinnedBytes: 90 } });
    const offs: (() => void)[] = [];
    const sec = historySection(offs);
    document.body.append(sec);
    try {
      await vi.waitFor(() => expect(sec.querySelectorAll(".auto-item").length, sec.textContent?.slice(-160)).toBe(300));
      expect(sec.querySelector(".alert")?.hasAttribute("hidden")).toBe(false);
      // Only "Open report" and "View on charts" of each item, until its menu opens.
      expect(sec.querySelectorAll(".auto-item button")).toHaveLength(600);
      const menus = sec.querySelectorAll("details");
      for (const menu of [menus[0], menus[299]]) {
        menu.open = true;
        menu.dispatchEvent(new Event("toggle"));
        expect(menu.querySelectorAll("button")).toHaveLength(10);
      }
    } finally {
      offs.forEach((f) => f());
      sec.remove();
    }
  });

  it("renders translated event counts instead of abbreviations and disables mutations when notSaving", async () => {
    const { setLang, t } = await import("./i18n");
    const { state } = await import("./store");
    const { historySection } = await import("./views/history");
    setLang("pt-BR");

    apiMock.historyOverview.mockRejectedValueOnce(new Error("quota"));
    apiMock.historyList.mockResolvedValue([
      {
        id: "session:abc",
        kind: "session",
        vehicle: { vin: null, profileId: null, profileName: null, timeZone: "UTC", demo: false },
        startedAtUnixMs: 1_700_000_000_000,
        endedAtUnixMs: 1_700_000_060_000,
        durationMs: 60_000,
        saved: false,
        revision: 1,
        derivedReady: true,
        eventSummary: { dtcCount: 1, alertCount: 2, markCount: 1, findingCount: 3, codes: ["P0300"] },
      },
    ]);

    state.connection = "connected";
    state.carSave = "off";
    const offs: (() => void)[] = [];
    const sec = historySection(offs);
    document.body.append(sec);
    try {
      await vi.waitFor(() => expect(sec.textContent).toContain("1 código"));
      expect(sec.textContent).toContain("2 alertas");
      expect(sec.textContent).toContain("1 marca");
      expect(sec.textContent).toContain("3 indícios");
      expect(sec.textContent).not.toMatch(/(?<!\p{L})(2 alt|1 mk|3 ind)(?!\p{L})/u);

      const menu = sec.querySelector<HTMLDetailsElement>(".auto-item details")!;
      menu.open = true;
      menu.dispatchEvent(new Event("toggle"));
      const pinBtn = [...sec.querySelectorAll("button")].find((b) => b.textContent === t("archive.save"))!;
      const delBtn = [...sec.querySelectorAll("button")].find((b) => b.textContent === t("archive.delete"))!;
      expect(pinBtn.disabled).toBe(true);
      expect(delBtn.disabled).toBe(true);
    } finally {
      offs.forEach((f) => f());
    }
  });

  it("styles post-recording dialog with card sheet + aria-labelledby and returns focus on close", async () => {
    const { promptAfterRecording } = await import("./history");
    const { setLang, t } = await import("./i18n");
    setLang("pt-BR");
    const opener = document.createElement("button");
    opener.textContent = "Gravar";
    document.body.append(opener);
    opener.focus();

    const p = promptAfterRecording({
      recording: false,
      frames: 0,
      marks: 0,
      lastFrames: 120,
      lastDurationS: 30,
      startedAtUnixMs: null,
      activeId: null,
      lastId: "rec-1",
      lastHistoryVehicle: { vin: null, profileId: null, profileName: null, timeZone: "UTC", demo: false },
      lastStartedAtUnixMs: 1_700_000_000_000,
      lastEndedAtUnixMs: 1_700_000_030_000,
      lastCaptureDurationMs: 30_000,
      historyError: null,
      events: [],
    });

    const dlg = document.querySelector<HTMLDialogElement>("dialog.post-recording-dialog")!;
    expect(dlg.classList.contains("card")).toBe(true);
    expect(dlg.classList.contains("sheet")).toBe(true);
    const titleId = dlg.getAttribute("aria-labelledby");
    expect(titleId).toBeTruthy();
    expect(dlg.querySelector(`#${titleId}`)?.textContent).toBe(t("archive.postTitle"));

    const doneBtn = [...dlg.querySelectorAll("button")].find((b) => b.textContent === t("archive.postDone"))!;
    doneBtn.click();
    await p;
    expect(document.activeElement).toBe(opener);
  });
});

describe("Maker protection, docSections cache, lazy en-GB, and log trimming", () => {
  it("blocks chooseMakerModel and setMakerExperimental when notSaving is active", async () => {
    const { chooseMakerModel, setMakerExperimental } = await import("./maker");
    const { profile } = await import("./prefs");
    const { state } = await import("./store");

    state.connection = "connected";
    state.carSave = "off";
    await chooseMakerModel("toyota_corolla");
    setMakerExperimental(true);
    expect(profile().makerModel ?? null).toBeNull();
    expect(profile().makerExperimental).toBeFalsy();

    // Positive case when disconnected
    state.connection = "disconnected";
    await chooseMakerModel("toyota_corolla");
    setMakerExperimental(true);
    expect(profile().makerModel).toBe("toyota_corolla");
    expect(profile().makerExperimental).toBe(true);
  });

  it("caches docSections per language and lazily builds en-GB on demand", async () => {
    const { docSections } = await import("./docs");
    const first = docSections("pt-BR");
    const second = docSections("pt-BR");
    expect(second).toBe(first);
    expect(first.length).toBeGreaterThan(0);

    const { getEnGB } = await import("./locales/en-GB");
    const gb1 = getEnGB();
    const gb2 = getEnGB();
    expect(gb2).toBe(gb1);
    expect(gb1.pids.def_concentration.name).toContain("AdBlue");
  });

  it("amortizes state.logs trimming and omits redundant values field on playback checkpoints", async () => {
    const { pushLog, state } = await import("./store");
    state.connection = "connected";
    state.logs.length = 0;
    for (let i = 0; i < 1600; i++) pushLog({ connectionId: state.connectionId, linkRevision: state.linkRevision, dir: "rx", text: `line ${i}` });
    expect(state.logs.length).toBe(1600);
    for (let i = 0; i < 200; i++) pushLog({ connectionId: state.connectionId, linkRevision: state.linkRevision, dir: "rx", text: `extra ${i}` });
    expect(state.logs.length).toBeLessThanOrEqual(1550);

    const { startPlayback, stopPlayback } = await import("./playback");
    startPlayback("test", {
      format_version: 1,
      app_version: "1",
      started_at_unix_ms: 0,
      adapter: "Sim",
      protocol: "CAN",
      vehicle: { vin: null, calibration_id: null, ecu_name: null },
      pids: [],
      frames: [{ t_ms: 0, values: { rpm: 800 } }],
    });
    expect("values" in state.playback!.checkpoints[0]).toBe(false);
    expect(state.playback!.checkpoints[0].latest).toEqual({});
    stopPlayback();
  });
});
