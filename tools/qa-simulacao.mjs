import assert from "node:assert/strict";
import { readdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import { runQa } from "./qa-windows.mjs";
import { createCarState, startElmSimulator } from "./sim-elm-tcp.mjs";

const profileName = "Civic Simulado";
const alertSignals = [
  { key: "coolant_temp", name: "Temperatura do líquido de arrefecimento (ECT)", reading: /^115$/ },
  // ATRV adds the adapter's offset. PID 07 reports LTFT at the wire resolution.
  { key: "battery_voltage", name: "Tensão no conector OBD", reading: /^11,50$/ },
  { key: "ltft_b1", name: "Correção de combustível de longo prazo – banco 1", reading: /^24,2$/ },
];

async function acceptSafety(page) {
  const safety = page.locator('dialog[aria-labelledby="safety-title"]');
  await safety.getByRole("combobox").selectOption("pt-BR");
  await safety.getByRole("button", { name: "Li e concordo", exact: true }).click();
  await safety.waitFor({ state: "hidden" });
}

async function openNav(page, name) {
  const link = page.getByRole("navigation").getByRole("link", { name, exact: true });
  await link.click();
  await link.evaluate((el) => el.getAttribute("href")).then(async (href) => {
    if (href) {
      await page.getByRole("navigation").locator(`a[href="${href}"][aria-current="page"]`).waitFor();
      await page.waitForFunction((target) => {
        const content = document.querySelector("#content");
        return location.hash === target && Boolean(content && content.firstElementChild && (content.textContent ?? "").trim().length > 0);
      }, href);
    }
  });
}

async function checkAlerts(page) {
  const picker = page.getByRole("button", { name: "Escolher parâmetros", exact: true });
  await picker.click();
  for (const { key } of alertSignals) {
    await page.locator(`input[data-debug-action="dashboard-parameter-${key}"]`).check();
  }
  await picker.click();
  for (const { name, reading } of alertSignals) {
    await page.getByRole("article", { name, exact: true }).locator(".value").filter({ hasText: reading }).waitFor();
  }

  // LTFT must stay above the limit for five seconds of live readings.
  const alertPill = page.locator(".topbar .status button.pill-rec");
  const names = alertSignals.map(({ name }) => name);
  await page.waitForFunction((expected) => {
    const title = document.querySelector(".topbar .status button.pill-rec")?.getAttribute("title");
    return title && expected.every((name) => title.includes(name));
  }, names);
  await openNav(page, "Gráficos");
  await alertPill.click();
  const summary = page.getByRole("dialog", { name: "Alertas da conexão", exact: true });
  await summary.getByRole("heading", { name: "Ativos agora", exact: true }).waitFor();
  const active = await summary.locator(".alerts-sheet-item.active strong").allTextContents();
  assert.deepEqual(active.sort(), names.sort(), "Alertas ativos mostrados no resumo.");
  assert.equal(await alertPill.innerText(), `${names.length} alertas ativos`);
  await summary.getByRole("button", { name: "Fechar", exact: true }).click();
  await summary.waitFor({ state: "hidden" });
  console.log("Alertas confirmados: " + names.join(", ") + ".");
}

async function captureFailure(page, run, step, error, diagnostics, state, processInfo) {
  const ui = await page.evaluate(() => ({
    route: location.hash,
    status: [...document.querySelectorAll(".topbar .status > *")].map((el) => ({
      text: el.textContent, title: el.getAttribute("title"),
    })),
    readings: [...document.querySelectorAll(".value-grid article")].map((el) => ({
      name: el.getAttribute("aria-label"), value: el.querySelector(".value")?.textContent,
    })),
    dialogs: [...document.querySelectorAll("dialog[open]")].map((el) => el.innerText),
  })).catch((err) => ({ unavailable: err.message }));
  const reportPath = join(run, "falha-simulacao.json");
  const existing = await readFile(reportPath, "utf8").then((t) => JSON.parse(t), () => null);
  const payload = {
    firstError: existing?.firstError ?? { step, error: error.message },
    step, error: error.message,
    pageErrors: diagnostics.pageErrors,
    consoleErrors: diagnostics.consoleErrors,
    requestFailures: diagnostics.requestFailures,
    windowClosedAt: diagnostics.windowClosedAt,
    process: processInfo ? processInfo() : null,
    ui,
    simulator: {
      scenario: state.scenario, engineOff: state.engineOff, commandsHandled: state.commandsHandled,
      coolant: state.coolant, voltage: state.voltage, ltft: state.ltft, supportedPids: state.supportedPids,
      storedDtcs: state.storedDtcs, pendingDtcs: state.pendingDtcs, permanentDtcs: state.permanentDtcs,
    },
  };
  const results = await Promise.allSettled([
    page.screenshot({ path: join(run, "falha.png"), timeout: 3000 }),
    writeFile(reportPath, JSON.stringify(payload, null, 2)),
  ]);
  for (const result of results) {
    if (result.status === "rejected") console.warn("Falha ao salvar evidência do ensaio: " + result.reason.message);
  }
}

async function simulate(page, run, data, _options, processInfo) {
  page.setDefaultTimeout(15_000);
  await page.waitForURL((url) => ["http://tauri.localhost", "https://tauri.localhost"].includes(url.origin));
  let step = "Aviso inicial e privacidade padrão";
  const diagnostics = {
    pageErrors: [],
    consoleErrors: [],
    requestFailures: [],
    windowClosedAt: null,
  };
  page.on("pageerror", (error) => diagnostics.pageErrors.push(`[${step}] ${error.message}`));
  page.on("console", (msg) => {
    if (msg.type() === "error") diagnostics.consoleErrors.push(`[${step}] ${msg.text()}`);
  });
  page.on("requestfailed", (req) => {
    diagnostics.requestFailures.push(`[${step}] ${req.url()} (${req.failure()?.errorText ?? "erro"})`);
  });
  page.on("close", () => {
    diagnostics.windowClosedAt ??= { step, at: new Date().toISOString() };
  });

  await acceptSafety(page);

  // 1. A clean portable profile starts with private export settings.
  await openNav(page, "Configurações");
  const settingsPt = await page.locator("main").textContent();
  assert.equal(settingsPt?.includes("ai.privacy"), false);
  const privateExport = page.getByRole("radio", { name: /Privado \(recomendado\)/ });
  assert.ok(await privateExport.isChecked(), "A configuração padrão deve ser Privado.");

  // 2. Connect via Wi-Fi to synthetic MAP-only vehicle with active alerts & DTCs.
  const state = createCarState("trouble_map_only");
  const sim = await startElmSimulator(state);
  step = "Conexão e criação do perfil";
  try {
    await openNav(page, "Conexão");
    await page.getByRole("radio", { name: /Wi-Fi/i }).click();
    await page.getByLabel(/Endereço|IP/i).first().fill("127.0.0.1");
    await page.getByLabel(/Porta/i).first().fill(String(sim.port));
    await page.getByRole("button", { name: "Conectar", exact: true }).click();
    await page.getByRole("button", { name: "Desconectar", exact: true }).waitFor({ timeout: 25_000 });

    const carDialog = page.locator('dialog[open][aria-labelledby="car-choice-title"]');
    await carDialog.waitFor({ state: "visible", timeout: 10_000 });
    assert.equal((await carDialog.textContent())?.includes("caixa-preta"), false);
    const nameInput = carDialog.locator('input[type="text"]');
    await nameInput.fill(profileName);
    await carDialog.getByRole("button", { name: /Criar um perfil para este carro/i }).click();
    await carDialog.waitFor({ state: "hidden" });

    const linkDialog = page.locator('dialog[open][aria-labelledby="link-ask-title"]');
    if (await linkDialog.isVisible().catch(() => false)) {
      await linkDialog.getByRole("button", { name: /Decidir depois/i }).click();
    }

    // 3. Dashboard: MAP-only prompt, overheating badge, trip computer and persistent alerts.
    step = "Painel ao vivo e aviso de motor MAP";
    await openNav(page, "Painel ao vivo");
    await page.getByTitle(/\d+ amostras válidas\/s/).waitFor({ timeout: 15_000 });
    const mapDialog = page.getByRole("dialog", { name: "Dados do motor", exact: true });
    await mapDialog.waitFor({ state: "visible", timeout: 10_000 });
    const mapText = await mapDialog.textContent();
    assert.equal(mapText?.includes("engine.promptTitle"), false);
    await mapDialog.getByRole("button", { name: "Pular", exact: true }).click();
    await mapDialog.waitFor({ state: "hidden" });

    await page.locator(".warm-hot").filter({ hasText: "Motor superaquecendo" }).waitFor({ timeout: 10_000 });

    await page.getByRole("button", { name: "Ativar computador de bordo", exact: true }).click();
    await page.getByText("Consumo agora", { exact: true }).waitFor();

    step = "Seleção de parâmetros e alertas ativos";
    await checkAlerts(page);

    // 3b. Performance screen shows live detector readiness status beside speedometer.
    step = "Testes de desempenho";
    await openNav(page, "Testes de desempenho");
    await page.locator(".perf-live .perf-status").filter({ hasText: /0–100 km\/h/ }).waitFor({ timeout: 10_000 });

    // 4. Unified in-app confirmation dialog for Clear DTCs (works in WebView2!).
    step = "Confirmação de apagamento dos códigos simulados";
    state.engineOff = true;
    await openNav(page, "Códigos de falha");
    await page.getByRole("button", { name: "Ler códigos", exact: true }).click();
    await page.getByText("P0301", { exact: true }).first().waitFor();
    await page.getByRole("button", { name: "Apagar códigos", exact: true }).click();
    const confirmClear = page.locator("dialog[open]").last();
    await confirmClear.waitFor({ state: "visible" });
    await confirmClear.getByRole("button", { name: "Apagar códigos", exact: true }).click();
    await confirmClear.waitFor({ state: "hidden" });
    await page.getByText("Nenhum código.", { exact: true }).first().waitFor({ timeout: 10_000 });
    assert.equal(await page.getByText("P0301", { exact: true }).count(), 0);
    await page.getByText("P0420", { exact: true }).first().waitFor();
    assert.deepEqual(state.storedDtcs, [], "O simulador deve confirmar o apagamento dos códigos armazenados.");

    // 5. Active recording + TCP drop + reconnect + Markdown v3.0.1 privacy check.
    step = "Gravação, queda de Wi-Fi e reconexão";
    state.engineOff = false;
    await openNav(page, "Gravações e relatórios");
    await page.getByRole("button", { name: "Iniciar gravação", exact: true }).click();
    await page.getByRole("button", { name: "Parar gravação", exact: true }).waitFor();
    await delay(2500);
    sim.dropConnections();
    await page.getByText("Adaptador reconectado. O veículo respondeu.", { exact: true }).first().waitFor({ timeout: 20_000 });
    await page.getByRole("button", { name: "Parar gravação", exact: true }).click();
    const postRec = page.locator("dialog.post-recording-dialog[open]");
    await postRec.waitFor({ state: "visible" });
    await postRec.getByRole("button", { name: "Concluir", exact: true }).click();
    await postRec.waitFor({ state: "hidden" });

    step = "Geração do Markdown privado";
    const history = join(data, "historico");
    const histIds = await readdir(history, { withFileTypes: true });
    const sessions = histIds.filter((item) => item.isDirectory());
    assert.equal(sessions.length, 1, "Deve haver uma gravação no histórico portátil.");
    const sessionFolder = join(history, sessions[0].name);
    const mdPath = join(sessionFolder, "COMPLETO_DIRETO.md");
    let mdDireto = "";
    for (let i = 0; i < 20; i++) {
      mdDireto = await readFile(mdPath, "utf8").catch((readError) => {
        if (readError.code !== "ENOENT") throw readError;
        return "";
      });
      if (mdDireto) break;
      await delay(250);
    }
    assert.match(mdDireto, /"md_schema_version":\s*"3\.0\.1"/);
    assert.match(mdDireto, /^\*\*Privacidade aplicada:\*\* Privado$/m);
    const raw = JSON.parse(await readFile(join(sessionFolder, "session.json"), "utf8"));
    assert.equal(raw.vehicle.vin, state.vin, "O VIN sintético deve estar presente na gravação local.");
    assert.ok(raw.frames.length > 0, "A gravação deve conter leituras simuladas.");
    assert.ok(!mdDireto.includes(state.vin), "O Markdown Privado expôs o VIN sintético.");
    assert.ok(!mdDireto.includes(profileName), "O Markdown Privado expôs o nome do perfil.");

    assert.deepEqual(diagnostics.pageErrors, [], "Erros de JavaScript na simulação.");
    assert.deepEqual(diagnostics.consoleErrors, [], "Erros de console na simulação.");
    assert.deepEqual(diagnostics.requestFailures, [], "Falhas de carregamento na simulação.");
    console.log("Simulação Wi-Fi completa aprovada (perfil customizado, alertas, limpeza de DTCs, queda TCP e Markdown v3.0.1).");
  } catch (error) {
    await captureFailure(page, run, step, error, diagnostics, state, processInfo);
    throw error;
  } finally {
    await sim.close();
  }
}

const { values: options } = parseArgs({
  options: { reuse: { type: "boolean" }, screenshot: { type: "boolean" } },
});
await runQa(options, simulate, "qa:simulacao");
