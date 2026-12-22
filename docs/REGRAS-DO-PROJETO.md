# Regras do projeto

Todas as regras gerais do OBD2 Scanner num lugar só, em linguagem simples. Elas valem para qualquer pessoa (ou IA) que mexa no programa.

Há dois tipos de regra:

- **Regras do produto**: o que o programa faz, nunca faz e como ele se apresenta para quem usa.
- **Regras de trabalho**: como o projeto é desenvolvido, decidido, testado e publicado.

> Quando uma regra mudar, mude este arquivo no mesmo commit (e a cópia em inglês, `docs/en/REGRAS-DO-PROJETO.md`). Ele aparece dentro do programa, em **Documentação → Regras do projeto**.

---

## Os essenciais (leia estes primeiro)

As 10 regras que mais importam. O resto do arquivo explica cada regra com detalhes.

1. **Só leitura no carro e no adaptador** (P1, P2): nada é gravado nas centrais nem na memória do ELM327; a única ação é apagar códigos, com motor parado.
2. **Diagnóstico é indício, não sentença** (P4, P5): dado duvidoso é marcado como experimental.
3. **Funciona sem internet** (P9) e **a privacidade vem em primeiro lugar** (P18, P19): o modo demonstração não deixa rastro e o padrão das exportações e depuração é Privado, com Modo Desenvolvedor desligado.
4. **Português do Brasil e inglês, com documentação nos dois** (P12, P13, T19).
5. **Função nova só com aprovação do dono** (T1, T17); aprovada, entra na `main` quando o CI passar (T2, T18).
6. **Uma IA por vez em cada branch**, mudanças pequenas, uma por assunto; PR de regras ou de CI espera o dono (T10, T18).
7. **Toda regra de cálculo tem teste**, inclusive o caso em que não deve disparar (T8).
8. **Diagramas e manuais atualizados no mesmo commit** (T11, T12).
9. **Fonte e licença citadas** para tudo que vem de outros projetos (P16, P17).
10. **Instalador só `.exe` e `.zip` portátil** (T20); **1.0.0 só quando o dono pedir** (T15).

---

## Parte 1. Regras do produto

### 1.1 Segurança do carro e de quem usa

| # | Regra | Por quê |
| --- | --- | --- |
| P1 | **Só leitura.** O programa lê o carro e nunca grava nada nas centrais (sem codificação, configuração, reset de módulo, teste de atuadores). A única ação permitida é **apagar códigos de falha**, e só com o motor parado e o carro parado. | Uma escrita errada pode travar uma central e deixar o carro parado. |
| P2 | **O adaptador também não é alterado de forma permanente.** Comandos que gravam na memória do ELM327 (`ATPP`, `ATCV`, `ATSD`, `ATBRD` e semelhantes, como `ATBRT` e `AT@3`) são recusados, e toda ferramenta que muda alguma configuração temporária devolve o adaptador como estava. **Exceção:** `ATSP` (escolher o protocolo) é permitido, embora o adaptador guarde o protocolo escolhido; é o uso normal de todo programa de diagnóstico e não estraga o adaptador (decisão do dono, 29/11/2026). | Clones baratos podem ficar inutilizáveis. |
| P3 | **Aviso de segurança ao abrir.** Antes de usar, a pessoa lê e aceita o aviso (não usar dirigindo, testes de desempenho só em área fechada, resultados são indícios, prender bem adaptador e cabos, sem garantia). Se o texto mudar de forma importante, o aviso aparece de novo para todos. | Proteger quem usa e deixar claros os limites do programa. |
| P4 | **Diagnóstico é indício, não sentença.** Toda interpretação automática diz o que foi visto e o que verificar, com confirmação por tempo para evitar alarme falso. | Um scanner OBD2 genérico não vê tudo; a palavra final é de um mecânico. |
| P5 | **Dados não conferidos ficam marcados como experimentais** (ou escondidos atrás de uma opção "experimental"). Códigos próprios de montadora sem fonte confiável mostram esse aviso em vez de um texto inventado. | Melhor dizer "não sei" do que dar uma informação errada. |
| P18 | **Modo demonstração não deixa rastro.** As leituras do carro virtual servem para visualização na tela. O modo não gera gravações, relatórios nem registros de depuração com seus dados, e não permite exportá-los ou copiá-los pela interface. Histórico, viagens, totais, calibração, perfis, testes, pré-compra e Modo Desenvolvedor não guardam esses dados. | Dados de um carro de mentira não podem se misturar com os do carro real. |
| P19 | **Privacidade nas exportações e no Modo Desenvolvedor.** A política global de privacidade começa em **Privado** (oculta chassi/VIN, nome do perfil, placa e usuário do sistema) e o Modo Desenvolvedor começa **desligado**. O diário do Modo depuração só é gravado no computador quando a pessoa o liga, com limite de tamanho, e desliga sozinho depois de 7 dias; com ele desligado, os eventos da conexão ficam só na memória até a gravação ser salva. Nada é enviado para a internet, e o usuário controla quando exportar arquivos Markdown ou de depuração. A pessoa pode apagar o histórico, as gravações e o perfil de cada carro quando quiser. | Os dados do carro e da pessoa são dela, e ela escolhe o que compartilhar. |

