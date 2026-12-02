// `npm run verificar [base]`: roda localmente só as verificações que o CI vai rodar
// para os arquivos mudados (commits e pasta de trabalho) em relação à base (padrão origin/main).
// Menos idas e voltas com o CI falhando, e menos tempo e tokens das IAs.
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { requiredRules } from "./check-rules.mjs";

/** Quais verificações cada conjunto de arquivos pede (função pura, testada). */
export function plan(paths) {
  const any = (re) => paths.some((p) => re.test(p));
  const steps = [["Regras do projeto", "node", ["tools/check-rules.mjs"]]];
  if (any(/^(src\/|tools\/|docs\/|README\.md$|package(-lock)?\.json$|tsconfig\.json$|vite\.config\.|index\.html$|AGENTS\.md$|\.github\/pull_request_template\.md$)/)) {
    steps.push(["TypeScript", "npm", ["run", "typecheck"]], ["Testes da interface e documentos", "npm", ["test"]]);
  }
  if (any(/^(crates\/obd-core\/|Cargo\.(toml|lock)$)/)) steps.push(["Núcleo Rust", "cargo", ["test", "-p", "obd-core", "--all-features"]]);
  if (any(/^(crates\/(obd-core|obd-ai)\/|Cargo\.(toml|lock)$)/)) steps.push(["Acesso da IA", "cargo", ["test", "-p", "obd-ai"]]);
  return steps;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const base = process.argv[2] ?? "origin/main";
  const paths = execFileSync("git", ["diff", "--name-only", "--no-renames", base], { encoding: "utf8" }).split("\n").filter(Boolean);
  if (!paths.length) { console.log(`Nada mudou em relação a ${base}.`); process.exit(0); }
  const rules = requiredRules(paths);
  if (rules.length) console.log("Declare no PR → Regras lidas: " + rules.join(", "));
  console.log("Corpo de PR pronto: node tools/check-rules.mjs --corpo");
  if (paths.some((p) => p.startsWith("src-tauri/"))) console.log("Aviso: os testes do app (src-tauri) só rodam no Windows; o CI confere.");
  for (const [name, cmd, args] of plan(paths)) {
    console.log(`\n▶ ${name}: ${cmd} ${args.join(" ")}`);
    const r = spawnSync(cmd, args, { stdio: "inherit", shell: process.platform === "win32" });
    if (r.status !== 0) { console.error(`✗ ${name} falhou.`); process.exit(r.status ?? 1); }
  }
  console.log("\n✓ Verificações locais aprovadas.");
}
