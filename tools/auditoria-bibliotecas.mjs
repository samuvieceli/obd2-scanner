// Resume os relatórios de `cargo audit --json` e `npm audit --json` (F-7).
// Uso: node tools/auditoria-bibliotecas.mjs rust.json npm.json
// Escreve o texto do aviso; a primeira linha ("Impressão: ...") identifica o
// conjunto de alertas, para não abrir aviso repetido quando nada mudou.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

function readJson(path) {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return null;
  }
}

/** Alertas do Rust: { id, pacote, versão, título }. */
export function rustFindings(report) {
  const list = [...(report?.vulnerabilities?.list ?? [])];
  for (const kind of Object.values(report?.warnings ?? {})) list.push(...(Array.isArray(kind) ? kind : []));
  return list
    .filter((item) => item?.advisory?.id)
    .map((item) => ({
      id: item.advisory.id,
      pkg: item.package?.name ?? item.advisory.package ?? "?",
      version: item.package?.version ?? "?",
      title: item.advisory.title ?? "",
    }));
}

/** Alertas do npm: { id, pacote, gravidade }. */
export function npmFindings(report) {
  return Object.values(report?.vulnerabilities ?? {}).map((v) => ({
    id: `npm:${v.name}@${v.range ?? "*"}`,
    pkg: v.name,
    severity: v.severity ?? "?",
  }));
}

export function fingerprint(rust, npm) {
  return [...new Set([...rust.map((f) => `${f.id}:${f.pkg}@${f.version}`), ...npm.map((f) => `${f.id}:${f.severity}`)])].sort().join(" ");
}

export function issueBody(rust, npm) {
  const lines = [`Impressão: ${fingerprint(rust, npm) || "nenhum"}`, ""];
  lines.push("Verificação semanal das bibliotecas de terceiros (F-7). Para o dono: uma IA analisa cada linha e propõe a atualização; nada muda sozinho.", "");
  lines.push("## Rust (`cargo audit`)", "");
  lines.push(...(rust.length ? rust.map((f) => `- ${f.id}: \`${f.pkg}\` ${f.version}: ${f.title}`) : ["- Nenhum alerta."]), "");
  lines.push("## Interface (`npm audit`)", "");
  lines.push(...(npm.length ? npm.map((f) => `- \`${f.pkg}\`: gravidade ${f.severity}`) : ["- Nenhum alerta."]));
  return lines.join("\n");
}

/** Um relatório que não veio inteiro (rede, base de alertas) é erro, não "nenhum alerta". */
export function complete(rustReport, npmReport) {
  const problems = [];
  if (!rustReport?.vulnerabilities) problems.push("cargo audit não gerou o relatório");
  if (!npmReport || npmReport.error || !npmReport.vulnerabilities) problems.push("npm audit não gerou o relatório");
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const rustReport = readJson(process.argv[2]);
  const npmReport = readJson(process.argv[3]);
  const problems = complete(rustReport, npmReport);
  if (problems.length) {
    console.error(problems.join("\n"));
    process.exit(1);
  }
  const rust = rustFindings(rustReport);
  const npm = npmFindings(npmReport);
  process.stdout.write(rust.length || npm.length ? issueBody(rust, npm) : "");
}
