# Instruções para Agentes de IA (`AGENTS.md`)

**Este arquivo é a fonte única para agentes de IA** (T21). `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` e `.cursor/rules/` apenas apontam para cá. As regras completas estão em [docs/REGRAS-DO-PROJETO.md](docs/REGRAS-DO-PROJETO.md) (**P1–P19** e **T1–T25**). Veja também [docs/DECISOES-RECENTES.md](docs/DECISOES-RECENTES.md) (decisões do dono que valem agora). Responda ao dono em português do Brasil, em linguagem simples.

## O que ler (leitura sob demanda, T21)

1. **Sempre:** este arquivo, a seção **"Os essenciais"** de `docs/REGRAS-DO-PROJETO.md` (só ela: `sed -n '/^## Os essenciais/,/^## Parte 1/p' docs/REGRAS-DO-PROJETO.md` ou PowerShell `(Get-Content -Raw docs/REGRAS-DO-PROJETO.md) -split '(?m)^## Parte 1' | Select-Object -First 1`) e `docs/DECISOES-RECENTES.md`.
2. **Conforme a área que vai mexer:** só as regras e seções da tabela abaixo. O CI exige que o PR declare a linha `Regras lidas:` com essas regras. Para conferir antes, rode `node tools/check-rules.mjs --regras`, ou `node tools/check-rules.mjs --ler [área]` para imprimir só as linhas das regras dessa área.

| Área mexida | Regras para ler | Onde mais olhar |
| --- | --- | --- |
| `crates/obd-core/`, `crates/obd-teste-velocidade/`, `crates/obd-descoberta-did/` | P1, P2, P8 | `crates/obd-core/src/safety.rs`; seção do motor em `docs/ARQUITETURA.md` |
| `crates/obd-core/data/`, `tools/*.py` (bases de dados) | P5, P16 | `docs/CREDITOS.md` |
| `crates/obd-ai/` (Markdown e privacidade) | P18, P19 | seção da IA em `docs/ARQUITETURA.md` |
| `src-tauri/src/` (app em Rust) | P1, P18 | seção correspondente em `docs/ARQUITETURA.md` |
| `src/locales/` (textos) | P12, P13 | |
| `src/` (interface) | P12, P18 | seção da tela em `docs/ARQUITETURA.md` |
| `index.html` | P9 | sem scripts, folhas de estilo ou imagens da internet |
| `docs/`, `README.md` | T19 | T11 e T12 se mudou um componente ou uma tela |
| Instalador (`packaging/`, `tauri.conf.json`, `src-tauri/windows/`, `tools/package-windows.ps1`, `tools/testar-instalador.ps1`) | T20 | |
| Regras, decisões recentes, instruções das IAs (inclui `docs/ia/`), `.github/`, verificador (`tools/aprovacao-pr*`, `tools/check-rules*`, `tools/verificar*`) | T18, T21, T22 | o PR espera o dono: só entra com o rótulo `aprovado-pelo-dono` (passo 4) |

**Arquivos grandes: nunca abra inteiros.** `src/locales/*.ts` (mais de 200 KB cada), `docs/COMO-USAR.md`, `docs/DIAGRAMAS.md`, `docs/ARQUITETURA.md` e as cópias em `docs/en/`, `crates/obd-core/data/*`, `Cargo.lock` e `package-lock.json`. Procure o trecho (`grep -n`, ou PowerShell `Select-String -Pattern "..." <arquivo>`) e leia só o intervalo que precisa. Bases de dados se mexem pelos scripts de `tools/`. Uma leitura inteira dos textos custa mais que dez tarefas de leitura de regras.

Mudou um componente: atualize `docs/DIAGRAMAS.md` (T11). Função nova ou tela nova: atualize `docs/COMO-USAR.md` (T12).

## Fluxo de trabalho

