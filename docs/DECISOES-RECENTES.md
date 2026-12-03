# Decisões recentes

Resumo curto das decisões do dono do projeto que ainda não viraram regra numerada ou que mudam o que fazer **agora**. Quando uma decisão deixar de valer ou virar regra em [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remova-a daqui. Mantenha este arquivo com poucas linhas.

- **Versão beta:** a publicação do rascunho `0.9.0-beta` aguarda o pedido do dono. Antes de publicar, aguarde o CI da `main` atual e refaça o rascunho pelo fluxo **Release**, com **Run workflow** na `main`.
- **Versão 1.0.0:** só depois do teste no carro do dono (T15).
- **Instalador:** só `.exe` e `.zip` portátil (T20).
- **Modelo e esforço das IAs:** começar no mais barato e subir só se travar; Opus 5.5 alto ou Fable só com aprovação do dono; nunca `max` (T24, detalhes em `AGENTS.md`).
- **Continuidade entre IAs:** salvar sempre, PR em rascunho com ficha de passagem; outra IA assume depois de 6 horas sem envio (T5, detalhes em `AGENTS.md`).
- **PR de regras ou de CI:** só entra com o rótulo `aprovado-pelo-dono`, posto pelo dono (T18).
