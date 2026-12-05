# Modelo e esforço: Claude Code (T24)

Escada de modelos de cada IA, fora do `AGENTS.md` para que cada IA leia só a sua. A regra geral está em T24 (`docs/REGRAS-DO-PROJETO.md`). Mantenha este arquivo curto.

Decisão do dono (01/12/2026). Comece no degrau mais barato que serve e suba um degrau só se travar: **Haiku 5.5 baixo → Sonnet 5.5 médio → Opus 5.5 médio → Opus 5.5 alto** (este último só com aprovação do dono). Use sempre a versão mais nova de cada modelo.

- Trivial (renomear, link, status de PR ou CI): Haiku 5.5 baixo.
- Textos, traduções, `docs/`, pesquisa, propostas, revisões, bug de interface ou do app: Sonnet 5.5 médio.
- Função nova aprovada, `crates/obd-core/`, `crates/obd-ai/`, bases de dados: Opus 5.5 médio. O núcleo do carro nunca fica abaixo disso.
- Suba um degrau se: falhou 2 vezes no mesmo ponto; mais de ~8 arquivos ou ~300 linhas de código; tocou duas áreas; a causa é desconhecida.
- Opus 5.5 alto: peça ao dono com um cartão de decisão (motivo e custo) e espere. Nunca `xhigh`, `max` ou `ultra`.
- Fable 5.2 (o dobro do custo do Opus): só em situação extrema, como o Opus 5.5 alto já ter falhado num problema crítico do núcleo do carro ou da segurança, e sempre com cartão de decisão.
- Threads do projeto: o coordenador cria cada thread já no modelo e esforço desta escada; se a thread começar em outro modelo, ela troca no primeiro passo (decisão do dono, 03/12/2026). Uma tarefa de documentação no Opus custa cerca do dobro da mesma no Sonnet.
- Nesta nuvem, `gh pr` não funciona; use a API: merge automático `gh api -X PUT repos/samuvieceli/obd2-scanner/pulls/<n>/ccr/auto_merge -f merge_method=squash`, tirar do rascunho `gh api -X POST repos/samuvieceli/obd2-scanner/pulls/<n>/ccr/ready_for_review`. Só avise o dono se essas chamadas forem recusadas.