1. **Escopo (T1–T3, T17).** Auditoria começa só lendo. Confira sugestões de outras IAs no código real. Correção confirmada dentro do escopo autorizado pode seguir. Função nova ou ampliação de escopo: apresente o resumo em linguagem simples (o que muda, por quê, riscos, opções, recomendação) e o bloco técnico autocontido, e espere a aprovação.
2. **Isolamento (T5, T10, T18).** Uma tarefa, uma branch, uma IA. Use o prefixo da sua IA (`claude/`, `codex/`, `gemini/`, `copilot/`). Antes de começar, liste os PRs abertos e os arquivos que eles mexem; evite os mesmos arquivos. Em tarefa longa, abra o PR em rascunho no primeiro envio, com a ficha de passagem (veja "Trabalho em paralelo, créditos e retomada").
   - Auditoria ou correção de uma área com cerca de cinco arquivos fica com um agente. Subagentes em paralelo só para áreas grandes e independentes.
   - Antes de abrir o PR, rode `gh api 'repos/samuvieceli/obd2-scanner/pulls?state=open' --jq '.[].number'` e confira os arquivos de cada PR aberto. Só um agente da conversa abre o PR de cada entrega. Se já corrigirem o mesmo ponto em outro PR, comente nele.
   - Cole a saída de `node tools/check-rules.mjs --corpo` no corpo do PR e mantenha o texto dos itens do checklist.
3. **Verificação (T8, T9, T19).** Rode `npm run verificar`: ele roda localmente só o que o CI vai rodar para os arquivos mudados e mostra a linha `Regras lidas:`. Documento mudado em `docs/` tem a cópia em `docs/en/` atualizada no mesmo commit. Use simuladores e dados sintéticos. Sinalize o que depende de teste em carro real.
4. **PR e merge (T2, T18).** Abra o PR para a `main` com o modelo `.github/pull_request_template.md`, a linha `Regras lidas:` e as verificações feitas. Para trabalho autorizado, **habilite o merge automático (squash) e encerre** (T23). Se o seu ambiente não conseguir ligar o merge automático, avise o dono com o link do PR e encerre: não faça o merge sozinho nem fique esperando. Não é preciso atualizar a branch com a `main`, só se houver conflito. **Exceções:** siga a lista completa em T18. Nos PRs protegidos, apresente ao dono o SHA e a verificação para que ele aprove a versão certa e aplique o rótulo `aprovado-pelo-dono`. Em PR do núcleo ou com mais de 500 linhas computadas por T18, registre a revisão independente e o SHA revisado. A IA informa ao dono quando houver ação pendente. Corrija falhas dentro do escopo; se continuar falhando, registre o bloqueio. Publicar versões é ação do dono (T15, T16).

Ao terminar, registre em `docs/PENDENCIAS.md` toda decisão que depende do dono (uma linha com recomendação).
O que só dá para confirmar no Windows ou no carro vai para `docs/TESTAR-NO-WINDOWS.md`, em vez de repetir no relatório de cada thread.

## Esperas e silêncio (T23)

No início, consulte uma vez: `gh api 'repos/samuvieceli/obd2-scanner/actions/runs?branch=main&per_page=5' --jq '.workflow_runs[]|[.name,.status,.conclusion]|@tsv'`. Se o último CI terminou verde, siga. Só espere pelo CI da `main` se estiver rodando ou vermelho, sem consultar em laço.

Um comando longo (CI, compilação) **trava o turno**: mensagens do dono só são lidas quando ele termina, e a thread parece parada. Por isso:

1. **Responda antes de esperar.** Se há pergunta do dono sem resposta, responda primeiro. Antes de qualquer espera de mais de ~2 minutos, diga em uma frase o que espera e quanto deve levar.
2. **Não fique esperando o CI.** Ligue o merge automático (ou assine o PR para ser acordado pelo resultado; no Claude, `subscribe_pr_activity`) e encerre o turno. Não use `gh pr checks --watch` nem laços de consulta. Se o PR precisa do dono, avise e encerre.
3. **Comandos longos em segundo plano**, com limite de tempo, voltando ao chat entre as checagens.
4. **Limite de silêncio: 5 minutos.** Passar disso sem falar com o dono, com a thread "trabalhando", é falha. Ao receber cobrança, pare e responda na hora. Quem coordena as threads cobra aos 5 minutos e, se continuar parada aos 10, avisa o dono e oferece reiniciar.

