// Verificador automático de regras mecânicas do projeto (T21/T22).
// Roda no CI e à mão: `node tools/check-rules.mjs`. Só lê arquivos; não muda nada.
// Cada função de verificação é pura (recebe dados, devolve lista de problemas) para ser testada.
import { readdirSync, readFileSync, existsSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

// Termos de Portugal que não devem aparecer no português do Brasil (P13).
// ("rato" fica de fora: no Brasil também é o animal.)
export const PT_PT_TERMS = ["ecrã", "ecrãs", "ficheiro", "ficheiros", "utilizador", "utilizadores", "telemóvel", "autocarro", "registo", "registos", "travão", "embraiagem", "motor de arranque", "gasóleo", "contacto", "definições", "guardar como", "actualizar", "palavra-passe", "aceder"];

// Comandos que gravam na memória do adaptador (P2).
export const ELM_WRITE_COMMANDS = ["ATPP", "ATCV", "ATSD", "ATBRD", "ATBRT", "AT@3"];

/** T19: todo documento de docs/ tem cópia em docs/en/ com o mesmo nome (e vice-versa, exceto docs/en/README.md). */
export function missingEnglishCopies(ptDocs, enDocs) {
  const pt = new Set(ptDocs);
  const en = new Set(enDocs);
  return ptDocs
    .filter((f) => !en.has(f))
    .map((f) => `docs/${f} não tem cópia em docs/en/${f} (T19)`)
    .concat(
      enDocs
        .filter((f) => f !== "README.md" && !pt.has(f))
        .map((f) => `docs/en/${f} não tem original em docs/${f} (T19)`),
    );
}

/** P13: termos de Portugal em texto pt-BR. Linhas que explicam a regra (entre aspas ou "nada de") são ignoradas. */
export function ptPtTerms(name, text) {
  const out = [];
  const re = new RegExp(`(?<![\\p{L}])(${PT_PT_TERMS.join("|")})(?![\\p{L}])`, "iu");
  text.split("\n").forEach((line, i) => {
    if (/nada de|sem termos|termos de Portugal|"(ecrã|ficheiro|utilizador)"/i.test(line)) return;
    const m = re.exec(line);
    if (m) out.push(`${name}:${i + 1} usa "${m[1]}", termo de Portugal (P13)`);
  });
  return out;
}

/** Remove comentários HTML sem deixar marcadores parciais (CodeQL). */
function stripHtmlComments(html) {
  let out = "";
  let i = 0;
  while (i < html.length) {
    const start = html.indexOf("<!--", i);
    if (start < 0) {
      out += html.slice(i);
      break;
    }
    out += html.slice(i, start);
    const end = html.indexOf("-->", start + 4);
    if (end < 0) break;
    i = end + 3;
  }
  return out;
}

/** P9: o HTML principal não pode carregar nada da internet. */
export function externalResources(name, html) {
  const out = [];
  const clean = stripHtmlComments(html);
  const re = /<(?:script|link|img|iframe|source|video|audio|object|embed)\b[^>]*?(?<=\s)(?:src|href|srcset|poster|action|formaction)\s*=\s*["']?(?:https?:)?\/\/[^"'\s>]+/gi;
  for (const m of clean.matchAll(re)) out.push(`${name} carrega recurso externo: ${m[0].slice(0, 80)} (P9)`);
  return out;
}

/** T20: o instalador .msi foi abandonado. */
export function msiTargets(name, text) {
  const out = [];
  if (/"targets"\s*:\s*(\[[^\]]*)?"(msi|all)"/i.test(text)) out.push(`${name} gera instalador .msi (T20)`);
  // Sem "targets", o Tauri gera todos os formatos do Windows, inclusive .msi.
  if (name.endsWith("tauri.conf.json") && !/"targets"\s*:/.test(text)) out.push(`${name} não diz "targets": o padrão do Tauri inclui .msi (T20)`);
  if (/\bmsi:\s*true|--bundles[^\n]*\bmsi\b/i.test(text)) out.push(`${name} pede build .msi (T20)`);
  return out;
}

/** Referências a regras (P12, T19...) precisam existir em REGRAS-DO-PROJETO.md. */
export function unknownRuleCodes(name, text, rulesText) {
  const defined = new Set([...rulesText.matchAll(/^\|\s*([PT]\d+)\s*\|/gm)].map((m) => m[1]));
  const out = [];
  const semIntervalos = text.replace(/\b[PT]\d{1,2}\s*[–-]\s*[PT]?\d{1,2}\b/g, " "); // "P1–P17" é um intervalo, não uma citação solta
  for (const m of semIntervalos.matchAll(/\b([PT][1-9]\d?)\b/g)) {
    if (!defined.has(m[1])) out.push(`${name} cita a regra ${m[1]}, que não existe em docs/REGRAS-DO-PROJETO.md`);
  }
  return [...new Set(out)];
}

/** AGENTS.md precisa ficar curto (T21): agente que lê tudo gasta menos. */
export function agentsLength(text, maxLines = 140, maxBytes = 14336) {
  const normalized = text.replace(/\r\n/g, "\n");
  const n = normalized.split("\n").length;
  const bytes = Buffer.byteLength(normalized, "utf8");
  const out = [];
  if (n > maxLines) out.push(`AGENTS.md tem ${n} linhas (máximo ${maxLines}); mova detalhes para docs/ e deixe link (T21)`);
  if (bytes > maxBytes) out.push(`AGENTS.md tem ${bytes} bytes (máximo ${maxBytes}); mova detalhes para docs/ e deixe link (T21)`);
  return out;
}

/** Arquivos que mandam a IA ler as regras precisam existir e apontar para AGENTS.md (T21). */
export function pointerFiles(read) {
  const files = ["CLAUDE.md", "GEMINI.md", ".github/copilot-instructions.md", ".cursor/rules/regras-do-projeto.mdc"];
  const out = [];
  for (const f of files) {
    const t = read(f);
    if (t == null) out.push(`${f} não existe (T21)`);
    else if (!t.includes("AGENTS.md") || !t.includes("REGRAS-DO-PROJETO.md")) out.push(`${f} precisa apontar para AGENTS.md e docs/REGRAS-DO-PROJETO.md (T21)`);
  }
  return out;
}

/** P2: comandos de gravação do adaptador só podem aparecer em arquivos de Rust ou de documentação. */
export function elmWriteInUi(name, text) {
  const out = [];
  // A exceção vale só para comentários dedicados ou declarações explícitas de lista de recusados.
  const lines = text.split("\n").filter((l) => {
    if (/^\s*\/\//.test(l)) return false;
    const declaration = /^\s*(?:export\s+)?(?:const|let|var)\s+\w*(?:refus|recus|block|forbid|deny)\w*\s*=\s*(.*)$/i.exec(l);
    if (declaration) {
      const list = declaration[1].replace(/\s*;?\s*(?:\/\/.*)?$/, "");
      const rhs = /^(?:new\s+Set|Object\.freeze)\s*\(\s*(.*)\s*\)$/.exec(list)?.[1].trim() ?? list;
      if (/^\[\s*(?:(?:"[^"\\]*"|'[^'\\]*'|`[^`$\\]*`)\s*(?:,\s*|(?=\])))*\]$/.test(rhs)) return false;
    }
    return true;
  });
  for (const c of ELM_WRITE_COMMANDS) {
    const body = c.replace(/^AT/, "").replace("@", "\\@");
    // ATPPS (leitura da tabela de parâmetros) é permitido em safety.rs.
    const suffix = c === "ATPP" ? "(?!S(?![A-Z0-9]))" : "";
    const re = new RegExp(`["'\`]AT\\s*${body}${suffix}`, "i");
    if (lines.some((l) => re.test(l))) out.push(`${name} envia ${c}, que grava no adaptador (P2)`);
  }
  return out;
}


const ruleIds = (text) => [...text.matchAll(/^\|\s*([PT]\d+)\s*\|/gm)].map((m) => m[1]);

/** As cópias pt e en das regras têm os mesmos identificadores (T19). */
export function ruleIdsMatch(ptText, enText) {
  const pt = new Set(ruleIds(ptText)), en = new Set(ruleIds(enText));
  return [...pt].filter((x) => !en.has(x)).map((x) => `${x} só existe na versão em português das regras (T19)`)
    .concat([...en].filter((x) => !pt.has(x)).map((x) => `${x} só existe na versão em inglês das regras (T19)`));
}

/** Toda regra aparece na tabela "Quem confere cada regra" (e só regras que existem). */
export function whoChecksCovers(rulesText) {
  const defined = ruleIds(rulesText);
  const i = rulesText.search(/^## (Quem confere cada regra|Who checks each rule)/m);
  if (i < 0) return ["REGRAS-DO-PROJETO.md não tem a tabela \"Quem confere cada regra\" (T22)"];
  const rest = rulesText.slice(i);
  const nextHeading = rest.slice(3).search(/^## /m);
  const table = nextHeading >= 0 ? rest.slice(0, nextHeading + 3) : rest;
  const cited = new Set([...table.matchAll(/\b([PT]\d{1,2})\b/g)].map((m) => m[1]));
  const out = defined.filter((r) => !cited.has(r)).map((r) => `${r} não está na tabela "Quem confere cada regra"`);
  for (const r of cited) if (!defined.includes(r)) out.push(`a tabela "Quem confere" cita ${r}, que não existe`);
  return out;
}

/** P2: os comandos listados na regra precisam ser mesmo recusados pelo código (safety.rs). */
export function p2CommandsInCode(rulesText, safetyRs) {
  const row = rulesText.split("\n").find((l) => l.startsWith("| P2 |")) ?? "";
  const listed = [...row.matchAll(/`(AT[A-Z@0-9]+)`/g)].map((m) => m[1]);
  const out = listed.filter((c) => !safetyRs.includes(c)).map((c) => `P2 cita ${c}, mas safety.rs não o menciona`);
  for (const c of ELM_WRITE_COMMANDS) if (!listed.includes(c)) out.push(`P2 não lista ${c}`);
  return out;
}

/** Arquivos que mudam as regras do jogo: regras, instruções das IAs, .github/ e o verificador (T18, T21, T22). */
export const RULES_FILES =
  /^(AGENTS\.md|CLAUDE\.md|GEMINI\.md|docs\/(en\/)?(REGRAS-DO-PROJETO|DECISOES-RECENTES)\.md|docs\/ia\/|\.github\/|\.cursor\/|tools\/(aprovacao-pr|check-rules|verificar))/;

/**
 * Arquivos que o dono precisa olhar antes do merge (T18): os de regras e mais
 * a lista de comandos proibidos ao carro (safety.rs), as proteções e permissões
 * do app, as bibliotecas de terceiros, o instalador e o script de rascunho de
 * publicação com escrita.
 */
export const GUARDED_FILES = new RegExp(
  `${RULES_FILES.source}|^(crates\\/obd-core\\/src\\/safety\\.rs$|src-tauri\\/(tauri\\.conf\\.json$|capabilities\\/|build\\.rs$|windows\\/)|(.+\\/)?Cargo\\.(toml|lock)$|package(-lock)?\\.json$|vite\\.config\\.[\\w.]+$|index\\.html$|packaging\\/|tools\\/(package-windows|testar-instalador)\\.ps1$|tools\\/(atualizar-rascunho|auditoria-bibliotecas)\\.mjs$)`,
);

// Regras que a IA precisa ler conforme a área mexida (T21). A mesma tabela está em AGENTS.md.
export const AREA_RULES = [
  [/^crates\/obd-core\/data\/|^tools\/.*\.py$/, ["P5", "P16"]],
  [/^crates\/(obd-core|obd-teste-velocidade|obd-descoberta-did)\//, ["P1", "P2", "P8"]],
  [/^crates\/obd-ai\//, ["P18", "P19"]],
  [/^src-tauri\/(tauri\.conf\.json$|windows\/)|^packaging\/|^tools\/(package-windows|testar-instalador)\.ps1$/, ["T20"]],
  [/^src-tauri\/src\//, ["P1", "P18"]],
  [/^src\/locales\//, ["P12", "P13"]],
  [/^src\/(?!locales\/).*\.ts$/, ["P12", "P18"]],
  [/^index\.html$/, ["P9"]],
  [/^(docs\/|README\.md$)/, ["T19"]],
  [RULES_FILES, ["T18", "T21", "T22"]],
];

/** T18: rótulo que só o dono põe no PR. */
export const OWNER_LABEL = "aprovado-pelo-dono";

/** O CI e o verificador usam esta mesma lista, para não divergirem. */
export function touchesGuarded(paths) {
  return paths.some((p) => GUARDED_FILES.test(p));
}

/** T18: PR que mexe em regras ou no CI só passa com o rótulo posto pelo dono. */
export function ownerApproval(paths, labels) {
  if (!touchesGuarded(paths) || labels.includes(OWNER_LABEL)) return [];
  return [`Este PR mexe em regras, instruções das IAs, .github/, verificador, comandos proibidos (safety.rs), permissões do app, bibliotecas, instalador ou publicação: espera o dono. Ele põe o rótulo "${OWNER_LABEL}" quando aprovar (T18)`];
}

/** T18: linhas da tabela de pendências que o PR põe como "aprovada". */
export function approvedPendingRows(diff) {
  return diff
    .split("\n")
    .filter((line) => line.startsWith("+|"))
    .filter((line) => {
      const cells = line.slice(1).split("|").map((c) => c.replace(/[*_`]/g, "").trim()).filter(Boolean);
      return /^(aprovad[ao]|approved)\b/i.test(cells.at(-1) ?? "");
    });
}

/** T18: só o dono aprova uma pendência (a IA não se autoaprova). */
export function pendingApproval(diff, labels) {
  if (!approvedPendingRows(diff).length || labels.includes(OWNER_LABEL)) return [];
  return [`Este PR marca uma pendência como "aprovada" em docs/PENDENCIAS.md: só o dono aprova. Ele põe o rótulo "${OWNER_LABEL}" quando concordar (T18)`];
}

/** T18: PR do núcleo ou grande pede a revisão de outra IA. */
export const SECOND_REVIEW_LINES = 500;
export const SECOND_REVIEW_PATHS = /^crates\/obd-core\/src\//;

export function secondReview(body, paths, changedLines) {
  const core = paths.some((p) => SECOND_REVIEW_PATHS.test(p));
  if (!core && changedLines <= SECOND_REVIEW_LINES) return [];
  const text = (body ?? "").replace(/<!--[\s\S]*?(?:-->|$)/g, "");
  const line = /^Revisão de outra IA:(.*)$/m.exec(text);
  if (line && line[1].trim().length >= 10) return [];
  const why = core ? "mexe no núcleo (crates/obd-core/src/)" : `muda mais de ${SECOND_REVIEW_LINES} linhas`;
  return [`Este PR ${why}: peça a revisão de outra IA e registre no PR a linha "Revisão de outra IA: <quem revisou> — <resultado>" (T18)`];
}

/** Linhas mudadas pelo PR (somadas; sem arquivos binários nem as listas travadas de versões, que mudam sozinhas). */
export function changedLineCount(root, base) {
  const out = execFileSync("git", ["diff", "--numstat", ...prRange(root, base), "--", ".", ":(exclude,glob)**/Cargo.lock", ":(exclude,glob)**/package-lock.json"], { cwd: root, encoding: "utf8" });
  return out.split("\n").reduce((sum, row) => {
    const [added, removed] = row.split("\t");
    return sum + (Number(added) || 0) + (Number(removed) || 0);
  }, 0);
}

/** Mudanças do PR nas tabelas de pendências (pt e en). */
export function pendingDiff(root, base) {
  return execFileSync("git", ["diff", ...prRange(root, base), "--", "docs/PENDENCIAS.md", "docs/en/PENDENCIAS.md"], { cwd: root, encoding: "utf8" });
}

/** T21: regras ligadas aos arquivos mudados, em ordem (P antes de T). */
export function requiredRules(paths) {
  const codes = new Set();
  for (const path of paths) for (const [re, list] of AREA_RULES) if (re.test(path)) list.forEach((c) => codes.add(c));
  return [...codes].sort((a, b) => a[0].localeCompare(b[0]) || Number(a.slice(1)) - Number(b.slice(1)));
}

/** T21/T22: o PR declara "Regras lidas:" com todas as regras da área mexida. */
export function declaredRules(body, paths) {
  const needed = requiredRules(paths);
  if (!needed.length) return [];
  const text = (body ?? "").replace(/<!--[\s\S]*?(?:-->|$)/g, "");
  const line = /^Regras lidas:(.*)$/m.exec(text);
  const declared = new Set([...(line?.[1] ?? "").matchAll(/\b([PT]\d{1,2})\b/g)].map((m) => m[1]));
  const missing = needed.filter((c) => !declared.has(c));
  return missing.length ? [`Leia e declare no PR a linha "Regras lidas: ${needed.join(", ")}" (faltam ${missing.join(", ")}; veja a tabela em AGENTS.md)`] : [];
}

function hasGitRef(root, ref) {
  try {
    execFileSync("git", ["rev-parse", "--verify", "--quiet", ref], { cwd: root, stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

/** Intervalo do PR para o git diff: no merge sintético do GitHub Actions, HEAD^1 é a main atual e HEAD^2 é o PR. */
export function prRange(root, base, head = "HEAD") {
  if (
    head === "HEAD" &&
    (process.env.GITHUB_EVENT_NAME === "pull_request" || /^refs\/pull\/\d+\/merge$/.test(process.env.GITHUB_REF ?? "")) &&
    hasGitRef(root, "HEAD^2")
  ) {
    return ["HEAD^1", "HEAD"];
  }
  return [`${base}...${head}`];
}

// Sem "HEAD", o git compara com a pasta de trabalho (inclui o que ainda não virou commit).
export function changedPaths(root, base, head = "HEAD") {
  const options = { cwd: root, encoding: "utf8" };
  let diffArgs;
  if (!head) {
    let diffBase = base;
    try {
      const mergeBase = execFileSync("git", ["merge-base", base, "HEAD"], options).trim();
      if (mergeBase) diffBase = mergeBase;
    } catch {
      // Sem HEAD ou ancestral comum: compara direto com `base`.
    }
    diffArgs = ["diff", "--name-only", "--no-renames", "-z", diffBase];
  } else {
    diffArgs = ["diff", "--name-only", "--no-renames", "-z", ...prRange(root, base, head)];
  }
  const tracked = execFileSync("git", diffArgs, options);
  const untracked = head ? "" : execFileSync("git", ["ls-files", "--others", "--exclude-standard", "-z"], options);
  return [...new Set((tracked + untracked).split("\0").filter(Boolean))];
}

/** T21: devolve a linha "Regras lidas:" e as linhas exatas da tabela em REGRAS-DO-PROJETO.md para os caminhos dados. */
export function rulesForReading(rulesText, paths) {
  const needed = requiredRules(paths);
  if (!needed.length) return "Nenhuma regra de área para ler (leia AGENTS.md, \"Os essenciais\" e docs/DECISOES-RECENTES.md).";
  const body = rulesText.split(/^## (Quem confere cada regra|Who checks each rule)/m)[0];
  const rows = new Map();
  for (const line of body.split(/\r?\n/)) {
    const m = /^\|\s*([PT]\d{1,2})\s*\|/.exec(line);
    if (m && !rows.has(m[1])) rows.set(m[1], line);
  }
  const lines = needed.map((code) => rows.get(code) ?? `| ${code} | (não encontrada em docs/REGRAS-DO-PROJETO.md) |`);
  return [`Regras lidas: ${needed.join(", ")}`, "", ...lines].join("\n");
}

function checklistSection(markdown) {
  const text = (markdown ?? "").replace(/<!--[\s\S]*?(?:-->|$)/g, "");
  let items = null;
  let fence = null;
  for (const line of text.split(/\r?\n/)) {
    const marker = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (marker) {
      const [, marks, rest] = marker;
      if (!fence) fence = marks;
      else if (marks[0] === fence[0] && marks.length >= fence.length && !rest.trim()) fence = null;
      continue;
    }
    if (fence) continue;
    if (!items) {
      if (/^##[ \t]+Checklist \(T22\)(?:[ \t]|$)/.test(line)) items = [];
      continue;
    }
    if (/^#{1,2}[ \t]/.test(line)) break;
    const item = /^- \[([ xX])\] (.+)$/.exec(line.trimEnd());
    if (item) items.push({ text: item[2], checked: item[1] !== " " });
  }
  return items;
}

/** T22: confira todos os itens do modelo e exija que a leitura esteja marcada. */
export function pullRequestChecklist(body, template) {
  const expected = checklistSection(template);
  if (!expected?.length || !expected[0].text.startsWith("Li ")) {
    return ["O modelo de PR precisa da seção \"Checklist (T22)\" com a leitura das regras no primeiro item"];
  }
  const submitted = checklistSection(body);
  if (!submitted) return ["Copie a seção do modelo no texto do PR:\n## Checklist (T22) — marque o que se aplica\n" +
    expected.map((item, index) => checklistLine(item, index)).join("\n")];

  const problems = [];
  for (const [index, item] of expected.entries()) {
    const matches = submitted.filter((entry) => entry.text.startsWith(item.text));
    if (matches.length !== 1) problems.push("Inclua uma vez no checklist do PR:\n" + checklistLine(item, index));
    else if (index === 0 && !matches[0].checked) problems.push("Marque a leitura das regras no checklist do PR (T22):\n" + checklistLine(item, index));
  }
  return problems;
}

/** T5: campos da ficha de passagem que todo PR rascunho traz, na ordem. */
export const HANDOFF_FIELDS = ["Responsável", "Escopo aprovado", "Feito", "Falta", "Verificações", "Esperando"];
export const HANDOFF_TITLE = "## Estado para retomar";

/** T5: PR em rascunho traz a ficha de passagem preenchida (PR pronto não precisa). */
export function handoffCard(body, draft) {
  if (!draft) return [];
  const text = (body ?? "").replace(/<!--[\s\S]*?(?:-->|$)/g, "");
  const start = text.split(/\r?\n/).findIndex((line) => line.trim() === HANDOFF_TITLE);
  const skeleton = [HANDOFF_TITLE, ...HANDOFF_FIELDS.map((f) => `- ${f}: `)].join("\n");
  if (start < 0) return ["PR em rascunho: inclua a ficha de passagem (T5), preenchida:\n" + skeleton];
  const lines = [];
  for (const line of text.split(/\r?\n/).slice(start + 1)) {
    if (/^#{1,2}[ \t]/.test(line)) break;
    lines.push(line);
  }
  const empty = HANDOFF_FIELDS.filter((field) => !lines.some((line) => new RegExp(`^- (\\*\\*)?${field}:(\\*\\*)?\\s*\\S`).test(line)));
  return empty.length ? [`PR em rascunho: preencha na ficha "${HANDOFF_TITLE.slice(3)}" (T5): ${empty.join(", ")} (escreva "nada" se não houver). Modelo:\n${skeleton}`] : [];
}

function checklistLine(item, index) {
  return `- [${index === 0 ? "x" : " "}] ${item.text}`;
}

function prBody(template, paths, draft = false) {
  const [first] = checklistSection(template) ?? [];
  if (!first?.text.startsWith("Li ")) throw new Error("O modelo de PR precisa começar o checklist com a leitura das regras.");
  const body = template.replace(/^Regras lidas:[^\r\n]*/m, `Regras lidas: ${requiredRules(paths).join(", ")}`.trimEnd())
    .replace(`- [ ] ${first.text}`, checklistLine(first, 0));
  return draft ? [HANDOFF_TITLE, "", ...HANDOFF_FIELDS.map((f) => `- ${f}: `), "", body].join("\n") : body;
}

function walk(dir, ext, base = dir) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name);
    return e.isDirectory() ? walk(p, ext, base) : ext.some((x) => e.name.endsWith(x)) ? [p] : [];
  });
}

export function runAll(root) {
  const r = (p) => (existsSync(join(root, p)) ? readFileSync(join(root, p), "utf8") : null);
  const problems = [];
  const mds = (d) => readdirSync(join(root, d)).filter((f) => f.endsWith(".md"));
  problems.push(...missingEnglishCopies(mds("docs"), mds("docs/en")));
  if (r("README.md") != null && r("docs/en/README.md") == null) problems.push("README.md não tem cópia em docs/en/README.md (T19)");
  if (r("README.md") == null && r("docs/en/README.md") != null) problems.push("docs/en/README.md não tem original em README.md (T19)");
  const rules = r("docs/REGRAS-DO-PROJETO.md") ?? "";
  for (const f of mds("docs")) problems.push(...ptPtTerms(`docs/${f}`, r(`docs/${f}`)));
  problems.push(...ptPtTerms("README.md", r("README.md") ?? ""));
  for (const f of walk(join(root, "src/locales"), [".ts"])) if (f.endsWith("pt-BR.ts")) problems.push(...ptPtTerms(relative(root, f).replace(/\\/g, "/"), readFileSync(f, "utf8")));
  problems.push(...externalResources("index.html", r("index.html") ?? ""));
  const workflowFiles = existsSync(join(root, ".github/workflows"))
    ? readdirSync(join(root, ".github/workflows")).filter((f) => /\.ya?ml$/.test(f)).map((f) => `.github/workflows/${f}`)
    : [];
  for (const f of ["src-tauri/tauri.conf.json", "package.json", "tools/package-windows.ps1", ...workflowFiles]) problems.push(...msiTargets(f, r(f) ?? ""));
  const agents = r("AGENTS.md") ?? "";
  problems.push(...agentsLength(agents));
  const ruleRefFiles = [
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    ".cursor/rules/regras-do-projeto.mdc",
    ".github/copilot-instructions.md",
    ".github/pull_request_template.md",
    ...mds("docs").map((f) => `docs/${f}`),
    ...(existsSync(join(root, "docs/ia")) ? mds("docs/ia").map((f) => `docs/ia/${f}`) : []),
  ];
  for (const f of ruleRefFiles) {
    const content = r(f);
    if (content != null) problems.push(...unknownRuleCodes(f, content, rules));
  }
  problems.push(...pointerFiles(r));
  const rulesEn = r("docs/en/REGRAS-DO-PROJETO.md") ?? "";
  problems.push(...ruleIdsMatch(rules, rulesEn), ...whoChecksCovers(rules), ...whoChecksCovers(rulesEn));
  problems.push(...p2CommandsInCode(rules, r("crates/obd-core/src/safety.rs") ?? ""), ...p2CommandsInCode(rulesEn, r("crates/obd-core/src/safety.rs") ?? ""));
  if (process.env.PR_BODY !== undefined) {
    problems.push(...pullRequestChecklist(process.env.PR_BODY, r(".github/pull_request_template.md")));
    if (process.env.PR_BASE) {
      const paths = changedPaths(root, process.env.PR_BASE);
      problems.push(...declaredRules(process.env.PR_BODY, paths));
      problems.push(...secondReview(process.env.PR_BODY, paths, changedLineCount(root, process.env.PR_BASE)));
    }
    problems.push(...handoffCard(process.env.PR_BODY, process.env.PR_DRAFT === "true"));
  }
  if (process.env.PR_BASE && process.env.PR_LABELS !== undefined) {
    const labels = process.env.PR_LABELS.split(",").filter(Boolean);
    problems.push(...ownerApproval(changedPaths(root, process.env.PR_BASE), labels));
    problems.push(...pendingApproval(pendingDiff(root, process.env.PR_BASE), labels));
  }
  for (const f of walk(join(root, "src"), [".ts"])) if (!f.endsWith(".test.ts")) problems.push(...elmWriteInUi(relative(root, f).replace(/\\/g, "/"), readFileSync(f, "utf8")));
  return problems;
}

function normalizeAreaArg(root, arg) {
  const clean = arg.replace(/\\/g, "/");
  if (existsSync(join(root, clean)) && statSync(join(root, clean)).isDirectory() && !clean.endsWith("/")) {
    return clean + "/";
  }
  return clean;
}

const isMain = Boolean(process.argv[1]) && resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMain && process.argv[2] === "--corpo") {
  // `node tools/check-rules.mjs --corpo [base] [--rascunho]`: corpo de PR pronto (com a ficha T5 se for rascunho).
  const root = process.cwd();
  const template = readFileSync(join(root, ".github/pull_request_template.md"), "utf8");
  const args = process.argv.slice(3);
  const base = args.find((a) => !a.startsWith("--")) ?? "origin/main";
  process.stdout.write(prBody(template, changedPaths(root, base, null), args.includes("--rascunho")));
} else if (isMain && process.argv[2] === "--regras") {
  // `node tools/check-rules.mjs --regras [base]`: quais regras ler para as mudanças desta branch.
  const needed = requiredRules(changedPaths(process.cwd(), process.argv[3] ?? "origin/main", null));
  console.log(needed.length ? "Regras lidas: " + needed.join(", ") : "Nenhuma regra de área para estas mudanças.");
  process.exit(0);
} else if (isMain && process.argv[2] === "--ler") {
  // `node tools/check-rules.mjs --ler [area-ou-base]`: imprime só as linhas das regras necessárias.
  const root = process.cwd();
  const rulesText = readFileSync(join(root, "docs/REGRAS-DO-PROJETO.md"), "utf8");
  const args = process.argv.slice(3);
  let paths;
  if (!args.length) {
    paths = changedPaths(root, "origin/main", null);
  } else if (args.length === 1 && !AREA_RULES.some(([re]) => re.test(normalizeAreaArg(root, args[0]))) && !existsSync(join(root, args[0]))) {
    paths = changedPaths(root, args[0], null);
  } else {
    paths = args.map((a) => normalizeAreaArg(root, a));
  }
  console.log(rulesForReading(rulesText, paths));
  process.exit(0);
} else if (isMain && process.argv[2] === "--toca-regras") {
  // `node tools/check-rules.mjs --toca-regras <base>`: imprime true/false (usado pelo CI para o aviso).
  if (!process.argv[3]) {
    console.error("Uso: node tools/check-rules.mjs --toca-regras <base>");
    process.exit(2);
  }
  console.log(touchesGuarded(changedPaths(process.cwd(), process.argv[3])) ? "true" : "false");
  process.exit(0);
} else if (isMain) {
  const problems = runAll(process.cwd());
  if (problems.length) {
    console.error("Regras do projeto quebradas:\n" + problems.map((p) => " - " + p).join("\n"));
    process.exit(1);
  }
  console.log("Regras mecânicas do projeto: tudo certo.");
}