### 1.2 Plataforma e conexão

| # | Regra |
| --- | --- |
| P6 | **Windows (10 e 11) por enquanto.** Versão para celular (Android/iOS) foi discutida e ficou para depois. |
| P7 | **Adaptadores ELM327 originais, clones e simuladores**, por **Bluetooth clássico** (porta COM), **Bluetooth LE**, **USB/serial** e **Wi-Fi**, além do **modo demonstração** (carro virtual). |
| P8 | **Tolerante a clones.** O programa espera os defeitos comuns dos clones (respostas faltando, comandos recusados, travamentos) e se recupera sozinho, avisando o que aconteceu. |
| P9 | **Funciona sem internet.** Bases de dados, gráficos e documentação vêm dentro do programa; nada é carregado de sites. |

### 1.3 Interface e textos

| # | Regra |
| --- | --- |
| P10 | **Simples, completa e moderna**, com termos técnicos claros. |
| P11 | **Toda informação técnica tem explicação curta**: dica ao passar o mouse e o **Glossário** com todos os termos. |
| P12 | **Três idiomas:** português (Brasil), inglês (EUA) e inglês (Europa). **As unidades acompanham o idioma** (km/h e km/L no Brasil, mph e mpg nos EUA, L/100 km e bar na Europa) e podem ser ajustadas nas Configurações. Textos novos são escritos em pt-BR e en-US; o inglês europeu é gerado a partir do americano. |
| P13 | **Português do Brasil** de verdade (nada de "ecrã", "ficheiro", "utilizador"). |
| P14 | **Foco nos carros vendidos no Brasil** nos últimos 15 anos, nacionais e importados (normas OBDBr, flex, misturas de combustível da lei brasileira). As porcentagens de etanol na gasolina mudam por lei e precisam ser conferidas de tempos em tempos. |

### 1.4 Dados e arquivos

| # | Regra |
| --- | --- |
| P15 | **Salvar em formatos comuns:** CSV (inclusive no formato do Excel brasileiro), JSON, imagem PNG e PDF (relatório, gravado direto pelo botão **Salvar PDF**, sem janela de impressão). |
| P16 | **Toda base de dados e todo código aproveitado de outro projeto tem fonte e licença citadas** em [CREDITOS.md](CREDITOS.md) (no programa: Documentação → Fontes e licenças). Só entra material com licença compatível com a GPL-3.0. |
| P17 | **Código aberto, licença GPL-3.0-or-later.** Qualquer pessoa pode ver, estudar e melhorar o programa. |

---

## Parte 2. Regras de trabalho

### 2.1 Quem decide o quê

