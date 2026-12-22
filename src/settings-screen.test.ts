// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Every call to the program answers "nothing" (the page has no Tauri here).
vi.mock("./api", () => ({
  api: new Proxy({}, { get: () => () => Promise.resolve(undefined) }),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(), revealItemInDir: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));

beforeEach(() => {
  localStorage.clear();
  document.body.innerHTML = '<div id="app"></div>';
});
afterEach(() => {
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

describe("Settings screen on a real page", () => {
  it("requires a fresh removal confirmation when the profile changes outside the picker", async () => {
    const { prefs, newProfile, savePrefs, setActiveProfile } = await import("./prefs");
    const { t } = await import("./i18n");
    const { mount } = await import("./views/settings");
    const previous = prefs();
    savePrefs({ profiles: [newProfile("First", "a"), newProfile("Second", "b")], activeProfile: "a" });
    const root = document.getElementById("app")!;
    const unmount = mount(root);
    try {
      const click = () => [...root.querySelectorAll("button")].find(b => b.textContent === t("profiles.remove"))!.click();
      click();
      setActiveProfile("b");
      click();
      expect(document.body.textContent).toContain(t("profiles.removeConfirm", { name: "Second" }));
    } finally {
      unmount();
      savePrefs(previous);
    }
  });

  it("restores an invalid numeric entry but accepts an intentionally cleared alert", async () => {
    const { profile, saveProfile } = await import("./prefs");
    const { mount } = await import("./views/settings");
    const original = profile().alerts;
    const root = document.getElementById("app")!;
    const unmount = mount(root);
    try {
      const [, limit] = root.querySelectorAll<HTMLInputElement>('input[type="number"][aria-label][step="any"][placeholder="—"]');
      const initial = limit.value;
      expect(initial).not.toBe("");
      const validity = { badInput: true };
      Object.defineProperty(limit, "validity", { value: validity });
      limit.value = "";
      limit.dispatchEvent(new Event("change"));
      expect(limit.value).toBe(initial);
      expect(profile().alerts[0].above).toBe(original[0].above);
      validity.badInput = false;
      limit.value = "";
      limit.dispatchEvent(new Event("change"));
      expect(profile().alerts[0].above).toBeNull();
    } finally {
      unmount();
      saveProfile({ alerts: original });
    }
  });

  it.each([
    ["8333bc8f44ab", "CI (GitHub Actions)", "8333bc8f44ab"],
    ["a9ac83899eae", "CI (GitHub Actions)", "a9ac83899eae"],
    ["", "Local", "indeterminada"],
  ])("shows and copies the About identity for revision %s", async (sha, channel, revision) => {
    vi.stubEnv("OBD2_BUILD_REVISION", sha);
    const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    const { setLang } = await import("./i18n");
    const { state } = await import("./store");
    const { mount } = await import("./views/settings");
    const previousVersion = state.appVersion;
    state.appVersion = "0.9.0-beta";
    setLang("pt-BR");
    const root = document.getElementById("app")!;
    const unmount = mount(root);
    try {
      const about = [...root.querySelectorAll("section")].find((el) => el.querySelector("h2")?.textContent === "Sobre")!;
      expect(about.textContent).toContain("Versão 0.9.0-beta");
      expect(about.textContent).toContain(`Canal da compilação: ${channel} · Revisão: ${revision}`);
      const copy = [...about.querySelectorAll("button")].find((el) => el.textContent === "Copiar identificação")!;
      copy.click();
      expect(write).toHaveBeenCalledExactlyOnceWith(`Versão 0.9.0-beta · Canal da compilação: ${channel} · Revisão: ${revision}`);
      await vi.waitFor(() => expect(document.body.textContent).toContain("Identificação da compilação copiada."));
    } finally {
      unmount();
      state.appVersion = previousVersion;
    }
  });

  it("keeps the unit presets reachable with Tab when the units are mixed", async () => {
    const { saveUnits, UNIT_PRESETS, units } = await import("./units");
    const { mount } = await import("./views/settings");
    const before = { ...units() };
    const stops = (root: HTMLElement) => {
      const group = [...root.querySelectorAll<HTMLElement>("[role='radiogroup']")].find((g) => !g.classList.contains("theme-grid") && g.querySelector("button[role='radio']"))!;
      return [...group.querySelectorAll<HTMLButtonElement>("button")].map((b) => b.tabIndex);
    };
    const root = document.getElementById("app")!;
    for (const [mixed, expected] of [[true, 0], [false, 2]] as const) {
      const preset = Object.values(UNIT_PRESETS)[expected];
      const other = Object.values(UNIT_PRESETS).find((p) => p.speed !== preset.speed)!;
      saveUnits(mixed ? { ...preset, speed: other.speed } : preset);
      const unmount = mount(root);
      const tabs = stops(root);
      expect(tabs.filter((x) => x === 0)).toHaveLength(1);
      expect(tabs[expected]).toBe(0);
      unmount();
      root.replaceChildren();
    }
    saveUnits(before);
  });

  it("saves both limits of an alert typed one after the other, refuses a reversed range, and unmounts cleanly", async () => {
    const { setLang } = await import("./i18n");
    setLang("pt-BR");
    const { mount } = await import("./views/settings");
    const { profile } = await import("./prefs");
    const root = document.getElementById("app")!;
    const unmount = mount(root);

    const input = (label: RegExp) =>
      [...root.querySelectorAll<HTMLInputElement>("input[type=number]")].find((i) => label.test(i.getAttribute("aria-label") ?? ""))!;
    const change = (el: HTMLInputElement, value: string) => {
      el.value = value;
      el.dispatchEvent(new Event("change"));
    };
    const coolant = (p = profile()) => p.alerts.find((r) => r.key === "coolant_temp")!;

    change(input(/temperatura.*abaixo/i), "60");
    change(input(/temperatura.*acima/i), "105");
    expect(coolant()).toMatchObject({ below: 60, above: 105 });

    // Lower limit above the upper one: refused, nothing saved.
    change(input(/temperatura.*abaixo/i), "120");
    expect(coolant()).toMatchObject({ below: 60, above: 105 });

    // A comma decimal is accepted.
    change(input(/temperatura.*acima/i), "104,5");
    expect(coolant().above).toBe(104.5);

    if (typeof unmount === "function") unmount();
    root.innerHTML = "";
    expect(document.querySelectorAll("dialog, .overlay").length).toBe(0);
  });

  it("supports roving tabindex, arrow keys, and themechange sync in the theme radiogroup", async () => {
    const { setLang } = await import("./i18n");
    const { applyTheme, getTheme, THEMES } = await import("./theme");
    const { mount } = await import("./views/settings");
    setLang("pt-BR");
    applyTheme("dark");
    const root = document.getElementById("app")!;
    const unmount = mount(root);
    try {
      const group = root.querySelector<HTMLElement>(".theme-grid[role='radiogroup']")!;
      const cards = [...group.querySelectorAll<HTMLButtonElement>("button[role='radio']")];
      expect(cards).toHaveLength(THEMES.length);
      const darkIdx = THEMES.indexOf("dark");
      expect(cards[darkIdx].tabIndex).toBe(0);
      expect(cards[darkIdx].getAttribute("aria-checked")).toBe("true");
      expect(cards.filter((_, i) => i !== darkIdx).every((c) => c.tabIndex === -1)).toBe(true);

      // ArrowRight moves to next theme
      cards[darkIdx].focus();
      group.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
      const nextIdx = (darkIdx + 1) % THEMES.length;
      expect(getTheme()).toBe(THEMES[nextIdx]);
      expect(cards[nextIdx].tabIndex).toBe(0);
      expect(cards[nextIdx].getAttribute("aria-checked")).toBe("true");
      expect(cards[darkIdx].tabIndex).toBe(-1);

      // End moves to last theme
      group.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
      expect(getTheme()).toBe(THEMES[THEMES.length - 1]);
      expect(cards[THEMES.length - 1].getAttribute("aria-checked")).toBe("true");

      // External themechange keeps aria-checked synced
      applyTheme("night");
      const nightIdx = THEMES.indexOf("night");
      expect(cards[nightIdx].getAttribute("aria-checked")).toBe("true");
      expect(cards[nightIdx].tabIndex).toBe(0);
    } finally {
      unmount();
      applyTheme("dark");
    }
  });

  it("locks autoReconnect when notSaving is active and allows editing when disconnected", async () => {
    const { setLang } = await import("./i18n");
    const { emit, state } = await import("./store");
    const { prefs } = await import("./prefs");
    const { mount } = await import("./views/settings");
    setLang("pt-BR");
    state.connection = "connected";
    state.carSave = "off";
    const root = document.getElementById("app")!;
    const unmount = mount(root);
    try {
      const checkbox = [...root.querySelectorAll<HTMLInputElement>("input[type='checkbox']")]
        .find((el) => el.parentElement?.textContent?.includes("Reconectar"))!;
      expect(checkbox.disabled).toBe(true);
      const before = prefs().autoReconnect;
      checkbox.checked = !before;
      checkbox.dispatchEvent(new Event("change"));
      expect(prefs().autoReconnect).toBe(before);

      // Disconnecting re-enables editing
      state.connection = "disconnected";
      emit("connection");
      expect(checkbox.disabled).toBe(false);
      checkbox.checked = !before;
      checkbox.dispatchEvent(new Event("change"));
      expect(prefs().autoReconnect).toBe(!before);
    } finally {
      state.connection = "disconnected";
      state.carSave = "pending";
      unmount();
    }
  });
});
