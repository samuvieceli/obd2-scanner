import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { approvedPendingRows, changedLineCount, changedPaths, declaredRules, GUARDED_FILES, pendingApproval, secondReview, handoffCard, HANDOFF_FIELDS, ownerApproval, touchesGuarded, requiredRules, rulesForReading, p2CommandsInCode, pullRequestChecklist, ruleIdsMatch, whoChecksCovers, agentsLength, elmWriteInUi, externalResources, missingEnglishCopies, msiTargets, pointerFiles, ptPtTerms, runAll, unknownRuleCodes } from "./check-rules.mjs";

describe("verificador de regras", () => {
  it("T19: acha documento sem cópia em inglês, órfão em docs/en/ e aceita docs/en/README.md", () => {
    expect(missingEnglishCopies(["A.md", "B.md"], ["A.md"])).toHaveLength(1);
    expect(missingEnglishCopies(["A.md"], ["A.md", "ORPHAN.md"])).toHaveLength(1);
    expect(missingEnglishCopies(["A.md"], ["A.md", "README.md"])).toEqual([]);
    expect(missingEnglishCopies(["A.md"], ["A.md"])).toEqual([]);
  });
  it("P13: acha termo de Portugal, mas aceita a regra que o cita e palavras parecidas", () => {
    expect(ptPtTerms("x", "Abra o ficheiro no ecrã")).toHaveLength(1);
    expect(ptPtTerms("x", "Nada de \"ecrã\" nem \"ficheiro\"")).toEqual([]);
    expect(ptPtTerms("x", "roído por rato e o arquivo")).toEqual([]);
    expect(ptPtTerms("x", "Não consegue aceder ao registo")).toHaveLength(1);
    expect(ptPtTerms("x", "Use o motor de arranque e o travão")).toHaveLength(1);
    expect(ptPtTerms("x", "o registro de acessos e o motor de partida")).toEqual([]);
  });
  it("P9: acha recurso externo, aceita local e links normais", () => {
    expect(externalResources("i", '<script src="https://cdn.x/a.js"></script>')).toHaveLength(1);
    expect(externalResources("i", '<link href="//fonts.x/a.css">')).toHaveLength(1);
    expect(externalResources("i", '<script type="module" src="/src/main.ts"></script><a href="https://a.b">x</a>')).toEqual([]);
  });
  it("T20: acha .msi, aceita nsis e confere versao-de-teste.yml", () => {
    expect(msiTargets("c", '"targets": ["nsis", "msi"]')).toHaveLength(1);
    expect(msiTargets("c", '"targets": ["nsis"]')).toEqual([]);
    expect(msiTargets("w", "# no .msi for now")).toEqual([]);
    expect(msiTargets("c", '"targets": "all"')).toHaveLength(1);
    expect(msiTargets("src-tauri/tauri.conf.json", '{"bundle": {"active": true}}')).toHaveLength(1);
    expect(msiTargets(".github/workflows/versao-de-teste.yml", "npm run tauri build -- --bundles msi")).toHaveLength(1);
    expect(msiTargets(".github/workflows/versao-de-teste.yml", readFileSync(".github/workflows/versao-de-teste.yml", "utf8"))).toEqual([]);
  });
  it("T18: PR que mexe em regras só passa com o rótulo do dono, e PR comum não precisa dele", () => {
    for (const f of ["AGENTS.md", "docs/REGRAS-DO-PROJETO.md", "docs/en/DECISOES-RECENTES.md", ".github/workflows/ci.yml", "tools/check-rules.test.mjs", "tools/verificar.mjs", "docs/ia/claude.md"]) {
      expect(touchesGuarded([f]), f).toBe(true);
      expect(ownerApproval([f], [])).toHaveLength(1);
      expect(ownerApproval([f], ["aprovado-pelo-dono"])).toEqual([]);
    }
    expect(ownerApproval(["src/App.tsx", "docs/COMO-USAR.md", "docs/PENDENCIAS-HISTORICO.md", "tools/qa-windows.mjs"], [])).toEqual([]);
  });
  it("T18: também guarda a lista de comandos proibidos, as permissões do app, as bibliotecas, o instalador e a publicação", () => {
    for (const f of ["crates/obd-core/src/safety.rs", "src-tauri/tauri.conf.json", "src-tauri/capabilities/default.json", "Cargo.toml", "Cargo.lock", "crates/obd-core/Cargo.toml", "src-tauri/Cargo.toml", "package.json", "package-lock.json", "packaging/portable.txt", "tools/package-windows.ps1", "tools/testar-instalador.ps1", "tools/atualizar-rascunho.mjs"]) {
      expect(touchesGuarded([f]), f).toBe(true);
      expect(ownerApproval([f], []), f).toHaveLength(1);
      expect(ownerApproval([f], ["aprovado-pelo-dono"]), f).toEqual([]);
    }
    for (const f of ["crates/obd-core/src/safety_notes.rs", "crates/obd-core/src/live.rs", "src-tauri/src/main.rs", "src/package.ts", "docs/Cargo.md", "tools/atualizar-rascunho.test.mjs", "tools/qa-windows.mjs"]) {
      expect(touchesGuarded([f]), f).toBe(false);
    }
  });
  it("T18: pendência marcada como aprovada só passa com o rótulo do dono", () => {
    const approves = "@@ -1 +1 @@\n-| 05/12/2026 | Tema | Pergunta? | Sim | aberta |\n+| 05/12/2026 | Tema | Pergunta? | Sim | **aprovada** |";
    const approvesEn = "+| 12/05/2026 | Topic | Question? | Yes | approved |";
    const other = "+| 05/12/2026 | Tema | Aprovada a ideia? | Sim | aberta |\n+| 05/12/2026 | Tema | Pergunta? | Sim | feita |";
    expect(approvedPendingRows(approves)).toHaveLength(1);
    expect(approvedPendingRows(approvesEn)).toHaveLength(1);
    expect(approvedPendingRows(other)).toEqual([]);
    expect(pendingApproval(approves, [])).toHaveLength(1);
    expect(pendingApproval(approves, ["aprovado-pelo-dono"])).toEqual([]);
    expect(pendingApproval(other, [])).toEqual([]);
    expect(pendingApproval("", [])).toEqual([]);
  });
  it("T18: PR do núcleo ou com mais de 500 linhas pede a revisão de outra IA", () => {
    const ok = "texto\nRevisão de outra IA: Codex — sem problemas, 2 sugestões aplicadas\n";
    expect(secondReview("", ["src/main.ts"], 120)).toEqual([]);
    expect(secondReview("", ["crates/obd-core/src/live.rs"], 10)).toHaveLength(1);
    expect(secondReview("", ["src/main.ts"], 501)).toHaveLength(1);
    expect(secondReview(ok, ["crates/obd-core/src/live.rs"], 10)).toEqual([]);
    expect(secondReview(ok, ["src/main.ts"], 900)).toEqual([]);
    expect(secondReview("Revisão de outra IA: ok", ["crates/obd-core/src/live.rs"], 10)).toHaveLength(1);
    expect(secondReview("<!-- Revisão de outra IA: Codex — sem problemas -->", ["crates/obd-core/src/live.rs"], 10)).toHaveLength(1);
    expect(secondReview("", ["crates/obd-core/tests/live.rs"], 10)).toEqual([]);
  });
  it("cita regra inexistente", () => {
    const rules = "| P1 | a |\n| T2 | b |";
    expect(unknownRuleCodes("a", "ver P1 e T2", rules)).toEqual([]);
    expect(unknownRuleCodes("a", "faixa P0 dos códigos", rules)).toEqual([]);
    expect(unknownRuleCodes("a", "ver P99", rules)).toHaveLength(1);
    expect(unknownRuleCodes("a", "P1–P17 e T1–T18", rules)).toEqual([]);
  });
  it("AGENTS.md curto (linhas e bytes)", () => {
    expect(agentsLength("a\n".repeat(10))).toEqual([]);
    expect(agentsLength("a\n".repeat(200))).toHaveLength(1);
    expect(agentsLength("a".repeat(15000))).toHaveLength(1);
    expect(agentsLength("a".repeat(200) + "\n".repeat(200), 140, 100)).toHaveLength(2);
  });
  it("arquivos que apontam para as regras", () => {
    const ok = "AGENTS.md REGRAS-DO-PROJETO.md";
    expect(pointerFiles(() => ok)).toEqual([]);
    expect(pointerFiles((f) => (f === "GEMINI.md" ? null : ok))).toHaveLength(1);
    expect(pointerFiles(() => "oi")).toHaveLength(4);
  });
  it("P2: comando de gravação do adaptador na interface", () => {
    expect(elmWriteInUi("a.ts", 'send("ATPP 01 SV 00")')).toHaveLength(1);
    expect(elmWriteInUi("a.ts", 'send("ATPP0CSV23")')).toHaveLength(1);
    expect(elmWriteInUi("a.ts", 'send("AT PP 0C SV 23")')).toHaveLength(1);
    expect(elmWriteInUi("a.ts", 'send("ATSD01")')).toHaveLength(1);
    expect(elmWriteInUi("a.ts", 'send("ATPPS")')).toEqual([]);
    expect(elmWriteInUi("a.ts", 'send("ATZ")')).toEqual([]);
    expect(elmWriteInUi("a.ts", 'const refused = ["ATPP"]; // recusados')).toEqual([]);
    for (const rhs of ['api.sendRaw("ATPP")', '[api.sendRaw("ATPP")]', 'new Set([api.sendRaw("ATPP")])',
      'Object.freeze([api.sendRaw("ATPP")])', '["ATPP"]; api.sendRaw("ATPP")']) {
      expect(elmWriteInUi("a.ts", "const blocked = " + rhs)).toHaveLength(1);
    }
    expect(elmWriteInUi("a.ts", 'const blocked = new Set(["ATPP", "ATCV"]);')).toEqual([]);
    // Comentário inline com "refused" não libera o comando na mesma linha.
    expect(elmWriteInUi("a.ts", 'send("ATPP 01 SV 00"); // refused')).toHaveLength(1);
    // A palavra "recusado" em outra linha não libera o arquivo inteiro.
    expect(elmWriteInUi("a.ts", '// comandos recusados ficam no Rust\nsend("ATBRT 20")')).toHaveLength(1);
    expect(elmWriteInUi("a.ts", 'send("AT@3 abc")')).toHaveLength(1);
  });
  it("P9: recursos externos ignoram comentários e data-src", () => {
    expect(externalResources("index.html", '<!-- <img src="https://example.com/a.png"> -->')).toEqual([]);
    expect(externalResources("index.html", '<!<!-- <img src="https://example.com/a.png"> -->')).toEqual([]);
    expect(externalResources("index.html", '<div data-src="https://example.com/a.png"></div>')).toEqual([]);
    expect(externalResources("index.html", '<img src="https://example.com/a.png">')).toHaveLength(1);
  });
  it("identificadores de regras iguais em pt e en", () => {
    expect(ruleIdsMatch("| P1 | a |\n| T2 | b |", "| P1 | a |\n| T2 | b |")).toEqual([]);
    expect(ruleIdsMatch("| P1 | a |\n| T2 | b |", "| P1 | a |")).toHaveLength(1);
  });
  it("tabela quem confere", () => {
    const base = "| P1 | a |\n| T2 | b |\n## Quem confere cada regra\n| P1, T2 | CI |\n## Regras em discussão\nT99";
    expect(whoChecksCovers(base)).toEqual([]);
    expect(whoChecksCovers(base.replace("P1, T2", "P1"))).toHaveLength(1);
    expect(whoChecksCovers(base.replace("P1, T2", "P1, T2, T9"))).toHaveLength(1);
    expect(whoChecksCovers("| P1 | a |")).toHaveLength(1);
  });
  it("GUARDED_FILES cobre build, P9 e auditoria automática", () => {
    for (const f of ["vite.config.ts", "index.html", "src-tauri/build.rs", "src-tauri/windows/hooks.nsh", "tools/auditoria-bibliotecas.mjs"]) {
      expect(GUARDED_FILES.test(f)).toBe(true);
    }
  });
  it("P2 bate com o código", () => {
    const row = "| P2 | recusados (`ATPP`, `ATCV`, `ATSD`, `ATBRD`, `ATBRT`, `AT@3`) |";
    expect(p2CommandsInCode(row, "ATPP ATCV ATSD ATBRD ATBRT AT@3")).toEqual([]);
    expect(p2CommandsInCode(row, "ATPP ATCV ATSD ATBRT AT@3")).toHaveLength(1);
    expect(p2CommandsInCode("| P2 | `ATPP` |", "ATPP")).toHaveLength(5);
  });
  it("checklist do PR", () => {
    const template = readFileSync(".github/pull_request_template.md", "utf8");
    const complete = template.replace("- [ ] Li ", "- [X] Li ");
    const lastItem = complete.split(/\r?\n/).filter((line) => line.startsWith("- [ ] ")).at(-1);
    expect(pullRequestChecklist(complete, template)).toEqual([]);
    expect(pullRequestChecklist(complete.replace(lastItem, lastItem + " Conferido na revisão."), template)).toEqual([]);
    expect(pullRequestChecklist(template, template)).toHaveLength(1);
    expect(pullRequestChecklist(complete.replace(lastItem, ""), template)).toEqual([
      "Inclua uma vez no checklist do PR:\n" + lastItem,
    ]);
    expect(pullRequestChecklist(complete.replace(lastItem, lastItem + "\n" + lastItem + " Outra ocorrência."), template)).toHaveLength(1);
    expect(pullRequestChecklist(complete.replace(lastItem, "<!-- " + lastItem + " -->"), template)).toHaveLength(1);
    expect(pullRequestChecklist(complete.replace(lastItem, "## Outro assunto\n" + lastItem), template)).toHaveLength(1);
    expect(pullRequestChecklist("~~~md\n" + complete + "\n~~~", template)).toHaveLength(1);
    expect(pullRequestChecklist(null, template)).toHaveLength(1);
    expect(pullRequestChecklist(complete, null)).toHaveLength(1);
  });
  it("--corpo gera um PR válido a partir de arquivos adicionados e modificados", () => {
    const cli = resolve("tools/check-rules.mjs");
    const template = readFileSync(".github/pull_request_template.md", "utf8");
    const cwd = mkdtempSync(join(tmpdir(), "obd2-pr-body-"));
    const git = (...args) => execFileSync("git", args, { cwd, stdio: "pipe" });
    const write = (file, content) => writeFileSync(join(cwd, file), content);
    try {
      git("init");
      mkdirSync(join(cwd, ".github"));
      mkdirSync(join(cwd, "src/locales"), { recursive: true });
      write(".github/pull_request_template.md", template);
      write("src/docs.ts", "antes");
      git("add", ".");
      git("-c", "user.name=Teste", "-c", "user.email=teste@example.test", "commit", "-m", "Base");
      write("src/docs.ts", "depois");
      write("src/locales/pt-BR.ts", "novo");
      const body = execFileSync(process.execPath, [cli, "--corpo", "HEAD"], { cwd, encoding: "utf8" });
      expect(body).toBe(template
        .replace(/^Regras lidas:[^\r\n]*/m, "Regras lidas: P12, P13, P18")
        .replace("- [ ] Li ", "- [x] Li "));
      expect(pullRequestChecklist(body, template)).toEqual([]);
      expect(declaredRules(body, ["src/docs.ts", "src/locales/pt-BR.ts"])).toEqual([]);
      const draft = execFileSync(process.execPath, [cli, "--corpo", "HEAD", "--rascunho"], { cwd, encoding: "utf8" });
      expect(draft.endsWith(body)).toBe(true);
      expect(pullRequestChecklist(draft, template)).toEqual([]);
      expect(handoffCard(draft, true)).toHaveLength(1);
      expect(handoffCard(draft.replace(/^(- [^:\n]+:) $/gm, "$1 nada"), true)).toEqual([]);
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });
  it("T5: rascunho traz a ficha de passagem; PR pronto não precisa", () => {
    const card = "## Estado para retomar\n" + HANDOFF_FIELDS.map((f) => `- ${f}: algo`).join("\n") + "\n\n## O que muda e por quê\n";
    expect(handoffCard(card, true)).toEqual([]);
    expect(handoffCard(card.replace("- Feito: algo", "- **Feito:** algo"), true)).toEqual([]);
    expect(handoffCard("sem ficha", false)).toEqual([]);
    expect(handoffCard(null, false)).toEqual([]);
    expect(handoffCard("sem ficha", true)[0]).toContain("- Responsável: ");
    expect(handoffCard(card.replace("- Falta: algo", "- Falta: "), true)[0]).toContain("Falta");
    expect(handoffCard(card.replace("- Falta: algo", ""), true)).toHaveLength(1);
    expect(handoffCard("<!--\n" + card + "-->", true)).toHaveLength(1);
    expect(handoffCard(card.replace("## O que muda e por quê\n", "") .replace("- Esperando: algo", "## Outra\n- Esperando: algo"), true)).toHaveLength(1);
  });
  it("T21: regras exigidas pela área mexida", () => {
    expect(requiredRules(["crates/obd-core/src/elm.rs"])).toEqual(["P1", "P2", "P8"]);
    expect(requiredRules(["crates/obd-teste-velocidade/src/lib.rs"])).toEqual(["P1", "P2", "P8"]);
    expect(requiredRules(["crates/obd-descoberta-did/src/lib.rs"])).toEqual(["P1", "P2", "P8"]);
    expect(requiredRules(["crates/obd-core/data/dtc_brands.json"])).toEqual(["P1", "P2", "P5", "P8", "P16"]);
    expect(requiredRules(["src-tauri/windows/installer-hooks.nsh", "tools/testar-instalador.ps1"])).toEqual(["T20"]);
    expect(requiredRules(["index.html"])).toEqual(["P9"]);
    expect(requiredRules(["docs/COMO-USAR.md", "docs/en/COMO-USAR.md"])).toEqual(["T19"]);
    expect(requiredRules(["src/locales/pt-BR.ts"])).toEqual(["P12", "P13"]);
    expect(requiredRules(["Cargo.lock", "package.json"])).toEqual([]);
  });
  it("T21: --ler imprime as linhas exatas das regras da área", () => {
    const rules = "| P1 | Só leitura |\n| P2 | Adaptador |\n| P8 | Clones |\n| P9 | Sem internet |\n## Quem confere cada regra\n| P9 | CI |";
    const text = rulesForReading(rules, ["index.html"]);
    expect(text).toContain("Regras lidas: P9");
    expect(text).toContain("| P9 | Sem internet |");
    expect(text).not.toContain("| P9 | CI |");
    expect(text).not.toContain("| P1 |");
    const cli = resolve("tools/check-rules.mjs");
    const out = execFileSync(process.execPath, [cli, "--ler", "crates/obd-teste-velocidade/"], { encoding: "utf8" });
    expect(out).toContain("Regras lidas: P1, P2, P8");
    expect(out).toContain("| P1 | **Só leitura.**");
    expect(out).toContain("| P8 | **Tolerante a clones.**");
  });
  it("T18/T21: diff de 3 pontos ignora commits paralelos na main", () => {
    const cwd = mkdtempSync(join(tmpdir(), "obd2-diff-"));
    const git = (...args) => execFileSync("git", args, { cwd, stdio: "pipe" });
    try {
      git("init", "-b", "main");
      writeFileSync(join(cwd, "README.md"), "base");
      git("add", ".");
      git("-c", "user.name=T", "-c", "user.email=t@t", "commit", "-m", "base");
      git("checkout", "-b", "feat");
      mkdirSync(join(cwd, "src"));
      writeFileSync(join(cwd, "src/docs.ts"), "pr");
      git("add", ".");
      git("-c", "user.name=T", "-c", "user.email=t@t", "commit", "-m", "feat");
      git("checkout", "main");
      writeFileSync(join(cwd, "AGENTS.md"), "paralelo na main");
      git("add", ".");
      git("-c", "user.name=T", "-c", "user.email=t@t", "commit", "-m", "main parallel");
      git("checkout", "feat");
      expect(changedPaths(cwd, "main")).toEqual(["src/docs.ts"]);
      expect(changedPaths(cwd, "main", null)).toEqual(["src/docs.ts"]);
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });
  it("T18: contagem de linhas ignora Cargo.lock e package-lock.json, na raiz e em subpastas", () => {
    const cwd = mkdtempSync(join(tmpdir(), "obd2-linhas-"));
    const git = (...args) => execFileSync("git", args, { cwd, stdio: "pipe" });
    const many = (n) => Array.from({ length: n }, (_, i) => `linha ${i}`).join("\n") + "\n";
    try {
      git("init", "-b", "main");
      writeFileSync(join(cwd, "README.md"), "base\n");
      git("add", ".");
      git("-c", "user.name=T", "-c", "user.email=t@t", "commit", "-m", "base");
      git("checkout", "-b", "feat");
      mkdirSync(join(cwd, "sub"));
      writeFileSync(join(cwd, "Cargo.lock"), many(400));
      writeFileSync(join(cwd, "package-lock.json"), many(400));
      writeFileSync(join(cwd, "sub/Cargo.lock"), many(400));
      writeFileSync(join(cwd, "package.json"), many(3));
      git("add", ".");
      git("-c", "user.name=T", "-c", "user.email=t@t", "commit", "-m", "feat");
      expect(changedLineCount(cwd, "main")).toBe(3);
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });
  it("T21: PR declara as regras lidas", () => {
    const paths = ["src/locales/pt-BR.ts"];
    expect(declaredRules("Regras lidas: P12, P13", paths)).toEqual([]);
    expect(declaredRules("Regras lidas: P12", [...paths, "src/docs.ts"])[0]).toContain("Regras lidas: P12, P13, P18");
    expect(declaredRules("<!-- Regras lidas: P12, P13 -->", paths)).toHaveLength(1);
    expect(declaredRules("nada", paths)).toHaveLength(1);
    expect(declaredRules("nada", ["Cargo.lock"])).toEqual([]);
  });
  it("o repositório de verdade passa e runAll reprova .msi em versao-de-teste.yml", () => {
    expect(runAll(process.cwd())).toEqual([]);
    const cwd = mkdtempSync(join(tmpdir(), "obd2-msi-workflow-"));
    try {
      mkdirSync(join(cwd, "docs/en"), { recursive: true });
      mkdirSync(join(cwd, ".github/workflows"), { recursive: true });
      mkdirSync(join(cwd, ".cursor/rules"), { recursive: true });
      mkdirSync(join(cwd, "src-tauri"), { recursive: true });
      mkdirSync(join(cwd, "crates/obd-core/src"), { recursive: true });
      writeFileSync(join(cwd, "AGENTS.md"), "AGENTS.md docs/REGRAS-DO-PROJETO.md\n");
      for (const p of ["CLAUDE.md", "GEMINI.md", ".github/copilot-instructions.md", ".cursor/rules/regras-do-projeto.mdc"]) {
        writeFileSync(join(cwd, p), "AGENTS.md docs/REGRAS-DO-PROJETO.md\n");
      }
      const rules = "| P2 | `ATPP`, `ATCV`, `ATSD`, `ATBRD`, `ATBRT`, `AT@3` |\n## Quem confere cada regra\n| P2 | CI |\n";
      writeFileSync(join(cwd, "docs/REGRAS-DO-PROJETO.md"), rules);
      writeFileSync(join(cwd, "docs/en/REGRAS-DO-PROJETO.md"), rules.replace("Quem confere cada regra", "Who checks each rule"));
      writeFileSync(join(cwd, "crates/obd-core/src/safety.rs"), "ATPP ATCV ATSD ATBRD ATBRT AT@3\n");
      writeFileSync(join(cwd, "src-tauri/tauri.conf.json"), '{"bundle": {"targets": ["nsis"]}}');
      writeFileSync(join(cwd, ".github/workflows/versao-de-teste.yml"), "run: npm run tauri build -- --bundles msi\n");
      const problems = runAll(cwd);
      expect(problems).toContain(".github/workflows/versao-de-teste.yml pede build .msi (T20)");
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });
});
