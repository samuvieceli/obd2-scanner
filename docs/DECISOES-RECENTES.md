# Decisões recentes

Resumo curto das decisões do dono do projeto que ainda não viraram regra numerada ou que mudam o que fazer **agora**. Quando uma decisão deixar de valer ou virar regra em [REGRAS-DO-PROJETO.md](REGRAS-DO-PROJETO.md), remova-a daqui. Mantenha este arquivo com poucas linhas.

- **Versão beta:** o rascunho `0.9.0-beta` existe no GitHub, mas **não deve ser publicado** até o dono pedir. Antes de publicar, refazer o rascunho a partir da `main` atual (workflow `release.yml`, "Run workflow").
- **Versão 1.0.0:** só depois do teste no carro do dono (T15).
- **Instalador:** só `.exe` e `.zip` portátil (T20).
- **Modo depuração (aprovado, em andamento):** registro das conversas com o adaptador e dos erros, com exportação em zip, para uma IA diagnosticar problemas sem adivinhar.
- **Trabalho em paralelo:** tarefas independentes rodam ao mesmo tempo, cada uma em sua *branch* (T18).
- **Trabalho interrompido** por limite de uso é retomado sozinho; salve o andamento (commit/push) quando os créditos estiverem acabando (T5).
