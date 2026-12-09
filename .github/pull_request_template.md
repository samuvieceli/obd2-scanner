<!-- PR em rascunho: comece com a ficha "## Estado para retomar" (T5). Corpo pronto: node tools/check-rules.mjs --corpo --rascunho -->

## O que muda e por quê

<!-- Explique em linguagem simples, para quem não programa. -->

## Verificações

<!-- Registre os testes, os resultados e as pendências, se houver. -->

Regras lidas: <!-- as regras da área mexida, pela tabela de AGENTS.md (ex.: P1, P2, P8). Confira com: node tools/check-rules.mjs --regras -->

Revisão de outra IA: <!-- só em PR do núcleo (crates/obd-core/src/) ou com mais de 500 linhas: quem revisou — resultado (T18). Apague a linha nos outros PRs. -->

## Checklist (T22) — marque o que se aplica

<!-- O CI já confere sozinho: cópias em docs/en (T19), termos de Portugal (P13), instalador sem .msi (T20) e recursos externos (P9). -->

- [ ] Li `AGENTS.md`, "Os essenciais" e as regras da área mexida antes de trabalhar.
- [ ] Só leitura no carro e no adaptador (P1, P2): nada novo grava em centrais ou na memória do ELM327.
- [ ] Modo demonstração não deixa rastro (P18) e a privacidade da IA foi respeitada (P19).
- [ ] `DIAGRAMAS.md` e manuais atualizados se um componente ou uma tela mudou (T11, T12).
- [ ] Fonte e licença citadas em `docs/CREDITOS.md` se entrou dado ou código de terceiros (P16).
- [ ] Testes novos ou ajustados, incluindo casos em que a regra **não** deve disparar (T8).
- [ ] Função nova só entra com aprovação do dono do projeto (T1).
