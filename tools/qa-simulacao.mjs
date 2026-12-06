import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import { runQa } from "./qa-windows.mjs";
import { createCarState, startElmSimulator } from "./sim-elm-tcp.mjs";

async function acceptSafety(page) {
  const safety = page.locator('dialog[aria-labelledby="safety-title"]');
  await safety.getByRole("combobox").selectOption("pt-BR");
  await safety.getByRole("button", { name: "Li e concordo", exact: true }).click();
  await safety.waitFor({ state: "hidden" });
}

async function openNav(page, name) {
  await page.getByRole("navigation").getByRole("link", { name, exact: true }).click();
  await page.locator("#content > *").first().waitFor({ state: "attached" });
}

async function simulate(page, _run, data) {
  page.setDefaultTimeout(15_000);
  await page.waitForURL((url) => ["http://tauri.localhost", "https://tauri.localhost"].includes(url.origin));
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));

  await acceptSafety(page);

  // 1. Settings privacy check in pt-BR and en-US (no raw translation keys).
  await openNav(page, "Configurações");
  const settingsPt = await page.locator("main").textContent();
  assert.equal(settingsPt?.includes("ai.privacy"), false);
  assert.ok(settingsPt?.includes("Privacidade"));

  // 2. Connect via Wi-Fi to synthetic MAP-only vehicle with active alerts & DTCs.
  const state = createCarState("trouble_map_only");
  const sim = await startElmSimulator(state);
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
    await nameInput.fill("Civic Simulado");
    await carDialog.getByRole("button", { name: /Criar um perfil para este carro/i }).click();
    await carDialog.waitFor({ state: "hidden" });

    const linkDialog = page.locator('dialog[open][aria-labelledby="link-ask-title"]');
    if (await linkDialog.isVisible().catch(() => false)) {
      await linkDialog.getByRole("button", { name: /Decidir depois/i }).click();
    }

    // 3. Dashboard: MAP-only prompt, overheating badge, fuel source badge, and 3 persistent alerts.
    await openNav(page, "Painel ao vivo");
    await page.getByText(/\d+ amostras válidas\/s/).waitFor({ timeout: 15_000 });
    const mapDialog = page.locator('[role="dialog"][aria-modal="true"]').last();
    await mapDialog.waitFor({ state: "visible", timeout: 10_000 });
    const mapText = await mapDialog.textContent();
    assert.equal(mapText?.includes("engine.promptTitle"), false);
    assert.ok(mapText?.includes("Dados do motor"));
    await mapDialog.getByRole("button", { name: "Pular", exact: true }).click();
    await mapDialog.waitFor({ state: "hidden" });

    await page.locator(".warm-hot").filter({ hasText: "Motor superaquecendo" }).waitFor({ timeout: 10_000 });

    await page.getByRole("button", { name: "Ativar computador de bordo", exact: true }).click();
    await page.getByText("Consumo agora", { exact: true }).waitFor();

    const alertPill = page.locator('.topbar .status button.pill-rec');
    await alertPill.filter({ hasText: "3 alertas ativos" }).waitFor({ timeout: 12_000 });
    await openNav(page, "Gráficos");
    await alertPill.click();
    const alertsSummary = page.locator('dialog[open][aria-labelledby="alerts-summary-title"]');
    await alertsSummary.waitFor({ state: "visible" });
    assert.ok((await alertsSummary.textContent())?.includes("Ativos agora"));
    await alertsSummary.getByRole("button", { name: "Fechar", exact: true }).click();
    await alertsSummary.waitFor({ state: "hidden" });

    // 3b. Performance screen shows live detector readiness status beside speedometer.
    await openNav(page, "Testes de desempenho");
    await page.locator(".perf-live .perf-status").filter({ hasText: /0–100 km\/h/ }).waitFor({ timeout: 10_000 });

    // 4. Unified in-app confirmation dialog for Clear DTCs (works in WebView2!).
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

    // 5. Active recording + TCP drop + reconnect + Markdown v3.0.0 privacy check.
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

    const histIds = await readdir(join(data, "historico"));
    assert.ok(histIds.length >= 1);
    const mdPath = join(data, "historico", histIds[0], "COMPLETO_DIRETO.md");
    let mdDireto = "";
    for (let i = 0; i < 20; i++) {
      mdDireto = await readFile(mdPath, "utf8").catch(() => "");
      if (mdDireto) break;
      await delay(250);
    }
    assert.ok(mdDireto.length > 0);
    assert.equal(mdDireto.includes("93HFA16808Z123456"), false);

    console.log("Simulação Wi-Fi completa aprovada (perfil customizado, alertas, limpeza de DTCs, queda TCP e Markdown v3.0.0).");
  } finally {
    await sim.close();
  }

  assert.deepEqual(errors, [], "Erros de JavaScript na simulação.");
}

const { values: options } = parseArgs({
  options: { reuse: { type: "boolean" }, screenshot: { type: "boolean" } },
});
await runQa(options, simulate, "qa:simulacao");
