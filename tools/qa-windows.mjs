import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { access, copyFile, mkdir, mkdtemp, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { randomUUID } from "node:crypto";
import { chromium } from "playwright-core";

const repo = fileURLToPath(new URL("..", import.meta.url));

async function testBackup(page, run) {
  const open = (name) => page.getByRole("navigation").getByRole("link", { name, exact: true }).click();
  const button = (name) => page.getByRole("button", { name, exact: true });
  const choose = async (path) => {
    const chooser = page.waitForEvent("filechooser");
    await button("Restaurar cópia de segurança").click();
    await (await chooser).setFiles(path);
  };
  const valid = join(run, "copia-de-teste.json");
  const invalid = join(run, "copia-danificada.json");
  const unsupported = join(run, "copia-de-outra-versao.json");
  const backup = {
    format: "obd2-scanner-backup", version: 1, createdAt: "2026-01-01T12:00:00Z", appVersion: "0.9.0-beta",
    anonymous: false, prefs: { profiles: [{ id: "qa-copia", name: "Carro de teste", vin: null }] }, storage: {}, journeys: [],
  };
  await writeFile(valid, JSON.stringify(backup));
  await writeFile(invalid, '{"version":');
  await writeFile(unsupported, JSON.stringify({ ...backup, version: 999 }));
  await open("Configurações");
  await choose(valid);
  const merge = button("Juntar com o que tenho");
  await merge.waitFor();
  await choose(invalid);
  await page.getByText(/texto está danificado/).last().waitFor();
  await merge.waitFor({ state: "hidden" });
  assert.equal(await button("Substituir").count(), 0);
  await choose(valid);
  await merge.waitFor();
  await merge.locator("..").getByRole("button", { name: "Cancelar", exact: true }).click();
  await merge.waitFor({ state: "hidden" });
  assert.equal(await page.locator('option[value="qa-copia"]').count(), 0);

  // Hold one real file read until a later selection has already been checked.
  await page.evaluate(() => {
    const read = File.prototype.text;
    File.prototype.text = async function () {
      const content = await read.call(this);
      if (this.name === "copia-de-teste.json") {
        const released = new Promise((resolve) => window.addEventListener("qa-release-backup", resolve, { once: true }));
        document.documentElement.dataset.qaBackupHeld = "true";
        await released;
        File.prototype.text = read;
      }
      return content;
    };
  });
  await choose(valid);
  await page.locator("html[data-qa-backup-held]").waitFor({ state: "attached" });
  await choose(unsupported);
  await page.getByText(/feita por uma versão diferente do programa/).waitFor();
  await page.evaluate(async () => {
    window.dispatchEvent(new Event("qa-release-backup"));
    await new Promise((resolve) => requestAnimationFrame(resolve));
  });
  assert.equal(await merge.count(), 0);
  assert.equal(await button("Substituir").count(), 0);

  await choose(valid);
  await merge.waitFor();
  const reloaded = page.waitForEvent("load");
  await merge.click();
  await reloaded;
  await page.locator('option[value="qa-copia"]').first().waitFor({ state: "attached" });
  console.log("Backup recusado limpa a oferta anterior; a cópia válida pode ser reaberta e restaurada.");
  console.log("Cancelar a prévia não restaura dados e concluir uma leitura atrasada não reabre a oferta antiga.");
}

async function testPlayback(page, data) {
  // A synthetic saved recording uses the same Rust loader and frame pages as
  // JSON files opened through the native file picker.
  const id = randomUUID();
  const folder = join(data, "historico", id);
  const started = Date.now() - 900_000;
  await mkdir(folder, { recursive: true });
  await writeFile(join(folder, "recording.json"), JSON.stringify({
    id: "recording:" + id, kind: "recording", vehicle: { profileId: "qa-replay", profileName: "Ensaio de reprodução" },
    startedAtUnixMs: started, endedAtUnixMs: started + 900_000, durationMs: 900_000, saved: true,
  }));
  await writeFile(join(folder, "session.json"), JSON.stringify({
    format_version: 1, app_version: "0.9.0-beta", started_at_unix_ms: started,
    protocol: "QA", adapter: "QA fixture", pids: [], vehicle: {},
    frames: Array.from({ length: 2701 }, (_, i) => ({
      t_ms: Math.round(i * 1000 / 3), values: { rpm: i === 2700 ? 4321 : 1800, speed: 36 },
    })),
  }));
  const nav = page.getByRole("navigation");
  await nav.getByRole("link", { name: "Configurações", exact: true }).click();
  await nav.getByRole("link", { name: "Gravações e relatórios", exact: true }).click();
  const history = page.locator("section").filter({ has: page.getByRole("heading", { name: "Histórico", exact: true }) });
  await history.getByRole("combobox").selectOption("profile:qa-replay");
  await history.getByRole("button", { name: "Reproduzir gravação", exact: true }).click();
  const player = page.getByRole("slider", { name: "Posição na gravação" });
  await player.waitFor();
  await page.getByRole("button", { name: "Pausar", exact: true }).click();
  const rpm = page.getByRole("article", { name: "Rotação do motor" }).locator(".value");
  assert.equal(await player.getAttribute("max"), "900000");
  await player.press("End");
  assert.equal(await player.inputValue(), "900000");
  await rpm.filter({ hasText: /4\D?321/ }).waitFor();
  await player.press("Home");
  assert.equal(await player.inputValue(), "0");
  await page.getByText("0:00 / 15:00", { exact: true }).waitFor();
  await rpm.filter({ hasText: /1\D?800/ }).waitFor();
  await page.getByRole("button", { name: "Fechar gravação", exact: true }).click();
  await player.waitFor({ state: "hidden" });
  console.log("Gravação de 15 minutos reaberta pelo Histórico, com saltos do fim para o início.");
}

async function testPrepurchase(page, longDrive) {
  const open = (name) => page.getByRole("navigation").getByRole("link", { name, exact: true }).click();
  const button = (name) => page.getByRole("button", { name, exact: true });
  await open("Conexão");
  await button("Conectar").click();
  await button("Desconectar").waitFor();
  await open("Checagem pré-compra");
  await button("Começar uma checagem").click();
  await button("Próximo").click();
  await button("Desligar o motor virtual").click();
  await button("Ler agora").click();
  await page.getByText("Primeira impressão", { exact: true }).waitFor();
  await button("Próximo").click();
  await button("Dar partida no motor virtual").click();
  await page.getByRole("heading", { name: "Motor em marcha lenta" }).waitFor();
  await button("Pular esta etapa").click();
  await button("Começar a volta").click();
  await button("Terminar a volta").waitFor();
  const readings = page.getByText(/^Gravando: [1-9]\d*(?:\.\d{3})* leituras?$/);
  await open("Gravações e relatórios");
  await readings.waitFor();
  if (longDrive) {
    // The Rust simulator and recorder use real elapsed time.
    for (let minute = 1; minute <= 15; minute++) {
      await delay(60_000);
      console.log(`Volta simulada longa: ${minute}/15 min.`);
    }
    const count = Number((await readings.textContent()).replace(/\D/g, ""));
    assert.ok(count >= 1000, `A volta longa gravou apenas ${count} leituras.`);
    console.log(`Volta longa registrou ${count.toLocaleString("pt-BR")} leituras.`);
  }
  await open("Checagem pré-compra");
  await button("Terminar a volta").click();
  await page.getByText("Modo demonstração: este resultado não foi guardado no histórico.", { exact: true })
    .waitFor({ timeout: 30_000 });
  await button("Relatório (PDF)").click();
  const heading = page.frameLocator("iframe.report-frame").getByRole("heading", { name: "Relatório de checagem pré-compra" });
  await heading.waitFor();
  await heading.click();
  await page.keyboard.press("Escape");
  await page.locator(".report-overlay").waitFor({ state: "hidden" });
  console.log("Checagem pré-compra percorreu motor desligado, partida, volta simulada e relatório.");
}

async function webViewEndpoint(data, app) {
  const activePort = join(data, "EBWebView", "DevToolsActivePort");
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline && app.exitCode === null && app.signalCode === null) {
    const value = await readFile(activePort, "utf8").catch((error) => {
      if (error.code === "ENOENT") return "";
      throw error;
    });
    const [port, endpoint] = value.trim().split(/\r?\n/);
    if (/^\d+$/.test(port) && Number(port) > 0 && Number(port) <= 65535
      && /^\/devtools\/browser\/[a-f\d-]+$/i.test(endpoint ?? "")) {
      return "ws://127.0.0.1:" + port + endpoint;
    }
    await delay(200);
  }
  const exit = app.exitCode === null && app.signalCode === null
    ? "o programa continuava aberto"
    : "o programa encerrou (código " + app.exitCode + ", sinal " + app.signalCode + ")";
  const files = await readdir(join(data, "EBWebView")).then((names) => names.slice(0, 20).join(", "), (error) => "pasta ilegível: " + error.code);
  throw new Error("WebView2 de teste indisponível: " + exit + "; conteúdo de EBWebView: " + (files || "vazio")
    + ". Use uma sessão Windows interativa, sem executar como administrador.");
}

