# Guia para iniciantes: ver, alterar, testar e manter o código

Este guia é para quem nunca programou. Ele explica, passo a passo e no Windows, como ver o código do OBD2 Scanner, fazer pequenas alterações, testar o programa e manter tudo sincronizado com o GitHub (onde o código fica guardado e onde os agentes de IA também trabalham).

---

## 1. Cinco palavras que você vai ver

| Palavra | O que significa na prática |
| --- | --- |
| **Repositório** | A pasta do projeto, com todo o histórico de mudanças. Fica no GitHub e pode ter uma cópia no seu computador. |
| **Commit** | Um "salvamento com descrição" de um conjunto de mudanças. Ex.: "Corrige texto da tela de conexão". |
| **Branch** (ramo) | Uma linha de trabalho separada. A principal se chama `main`. Cada IA trabalha em outra (o nome muda a cada tarefa e começa com o prefixo da IA: `claude/`, `codex/`, `gemini/` ou `copilot/`; é a que aparece no PR aberto) para você revisar antes de juntar. |
| **Pull request (PR)** | O pedido para juntar uma branch na `main`. É onde você vê o que mudou e aprova. |
| **Merge** | Juntar a branch na `main`, depois de aprovar o PR. |

**Sync** (sincronizar) no VS Code faz duas coisas: baixa o que mudou no GitHub (*pull*) e envia o que você salvou com commit (*push*).

---

## 2. Só olhar o código (sem instalar nada)

Abra https://github.com/samuvieceli/obd2-scanner no navegador. Para ver a versão mais nova, antes do merge, troque a branch no botão do canto superior esquerdo da lista de arquivos (onde está escrito `main`) para a branch do PR aberto (começa com `claude/`, `codex/`, `gemini/` ou `copilot/`).

Mapa das pastas:

| Pasta / arquivo | O que tem |
| --- | --- |
| `src/` | A interface (as telas). `src/views/` tem um arquivo por tela. |
| `src/locales/pt-BR.ts` e `en-US.ts` | **Todos os textos** do programa, em português e inglês. É o lugar mais fácil para começar a mexer. O `en-GB.ts` (English Europe) é feito automaticamente a partir do `en-US.ts`. |
| `src/styles.css` | Cores, tamanhos e temas. |
| `src/trip.ts`, `src/trips.ts` e `src/refuel.ts` | O computador de bordo: a conta do consumo, a Trip A e a Trip B e o ajuste pelo abastecimento ("Tanque cheio" e "Abasteci"). |
| `src/fuels.ts` | Os combustíveis e as misturas de cada região (Brasil, EUA, Europa/Reino Unido), que acompanham o idioma. |
| `src/journey.ts` e `src/views/journey.ts` | A tela **Viagem**: análise de um trajeto (onde o combustível foi gasto, jeito de dirigir, cortar um trecho, comparar viagens). |
| `src/prepurchase.ts` e `src/views/prepurchase.ts` | A **Checagem pré-compra**: o assistente de 5 etapas, o semáforo e o relatório. |
| `src/maker.ts` | Os parâmetros do fabricante (piloto, dados do OBDb). |
| `src/perf.ts` | Os testes de desempenho (0–100, retomadas, frenagem). |
| `src/recording-diagnostics.ts` e `src/views/report.ts` | O que a gravação lê do carro (códigos, prontidão, Modo 06) e o relatório de diagnóstico. |
| `crates/obd-core/src/interpret.rs` e `src/mode06hints.ts` | As regras da interpretação automática (indícios) dos dados ao vivo e dos testes da central (Modo 06). |
| `crates/obd-core/` | O "motor": conversa com o adaptador ELM327, fórmulas dos sensores, códigos de falha, simulador. |
| `crates/obd-core/data/` | Descrições dos códigos de falha (arquivos JSON). |
| `src-tauri/` | A "casca" do programa para Windows (janela, instalador, ícones). |
| `docs/` | Documentação (este guia, como usar, arquitetura, créditos). O **mapa visual com diagramas** de todos os componentes está em `docs/DIAGRAMAS.md`. As versões em inglês estão em `docs/en/`. |
| `src/docs.ts` e `src/views/docs.ts` | A tela **Documentação**, que mostra os documentos no idioma escolhido. |
| `.github/workflows/ci.yml` | O GitHub testa as mudanças e monta os pacotes Windows na `main` e nos PRs que alteram o empacotamento. |

