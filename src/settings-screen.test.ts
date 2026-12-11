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
});
