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
  document.body.innerHTML = "";
});

describe("Connection screen on a real page", () => {
  it("first steps lead straight to the three usual goals, connected or not", async () => {
    const { setLang } = await import("./i18n");
    setLang("pt-BR");
    const { mount } = await import("./views/connection");
    const root = document.getElementById("app")!;
    const unmount = mount(root);

    const goals = [...root.querySelectorAll<HTMLAnchorElement>(".first-steps .goals a")];
    expect(goals.map((a) => [a.textContent, a.getAttribute("href")])).toEqual([
      ["Ver se tem defeito", "#/diagnostics"],
      ["Ver consumo", "#/journey"],
      ["Checar carro usado", "#/prepurchase"],
    ]);

    if (typeof unmount === "function") unmount();
  });
});
