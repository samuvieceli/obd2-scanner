import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AdapterInfo } from "./api";
import { t } from "./i18n";
import { FIRST_PROFILE, newProfile, savePrefs } from "./prefs";
import { pushFrame, state } from "./store";
import { markDisconnected } from "./views/connection";
import { closeSummary, initDriveSummary, lastDrive, lastDriveForProfile, renderSummaryNotice, showSummary } from "./views/drive-summary";

vi.mock("./playback", async (original) => ({
  ...await original<typeof import("./playback")>(),
  isSeeking: () => false,
}));

class FakeEl {
  children: unknown[] = [];
  parent?: FakeEl;
  className = "";
  attrs: Record<string, unknown> = {};
  textContent = "";
  inert = false;
  isConnected = true;
  listeners: Record<string, ((e: unknown) => void)[]> = {};

  constructor(readonly tag = "div") {}

  append(...nodes: unknown[]) {
    for (const n of nodes.flat(Infinity)) {
      if (n == null || n === false) continue;
      if (n instanceof FakeEl) {
        n.parent = this;
        this.children.push(n);
      } else {
        this.children.push(String(n));
      }
    }
  }

  remove() {
    if (this.parent) {
      this.parent.children = this.parent.children.filter((c) => c !== this);
      this.parent = undefined;
    }
    this.isConnected = false;
  }

  replaceChildren() {
    this.children = [];
  }

  setAttribute(k: string, v: string) {
    this.attrs[k] = v;
  }

  addEventListener(type: string, fn: (e: unknown) => void) {
    (this.listeners[type] ??= []).push(fn);
  }

  querySelector(sel: string): FakeEl | null {
    if (sel === ".btn-primary" && this.className.includes("btn-primary")) return this;
    for (const c of this.children) {
      if (c instanceof FakeEl) {
        const hit = c.querySelector(sel);
        if (hit) return hit;
      }
    }
    return null;
  }

  focus() {}
}

function findText(el: FakeEl, needle: string): boolean {
  if (el.textContent === needle) return true;
  for (const c of el.children) {
    if (typeof c === "string" && c === needle) return true;
    if (c instanceof FakeEl && findText(c, needle)) return true;
  }
  return false;
}

const adapter: AdapterInfo = {
  version: "ELM327", protocol: "CAN", protocol_number: "6", transport: "Serial COM3",
  likely_clone: false, supported_pids: [], unsupported_at: [],
};

let body!: FakeEl;
let disposeSummary: (() => void) | undefined;

beforeEach(() => {
  const store = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  });
  body = new FakeEl("body");
  const app = new FakeEl("div");
  vi.stubGlobal("HTMLElement", FakeEl);
  vi.stubGlobal("Node", FakeEl);
  vi.stubGlobal("document", {
    body,
    documentElement: {},
    activeElement: null,
    getElementById: (id: string) => (id === "app" ? app : null),
    createElement: (tag: string) => new FakeEl(tag),
    createTextNode: (text: string) => text,
    addEventListener: () => {},
    removeEventListener: () => {},
  });
  savePrefs({ profiles: [newProfile("Meu carro", FIRST_PROFILE)], activeProfile: FIRST_PROFILE });
  disposeSummary = initDriveSummary();
});

afterEach(() => {
  closeSummary();
  disposeSummary?.();
  markDisconnected();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function driveTwoMinutes(transport: string, carSave: typeof state.carSave, beforeEnd?: () => void) {
  state.connection = "connected";
  state.connectionId += 1;
  state.carSave = carSave;
  state.polling = true;
  state.adapter = { ...adapter, transport };
  for (let t = 0; t <= 126; t++) {
    pushFrame({ t_ms: t * 1000, values: { rpm: 1800, speed: 30 }, missing: [], deferred: [], rate_hz: 1 });
  }
  beforeEnd?.();
  markDisconnected();
}

/** The notice at the top of the window, as drawn now. */
function noticeBar() {
  const bar = new FakeEl();
  renderSummaryNotice(bar as unknown as HTMLElement);
  return bar as FakeEl & { hidden?: boolean };
}
const openFromNotice = () => noticeBar().querySelector(".btn-primary")!.listeners.click[0]({});

describe("summary notice", () => {
  it("offers the summary without taking the screen, and goes away once seen", () => {
    expect(noticeBar().hidden).toBe(true);
    driveTwoMinutes("Serial COM3", "saving");
    expect(body.children).toHaveLength(0);
    expect(noticeBar().hidden).toBe(false);
    openFromNotice();
    expect(body.children.length).toBeGreaterThan(0);
    expect(noticeBar().hidden).toBe(true);
  });

  it("does not appear for a short engine start", () => {
    state.connection = "connected";
    state.adapter = adapter;
    state.polling = true;
    for (let s = 0; s < 40; s++) pushFrame({ t_ms: s * 1000, values: { rpm: 800, speed: 0 }, missing: [], deferred: [], rate_hz: 1 });
    markDisconnected();
    expect(noticeBar().hidden).toBe(true);
  });
});

describe("drive-summary privacy and sharing", () => {
  it("never keeps lastDrive or renders share.copy in demo mode when isSeeking() is false", () => {
    driveTwoMinutes("Demo (clone)", "saving");
    expect(lastDrive).toBeNull();
    openFromNotice();
    expect(body.children.length).toBeGreaterThan(0);
    expect(findText(body, t("share.copy"))).toBe(false);
    expect(findText(body, t("common.close"))).toBe(true);
  });

  it("never keeps lastDrive or renders share.copy for an unsaved car", () => {
    driveTwoMinutes("Serial COM3", "off");
    expect(lastDrive).toBeNull();
    openFromNotice();
    expect(findText(body, t("share.copy"))).toBe(false);
  });

  it("does not recreate a drive for a deleted profile", () => {
    const previous = lastDrive;
    driveTwoMinutes("Serial COM3", "saving", () => {
      savePrefs({ profiles: [newProfile("Other", "other")], activeProfile: "other" });
    });
    expect(lastDrive).toBe(previous);
    openFromNotice();
    expect(findText(body, t("share.copy"))).toBe(false);
  });

  it("keeps lastDrive and renders share.copy for a real settled car", () => {
    driveTwoMinutes("Serial COM3", "saving");
    expect(lastDrive).not.toBeNull();
    openFromNotice();
    expect(findText(body, t("share.copy"))).toBe(true);
  });

  it("only reopens the last summary for the profile that made it", () => {
    driveTwoMinutes("Serial COM3", "saving");
    expect(lastDriveForProfile()).toBeTruthy();
    savePrefs({ profiles: [newProfile("Other", "other")], activeProfile: "other" });
    expect(lastDriveForProfile()).toBeNull();
  });

  it("hides share.copy when showSummary is called directly while notSaving()", () => {
    state.connection = "connected";
    state.adapter = { ...adapter, transport: "Demo" };
    showSummary({
      reason: "engine_off",
      endedAt: 130_000,
      runningS: 130,
      movingS: 100,
      idleS: 30,
      distanceKm: 1.5,
      fuelL: 0.2,
      fuelTimeS: 130,
      alerts: [],
    });
    expect(findText(body, t("share.copy"))).toBe(false);
  });
});