async function checkChartSizing(page) {
  await page.locator(".chart-card canvas").first().waitFor();
  const cdp = await page.context().newCDPSession(page);
  try {
    for (const [width, height, deviceScaleFactor] of [[944, 620, 1.25], [1024, 720, 2.5]]) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor, mobile: false });
      await page.waitForFunction(() => {
        const canvases = [...document.querySelectorAll(".chart-card canvas")];
        return canvases.length > 0 && canvases.every((canvas) => {
          const card = canvas.closest(".chart-card");
          const bounds = canvas.getBoundingClientRect();
          const rightPadding = parseFloat(getComputedStyle(card).paddingRight);
          const contentRight = card.getBoundingClientRect().right - card.clientLeft - rightPadding;
          return bounds.right <= contentRight
            && canvas.width === Math.round(bounds.width * devicePixelRatio)
            && canvas.height === Math.round(bounds.height * devicePixelRatio);
        });
      });
    }
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride");
    await cdp.detach();
  }
}

async function smoke(page, run, data, options) {
  page.setDefaultTimeout(15_000);
  await page.waitForURL((url) => url.origin === "http://tauri.localhost" || url.origin === "https://tauri.localhost");
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const safety = page.locator('dialog[aria-labelledby="safety-title"]');
  await safety.getByRole("combobox").selectOption("pt-BR");
  await safety.getByRole("button", { name: "Li e concordo" }).click();
  await safety.waitFor({ state: "hidden" });
  const blackbox = page.locator('dialog[aria-labelledby="blackbox-intro-title"]');
  await blackbox.getByRole("button", { name: "Deixar desligada" }).click();
  await blackbox.waitFor({ state: "hidden" });

  const searchButton = page.locator(".search-btn");
  await searchButton.click();
  const searchPanel = page.locator(".search-sheet");
  const searchInput = searchPanel.getByRole("searchbox");
  await searchInput.waitFor();
  for (const key of ["Tab", "Shift+Tab"]) {
    await page.keyboard.press(key);
    assert.equal(await searchInput.evaluate((el) => document.activeElement === el), true);
  }
  await page.keyboard.press("Escape");
  await searchPanel.waitFor({ state: "hidden" });
  assert.equal(await searchButton.evaluate((el) => document.activeElement === el), true);

  const nav = page.getByRole("navigation");
  const open = (name) => nav.getByRole("link", { name, exact: true }).click();
  const button = (name) => page.getByRole("button", { name, exact: true });
  await open("Configurações");
  const portable = page.getByText("Versão portátil: configurações e dados ficam em", { exact: false });
  assert.ok((await portable.textContent())?.includes(basename(run) + "\\OBD2-Scanner-dados"),
    "A janela não confirmou a pasta portátil do teste: " + data);
  console.log("Aviso inicial e pasta portátil confirmados.");

  await open("Gráficos");
  await page.getByRole("button", { name: /Escolher parâmetros/ }).click();
  await page.getByText("Aguardando resposta do veículo.", { exact: true }).waitFor();
  assert.equal(await page.locator(".picker input[type=checkbox]").count(), 0);

  await open("Conexão");
  const demo = page.getByRole("radio", { name: /^Demonstração/ });
  assert.equal(await demo.getAttribute("aria-checked"), "true", "O teste só pode conectar em Demonstração.");
  await button("Conectar").click();
  await button("Desconectar").waitFor();
  await open("Painel ao vivo");
  const rate = page.getByText(/\d+ amostras válidas\/s/);
  const rpm = page.getByRole("article", { name: "Rotação do motor" }).locator(".value").filter({ hasText: /\d/ });
  await rate.waitFor();
  await rpm.waitFor();
  console.log("Demonstração conectada e RPM recebido pela interface.");
  await open("Veículo e prontidão");
  await page.getByText(/É um indício: cada inspeção tem suas regras/).waitFor();
  await open("Painel ao vivo");
  console.log("Prontidão lida ao abrir a tela na demonstração.");
  const enableTrip = button("Ativar computador de bordo");
  const disableTrip = button("Desativar computador de bordo");
  await enableTrip.waitFor();
  assert.equal(await page.getByText("Consumo agora", { exact: true }).count(), 0);
  await enableTrip.click();
  await disableTrip.waitFor();
  await page.getByText("Consumo agora", { exact: true }).waitFor();
  await page.getByRole("columnheader", { name: /Trip A/ }).waitFor();
  console.log("Computador de bordo desligado por padrão e Trip A/B disponíveis após ativar.");
  if (options.screenshot) await page.screenshot({ path: join(run, "painel.png") });

  await open("Testes de desempenho");
  await page.getByText(/leituras de velocidade por segundo/).waitFor();
  await button("Modo preciso para uma prova").click();
  await page.getByText(/Modo preciso ativo/).waitFor();
  await button("Cancelar modo preciso").click();
  await page.getByText(/O modo preciso foi cancelado/).waitFor();
  await button("Modo preciso para uma prova").waitFor();
  await open("Painel ao vivo");
  await rpm.waitFor();
  console.log("Modo preciso de uma prova, cancelamento e retomada dos sensores conferidos.");

  await open("Head-up display (HUD)");
  const viewport = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }));
  await button("Mini janela").click();
  await page.waitForFunction(() => innerWidth === 360);
  await page.keyboard.press("Escape");
  await page.waitForFunction(({ width, height }) => innerWidth === width && innerHeight === height, viewport);
  await open("Painel ao vivo");
  console.log("Mini janela fechada com Escape e dimensões restauradas.");

  const boost = "Pressão de sobrealimentação medida – A";
  const manifold = "Pressão absoluta do coletor de admissão (MAP)";
  const ethanol = page.getByRole("article", { name: "Teor de álcool no combustível" });
  await button("Admissão e turbo").click();
  for (const name of [boost, manifold]) {
    await page.getByRole("article", { name, exact: true }).locator(".value").filter({ hasText: /\d/ }).waitFor();
  }
  await open("Gráficos");
  await button("Turbo").click();
  for (const name of [boost, manifold]) {
    await page.locator(".chart-title strong").filter({ hasText: name }).waitFor();
  }
  await checkChartSizing(page);
  await open("Testes guiados");
  await page.getByRole("tab", { name: "Sondas e catalisador" }).click();
  await checkChartSizing(page);
  console.log("Gráficos ao vivo e das sondas conferidos em escalas de 125% e 250%.");
  await open("Painel ao vivo");
  await button("Injeção e combustível").click();
  await ethanol.locator(".value").filter({ hasText: /\d/ }).waitFor();
  console.log("Pressões de turbo e coletor em painéis e gráficos e teor de etanol na injeção conferidos.");

  await button("Escolher parâmetros").click();
  assert.ok(await page.locator(".picker input[type=checkbox]").count() > 0);
  await button("Quadro congelado (02)").click();
  await button("Ler").click();
  await page.locator(".parameter-mode").getByText(/P0301/).waitFor();
  await button("Monitores (06)").click();
  await button("Ler").click();
  await page.locator(".parameter-mode tbody tr").first().waitFor();
  await button("Identificação (09)").click();
  await button("Ler").click();
  await page.locator(".parameter-mode").getByText("SIMCAL-0001", { exact: true }).waitFor();
  await button("Ao vivo (01)").click();
  await button("Escolher parâmetros").click();
  console.log("Seletor antes da conexão e modos 01, 02, 06 e 09 conferidos.");

  await button("Visão geral").click();
  await open("Gráficos");
  await button("Elétrica").click();
  await open("Painel ao vivo");
  await button("Busca de problemas").click();
  const problem = page.getByRole("combobox", { name: "Qual problema você quer investigar?" });
  assert.equal(await problem.locator('option[value="catalystB2"]').isDisabled(), true);
  await problem.selectOption("overheating");
  const coolant = page.getByRole("article", { name: "Temperatura do líquido de arrefecimento" });
  await coolant.locator(".value").filter({ hasText: /\d/ }).waitFor();
  assert.equal(await page.locator(".value-grid > article").count(), 3);
  assert.equal(await rpm.count(), 0);
  await open("Gráficos");
  await page.getByRole("link", { name: /Os gráficos ao vivo acompanham a Busca de problemas/ }).waitFor();
  const focusedCharts = page.locator(".chart-title strong");
  await focusedCharts.nth(2).waitFor();
  assert.deepEqual(await focusedCharts.allTextContents(),
    ["Temperatura do líquido de arrefecimento (ECT)", "Temperatura do óleo do motor (EOT)", "Velocidade do veículo"]);
  await open("Painel ao vivo");
  await button("Sair da busca de problemas").click();
  await rpm.waitFor();
  await disableTrip.click();
  await enableTrip.waitFor();
  assert.equal(await button("Visão geral").getAttribute("aria-pressed"), "true");
  await open("Gráficos");
  assert.equal(await button("Elétrica").getAttribute("aria-pressed"), "true");
  console.log("Busca de problemas, gráficos focados e restauração dos painéis conferidos.");

  await open("Códigos de falha");
  await button("Ler códigos").click();
  await page.getByText("P0301", { exact: true }).first().waitFor();
  await page.getByText("P0171", { exact: true }).first().waitFor();
  console.log("Códigos sintéticos de falha lidos.");

  await open("Terminal AT");
  const command = page.locator("main").getByRole("textbox");
  const send = button("Enviar");
  const terminal = page.locator("pre.terminal");
  await command.waitFor();
  assert.equal(await send.isDisabled(), true);
  const beforeEmpty = await terminal.textContent();
  await command.fill("   ");
  assert.equal(await send.isDisabled(), true);
  await command.press("Enter");
  await command.press("Enter");
  assert.equal(await terminal.textContent(), beforeEmpty);
  await command.fill("ATI");
  assert.equal(await send.isEnabled(), true);
  await command.press("Enter");
  await terminal.filter({ hasText: /ELM327/i }).waitFor();
  assert.equal(await send.isDisabled(), true);
  await command.press("ArrowUp");
  assert.equal(await send.isEnabled(), true);
  await command.press("ArrowDown");
  assert.equal(await send.isDisabled(), true);
  console.log("Terminal bloqueia entradas vazias e acompanha digitação e histórico.");

  await open("Conexão");
  await page.getByText("Simular falhas de adaptador clone (demonstração)", { exact: true }).click();
  await button("Cair Bluetooth").click();
  await page.getByText("Adaptador reconectado. O veículo respondeu.", { exact: true }).first()
    .waitFor({ timeout: 40_000 });
  await open("Painel ao vivo");
  await rate.waitFor();
  await rpm.waitFor();
  await open("Conexão");
  await button("Desconectar").click();
  await button("Conectar").waitFor();
  console.log("Queda simulada, recuperação das leituras e desconexão conferidas.");

  await button("Conectar").click();
  await button("Desconectar").waitFor();
  await open("Gravações e relatórios");
  await button("Iniciar gravação").click();
  await page.getByText(/Gravando: [1-9][0-9]* leitura/).waitFor();
  await open("Conexão");
  await button("Desconectar").click();
  await button("Conectar").waitFor();
  await open("Gravações e relatórios");
  await button("Relatório da última gravação").click();
  const report = page.getByRole("dialog", { name: "Relatório de diagnóstico" });
  await page.frameLocator("iframe.report-frame").locator("h1").first().click();
  assert.equal(await report.locator("iframe").evaluate((el) => document.activeElement === el), true);
  await page.keyboard.press("Escape");
  await report.waitFor({ state: "hidden" });
  console.log("Escape fecha o relatório com o foco dentro dele.");
  await testPlayback(page, data);
  await testBackup(page, run);
  await testPrepurchase(page, options["long-drive"]);
  assert.deepEqual(errors, [], "Erros de JavaScript na janela do scanner.");
}

