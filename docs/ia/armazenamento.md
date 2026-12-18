# Disco do PC do dono: o que guardar e o que apagar (T25)

Vale para todas as IAs (Claude Code, Codex, Gemini CLI, Antigravity, Copilot) quando trabalham no OBD2 **no PC do dono** (Windows, disco SSD). Na nuvem, siga só a ideia geral: não deixe sobras. Vale só para o OBD2: não mexa em pastas de outros projetos. Mantenha este arquivo curto.

## 1. Um clone e poucas cópias de trabalho

- Clone principal: `C:\Users\samue\Documents\OBD2\OBD2\scanner`. Também existe `C:\Users\samue\Documents\AUDITORIA OBD2\obd2-scanner` (antigo). Não crie outros clones nem copie a pasta do projeto.
- Para trabalhar em paralelo, use `git worktree` a partir do clone principal (ou a cópia que a sua ferramenta cria sozinha, como `.codex\worktrees`).
- No máximo **3 cópias de trabalho abertas**, somando todas as IAs. Se já houver 3, remova uma já enviada antes de criar outra.
- Remova a sua cópia (`git worktree remove`) assim que o ramo estiver no GitHub ou for descartado. Antes, confira com `git status` e `git log --branches --not --remotes` que nada ficou sem commit ou sem envio.

## 2. Sobras de compilação

- `target`, `node_modules`, `dist` e `src-tauri/gen` são recriados na próxima compilação e podem ser apagados sem pedir.
- Ao terminar, apague essas pastas de toda cópia de trabalho ou pasta temporária que você criou (ou remova a cópia inteira).
- No clone principal, se `target` passar de **20 GB**, rode `cargo clean`.
- Não mude o local do `target` (`CARGO_TARGET_DIR`): os guias indicam o instalador em `target\release\bundle`.

## 3. Arquivos temporários

- Rascunhos, logs, capturas de QA, simulações e pastas de auditoria vão para `%TEMP%` ou para a pasta de rascunho da própria IA. Nunca para `Documents\OBD2`, `Downloads`, a Área de Trabalho ou a pasta do projeto.
- O Windows não limpa o `%TEMP%` com garantia: apague no fim da tarefa o que você criou lá.
- Não baixe instaladores nem ferramentas (Node, Rust etc.) para dentro do projeto. Instalador usado é apagado depois.

## 4. Entregas entre IAs

- Um único `.zip` por entrega, em `C:\Users\samue\Documents\OBD2`. Depois de conferir que o `.zip` abre e está completo, apague a pasta de origem.
- Sem `target`, `node_modules`, `dist` nem executáveis de teste. Se a entrega precisar do histórico, use `git bundle` em vez de copiar `.git`.
- Guarde só as **2 entregas mais recentes**. Uma mais antiga pode ser apagada (mesmo de outra IA) se o código dela já está no GitHub; se não está, mova o `.zip` para `C:\Users\samue\Documents\ARQUIVO-PROJETOS` e anote no `INDICE.md` de lá.

## 5. O que nunca apagar e quando perguntar

- Nunca apague: os dados do app (`%LOCALAPPDATA%\io.github.samuvieceli.obd2scanner`, com gravações e perfis do carro), o app instalado, os históricos de conversa das IAs, arquivos pessoais e pastas de outros projetos.
- Trabalho que não está no GitHub só sai depois de guardado (`git bundle` ou `.zip`) em `ARQUIVO-PROJETOS`, com uma linha no `INDICE.md`.
- Para apagar qualquer outra coisa que não seja sobra de compilação nem algo que você criou nesta tarefa, mostre a lista ao dono, em linguagem simples, e espere o OK.

## 6. No fim de cada tarefa

Diga em uma linha o que a tarefa deixou no disco. Exemplo: "cópia de trabalho removida, target apagado, nada a mais no disco".
