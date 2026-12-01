# Instruções para Agentes de IA (`AGENTS.md`)

**Este arquivo é a fonte única para agentes de IA** (T21). `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` e `.cursor/rules/` apenas apontam para cá. As regras completas estão em [docs/REGRAS-DO-PROJETO.md](docs/REGRAS-DO-PROJETO.md) (**P1–P19** e **T1–T22**). Veja também [docs/DECISOES-RECENTES.md](docs/DECISOES-RECENTES.md) (decisões do dono que valem agora). Responda ao dono em português do Brasil, em linguagem simples.

## O que ler (leitura sob demanda, T21)

1. **Sempre:** este arquivo, a seção **"Os essenciais"** de `docs/REGRAS-DO-PROJETO.md` e `docs/DECISOES-RECENTES.md`.
2. **Conforme a área que vai mexer:** só as regras e seções da tabela abaixo. O CI exige que o PR declare a linha `Regras lidas:` com essas regras. Para conferir antes, rode `node tools/check-rules.mjs --regras`.

| Área mexida | Regras para ler | Onde mais olhar |
| --- | --- | --- |
| `crates/obd-core/` (comunicação com o carro) | P1, P2, P8 | `crates/obd-core/src/safety.rs`; seção do motor em `docs/ARQUITETURA.md` |
| `crates/obd-core/data/`, `tools/*.py` (bases de dados) | P5, P16 | `docs/CREDITOS.md` |
| `crates/obd-ai/` (acesso da IA) | P18, P19 | seção da IA em `docs/ARQUITETURA.md` |
| `src-tauri/src/` (app em Rust) | P1, P18 | seção correspondente em `docs/ARQUITETURA.md` |
| `src/locales/` (textos) | P12, P13 | |
| `src/` (interface) | P12, P18 | seção da tela em `docs/ARQUITETURA.md` |
| `docs/`, `README.md` | T19 | T11 e T12 se mudou um componente ou uma tela |
| Instalador (`packaging/`, `tauri.conf.json`) | T20 | |
| Regras, instruções das IAs, `.github/`, verificador | T18, T21, T22 | o PR espera o dono (passo 4) |

Mudou um componente: atualize `docs/DIAGRAMAS.md` (T11). Função nova ou tela nova: atualize `docs/COMO-USAR.md` (T12).

## Fluxo de trabalho

1. **Escopo (T1–T3, T17).** Auditoria começa só lendo. Confira sugestões de outras IAs no código real. Correção confirmada dentro do escopo autorizado pode seguir. Função nova ou ampliação de escopo: apresente o resumo em linguagem simples (o que muda, por quê, riscos, opções, recomendação) e o bloco técnico autocontido, e espere a aprovação.
2. **Isolamento (T5, T10, T18).** Uma tarefa, uma branch, uma IA. Use o prefixo da sua IA (`claude/`, `codex/`, `gemini/`, `copilot/`). Antes de começar, liste os PRs abertos e os arquivos que eles mexem; evite os mesmos arquivos. Em tarefa longa, abra cedo um PR rascunho para marcar a área. Ao interromper, registre o commit-base, o estado, as verificações e o próximo passo.
3. **Verificação (T8, T9, T19).** Rode `npm run verificar`: ele roda localmente só o que o CI vai rodar para os arquivos mudados e mostra a linha `Regras lidas:`. Documento mudado em `docs/` tem a cópia em `docs/en/` atualizada no mesmo commit. Use simuladores e dados sintéticos. Sinalize o que depende de teste em carro real.
4. **PR e merge (T2, T18).** Abra o PR para a `main` com o modelo `.github/pull_request_template.md`, a linha `Regras lidas:` e as verificações feitas. Para trabalho autorizado, **habilite o merge automático (squash) e encerre**: não fique consultando o CI em laço. O GitHub avisa se algo falhar; se precisar mesmo esperar, use um único `gh pr checks <número> --watch --fail-fast` **só depois de responder ao dono** (regra de espera abaixo). Não é preciso atualizar a branch com a `main`, só se houver conflito. **Exceção:** PR que mexe em regras, nas instruções das IAs, em `.github/` ou no verificador não usa merge automático: avise o dono e espere. Corrija falhas dentro do escopo; se continuar falhando, registre o bloqueio. Publicar versões é ação do dono (T15, T16).

## Esperas e silêncio (decisão do dono, 01/12/2026)

Um comando longo (CI, compilação, `--watch`) **trava o turno**: mensagens do dono ou do coordenador só são lidas quando ele termina, e o dono vê a thread parada. Para isso não se repetir:

