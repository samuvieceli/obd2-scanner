# Pendências do projeto

Cada linha traz uma decisão para o dono do projeto. Atualize o status para `aberta`, `aprovada`, `recusada` ou `feita`.

## Estado para quem assume

Resumo para um agente novo (Claude, Codex ou outro) saber o que está em andamento antes de pegar uma linha da tabela.

- **Em andamento:** o que alguma IA está fazendo agora são os PRs em rascunho abertos (cada um com a ficha de passagem, T5). Liste com o comando de `AGENTS.md`, seção "Trabalho em paralelo, créditos e retomada". Este arquivo não guarda essa lista, para não ficar desatualizado.
- **Versão 0.9.0-beta:** o rascunho no GitHub ainda é da `main` de 01/12 (`eb67a76`) e **não deve ser publicado** sem pedido do dono. Para refazê-lo, só depois do CI da `main` verde (ver `docs/DECISOES-RECENTES.md`).
- **Antes do próximo teste no carro:** o programa instalado no computador do dono é anterior à `main` (gravação no formato antigo, sem as correções de 03/12). O dono deve instalar a versão mais nova do CI (artefato `obd2-scanner-windows-pacotes`).
- **Ações que só o dono faz no GitHub:** dispensar o [alerta Dependabot nº 1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, só da versão Linux) como "Vulnerable code is not actually used"; pôr o rótulo `aprovado-pelo-dono` em PRs de regras, `.github/` ou verificador.
- **Linhas desta tabela:** acrescente linhas novas só no fim. Só implemente uma linha com status `aprovada`. As `aberta` esperam a decisão do dono; o que depende de carro ou Windows está em `docs/TESTAR-NO-WINDOWS.md`. Relatórios completos das auditorias ficam fora do repositório, na pasta do projeto do dono (`obd2/analises/`).