export async function runQa(options, check, command) {
  if (process.platform !== "win32") throw new Error("O teste da janela Tauri precisa do Windows com WebView2.");
  if (!options.reuse) {
    const npm = process.env.npm_execpath;
    if (!npm) throw new Error("Execute a compilação com npm run " + command + ".");
    const build = spawnSync(process.execPath, [npm, "run", "tauri", "--", "build", "--debug", "--no-bundle"], {
      cwd: repo,
      stdio: "inherit",
    });
    if (build.error) throw build.error;
    if (build.status !== 0) throw new Error("Falha ao compilar o scanner para o teste.");
  }

  const binary = join(repo, "target", "debug", "obd2-scanner.exe");
  await access(binary).catch(() => { throw new Error("Executável ausente. Rode npm run " + command + " para compilar."); });
  const parent = join(repo, "target", "qa-windows");
  await mkdir(parent, { recursive: true });
  const root = await realpath(parent);
  const run = await mkdtemp(join(root, "ensaio-"));
  const data = join(run, "OBD2-Scanner-dados");
  await mkdir(data);
  await writeFile(join(data, ".qa-write-probe"), "", { flag: "wx" });
  await rm(join(data, ".qa-write-probe"));
  const appPath = join(run, "OBD2-Scanner.exe");
  await copyFile(binary, appPath);
  await copyFile(join(repo, "packaging", "portable.txt"), join(run, "portable.txt"));

  const app = spawn(appPath, [], {
    cwd: run,
    stdio: "inherit",
    env: {
      ...process.env,
      WEBVIEW2_USER_DATA_FOLDER: data,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: options.manual ? "" : "--remote-debugging-port=0",
    },
  });
  const exited = once(app, "exit").catch(() => [null]);
  await once(app, "spawn");
  console.log("Janela real do scanner (" + app.pid + "). Dados de teste: " + data);
  const stop = () => app.kill();
  process.once("SIGINT", stop);
  let browser;
  let page;
  let passed = false;
  try {
    if (options.manual) {
      const [code] = await exited;
      if (code !== 0 && code !== null) throw new Error("A janela de teste encerrou com código " + code + ".");
    } else {
      browser = await chromium.connectOverCDP(await webViewEndpoint(data, app), { timeout: 10_000 });
      const context = browser.contexts()[0];
      page = context.pages()[0] ?? await context.waitForEvent("page", { timeout: 10_000 });
      await check(page, run, data, options);
    }
    passed = true;
  } catch (error) {
    if (page) await page.screenshot({ path: join(run, "falha.png"), timeout: 3000 }).catch(() => {});
    throw error;
  } finally {
    await browser?.close().catch(() => {});
    if (app.exitCode === null && app.signalCode === null) app.kill();
    await exited;
    process.removeListener("SIGINT", stop);
    if (passed && !options.screenshot) {
      const resolved = await realpath(run);
      if (dirname(resolved) === root && basename(resolved).startsWith("ensaio-")) {
        await rm(resolved, { recursive: true, maxRetries: 4, retryDelay: 200 });
      }
    } else {
      console.log("Evidências preservadas em " + run);
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values: options } = parseArgs({
    options: { manual: { type: "boolean" }, reuse: { type: "boolean" }, screenshot: { type: "boolean" }, "long-drive": { type: "boolean" } },
  });
  await runQa(options, smoke, "qa:windows");
}
