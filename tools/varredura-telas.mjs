import assert from "node:assert/strict";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import enUS from "../src/locales/en-US.ts";
import ptBR from "../src/locales/pt-BR.ts";
import { THEMES } from "../src/theme.ts";
import { runQa } from "./qa-windows.mjs";

export const LANGUAGES = ["pt-BR", "en-US", "en-GB"];
export const SIZES = [[944, 620], [960, 620], [1280, 800]];
export const ROUTES = Object.keys(ptBR.nav).filter((k) => k !== "label");
const FILE_EXT = "(?:rs|ts|js|mjs|json|md|css|html|ps1|yml|toml|exe|zip|csv|pdf|png|txt)";
export const translationKey =
  "\\b(?:" + Object.keys(ptBR).join("|") + ")(?!\\." + FILE_EXT + "\\b)(?:\\.[a-zA-Z_][\\w-]*)+\\b";

export function formatContext(ctx) {
  return [ctx.lang, ctx.theme, ctx.size, ctx.route, ctx.step].filter(Boolean).join(" / ");
}

export function attachPageMonitors(page, getContext) {
  const errors = [];
  const push = (kind, detail) => {
    const ctx = formatContext(getContext());
    errors.push(`[${ctx}] ${kind}: ${detail}`);
  };
  page.on("pageerror", (error) => push("JavaScript", error?.message ?? String(error)));
  page.on("console", (msg) => {
    if (msg.type?.() === "error") push("Console", msg.text?.() ?? String(msg));
  });
  page.on("requestfailed", (req) => {
    const reason = req.failure?.()?.errorText ?? "falha de rede";
    push("Carregamento", `${req.url?.() ?? "?"} (${reason})`);
  });
  return errors;
}

export async function waitForRouteReady(page, route) {
  const nav = page.getByRole("navigation");
  await nav.locator('a[href="#/' + route + '"][aria-current="page"]').waitFor();
  await page.waitForFunction((target) => {
    const h = location.hash;
    const hashOk =
      h === "#/" + target
      || h.startsWith("#/" + target + "/")
      || (target === "connection" && (h === "" || h === "#"));
    const content = document.querySelector("#content");
    const hasContent = Boolean(content && content.firstElementChild && (content.textContent ?? "").trim().length > 0);
    if (!hashOk || !hasContent) return false;
    if (target === "docs") {
      const diagrams = [...content.querySelectorAll(".diagram")];
      return diagrams.every((box) => box.querySelector("svg, pre"));
    }
    return true;
  }, route);
}

async function inspect(page) {
  const problems = await page.evaluate((keyPattern) => {
    const issues = new Set();
    const raw = new RegExp(keyPattern + "|\\b(?:undefined|NaN)\\b");
    const label = (el) => el.localName + (el.id ? "#" + el.id : el.classList[0] ? "." + el.classList[0] : "");
    const width = document.documentElement.clientWidth;
    const checkText = (text) => {
      const match = raw.exec(text ?? "");
      if (match) issues.add("texto inválido: " + match[0]);
    };

    for (const el of document.querySelectorAll("body, body *")) {
      if (!el.getClientRects().length || getComputedStyle(el).visibility !== "visible") continue;
      if (!el.closest("pre, code, script, style")) {
        for (const child of el.childNodes) {
          if (child.nodeType === Node.TEXT_NODE) checkText(child.nodeValue);
        }
        for (const attr of ["aria-label", "title", "placeholder", "alt"]) checkText(el.getAttribute(attr));
      }
      if (!(el instanceof HTMLElement)) continue;
      const rect = el.getBoundingClientRect();
      if (rect.width && (rect.left < -1 || rect.right > width + 1)) {
        issues.add("fora da largura da janela: " + label(el));
      }
      const horizontallyScrollable = /^(auto|scroll)$/.test(getComputedStyle(el).overflowX);
      if ((horizontallyScrollable || el === document.body) && el.scrollWidth > el.clientWidth + 1) {
        issues.add("rolagem horizontal: " + label(el));
      }
    }
    for (const box of document.querySelectorAll("#content .diagram")) {
      if (!box.querySelector("svg")) issues.add("diagrama Mermaid não renderizado");
    }
    if (document.documentElement.scrollWidth > width + 1) issues.add("rolagem horizontal na janela");
    if (document.documentElement.scrollHeight > document.documentElement.clientHeight + 1) {
      issues.add("conteúdo fora da altura da janela");
    }
    return [...issues];
  }, translationKey);

  const unnamed = await page.getByRole("button", { name: "", exact: true }).count();
  if (unnamed) problems.push(unnamed + " botão(ões) sem nome acessível");
  return problems;
}