1. **Responda antes de esperar.** Se há pergunta do dono sem resposta, responda primeiro. Antes de qualquer espera de mais de ~2 minutos, mande uma frase dizendo o que espera e quanto deve levar.
2. **Não bloqueie esperando CI.** Ligue o merge automático (ou assine o PR com `subscribe_pr_activity`) e encerre o turno; o resultado acorda a thread. Quando o PR precisa do dono, avise e encerre.
3. **Comandos longos em segundo plano**, com limite de tempo, e volte ao chat entre uma checagem e outra. Nenhuma espera passa de ~5 minutos sem uma mensagem de andamento.
4. **Limite de silêncio:** mais de 5 minutos sem falar com o dono, estando a thread "trabalhando", é falha. Ao receber aviso de silêncio do coordenador, pare o que fazia e responda na hora.
5. **Coordenador:** ao ver thread "trabalhando" sem mensagem há mais de 5 minutos, ou uma pergunta do dono sem resposta, cobra a thread; se continuar parada após 10 minutos, avisa o dono e oferece reiniciar a thread.

## Modelo e esforço (Claude Code)

Decisão do dono (01/12/2026). Comece no degrau mais barato que serve e suba um degrau só se travar: **Haiku 5.5 baixo → Sonnet 5.5 médio → Opus 5.5 médio → Opus 5.5 alto** (este último só com aprovação do dono). Use sempre a versão mais nova de cada modelo.

- Trivial (renomear, link, status de PR ou CI): Haiku 5.5 baixo.
- Textos, traduções, `docs/`, pesquisa, propostas, revisões, bug de interface ou do app: Sonnet 5.5 médio.
- Função nova aprovada, `crates/obd-core/`, `crates/obd-ai/`, bases de dados: Opus 5.5 médio. O núcleo do carro nunca fica abaixo disso.
- Suba um degrau se: falhou 2 vezes no mesmo ponto; mais de ~8 arquivos ou ~300 linhas de código; tocou duas áreas; a causa é desconhecida.
- Opus 5.5 alto: peça ao dono com um cartão de decisão (motivo e custo) e espere. Nunca `xhigh` nem `max`.
- Fable 5.2 (o dobro do custo do Opus): só em situação extrema, como o Opus 5.5 alto já ter falhado num problema crítico do núcleo do carro ou da segurança, e sempre com cartão de decisão.

## Modelo e esforço (Codex)

Use a versão mais nova disponível de cada modelo, em velocidade padrão. Comece no degrau mais barato que serve para a tarefa.

- GPT-6 Luna baixo para tarefas triviais, como corrigir links ou consultar o estado de um PR.
- GPT-6.2 Sol baixo para textos, traduções, documentação e pequenas correções de causa conhecida.
- GPT-6.2 Sol médio para propostas, revisões, funções novas aprovadas, acesso da IA e bases de dados. Todo trabalho em `crates/obd-core/` começa pelo menos neste degrau. Este é o teto sem aprovação do dono.
- GPT-6.2 Sol alto só com aprovação do dono.
- GPT-6.2 Astra médio, o mais caro desta escada, só em situação extrema, como um problema crítico do núcleo ou de segurança que persistiu no Sol alto. Peça nova aprovação.

Suba um degrau por vez se falhar duas vezes no mesmo ponto, se a mudança passar de cerca de 8 arquivos ou 300 linhas de código, se tocar duas áreas ou se a causa continuar desconhecida após a checagem inicial. Reavalie antes de subir de novo. Ao pedir aprovação, diga o que travou, qual é o próximo degrau e quanto ele pode aumentar o consumo. Nunca use `xhigh`, `max` ou `ultra`.

Se a troca depender do seletor do Codex, informe ao dono qual modelo e nível selecionar.

## Comandos e mapa do código

- Núcleo Rust: `cargo test -p obd-core --all-features`; acesso da IA: `cargo test -p obd-ai`
- Interface: `npm ci`, depois `npm run typecheck` e `npm test` (um arquivo: `npx vitest run src/docs.test.ts`)
- Tudo o que a mudança pede, de uma vez: `npm run verificar`
- Regras: `node tools/check-rules.mjs` (e `--regras` para saber o que declarar)
- Janela real no Windows: `npm run qa:windows` (`-- --manual` para revisão visual, `--reuse` para reaproveitar a compilação); roteiro em [docs/GUIA-INICIANTE.md](docs/GUIA-INICIANTE.md#testar-a-janela-no-windows)
- Pastas: `crates/obd-core` (núcleo), `crates/obd-ai` (acesso da IA), `src-tauri` (app Tauri), `src` (interface), `src/locales` (textos), `docs` e `docs/en`, `tools` (importação de dados e verificador)
- Mapa de componentes: [docs/ARQUITETURA.md](docs/ARQUITETURA.md) e [docs/DIAGRAMAS.md](docs/DIAGRAMAS.md): abra só a seção da área.

## O que o CI confere (`.github/workflows/ci.yml`)

Linux: regras, TypeScript, Vitest e testes Rust. Windows: testes Rust e do app; o instalador `.exe` e o `.zip` portátil na `main` e nos PRs de empacotamento. PR só de documentação roda só regras, TypeScript e Vitest. **Checklist do PR** confere o modelo e a linha `Regras lidas:`; editar o texto do PR repete só o checklist.