| # | Regra |
| --- | --- |
| T1 | **Função nova só com aprovação do dono do projeto.** Propostas chegam explicadas em linguagem simples, com as opções e a recomendada. |
| T2 | **O trabalho autorizado segue até a integração.** Funções, ampliação de dados e correções no escopo aprovado entram na `main` pelo fluxo T18. A aprovação vale por todo o escopo. |
| T3 | **Auditoria em modo de leitura.** Confira cada apontamento no código e reporte o resultado. Revisores podem trabalhar em paralelo. Uma correção confirmada segue se estiver dentro do trabalho autorizado. Uma proposta que amplie o escopo segue T17. |
| T4 | **Decisões grandes viram notificação**, com explicação para leigo, mesmo quando o dono do projeto está ausente. O resto segue sozinho. |
| T5 | **Trabalho sempre salvo e retomável.** A IA não recebe aviso de que os créditos estão acabando, então salva sem esperar aviso: commit e envio a cada etapa concluída. Em tarefa longa (mais de ~30 minutos ou de ~8 arquivos), envia também a cada ~20 minutos de edição e, no primeiro envio, abre o PR em rascunho com a ficha de passagem (responsável, escopo aprovado, feito, falta, verificações, esperando). Tarefa curta abre o PR já pronto, sem rascunho nem ficha. A IA que parou tem prioridade por 6 horas desde o último envio; depois, qualquer IA pode assumir sem perguntar, em branch própria, se houver ficha e escopo aprovado, e avisa o dono (decisão do dono, 03/12/2026). Detalhes em `AGENTS.md`. |
| T17 | **Propostas prontas para o dono e para outra IA.** Uma função nova ou ampliação de escopo exige aprovação antes da implementação. A proposta traz (1) um resumo em linguagem simples, com opções e recomendação, e (2) um bloco técnico autocontido para segunda revisão, com contexto, arquivos, riscos e testes previstos. |
| T18 | **Edições isoladas e integração por Pull Request.** Cada tarefa com edição usa pasta de trabalho e branch próprias, com um responsável pela escrita e o prefixo da IA (`claude/`, `codex/`, `gemini/`, `copilot/`). Antes de começar, a IA confere os PRs abertos para não mexer nos mesmos arquivos. O PR documenta escopo, testes e pendências. O merge na `main` é só por **squash** (um commit por PR) e exige **CI aprovado** e **Checklist do PR** na versão atual do PR. A branch não precisa estar atualizada com a `main`; o CI completo roda na `main` depois de cada merge. O trabalho autorizado usa merge automático, e a IA não fica consultando o CI em laço. **Exceções:** (1) PR que mexe em regras, nas decisões recentes, nas instruções das IAs, em `.github/`, no verificador, na lista de comandos proibidos (`crates/obd-core/src/safety.rs`), nas proteções e permissões do app (`src-tauri/tauri.conf.json`, `src-tauri/capabilities/`), nas bibliotecas de terceiros (`Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`), no instalador (`packaging/`, scripts do instalador) ou no script de publicação de rascunho (`tools/atualizar-rascunho.mjs`), ou que marca uma pendência como `aprovada`, espera o dono colocar o rótulo `aprovado-pelo-dono` e não usa merge automático; o merge é manual. (2) PR que mexe em `crates/obd-core/src/` ou muda mais de 500 linhas (sem contar `Cargo.lock` e `package-lock.json`) passa pela revisão de **outra** IA antes do merge, registrada no PR com a linha `Revisão de outra IA: <quem revisou> — <resultado>`. |

### 2.2 Qualidade

| # | Regra |
| --- | --- |
| T6 | **Tecnologia moderna, rápida e sólida:** Rust + Tauri 2 no programa, TypeScript na interface, dependências estáveis e atualizadas. |
| T7 | **Código que se explica:** organizado, curto e com comentários que dizem o porquê, para servir de documentação. |
| T8 | **Toda regra de cálculo ou diagnóstico tem teste**, incluindo casos em que ela **não** deve disparar. |
| T9 | **Verificações proporcionais ao risco.** Em mudanças de segurança do veículo, privacidade ou distribuição, teste o uso normal e as recusas e falhas relevantes. Agentes usam simuladores e dados sintéticos. Indique quando a validação em carro real depende do dono. Após etapas grandes, revise erros gerais e de tela, compare com outros scanners e teste como usuário leigo e avançado. |
| T10 | **Mudanças pequenas, uma por assunto** (um pedido de alteração por tema), para facilitar revisar e desfazer. |