## Trabalho em paralelo, créditos e retomada (T5, T10, T18)

A IA não recebe aviso de que os créditos estão acabando: o limite de uso (janela de ~5 horas e semanal, no Claude e no Codex) pode parar o trabalho no meio. Por isso o trabalho fica sempre salvo e visível, sem depender de aviso.

1. **Salve sempre.** Faça commit e envie à branch da tarefa a cada etapa concluída e antes de qualquer passo longo (teste completo, compilação). **Tarefa longa** (mais de ~30 minutos ou de ~8 arquivos): envie também a cada ~20 minutos de edição e siga os passos 2 e 3. **Tarefa curta:** abra o PR já pronto, sem rascunho nem ficha. Confira o conteúdo antes de enviar: senhas, chaves, configurações pessoais e dados do carro ficam fora do commit, dos comentários e dos registros de teste.
2. **Tarefa longa: abra o PR em rascunho no primeiro envio** (`node tools/check-rules.mjs --corpo --rascunho` gera o corpo). O rascunho marca a área para as outras IAs. Antes de começar, liste os rascunhos abertos e não mexa na mesma tarefa: `gh api 'repos/samuvieceli/obd2-scanner/pulls?state=open' --jq '.[]|select(.draft)|[.number,.head.ref,.updated_at,.title]|@tsv'`. Ao terminar, marque o PR como pronto e siga o passo 4 do fluxo; o merge automático só é ligado depois disso.
3. **Mantenha a ficha de passagem** no topo do rascunho, atualizada a cada envio (o Checklist do PR exige os 6 campos; escreva "nada" se não houver):
   - `Responsável:` IA e modelo (ex.: Claude Sonnet 5.5 médio).
   - `Escopo aprovado:` o que o dono pediu, com o link da decisão.
   - `Feito:` o que já está pronto e o SHA do último envio.
   - `Falta:` o primeiro passo que outra IA deve executar. Se houver arquivos compartilhados com outro PR aberto, anote o link e a ordem combinada.
   - `Verificações:` o comando, o resultado e o SHA testado. Indique a pasta de teste ou os dados sintéticos necessários para repetir a verificação.
   - `Esperando:` decisão do dono ou bloqueio. Para uma decisão, registre o impacto e a verificação que sustenta a recomendação.
4. **Quem retoma.** A IA que parou tem prioridade por **6 horas** desde o último envio (cobre o reset da janela de uso). Depois disso, qualquer IA pode assumir sem perguntar, se o rascunho tiver a ficha e o escopo já estiver aprovado: cria a **própria branch** a partir da anterior (ex.: `codex/x` a partir de `claude/x`), abre o próprio rascunho, anota na ficha "Assumido por <IA> em <data>, de #<PR antigo>", fecha o rascunho antigo com o link do novo e avisa o dono em uma linha. O dono pode passar a tarefa para qualquer IA a qualquer momento. Se a IA original voltar, ela lê o PR novo e não envia mais nada na branch antiga.
5. **Retome a partir do que foi verificado.** Leia a ficha, compare o SHA testado com a revisão atual da branch, confira o CI e continue pelo item `Falta:`. Se a revisão tiver mudado, repita as verificações afetadas. O que ainda precisa de verificação fica em `Verificações:`. Texto pronto para o dono colar em qualquer IA: *"Retome o trabalho do PR rascunho #N: leia AGENTS.md e a ficha do PR, confira o CI e continue pelo item Falta."*
6. **Respeite o escopo aprovado.** Se a retomada ampliar o escopo, mudar o comportamento aprovado ou exigir nova decisão sobre exclusão de dados, permissões ou publicação, peça aprovação ao dono antes de seguir. Claude Code e Codex podem trabalhar em paralelo em tarefas independentes; se precisarem do mesmo arquivo, quem tem o rascunho mais antigo edita primeiro. Em `docs/PENDENCIAS.md`, acrescente linhas só no fim da tabela.

