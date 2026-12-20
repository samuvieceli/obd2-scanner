// `npm run verificar [base]`: roda verificações locais proporcionais à mudança. O CI também empacota o app.
// para os arquivos mudados (commits e pasta de trabalho) em relação à base (padrão origin/main).
// Menos idas e voltas com o CI falhando, e menos tempo e tokens das IAs.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { changedPaths, requiredRules } from "./check-rules.mjs";

/** Seleção compartilhada com o CI para os binários fora do instalador. */
export function consumerChecks(paths) {
  const shared = paths.some((p) => /^(crates\/obd-core\/|Cargo\.(toml|lock)$|rust-toolchain(\.toml)?$|\.cargo\/|\.github\/workflows\/ci\.yml$)/.test(p));
  const needs = (crate, workflow) => shared || paths.some((p) =>
    p.startsWith("crates/" + crate + "/") || p === ".github/workflows/" + workflow + ".yml");
  return {
    test_speed: needs("obd-teste-velocidade", "teste-velocidade"),
    test_discovery: needs("obd-descoberta-did", "descoberta-pids"),
  };
}

/** Quais verificações cada conjunto de arquivos pede (função pura, testada). */
export function plan(paths, platform = process.platform) {
  const any = (re) => paths.some((p) => re.test(p));
  const rustEnv = /^(Cargo\.(toml|lock)$|rust-toolchain(\.toml)?$|\.cargo\/|\.github\/workflows\/ci\.yml$)/;
  const steps = [["Regras do projeto", "node", ["tools/check-rules.mjs"]]];
  if (any(/^(src\/|tools\/|docs\/|public\/|crates\/obd-core\/tests\/fixtures\/|README\.md$|package(-lock)?\.json$|tsconfig\.json$|vite\.config\.|vitest\.config\.|index\.html$|AGENTS\.md$|\.github\/pull_request_template\.md$)/)) {
    steps.push(["TypeScript", "npm", ["run", "typecheck"]], ["Testes da interface e documentos", "npm", ["test"]]);
  }
  const needsUiBuild = any(/^(src\/|public\/|index\.html$|vite\.config\.|tsconfig\.json$|package(-lock)?\.json$)/);
  if (needsUiBuild) {
    steps.push(["Build da interface", "npm", ["run", "build"]]);
  }
  if (any(rustEnv) || any(/^crates\/obd-core\//)) steps.push(["Núcleo Rust", "cargo", ["test", "-p", "obd-core", "--all-features"]]);
  if (any(rustEnv) || any(/^crates\/(obd-core|obd-ai)\//)) steps.push(["Acesso da IA", "cargo", ["test", "-p", "obd-ai"]]);
  const consumers = consumerChecks(paths);
  if (consumers.test_speed) steps.push(["Teste de velocidade", "cargo", ["test", "-p", "obd-teste-velocidade"]]);
  if (consumers.test_discovery) steps.push(["Descoberta de PIDs", "cargo", ["test", "-p", "obd-descoberta-did"]]);
  if (platform === "win32" && (any(rustEnv) || any(/^(src-tauri\/|crates\/(obd-core|obd-ai)\/)/))) {
    steps.push(["App Windows", "cargo", ["test", "-p", "obd2-scanner", "--lib"]]);
  }
  // Same check as the CI: Rust code keeps the standard formatting (I-5, 16/12/2026).
  if (any(/\.rs$/)) steps.push(["Formatação do Rust", "cargo", ["fmt", "--all", "--check"]]);
  return steps;
}

if (Boolean(process.argv[1]) && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === "--ferramentas") {
    const paths = readFileSync(process.argv[3], "utf8").split("\0").filter(Boolean);
    for (const [key, value] of Object.entries(consumerChecks(paths))) console.log(key + "=" + value);
    process.exit(0);
  }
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
  const alreadyBuildsUi = steps.some(([, cmd, args]) => cmd === "npm" && args[0] === "run" && args[1] === "build");
  const run = (cmd, args) =>
    process.platform === "win32" && cmd === "npm"
      ? spawnSync([cmd, ...args].join(" "), { stdio: "inherit", shell: true })
      : spawnSync(cmd, args, { stdio: "inherit" });
  if (!alreadyBuildsUi && steps.some(([, cmd, args]) => cmd === "cargo" && args.includes("obd2-scanner"))) {
    console.log("\n▶ Gerar interface para os testes do app: npm run build");
    const build = run("npm", ["run", "build"]);
    if (build.status !== 0) { console.error("✗ Build da interface falhou."); process.exit(build.status ?? 1); }
  }
  for (const [name, cmd, args] of steps) {
    console.log(`\n▶ ${name}: ${cmd} ${args.join(" ")}`);
    const r = run(cmd, args);
    if (r.status !== 0) { console.error(`✗ ${name} falhou.`); process.exit(r.status ?? 1); }
  }
  console.log("\n✓ Verificações locais aprovadas.");
}
