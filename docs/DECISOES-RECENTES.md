# Decisões recentes

Resumo curto das decisões do dono do projeto que ainda não viraram regra numerada ou que mudam o que fazer **agora**. Quando uma decisão deixar de valer ou virar regra em [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remova-a daqui. Mantenha este arquivo com poucas linhas.

- **Versão beta:** a publicação do rascunho `0.9.0-beta` aguarda o pedido do dono. O rascunho no GitHub ainda é da `main` de 01/12 (`eb67a76`). Antes de publicar, aguarde o CI da `main` atual e refaça o rascunho pelo fluxo **Release**, com **Run workflow** na `main`.
- **Antes do próximo teste no carro:** o programa instalado no computador do dono é anterior à `main` (gravação no formato antigo, sem as correções de 03/12). O dono deve instalar a "Versão de teste" mais nova da página Releases (ver `docs/TESTAR-NO-WINDOWS.md`).
- **Ações que só o dono faz no GitHub:** dispensar o [alerta Dependabot nº 1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, só da versão Linux) como "Vulnerable code is not actually used"; pôr o rótulo `aprovado-pelo-dono` nos PRs que esperam por ele (lista na T18).