| Data | Tema | Decisão pedida | Recomendação | Status |
| --- | --- | --- | --- | --- |
| 02/12/2026 | Conexão | Acrescentar aviso "Ligue a ignição" após cerca de 10 s? | Sim, se o tempo for confirmado no Windows e no carro. | aberta |
| 02/12/2026 | Conexão | Explicar por que um adaptador USB sem número de série não reconecta sozinho? | Mostrar o motivo e indicar como reconectar pela tela de Conexão. | aberta |
| 02/12/2026 | Conexão | Pedir confirmação quando o adaptador reconecta e o carro não informa o chassi? | Perguntar antes de associar a conexão a um perfil. | aberta |
| 02/12/2026 | Conexão | Aceitar clones que não respondem "OK" a alguns comandos? | Aceitar quando outra resposta confirmar que o comando funcionou. | aberta |
| 02/12/2026 | Conexão | Permitir seleção pelo teclado, evitar pré-selecionar Bluetooth de entrada e validar Wi-Fi vazio? | Aplicar as três mudanças e conferir o foco no Windows. | aberta |
| 02/12/2026 | Conexão | Encerrar a conexão Bluetooth LE quando a abertura expirar? | Testar com adaptador real antes de decidir. | aberta |
| 02/12/2026 | Viagem e pré-compra | Mostrar amarelo na pré-compra entre 12,8 e 13,2 V em carros com carga inteligente? | Sim, com uma explicação sobre carga inteligente. | aberta |
| 02/12/2026 | Viagem e pré-compra | A etapa de partida do teste da bateria deve aguardar o botão "Pular"? | Sim, deixar a pessoa escolher quando pular. | aberta |
| 02/12/2026 | Viagem e pré-compra | O tempo com motor desligado deve contar na viagem A/B? | Contar no tempo total e diferenciar de tempo com motor ligado. | aberta |
| 02/12/2026 | Dados | Confirmar a fórmula do PID 0x54 na norma J1979? | Conferir na norma antes de mudar a fórmula. | aberta |
| 02/12/2026 | Dados | Quando mostrar "velocidade ausente" em híbrido ou em regeneração do DPF? | Conferir exemplos reais antes de decidir quando alertar. | aberta |
| 02/12/2026 | Dados | Filtrar valores inválidos como RPM 16383 e 0 V? | Ignorar leituras comprovadamente inválidas e sinalizar quando faltarem dados. | aberta |
| 02/12/2026 | Dados | Alertar sobre superaquecimento com o motor desligado e sem RPM? | Decidir depois de testar com dados de temperatura válidos. | aberta |
| 02/12/2026 | Dados | Incluir `fuel_low` e `mixture_unverified` na tabela do manual? | Sim, com explicação em linguagem simples. | aberta |
| 02/12/2026 | Salvamento | Incluir desempenho, pré-compra e histórico de trajetos na cópia de segurança? | Incluir os três e testar a restauração. | aberta |
| 02/12/2026 | Interface | Confirmar que o aviso da primeira abertura começa no topo com foco no título? | Conferir no Windows a correção do PR #159. | aberta |
| 02/12/2026 | CI | Tornar os novos testes de Windows obrigatórios depois de uma semana verde? | Revisar os resultados após uma semana de execuções aprovadas. | aberta |
| 03/12/2026 | Conexão | Fazer o simulador imitar duas centrais respondendo e o atraso que o dígito de resposta causa, para testar a volta ao modo padrão sem carro? | Sim: muda só testes e demonstração. | aberta |
| 03/12/2026 | Diagnóstico | Manter na tela o último resultado da mistura durante acelerada forte e freio-motor, como o manual e o código prometem, ou corrigir o manual? | Manter na tela (por até 1 minuto, como a marcha lenta e o catalisador); hoje o aviso some e volta a cada ultrapassagem. | aberta |
| 03/12/2026 | Alertas | Subir o alerta padrão de bateria alta de 15,2 V para 15,5 V? | Sim: carros com recuperação de energia na frenagem passam de 15 V por alguns segundos de propósito, e o diagnóstico automático já tolera isso. | aberta |
| 03/12/2026 | Checagem antes da estrada | Usar no alternador os mesmos limites do teste guiado da bateria? | Sim: hoje 15,1 V é "problema" numa tela e "atenção" na outra. | aberta |
| 03/12/2026 | Diagnóstico | Ajustar regras para start-stop (carência do alternador), partida no frio (abaixo de 10 °C), troca de combustível no flex, regeneração do DPF e corte de combustível no teste de sondas? | Conferir com gravações reais antes de mudar limites. | aberta |
| 03/12/2026 | Dados | Confirmar na norma J1979 a escala do PID 0x73 (pressão do escapamento, hoje 0,01 kPa por bit)? | Conferir na norma antes de mudar. | aberta |
| 03/12/2026 | Interface | Traduzir os nomes de arquivo sugeridos ao salvar (hoje sempre em português, ex.: obd2-viagem)? | Sim, para en-US/en-GB; manter os nomes que o programa reconhece ao abrir. | aberta |
| 03/12/2026 | Interface | Tema Noite: clarear o texto apagado (contraste 3,7:1, abaixo do mínimo 4,5:1)? | Clarear um pouco (ex.: #d0605a), mantendo o vermelho para a visão noturna. | aberta |
| 03/12/2026 | Interface | O resumo da viagem deve abrir sozinho e tomar o foco ao desligar o motor? | Mostrar um aviso com botão "Ver resumo" em vez de abrir por cima. | aberta |
| 03/12/2026 | Interface | Dar aos gráficos uma descrição em texto para leitor de tela (nome, último, mínimo, máximo)? | Sim, é pequeno e não muda a tela. | aberta |
| 03/12/2026 | CodeQL | Depois de aprovar o PR do `codeql.yml`: desligar a configuração padrão do CodeQL (Settings > Code security > CodeQL analysis) antes do merge, para não rodar duas análises. | Sim: o CodeQL passa a pular PR só de docs, cancelar execuções antigas e analisar o Rust em PR só quando o Rust mudou (~6 min a menos). Voltar atrás: apagar o arquivo e religar a padrão. | aberta |
| 05/12/2026 | Ampliação de funcionalidades | Ponte direta dos indícios (`findings`) para Painel Focado, Teste Guiado ou Gráfico correspondente? | Sim: reduz fricção de navegação levando o usuário direto ao instrumento de confirmação. | aberta |
| 05/12/2026 | Ampliação de funcionalidades | Painel longitudinal "Saúde ao longo do tempo" por veículo (tensão mínima na partida, deriva de LTFT, aquecimento e picos)? | Sim: reutiliza históricos já salvos (`drives`, pré-compra e relatórios) para detectar desgaste gradual. | aberta |
| 05/12/2026 | Ampliação de funcionalidades | Checagem rápida pós-conexão em 1 clique na tela Conexão (códigos, luz de injeção, prontidão e bateria em ~2 s)? | Sim: reutiliza a etapa leve da pré-compra com semáforo em linguagem simples. | aberta |
| 05/12/2026 | Ampliação de funcionalidades | Suporte a parâmetros de fabricante (`mfr_*`) e calculados (`calc_*`) nas regras de alertas/caixa-preta + histórico de alertas da sessão? | Sim: aproveita canais já lidos e evita perder alertas após o aviso sumir da tela. | aberta |
| 05/12/2026 | Ampliação de funcionalidades | Botão "Copiar pergunta pronta para IA" (respeitando modo Privado) e barras visuais de margem no Modo 06? | Sim: facilita uso do MCP e destaca testes aprovados próximos do limite. | aberta |
| 07/12/2026 | Plataformas | Implementar e empacotar versão do aplicativo para Windows ARM (ARM64)? | Sim: aproveitar o código atual de Windows via build no CI e testar em hardware ARM (ou publicar inicialmente como experimental sem teste físico). | aberta |
| 07/12/2026 | Plataformas | Implementar e empacotar versão do aplicativo para Linux (adaptando PDF, tela ligada, permissões USB/Bluetooth e pacote)? | Sim, como etapa separada após o Windows x64, começando com testes em máquina virtual e validação com testadores no carro antes de declarar suporte estável. | aberta |
| 08/12/2026 | Testes | Atualizar o `npm run qa:windows`? Dois passos falham com o programa atual: a conferência dos gráficos em 250% (o WebView2 158 não avisa a troca de escala simulada) e o botão "Relatório da última gravação", que não aparece mais onde o teste procura. | Sim: ajustar os dois passos para o teste voltar a ficar verde. A varredura de telas e a auditoria de responsividade de 08/12 passaram. | aberta |

Linhas com status `feita` ou `recusada` e os achados de menor potencial das auditorias ficam em `docs/PENDENCIAS-HISTORICO.md`. Ao resolver uma linha, mova-a para lá.