async function scan(page, _run, _data, _options, _processInfo, setStep) {
  page.setDefaultTimeout(15_000);
  await page.waitForURL((url) => ["http://tauri.localhost", "https://tauri.localhost"].includes(url.origin));
  const ctx = { lang: "pt-BR", theme: "system", size: "inicial", route: "safety", step: "aviso inicial" };
  setStep(formatContext(ctx));
  const errors = attachPageMonitors(page, () => ctx);
  const safety = page.locator('dialog[aria-labelledby="safety-title"]');
  await safety.getByRole("combobox").selectOption("pt-BR");
  await safety.getByRole("button", { name: "Li e concordo", exact: true }).click();
  await safety.waitFor({ state: "hidden" });

  const nav = page.getByRole("navigation");
  const open = async (route, step = "navegação") => {
    ctx.route = route;
    ctx.step = step;
    setStep(formatContext(ctx));
    const started = performance.now();
    const link = nav.locator('a[href="#/' + route + '"]');
    if (await link.getAttribute("aria-current") !== "page") await link.click();
    await waitForRouteReady(page, route);
    if (route === "docs") console.log("Documentação", formatContext(ctx), Math.round(performance.now() - started), "ms");
  };

  const findings = new Map();
  for (const lang of LANGUAGES) {
    ctx.lang = lang;
    ctx.step = "trocar idioma";
    setStep(formatContext(ctx));
    const locale = lang === "pt-BR" ? ptBR : enUS;
    await page.locator(".sidebar-foot select.lang-select").filter({
      has: page.locator('option[value="en-GB"]'),
    }).selectOption(lang);
    await page.locator('html[lang="' + lang + '"]').waitFor({ state: "attached" });

    await open("connection", "conectar demonstração");
    const demo = page.getByRole("radio", { name: new RegExp("^" + locale.connection.types.demo + "\\b") });
    assert.equal(await demo.getAttribute("aria-checked"), "true", "A varredura exige a conexão em Demonstração.");
    await page.getByRole("button", { name: locale.common.connect, exact: true }).click();
    await page.getByRole("button", { name: locale.common.disconnect, exact: true }).waitFor();
    await open("dashboard", "aguardar amostras");
    await page.getByTitle(/\d+ (?:amostras válidas\/s|valid samples\/s)/).waitFor();

    for (const [width, height] of SIZES) {
      ctx.size = width + "×" + height;
      ctx.step = "redimensionar";
      await page.setViewportSize({ width, height });
      await page.waitForFunction(([w, h]) => innerWidth === w && innerHeight === h, [width, height]);
      console.log("Varrendo " + lang + " a " + ctx.size + ".");
      for (const [index, theme] of THEMES.entries()) {
        ctx.theme = theme;
        await open("settings", "selecionar tema");
        await page.locator(".theme-grid").getByRole("radio").nth(index).click();
        assert.equal(await page.locator("html").getAttribute("data-theme"), theme === "system" ? null : theme);
        for (const route of ROUTES) {
          await open(route, "inspecionar tela");
          if (route === "docs" && index === 0 && width === SIZES[0][0]) {
            ctx.step = "renderizar diagramas";
            const diagramBtn = page.locator(".docs-list button").filter({ hasText: /Diagramas|Diagrams/i }).first();
            if (await diagramBtn.count()) {
              await diagramBtn.click();
              await waitForRouteReady(page, "docs");
            }
          }
          // Give charts and other resize observers a full paint after navigation.
          await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
          for (const problem of await inspect(page)) {
            const key = route + ": " + problem;
            if (!findings.has(key)) findings.set(key, []);
            findings.get(key).push(lang + "/" + theme + "/" + ctx.size);
          }
        }
      }
    }

    await open("connection", "desconectar demonstração");
    await page.getByRole("button", { name: locale.common.disconnect, exact: true }).click();
    await page.getByRole("button", { name: locale.common.connect, exact: true }).waitFor();
  }
  const uniqueErrors = [...new Set(errors)];
  for (const error of uniqueErrors) console.error(error);
  for (const [problem, cases] of findings) console.error(problem + " (" + cases.length + " casos, exemplo: " + cases[0] + ")");
  assert.ok(!uniqueErrors.length && !findings.size, "A varredura encontrou " + (uniqueErrors.length + findings.size) + " problemas distintos.");
  console.log(ROUTES.length * LANGUAGES.length * THEMES.length * SIZES.length + " combinações aprovadas.");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values: options } = parseArgs({ options: { reuse: { type: "boolean" } } });
  await runQa(options, scan, "qa:telas");
}