---

## 3. Preparar o computador (uma vez só)

Instale, nesta ordem, aceitando as opções padrão:

1. **Git**: https://git-scm.com/download/win
2. **Visual Studio Code**: https://code.visualstudio.com
3. **Node.js 26 (LTS)**: https://nodejs.org
4. **Ferramentas de Build do Visual Studio**: https://visualstudio.microsoft.com/visual-cpp-build-tools/ . No instalador, marque **"Desenvolvimento para desktop com C++"**. (É grande, cerca de 6 GB.)
5. **Rust**: https://rustup.rs . Baixe e rode o `rustup-init.exe`, e aperte Enter para a opção padrão. Depois, num terminal novo, rode `rustup component add rustfmt`: é o formatador que o `npm run verificar` e o GitHub usam para conferir o código Rust.

Depois, **reinicie o computador**. O WebView2, que o programa usa para desenhar a janela, já vem no Windows 10 e 11 atualizados.

No VS Code, instale também as extensões **rust-analyzer** e **Tauri** (ícone de quadradinhos na barra da esquerda, depois pesquise o nome).

---

## 4. Baixar o código para o seu computador (clonar)

1. Abra o VS Code e aperte `Ctrl+Shift+P`. Digite **Git: Clone** e aperte Enter.
2. Cole `https://github.com/samuvieceli/obd2-scanner` e aperte Enter.
3. Escolha uma pasta (por exemplo, `Documentos`). Quando perguntar, clique em **Abrir**.
4. Se pedir login no GitHub, faça. Ele só pede uma vez.

**Para ver o trabalho mais novo do agente de IA** (antes do merge): clique no nome da branch no canto inferior esquerdo do VS Code (aparece `main`) e escolha a branch do PR aberto (`origin/claude/...`, `origin/codex/...`, `origin/gemini/...` ou `origin/copilot/...`). Depois do merge do PR, volte para `main`.

---

## 5. Rodar o programa no modo de desenvolvimento

1. No VS Code, abra o terminal: menu **Terminal → Novo Terminal**.
2. Na primeira vez (e sempre que o arquivo `package.json` mudar), digite:
   ```
   npm install
   ```
3. Para abrir o programa:
   ```
   npm run tauri dev
   ```
   A primeira vez demora alguns minutos, porque o Rust compila tudo. Depois, fica rápido.
4. A janela abre. Para testar **sem carro**, deixe **Demonstração** selecionada, clique em **Conectar**, vá em **Painel ao vivo** (a leitura começa sozinha; o botão **Pausar leitura** para e, depois, vira **Retomar leitura**). O carro virtual tem falhas de propósito, para você testar os códigos de falha, o Modo 06 e o resto.
5. Para fechar, feche a janela ou aperte `Ctrl+C` no terminal.

Enquanto o programa está aberto, **mudanças na interface aparecem na hora** quando você salva (`Ctrl+S`). Mudanças no Rust (`crates/` ou `src-tauri/`) fazem o programa recompilar e reabrir sozinho.

---

## 6. Fazer uma alteração simples (exemplo)

Vamos trocar um texto:

1. Garanta que está atualizado: clique em **Sync** (ícone de setas circulares no canto inferior esquerdo).
2. Abra `src/locales/pt-BR.ts` (`Ctrl+P` e digite o nome do arquivo).
3. Aperte `Ctrl+F` e procure, por exemplo, `Painel ao vivo`.
4. Troque o texto **entre as aspas**. Não apague aspas, vírgulas nem chaves `{ }`.
5. Salve com `Ctrl+S`. Com o `npm run tauri dev` aberto, a mudança aparece na hora.

Dicas:

- Ao mudar um texto em `pt-BR.ts`, mude o equivalente em `en-US.ts`, para os idiomas ficarem iguais. O English (Europe) segue o `en-US.ts` sozinho.
- Escreva valores com unidade no sistema métrico (`60 °C`, `200 km`): o programa converte para mph, °F etc. quando a pessoa escolhe essas unidades.
- Palavras entre chaves, como `{rate}` ou `{name}`, são preenchidas pelo programa. Deixe-as no texto.
- Se algo der errado, a aba **Controle do Código-Fonte** (ícone de ramo, `Ctrl+Shift+G`) mostra o que mudou. Clique com o botão direito no arquivo e escolha **Descartar Alterações** para voltar ao que era.

