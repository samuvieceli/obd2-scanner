import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { access, copyFile, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { chromium } from "playwright-core";

const repo = fileURLToPath(new URL("..", import.meta.url));
const { values: options } = parseArgs({
  options: { manual: { type: "boolean" }, reuse: { type: "boolean" }, screenshot: { type: "boolean" } },
});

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
  throw new Error("WebView2 de teste indisponível. Use uma sessão Windows interativa, sem executar como administrador.");
}

async function smoke(page, run, data) {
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
  assert.deepEqual(await page.locator(".chart-title strong").allTextContents(),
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
  assert.deepEqual(errors, [], "Erros de JavaScript na janela do scanner.");
}

async function runQa() {
  if (process.platform !== "win32") throw new Error("O teste da janela Tauri precisa do Windows com WebView2.");
  if (!options.reuse) {
    const npm = process.env.npm_execpath;
    if (!npm) throw new Error("Execute a compilação com npm run qa:windows.");
    const build = spawnSync(process.execPath, [npm, "run", "tauri", "--", "build", "--debug", "--no-bundle"], {
      cwd: repo,
      stdio: "inherit",
    });
    if (build.error) throw build.error;
    if (build.status !== 0) throw new Error("Falha ao compilar o scanner para o teste.");
  }

  const binary = join(repo, "target", "debug", "obd2-scanner.exe");
  await access(binary).catch(() => { throw new Error("Executável ausente. Rode npm run qa:windows para compilar."); });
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
      await smoke(page, run, data);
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

await runQa();
