# Modelo e esforço: Codex (T24)

Escada de modelos de cada IA, fora do `AGENTS.md` para que cada IA leia só a sua. A regra geral está em T24 (`docs/REGRAS-DO-PROJETO.md`). Mantenha este arquivo curto.

Use a versão mais nova disponível de cada modelo, em velocidade padrão. Comece no degrau mais barato que serve para a tarefa.

- GPT-6 Luna baixo para tarefas triviais, como corrigir links ou consultar o estado de um PR.
- GPT-6.2 Sol baixo para textos, traduções, documentação e pequenas correções de causa conhecida.
- GPT-6.2 Sol médio para propostas, revisões, funções novas aprovadas, Markdown e privacidade (`crates/obd-ai`) e bases de dados. Todo trabalho em `crates/obd-core/` começa pelo menos neste degrau. Este é o teto sem aprovação do dono.
- GPT-6.2 Sol alto só com aprovação do dono.
- GPT-6.2 Astra médio, o mais caro desta escada, só em situação extrema, como um problema crítico do núcleo ou de segurança que persistiu no Sol alto. Peça nova aprovação.

Suba um degrau por vez se falhar duas vezes no mesmo ponto, se a mudança passar de cerca de 8 arquivos ou 300 linhas de código, se tocar duas áreas ou se a causa continuar desconhecida após a checagem inicial. Reavalie antes de subir de novo. Ao pedir aprovação, diga o que travou, qual é o próximo degrau e quanto ele pode aumentar o consumo. Nunca use `xhigh`, `max` ou `ultra`.

Se a troca depender do seletor do Codex, informe ao dono qual modelo e nível selecionar.