### 2.3 Documentação

| # | Regra |
| --- | --- |
| T11 | **Mapa visual sempre atualizado:** quem cria, muda ou remove uma parte do programa atualiza [DIAGRAMAS.md](DIAGRAMAS.md) no mesmo commit, com legendas em linguagem simples. |
| T12 | **Manual atualizado junto com a função:** [COMO-USAR.md](COMO-USAR.md) explica cada tela; [CARROS-BRASILEIROS.md](CARROS-BRASILEIROS.md) diz o que o programa sabe sobre carros do Brasil e quais são as lacunas. |
| T13 | **Guia para iniciantes** em [GUIA-INICIANTE.md](GUIA-INICIANTE.md): como ver, alterar, testar e publicar o código sem saber programar muito. |
| T14 | **Os documentos aparecem dentro do programa** (tela Documentação). Um documento novo para usuários entra também na lista dessa tela (`src/docs.ts`). |
| T19 | **Documentação em todos os idiomas do programa:** todo documento existe em português (Brasil) em `docs/` e em inglês em `docs/en/` (mesmos nomes de arquivo). Quem muda um atualiza o outro no mesmo commit. A tela Documentação mostra a versão do idioma escolhido, e o inglês (Europa) é o texto americano com a grafia britânica, sem arquivo extra. |

### 2.4 Versões

| # | Regra |
| --- | --- |
| T15 | **A versão 1.0.0 só é publicada quando o dono do projeto pedir**, depois de testar no carro dele. |
| T16 | **Publicação em duas etapas.** A etiqueta `vX.Y.Z` ou o disparo manual na `main` prepara um rascunho com as notas de `docs/release-notes/`. O fluxo usa o instalador e o ZIP portátil do CI aprovado para aquele commit da `main`. O dono do projeto confere e clica em "Publish release". |
| T20 | **Instalador do Windows: só `.exe` (instalador) e `.zip` portátil.** O formato `.msi` foi abandonado. |

### 2.5 Agentes de IA

| # | Regra | Por quê |
| --- | --- | --- |
| T21 | **IAs leem as regras antes de trabalhar, sob demanda:** `AGENTS.md` é a fonte única para agentes; `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` e `.cursor/rules/` só apontam para ele, sem copiar regras. A IA sempre lê `AGENTS.md`, "Os essenciais" e as decisões recentes; das outras regras, lê as da área que vai mexer, pela tabela do `AGENTS.md`, e as declara no PR na linha `Regras lidas:`. | Evita regras duplicadas que ficam desatualizadas, e ler só o necessário gasta menos e mantém a atenção no que importa. |
| T22 | **O CI confere as regras mecânicas.** O verificador `tools/check-rules.mjs` confere cópias de documentos, termos de Portugal, configuração do instalador, recursos externos no `index.html`, referências a regras, comandos de gravação do adaptador na interface e arquivos que apontam para `AGENTS.md`. Todo PR traz todos os itens do modelo `.github/pull_request_template.md`, com a leitura marcada e os demais itens marcados conforme se aplicam, e a linha `Regras lidas:` com as regras da área mexida (T21). O verificador confere os identificadores das regras nos dois idiomas, a cobertura da tabela abaixo e se os comandos citados em P2 são mencionados em `safety.rs`. O revisor confere se os textos têm o mesmo sentido nos dois idiomas. | Regra que o computador confere não depende da memória da IA. |
| T23 | **Esperas e silêncio.** Um comando longo trava o turno da IA e deixa o dono sem resposta. Por isso: responder antes de esperar; não ficar esperando o CI (ligar o merge automático ou assinar o PR e encerrar); comandos longos em segundo plano; mais de **5 minutos** sem falar com o dono, com a thread trabalhando, é falha (decisão do dono, 01/12/2026). Detalhes em `AGENTS.md`. | Evita threads paradas e perguntas sem resposta. |
| T24 | **Modelo e esforço das IAs.** Começar no degrau mais barato que serve e subir um degrau só se travar. Opus 5.5 alto, GPT-6.2 Sol alto e modelos mais caros só com aprovação do dono; nunca `xhigh`, `max` ou `ultra`. A escada de cada IA fica em `docs/ia/` (`claude.md`, `codex.md`, `gemini.md`, `copilot.md`), e cada IA lê só a sua (decisão do dono, 01/12/2026). | Gastar só o necessário e manter o dono no controle do custo. |
| T25 | **Disco do PC do dono.** No PC do dono (SSD), as IAs mantêm um clone do projeto, no máximo 3 cópias de trabalho, rascunhos só em `%TEMP%`, um `.zip` por entrega (só as 2 últimas), apagam as sobras de compilação (`target`, `node_modules`) das suas cópias ao terminar e nunca apagam trabalho não enviado sem cópia de segurança em `Documents\ARQUIVO-PROJETOS`. Detalhes em `docs/ia/armazenamento.md` (decisão do dono, 18/12/2026). | Cópias e compilações esquecidas tinham ocupado cerca de 300 GB do SSD. |

