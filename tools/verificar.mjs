// `npm run verificar [base]`: roda localmente só as verificações que o CI vai rodar
// para os arquivos mudados (commits e pasta de trabalho) em relação à base (padrão origin/main).
// Menos idas e voltas com o CI falhando, e menos tempo e tokens das IAs.
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { changedPaths, requiredRules } from "./check-rules.mjs";

/** Quais verificações cada conjunto de arquivos pede (função pura, testada). */
export function plan(paths, platform = process.platform) {
  const any = (re) => paths.some((p) => re.test(p));
  const steps = [["Regras do projeto", "node", ["tools/check-rules.mjs"]]];
  if (any(/^(src\/|tools\/|docs\/|README\.md$|package(-lock)?\.json$|tsconfig\.json$|vite\.config\.|index\.html$|AGENTS\.md$|\.github\/pull_request_template\.md$)/)) {
    steps.push(["TypeScript", "npm", ["run", "typecheck"]], ["Testes da interface e documentos", "npm", ["test"]]);
  }
  if (any(/^(crates\/obd-core\/|Cargo\.(toml|lock)$)/)) steps.push(["Núcleo Rust", "cargo", ["test", "-p", "obd-core", "--all-features"]]);
  if (any(/^(crates\/(obd-core|obd-ai)\/|Cargo\.(toml|lock)$)/)) steps.push(["Acesso da IA", "cargo", ["test", "-p", "obd-ai"]]);
  if (any(/^(crates\/(obd-core|obd-teste-velocidade)\/|Cargo\.(toml|lock)$)/)) steps.push(["Teste de velocidade", "cargo", ["test", "-p", "obd-teste-velocidade"]]);
  if (any(/^(crates\/(obd-core|obd-descoberta-did)\/|Cargo\.(toml|lock)$)/)) steps.push(["Descoberta de PIDs", "cargo", ["test", "-p", "obd-descoberta-did"]]);
  if (platform === "win32" && any(/^(src-tauri\/|crates\/(obd-core|obd-ai)\/|Cargo\.(toml|lock)$)/)) {
    steps.push(["App Windows", "cargo", ["test", "-p", "obd2-scanner", "--lib"]]);
  }
  return steps;
}

if (Boolean(process.argv[1]) && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const base = process.argv[2] ?? "origin/main";
  const paths = changedPaths(process.cwd(), base, null);
  if (!paths.length) { console.log(`Nada mudou em relação a ${base}.`); process.exit(0); }
  const rules = requiredRules(paths);
  if (rules.length) console.log("Declare no PR → Regras lidas: " + rules.join(", "));
  console.log("Corpo de PR pronto: node tools/check-rules.mjs --corpo");
  if (process.platform !== "win32" && paths.some((p) => p.startsWith("src-tauri/"))) {
    console.log("Aviso: os testes do app (src-tauri) só rodam no Windows; o CI confere.");
  }
  const steps = plan(paths);
  if (steps.some(([, cmd, args]) => cmd === "cargo" && args.includes("obd2-scanner")) && !existsSync("dist")) {
    console.log("\n▶ Gerar interface para os testes do app: npm run build");
    const build = spawnSync("npm", ["run", "build"], { stdio: "inherit", shell: process.platform === "win32" });
    if (build.status !== 0) { console.error("✗ Build da interface falhou."); process.exit(build.status ?? 1); }
  }
  for (const [name, cmd, args] of steps) {
    console.log(`\n▶ ${name}: ${cmd} ${args.join(" ")}`);
    const r = spawnSync(cmd, args, { stdio: "inherit", shell: process.platform === "win32" });
    if (r.status !== 0) { console.error(`✗ ${name} falhou.`); process.exit(r.status ?? 1); }
  }
  console.log("\n✓ Verificações locais aprovadas.");
}
