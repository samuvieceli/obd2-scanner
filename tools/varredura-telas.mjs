import assert from "node:assert/strict";
import { parseArgs } from "node:util";
import enUS from "../src/locales/en-US.ts";
import ptBR from "../src/locales/pt-BR.ts";
import { THEMES } from "../src/theme.ts";
import { runQa } from "./qa-windows.mjs";

const languages = ["pt-BR", "en-US", "en-GB"];
const sizes = [[960, 620], [1280, 800]];
const routes = Object.keys(ptBR.nav).filter((k) => k !== "label");
const translationKey = "\\b(?:" + Object.keys(ptBR).join("|") + ")(?:\\.[a-zA-Z_][\\w-]*)+\\b";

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

async function scan(page) {
  page.setDefaultTimeout(15_000);
  await page.waitForURL((url) => ["http://tauri.localhost", "https://tauri.localhost"].includes(url.origin));
  const errors = new Set();
  page.on("pageerror", (error) => errors.add("JavaScript: " + error.message));
  const safety = page.locator('dialog[aria-labelledby="safety-title"]');
  await safety.getByRole("combobox").selectOption("pt-BR");
  await safety.getByRole("button", { name: "Li e concordo", exact: true }).click();
  await safety.waitFor({ state: "hidden" });

  const nav = page.getByRole("navigation");
  const open = async (route) => {
    const link = nav.locator('a[href="#/' + route + '"]');
    if (await link.getAttribute("aria-current") !== "page") await link.click();
    await nav.locator('a[href="#/' + route + '"][aria-current="page"]').waitFor();
    await page.locator("#content > *").first().waitFor({ state: "attached" });
  };

  const findings = new Map();
  for (const lang of languages) {
    const locale = lang === "pt-BR" ? ptBR : enUS;
    await page.locator(".sidebar-foot select.lang-select").filter({
      has: page.locator('option[value="en-GB"]'),
    }).selectOption(lang);
    await page.locator('html[lang="' + lang + '"]').waitFor({ state: "attached" });

    await open("connection");
    const demo = page.getByRole("radio", { name: new RegExp("^" + locale.connection.types.demo + "\\b") });
    assert.equal(await demo.getAttribute("aria-checked"), "true", "A varredura exige a conexão em Demonstração.");
    await page.getByRole("button", { name: locale.common.connect, exact: true }).click();
    await page.getByRole("button", { name: locale.common.disconnect, exact: true }).waitFor();
    await open("dashboard");
    await page.getByText(/\d+ (?:amostras válidas\/s|valid samples\/s)/).waitFor();

    for (const [width, height] of sizes) {
      await page.setViewportSize({ width, height });
      await page.waitForFunction(([w, h]) => innerWidth === w && innerHeight === h, [width, height]);
      console.log("Varrendo " + lang + " a " + width + "×" + height + ".");
      for (const [index, theme] of THEMES.entries()) {
        await open("settings");
        await page.locator(".theme-grid").getByRole("radio").nth(index).click();
        assert.equal(await page.locator("html").getAttribute("data-theme"), theme === "system" ? null : theme);
        for (const route of routes) {
          await open(route);
          // Give charts and other resize observers a full paint after navigation.
          await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
          for (const problem of await inspect(page)) {
            const key = route + ": " + problem;
            if (!findings.has(key)) findings.set(key, []);
            findings.get(key).push(lang + "/" + theme + "/" + width + "×" + height);
          }
        }
      }
    }

    await open("connection");
    await page.getByRole("button", { name: locale.common.disconnect, exact: true }).click();
    await page.getByRole("button", { name: locale.common.connect, exact: true }).waitFor();
  }
  for (const error of errors) console.error(error);
  for (const [problem, cases] of findings) console.error(problem + " (" + cases.length + " casos, exemplo: " + cases[0] + ")");
  assert.ok(!errors.size && !findings.size, "A varredura encontrou " + (errors.size + findings.size) + " problemas distintos.");
  console.log(routes.length * languages.length * THEMES.length * sizes.length + " combinações aprovadas.");
}

const { values: options } = parseArgs({ options: { reuse: { type: "boolean" } } });
await runQa(options, scan, "qa:telas");