## Modelo e esforço (T24)

Comece pelo modelo mais barato que serve e suba um degrau só se travar (falhou 2 vezes no mesmo ponto, mais de ~8 arquivos ou ~300 linhas, duas áreas, causa desconhecida). Modelo ou esforço mais caro só com aprovação do dono; nunca `xhigh`, `max` ou `ultra`. A escada de cada IA fica em um arquivo próprio; leia só o da sua: [Claude Code](docs/ia/claude.md), [Codex](docs/ia/codex.md), [Gemini](docs/ia/gemini.md), [Copilot](docs/ia/copilot.md).

## Disco do PC do dono (T25)

No PC do dono (SSD), siga [docs/ia/armazenamento.md](docs/ia/armazenamento.md): um clone, no máximo 3 cópias de trabalho, rascunhos só em `%TEMP%`, um `.zip` por entrega (só as 2 últimas), apagar `target`/`node_modules` das cópias ao terminar e nada de apagar sem cópia de segurança. Leia antes de criar cópias, pacotes ou pastas temporárias.

## Comandos e mapa do código

- Núcleo Rust: `cargo test -p obd-core --all-features`; Markdown e privacidade: `cargo test -p obd-ai`. Na nuvem (Linux sem `libdbus-1-dev` e `libudev-dev`): instale-as com `sudo apt-get install -y libdbus-1-dev libudev-dev pkg-config` ou rode `cargo test -p obd-core --no-default-features` e diga no PR o que não rodou
- Interface: `npm ci`, depois `npm run typecheck` e `npm test` (um arquivo: `npx vitest run src/docs.test.ts`)
- Tudo o que a mudança pede, de uma vez: `npm run verificar`
- Regras: `node tools/check-rules.mjs` (`--regras` para o PR; `--ler [área]` para ler só as regras da área)
- Janela real no Windows: `npm run qa:windows` (`-- --manual` para revisão visual, `--reuse` para reaproveitar a compilação); roteiro em [docs/GUIA-INICIANTE.md](docs/GUIA-INICIANTE.md#testar-a-janela-no-windows)
- Pastas: `crates/obd-core` (núcleo), `crates/obd-ai` (Markdown e privacidade), `src-tauri` (app Tauri), `src` (interface), `src/locales` (textos), `docs` e `docs/en`, `tools` (importação de dados e verificador)
- Mapa de componentes: [docs/ARQUITETURA.md](docs/ARQUITETURA.md) e [docs/DIAGRAMAS.md](docs/DIAGRAMAS.md): abra só a seção da área.

## O que o CI confere (`.github/workflows/ci.yml`)

Linux: regras, TypeScript, Vitest, testes Rust, clippy no workspace (exceto o app, que roda no Windows; qualquer aviso reprova) e formatação padrão do Rust (`cargo fmt --all --check`; antes de enviar, rode `cargo fmt --all`). Toda segunda, a auditoria das bibliotecas abre um aviso quando há alerta novo. Windows: testes do app (e do núcleo Rust só quando `crates/` ou `Cargo.*` mudam; na `main`, sempre); em paralelo, o instalador `.exe` e o `.zip` portátil na `main` e nos PRs de empacotamento, com teste de instalar em silêncio (pasta com espaços e acentos), abrir, desinstalar sem sobras e abrir o portátil (`tools/testar-instalador.ps1`). PR só de documentação roda só regras, TypeScript e testes de documentos (`src/docs.test.ts`). **Checklist do PR** confere o modelo, a linha `Regras lidas:` e a ficha de passagem dos rascunhos, com o verificador da `main` (um PR não muda a própria trava); editar o texto do PR repete só o checklist.
