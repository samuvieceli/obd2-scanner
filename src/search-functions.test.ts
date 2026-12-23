// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it } from "vitest";
import { setLang, t, type Lang } from "./i18n";
import { state } from "./store";
import { mount as mountSettings } from "./views/settings";
import { close, initSearch, openSearch } from "./views/search";
import { SETTINGS_BLOCKS } from "./views/settings-blocks";

const SCREENS = ["connection", "dashboard", "hud", "journey", "performance", "guided", "prepurchase", "charts", "diagnostics", "vehicle", "terminal", "sessions", "glossary", "docs", "settings"];
const previous = { ...state };
initSearch(SCREENS);

const type = (query: string) => {
  const input = document.querySelector<HTMLInputElement>(".search-input")!;
  input.value = query;
  input.dispatchEvent(new Event("input"));
};
const first = () => {
  const li = document.querySelector(".search-item");
  return li ? [li.querySelector(".search-kind")!.textContent, li.querySelector("strong")!.textContent] : null;
};
const found = () => [...document.querySelectorAll(".search-item strong")].map((e) => e.textContent);
const start = (lang: Lang) => { setLang(lang); document.body.replaceChildren(); openSearch(); };

beforeEach(() => {
  location.hash = "";
  state.catalog = ["coolant_temp", "battery_voltage", "speed", "hybrid_battery_life"].map((key) => ({ key, pid: 0x05, unit: "", min: 0, max: 100, category: "engine" as const }));
});
afterEach(() => {
  close();
  Object.assign(state, previous);
});

it("finds functions by everyday words, before readings with the same word", () => {
  start("pt-BR");
  const cases: [string, string, string][] = [
    ["bateria", "test", "guided.tabs.battery"],
    ["preço", "setting", "cost.title"],
    ["unidades", "setting", "units.title"],
    ["otimizar", "setting", "linkOpt.title"],
    ["alerta", "setting", "settings.alerts"],
    ["superaquecimento", "panel", "dashboard.preset.cooling.name"],
    ["luz da injeção", "screen", "nav.diagnostics"],
    ["barulho", "screen", "nav.diagnostics"],
  ];
  cases.push(["velocidade", "pid", "pids.speed.name"]);
  for (const [query, kind, title] of cases) {
    type(query);
    expect([query, ...first() ?? []]).toEqual([query, t(`search.kinds.${kind}`), t(title)]);
  }
});

it("works in English too, and still puts the exact reading first", () => {
  start("en-US");
  type("overheating");
  expect(first()![1]).toBe(t("dashboard.preset.cooling.name"));
  type("price");
  expect(first()![1]).toBe(t("cost.title"));
  type(t("pids.speed.name"));
  expect(first()).toEqual([t("search.kinds.pid"), t("pids.speed.name")]);
});

it("finds nothing for a word that is nowhere, and offers no panel over a recording", () => {
  start("pt-BR");
  type("xyzabc");
  expect(first()).toBeNull();
  close();
  state.playback = {} as typeof state.playback;
  start("pt-BR");
  type("superaquecimento");
  expect(found()).not.toContain(t("dashboard.preset.cooling.name"));
});

it("opens the place of a result", () => {
  start("pt-BR");
  type("preço");
  document.querySelector(".search-item")!.dispatchEvent(new MouseEvent("mousedown"));
  expect(location.hash).toBe("#/settings");
  expect(document.querySelector(".search-input")).toBeNull();
});

it("every block offered by the search is a title of the Settings screen", () => {
  setLang("pt-BR");
  const root = document.createElement("div");
  const dispose = mountSettings(root) as unknown as () => void;
  const titles = [...root.querySelectorAll("section > h2")].map((e) => e.textContent);
  for (const key of Object.values(SETTINGS_BLOCKS)) expect(titles).toContain(t(key));
  dispose();
});