---

## 7. Testar antes de enviar

Para testar no Windows de 64 bits, confira o campo host de `rustc -vV`. No PowerShell, use `$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-msvc'` com essa ferramenta instalada. Confira a revisão com `git rev-parse HEAD`. Rode `npm run qa:windows` para compilar e testar. Use `-- --reuse` apenas se o executável corresponder ao código e aos recursos atuais. O relatório mostra a revisão local, a ferramenta, a origem e o SHA-256 do executável. Ao usar OBD2_TEST_BINARY, confira a origem separadamente.

No terminal do VS Code:

| Comando | O que verifica | Tempo |
| --- | --- | --- |
| `npm run verificar` | Roda só os testes abaixo que a sua mudança pede, os mesmos que o GitHub vai rodar, e diz quais regras declarar no PR. | segundos a alguns minutos |
| `npm run typecheck` | Erros de digitação no código da interface. | segundos |
| `npm test` | As contas da interface: testes de desempenho, testes guiados, consumo, Trip A/B, ajuste pelo abastecimento, relatório, unidades e mais. | segundos |
| `cargo test -p obd-core --all-features` | O "motor": fórmulas, códigos de falha, interpretação automática, relatório, simulador, adaptadores clones. | 1 a 3 min na primeira vez |
| `cargo test -p obd-ai` | O acesso da IA: criptografia, filtro de privacidade, registro de acessos, sessões de depuração. | segundos a 1 min |
| `node tools/check-rules.mjs` | As regras mecânicas do projeto (T22): cópia em inglês dos documentos, termos de Portugal, sem `.msi`, nada carregado da internet. | segundos |
| `npm run qa:windows` | Abre uma cópia portátil da janela e testa o aviso, as leituras, os códigos e a recuperação da conexão no modo Demonstração. | Compilação inicial e alguns segundos de ensaio |
| `npm run qa:simulacao` | Conecta uma cópia portátil da janela a um simulador ELM327 TCP via Wi-Fi para testar perfis, alertas, limpeza de códigos, gravação com queda e Markdown. | Compilação inicial e cerca de 30 s |
| `npm run tauri build` | Gera o instalador em `target\release\bundle\nsis\`. | 5 a 10 min |

Se tudo terminar sem a palavra `error` (em vermelho), está ok.

O GitHub mostra as verificações em **Actions**. PRs só de documentação passam pelo verificador, TypeScript e Vitest. PRs que alteram o empacotamento validam os pacotes Windows. Na `main`, eles ficam disponíveis em **Artifacts**. Editar a descrição do PR roda novamente o **Checklist do PR**, sem repetir os testes de código. Se trocar o destino de um PR para a `main`, sincronize a branch ou reabra o PR para testar a nova base.

### Testar a janela no Windows

Use `npm run qa:windows` numa sessão interativa do Windows, com Node, Rust, as dependências do projeto e o WebView2. O comando compila o executável de depuração com a interface incluída e abre uma cópia em `target/qa-windows/`, com dados e perfil WebView2 próprios. O teste usa o simulador Rust através da mesma janela e dos mesmos botões do programa. `--reuse` reaproveita um executável da mesma revisão. `--screenshot` guarda uma captura do painel e a pasta do ensaio. Em caso de falha, confira o caminho impresso no terminal.

Para revisão por um agente ou por você, use `npm run qa:windows -- --manual`. O terminal mostra o PID da janela e a pasta de dados de teste e espera até a janela fechar.

Rode `npm run qa:telas` para abrir as telas principais com o carro virtual nos três idiomas, em todos os temas e nas áreas de 960 × 620 e 1280 × 800. A varredura procura texto de tradução cru, valores inválidos, botões sem nome acessível e conteúdo que ultrapassa a largura disponível. Se você já compilou a mesma revisão com `npm run qa:windows`, use `npm run qa:telas -- --reuse`. No CI, o passo segue informativo (o runner hospedado não tem sessão interativa para o WebView2); rode-o localmente para validar layout, texto e acessibilidade.

O roteiro automatizado também verifica o Terminal, a reprodução de uma gravação sintética de 15 minutos e a checagem pré-compra. O roteiro também confere que a demonstração bloqueia a gravação da volta e a geração de relatório. Junte `--reuse` se já compilou a mesma revisão.

Para guardar uma cópia dos dados do scanner, feche o app e copie a pasta inteira. No app instalado, use `%LOCALAPPDATA%\io.github.samuvieceli.obd2scanner`. No portátil, use `OBD2-Scanner-dados` ao lado do executável. Guarde os arquivos exportados em outras pastas junto da cópia, se precisar deles. O backup Git protege commits, branches e tags do código. Os dados do app precisam de uma cópia própria.

1. Aceite o aviso da cópia de teste e confirme a pasta portátil em **Configurações → Sobre**. Use só **Demonstração** na tela **Conexão**, com acesso da IA e modo depuração desligados.
2. Conecte, confira RPM e taxa de amostras no **Painel ao vivo** e leia os códigos sintéticos em **Códigos de falha**. Se a área alterada justificar, pause e retome as leituras, navegue por teclado e redimensione a janela.
3. Em **Conexão → Simular falhas de adaptador clone**, acione **Cair Bluetooth** para simular a queda do transporte virtual. Confira a confirmação de reconexão e as novas leituras. Depois desconecte e feche a janela de teste.
4. Registre no PR o commit, idioma, tamanho e escala da janela quando relevantes, passos, resultado esperado e observado. Anexe evidências só da cópia de teste. Para diálogos nativos e avaliação do layout, use a revisão manual.

---

## 8. Salvar e compartilhar (commit e sync)

1. Abra **Controle do Código-Fonte** (`Ctrl+Shift+G`). Os arquivos alterados aparecem na lista.
2. Escreva uma mensagem curta no campo de cima, dizendo o que mudou. Ex.: `Ajusta textos do painel`.
3. Clique em **Commit** (se perguntar se quer incluir todas as mudanças, responda **Sim**).
4. Clique em **Sync Changes**. Pronto, a mudança está no GitHub.

**Em qual branch fazer commit?**

- Mudanças pequenas suas (textos, cores): direto na `main` está ok.
- Enquanto o PR do agente estiver aberto, evite mexer nos mesmos arquivos que ele. Se quiser ajustar algo do PR, peça no chat ou faça o commit na branch do PR (a que começa com `claude/`, `codex/`, `gemini/` ou `copilot/`) e avise na conversa.

---

## 9. Trabalhando junto com agentes de IA

1. Você pede a mudança no chat do projeto.
2. O agente (Claude, Codex, Gemini ou Copilot) faz as alterações em uma pasta de trabalho e uma branch próprias, roda os testes e abre ou atualiza um **pull request**.
3. Quando a mudança faz parte de um pedido aprovado, o agente pode integrar com **CI aprovado** e **Checklist do PR**, inclusive pelo merge automático (T2, T18). PRs que mexem nas regras, nas instruções das IAs ou CI esperam você: confira e clique em **Squash and merge**. Se o pedido amplia o escopo, ele apresenta a proposta para você aprovar. Confira as mudanças na aba **Files changed**.
4. Depois do merge e do CI da `main`, os pacotes de teste ficam em **Actions → Artifacts → obd2-scanner-windows-pacotes**. Uma vez por dia, a pré-versão **Versão de teste** da página Releases é refeita com eles; é ela que você instala para os roteiros de `docs/TESTAR-NO-WINDOWS.md`.
5. No VS Code, volte para a branch `main` e clique em **Sync** para ficar atualizado.

**Regra de ouro:** sempre clique em **Sync** antes de começar a mexer e depois de fazer commit. Assim, você e os agentes estão sempre na mesma versão.

---

## 10. Lançar uma versão (página de download)

A página **Releases** do GitHub é onde qualquer pessoa baixa o instalador. Uma versão nova é feita assim:

1. A versão nova fica escrita em três arquivos (`package.json`, `src-tauri/tauri.conf.json` e `Cargo.toml`, no campo `version`) e as novidades ficam em `docs/release-notes/vX.Y.Z.md` (português e inglês no mesmo arquivo). Uma versão de teste leva um hífen, como `0.9.0-beta`: ela sai como **pré-lançamento** (pre-release). Pode pedir ao agente no chat: "prepare a versão 1.1".
2. Faça o merge do PR na `main` e aguarde **CI aprovado** no commit dessa branch.
3. Crie a **tag** da versão (por exemplo, `v1.0.0`) no commit aprovado. Outra opção é abrir **Actions → Release → Run workflow**, com a `main` selecionada. Nesse caminho, a tag é criada quando você publica o rascunho.
4. O fluxo **Release** confere o commit e reaproveita os pacotes .exe e .zip da execução aprovada do CI. Se os pacotes não estiverem disponíveis, confira o CI na aba **Actions**. O fluxo confere no GitHub os três arquivos e seus hashes antes de trocar o rascunho. Se já houver um rascunho para a versão, ele é mantido como cópia de recuperação com os arquivos e as notas anteriores.
5. Abra **Releases** no repositório, clique no rascunho, confira o texto e os arquivos e clique em **Publish release**. Pronto: a versão aparece no link "Baixar a versão mais recente" do README.

Se algo estiver errado no rascunho, é só apagar (botão **Delete**) e pedir a correção. Nada foi publicado.

---

## PRs que esperam você

Para aprovar um PR protegido por T18, confira o commit do PR. Escreva `Aprovo SHA_COMPLETO` em um comentário novo, substituindo `SHA_COMPLETO` pelos 40 caracteres que você revisou, e aplique `aprovado-pelo-dono`. Se precisar alterar o texto ou se a branch receber outro commit, publique um comentário novo com o SHA revisado. Em PRs do núcleo ou com mais de 500 linhas alteradas, o registro da segunda revisão também deve identificar o commit lido e as restrições que permaneceram. A verificação **Aprovação do dono** confere a versão exata e a conta do dono.

Alguns PRs esperam a sua aprovação antes de entrar: os que mexem nas regras, nas instruções das IAs, no CI (`.github/`), no verificador, na lista de comandos proibidos ao carro, nas permissões do app, nas bibliotecas de terceiros ou no instalador, e os que marcam uma pendência como "aprovada". O **Checklist do PR** fica vermelho até você agir.

1. Leia o resumo que a IA mandou no chat (o que muda e por quê).
2. No PR, clique em **Labels** e escolha `aprovado-pelo-dono`. O Checklist roda de novo.
3. Com os dois checks verdes, clique em **Squash and merge**.

Se a IA mudar o PR depois do rótulo, confira de novo antes do merge. PRs do núcleo ou com mais de 500 linhas trazem a linha "Revisão de outra IA", com quem revisou e o resultado.

## 11. Problemas comuns

| Problema | Solução |
| --- | --- |
| `npm` ou `cargo` "não é reconhecido" | Reinicie o computador depois de instalar Node.js e Rust. Feche e reabra o VS Code. |
| `cargo fmt` diz que o `rustfmt` não está instalado | Rode `rustup component add rustfmt` e repita o `npm run verificar`. |
| Erro com `link.exe` ou `MSVC` ao compilar | Faltam as Ferramentas de Build do Visual Studio com "Desenvolvimento para desktop com C++" (passo 3.4). |
| O **Sync** fala em **conflito** | Você e o agente de IA mudaram a mesma linha. Não force nada: peça ajuda no chat, informando o arquivo. |
| Fiz uma bagunça e quero voltar | Antes do commit: **Descartar Alterações** (seção 6). Depois do commit: peça ajuda no chat; nada se perde, porque o histórico guarda tudo. |
| O programa abre em branco | Feche, rode `npm install` de novo e depois `npm run tauri dev`. |
| O Windows avisa "editor desconhecido" ao instalar | Normal: o instalador ainda não é assinado. Clique em **Mais informações → Executar assim mesmo**. |

---

Mais detalhes: [COMO-USAR.md](COMO-USAR.md) (usar o programa), [DIAGRAMAS.md](DIAGRAMAS.md) (mapa visual dos componentes), [ARQUITETURA.md](ARQUITETURA.md) (como o código é organizado) e [CREDITOS.md](CREDITOS.md).
