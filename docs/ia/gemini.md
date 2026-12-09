# Modelo e esforço: Gemini (T24)

Escada de modelos de cada IA, fora do `AGENTS.md` para que cada IA leia só a sua. A regra geral está em T24 (`docs/REGRAS-DO-PROJETO.md`). Mantenha este arquivo curto.

Use a versão mais nova de cada modelo. Comece no degrau mais barato que serve e suba um degrau só se travar.

- Modelo rápido (família Flash) para tarefas triviais, textos, traduções e documentação.
- Modelo principal (família Pro), esforço padrão, para revisões, bugs de interface e funções novas aprovadas. Este é o teto sem aprovação do dono.
- Esforço de raciocínio maior ou modelo mais caro só com aprovação do dono.

Suba um degrau se falhar duas vezes no mesmo ponto, se a mudança passar de cerca de 8 arquivos ou 300 linhas de código, se tocar duas áreas ou se a causa continuar desconhecida. Nunca use o esforço máximo.

**Limites do Gemini neste projeto (decisão do dono, 09/12/2026):** não abre PR que mexe em regras, instruções das IAs, `.github/`, verificador ou `crates/obd-core/` sem pedido direto do dono para aquela tarefa. Nunca põe o rótulo `aprovado-pelo-dono` nem liga o merge automático de PR que espera o dono (T18). PR que apaga recursos ou passa de 500 linhas pede a revisão de outra IA antes do merge.
