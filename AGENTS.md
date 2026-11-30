# Instruções para Agentes de IA (`AGENTS.md`)

Este repositório segue integralmente as regras descritas em [docs/REGRAS-DO-PROJETO.md](docs/REGRAS-DO-PROJETO.md) (**P1–P19** e **T1–T22**). Comece pela seção **"Os essenciais"** (10 regras) e leia o resto sob demanda. Leia esse arquivo e [docs/ARQUITETURA.md](docs/ARQUITETURA.md) antes de propor ou alterar qualquer código. Veja também [docs/DECISOES-RECENTES.md](docs/DECISOES-RECENTES.md) (decisões do dono que valem agora). **Este arquivo é a fonte única para agentes de IA**; `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` e `.cursor/rules/` apenas apontam para cá (T21), sem copiar regras.

## Fluxo obrigatório de trabalho (combinado com o dono do projeto)

1. **Confirme o escopo (T1–T3, T17).** Uma auditoria solicitada começa em modo de leitura e pode ser dividida entre agentes de revisão. Confira sugestões de outras IAs no código real. Uma correção confirmada pode seguir quando estiver dentro do escopo autorizado. Para função nova ou ampliação de escopo, apresente dois blocos e espere a aprovação para implementar.
   - **Resumo em linguagem simples** com o que muda, por quê, riscos, opções e recomendação.
   - **Proposta técnica autocontida** para segunda revisão, com contexto, arquivos, plano, riscos e testes.
2. **Isole a implementação (T5, T18).** Confira a pasta, a branch, o commit-base e as alterações locais. Use uma pasta de trabalho e uma branch separadas para cada tarefa com edição. Cada uma tem um responsável pela escrita. Combine dependências e áreas de edição antes de dividir trabalho entre agentes. Ao interromper, registre o commit-base, o estado, as verificações executadas e o próximo passo. Retome conferindo o que mudou no repositório e faça commit ou push conforme o escopo autorizado.
3. **Verifique e integre o trabalho aprovado (T2, T8, T9, T18).**
   - Implemente as mudanças, atualize testes (T8), diagramas (`docs/DIAGRAMAS.md`, T11) e manuais (`docs/COMO-USAR.md`, `docs/CARROS-BRASILEIROS.md`, T12) quando aplicável.
   - **Documentação nos três idiomas (T19):** todo documento em `docs/` (e o `README.md`) tem uma cópia em inglês americano em `docs/en/`, com o mesmo nome de arquivo. Mudou um, atualize o outro no mesmo commit. O inglês da Europa (en-GB) não tem arquivos: é o texto americano com a grafia britânica, aplicada pela tela Documentação. As notas da versão (`docs/release-notes/`) trazem o português e o inglês no mesmo arquivo. O teste `src/docs.test.ts` confere que as duas versões têm a mesma estrutura.
   - Registre no PR o escopo, os testes executados, os resultados e as pendências. Para mudanças de segurança do veículo, privacidade ou distribuição, cubra o caminho normal e as recusas e falhas relevantes. Use simuladores e dados sintéticos para os testes dos agentes. Sinalize a validação em carro real que dependa do dono.
   - Abra o PR, aguarde **CI aprovado** para a versão atual do PR e faça o merge do trabalho autorizado na `main`. Investigue e corrija falhas dentro do escopo. Se uma verificação continuar falhando, registre o bloqueio antes de integrar. A publicação de versões é uma ação do dono (T15, T16).

## Regras críticas (resumo; o texto completo e o "por quê" estão em docs/REGRAS-DO-PROJETO.md)

- **P1 — Só leitura:** nunca gravar ou alterar configurações nas centrais do veículo (sem codificação, reset de módulo ou teste de atuadores). Única ação permitida: apagar códigos de falha, somente com motor e carro parados.
- **P2 — Adaptador ELM327 imutável:** comandos que gravam na memória do adaptador (`ATPP`, `ATCV`, `ATSD`, `ATBRD` e semelhantes) são recusados; configurações temporárias devem ser restauradas ao terminar. Exceção: `ATSP` (escolher o protocolo) é permitido.
- **P4 / P5 — Diagnósticos honestos:** interpretações são indícios, nunca sentenças; dados não conferidos ou códigos sem fonte confiável devem ser marcados como experimentais/sem descrição inventada.
- **P9 — 100% offline:** o aplicativo não deve carregar recursos da internet (sem CDNs, fontes ou scripts externos).
- **P12 / P13 — Idiomas e português do Brasil:** textos novos em `pt-BR` e `en-US` (com `en-GB` derivado de `en-US`), unidades métricas nos textos-fonte, e português do Brasil natural (sem termos de Portugal como "ecrã", "ficheiro" ou "utilizador").
- **P16 / P17 — Licença GPL-3.0-or-later:** citar fonte e licença em `docs/CREDITOS.md` para qualquer código ou dado aproveitado.
- **P18 — Modo demonstração não deixa rastro:** o carro virtual não grava caixa-preta, viagens, calibração, perfil nem acesso da IA.
- **P19 — Privacidade da IA:** acesso opcional, desligado por padrão, com aviso de que o que a IA lê vai para os servidores da empresa dela. O padrão "Privado" esconde VIN, perfil e localização. A IA só lê e recebe dados após o registro da consulta.
- **T20 — Instalador:** só `.exe` e `.zip` portátil (sem `.msi`).
- **T22 — O CI confere regras mecânicas** (`node tools/check-rules.mjs`, rode antes de abrir o PR). Inclua todos os itens do modelo `.github/pull_request_template.md`, marque a leitura e os demais itens que se aplicam. A tabela "Quem confere cada regra" em `docs/REGRAS-DO-PROJETO.md` indica quais verificações também dependem de revisão.

## Comandos prontos e mapa do código (para começar mais rápido)

- Núcleo Rust (roda em qualquer sistema): `cargo test -p obd-core --all-features`
- Interface: `npm ci`, depois `npm run typecheck` e `npm test` (um arquivo só: `npx vitest run src/docs.test.ts`)
- Rodar a interface no navegador: `npm run dev`; programa completo: `npm run tauri dev`
- Pastas: `crates/obd-core` (núcleo sem interface), `crates/obd-ai` (acesso da IA), `src-tauri` (app Tauri em Rust), `src` (interface em TypeScript), `src/locales` (textos), `docs` e `docs/en` (documentação nos dois idiomas), `tools` (scripts de importação de dados e o verificador `check-rules.mjs`)
- Mapa de componentes: [docs/ARQUITETURA.md](docs/ARQUITETURA.md) e [docs/DIAGRAMAS.md](docs/DIAGRAMAS.md)
- Mudou só documentação? Rode `npx vitest run src/docs.test.ts` antes de abrir o PR.

## Verificações do projeto (CI em `.github/workflows/ci.yml`)

- Núcleo Rust: `cargo test -p obd-core --all-features` e `cargo test -p obd-ai`
- Interface TypeScript: `npm run typecheck` e `npm test`
- Regras do projeto: `node tools/check-rules.mjs`
- Windows: `cargo test -p obd-core --all-features`, `cargo test -p obd-ai` e `cargo test -p obd2-scanner --lib`. O CI também gera e confere o instalador `.exe` e a versão portátil na `main` e nos PRs que mexem no empacotamento. PR só de documentação pula o Windows.
