import { describe, expect, it, vi } from "vitest";
import { configDefaults } from "vitest/config";
import viteConfig from "../vite.config.ts";
import { THEMES } from "../src/theme.ts";
import { attachPageMonitors, LANGUAGES, ROUTES, SIZES, translationKey, waitForRouteReady } from "./varredura-telas.mjs";

describe("configuração de testes e varredura de telas (4B2)", () => {
  it("exclui target/** no Vitest preservando exclusões padrão e configuração do Vite", () => {
    const resolved = viteConfig({ command: "serve", mode: "test" });
    expect(resolved.test?.exclude).toContain("target/**");
    for (const pattern of configDefaults.exclude) {
      expect(resolved.test?.exclude).toContain(pattern);
    }
    expect(resolved.build?.target).toBe("es2022");
    expect(resolved.server?.port).toBe(1420);
  });

  it("inclui 944×620 nas combinações da varredura de telas (1.080 combinações)", () => {
    expect(SIZES).toEqual([[944, 620], [960, 620], [1280, 800]]);
    expect(ROUTES.length * LANGUAGES.length * THEMES.length * SIZES.length).toBe(1080);
  });

  it("captura erros de página, console e carregamento com contexto completo", () => {
    const listeners = new Map();
    const fakePage = {
      on(event, fn) { listeners.set(event, fn); },
    };
    const ctx = { lang: "pt-BR", theme: "paper", size: "944×620", route: "docs", step: "renderizar diagramas" };
    const errors = attachPageMonitors(fakePage, () => ctx);

    listeners.get("console")({ type: () => "log", text: () => "ignorado" });
    listeners.get("console")({ type: () => "warning", text: () => "aviso ignorado" });
    expect(errors).toEqual([]);

    listeners.get("pageerror")(new Error("falha induzida"));
    listeners.get("console")({ type: () => "error", text: () => "erro de console" });
    listeners.get("requestfailed")({ url: () => "http://tauri.localhost/mermaid.js", failure: () => ({ errorText: "net::ERR_FAILED" }) });

    expect(errors).toEqual([
      "[pt-BR / paper / 944×620 / docs / renderizar diagramas] JavaScript: falha induzida",
      "[pt-BR / paper / 944×620 / docs / renderizar diagramas] Console: erro de console",
      "[pt-BR / paper / 944×620 / docs / renderizar diagramas] Carregamento: http://tauri.localhost/mermaid.js (net::ERR_FAILED)",
    ]);
  });

  it("aguarda destino exato e término dos diagramas na documentação", async () => {
    const waitNav = vi.fn().mockResolvedValue(undefined);
    const waitFn = vi.fn().mockResolvedValue(undefined);
    const fakePage = {
      getByRole: () => ({ locator: (sel) => ({ waitFor: () => waitNav(sel) }) }),
      waitForFunction: waitFn,
    };
    await waitForRouteReady(fakePage, "docs");
    expect(waitNav).toHaveBeenCalledWith('a[href="#/docs"][aria-current="page"]');
    expect(waitFn).toHaveBeenCalledTimes(1);
    const [predicate, arg] = waitFn.mock.calls[0];
    expect(arg).toBe("docs");
    expect(typeof predicate).toBe("function");

    // Confirma que a rota padrão "connection" aceita hash inicial vazio, mas outras rotas exigem hash exato.
    const prevLocation = globalThis.location;
    const prevDocument = globalThis.document;
    try {
      const fakeContent = { firstElementChild: {}, textContent: "ok", querySelectorAll: () => [] };
      globalThis.document = { querySelector: () => fakeContent };
      globalThis.location = { hash: "" };
      expect(predicate("connection")).toBe(true);
      expect(predicate("dashboard")).toBe(false);
      globalThis.location = { hash: "#/dashboard" };
      expect(predicate("dashboard")).toBe(true);
      expect(predicate("connection")).toBe(false);
    } finally {
      globalThis.location = prevLocation;
      globalThis.document = prevDocument;
    }

    // Nomes de arquivos nos diagramas não são chaves de tradução vazadas, mas chaves reais continuam sendo pegas.
    const keyRe = new RegExp(translationKey);
    expect(keyRe.test("connection.rs")).toBe(false);
    expect(keyRe.test("report.json")).toBe(false);
    expect(keyRe.test("journey.ts")).toBe(false);
    expect(keyRe.test("connection.types.demo")).toBe(true);
    expect(keyRe.test("docs.title")).toBe(true);
  });
});