---

## Quem confere cada regra

Nem toda regra é vigiada por um robô. Esta tabela diz o que está realmente garantido (**CI** = o robô do GitHub bloqueia o PR; **Teste** = um teste automático falha; **Revisão** = alguém precisa olhar; **Dono** = decisão sua).

| Regras | Quem confere |
| --- | --- |
| P1, P2 | **Teste** (`crates/obd-core/src/safety.rs` recusa os comandos) e **CI** (`check-rules`: interface não envia comandos de gravação) |
| P3, P4, P5, P10, P11, P14 | **Revisão** |
| P6, P7, P8 | **Teste** do simulador e **Revisão** |
| P9 | **CI** (`check-rules`: `index.html` sem recursos externos) |
| P12, P13 | **Teste** (`locales.test.ts`: textos nos idiomas; `docs.test.ts`: documentos) e **CI** (termos de Portugal) |
| P15 | **Teste** |
| P16, P17 | **Revisão** |
| P18, P19 | **Teste** (Rust e interface) e **Revisão** |
| T1, T4, T15, T17 | **Dono** |
| T2, T3, T6, T7, T9, T10, T13, T14 | **Revisão** |
| T5 | **CI** (rascunho sem a ficha de passagem é recusado) e **Revisão** |
| T8 | **Revisão** (cada PR traz o teste) |
| T11, T12 | **Revisão** e checklist do PR |
| T16 | **CI** (pacotes do commit aprovado) e **Dono** (publicação) |
| T18 | **GitHub** (proteção da `main`: só squash, **CI aprovado** e **Checklist do PR** obrigatórios), **CI** (aviso e trava pelo rótulo `aprovado-pelo-dono` em PR que mexe em regras, CI, comandos proibidos, permissões, bibliotecas, instalador ou aprova pendência; linha "Revisão de outra IA" em PR do núcleo ou grande) e **Revisão** (escopo e isolamento) |
| T19 | **CI** (arquivos e identificadores), **Teste** (`docs.test.ts`, estrutura) e **Revisão** (sentido das traduções) |
| T20 | **CI** (`check-rules`: sem `.msi`) |
| T21 | **CI** (`check-rules`: arquivos de apontamento existem e o PR declara as regras da área mexida) |
| T22 | **CI** (itens do modelo presentes e leitura marcada, com o verificador da `main`) e **Revisão** (itens aplicáveis e evidências) |
| T23 | **Revisão** (o coordenador cobra threads paradas) e **Dono** |
| T24 | **Dono** (aprovação do degrau caro) e **Revisão** |
| T25 | **Revisão** e **Dono** |

---

## Regras em discussão

Espaço para regras novas propostas e ainda não combinadas. Quando forem aprovadas, passam para a parte certa acima.

- *(nenhuma no momento)*
