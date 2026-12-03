# Pendências do projeto

Cada linha traz uma decisão para o dono do projeto. Atualize o status para `aberta`, `aprovada`, `recusada` ou `feita`.

## Estado para quem assume (03/12/2026)

Resumo para um agente novo (Claude, Codex ou outro) saber o que está em andamento antes de pegar uma linha da tabela.

- **PRs das auditorias de 03/12:** #174 a #180 já estão na `main` (documentação, biblioteca `pin-project-lite`, interface e idiomas, salvamento, fórmulas e diagnóstico, conexão, Claude Desktop da Microsoft Store).
- **PR aberto [#181](https://github.com/samuvieceli/obd2-scanner/pull/181)** (alerta de LTFT só após 5 s fora do limite, sessão real do Onix): espera o OK do dono para o merge. Ele também acrescenta três linhas a esta tabela (lembrar o protocolo, alertas no diário de depuração, relatório sem motor parado). Não refaça esse trabalho: espere o merge ou comente no próprio PR.
- **Versão 0.9.0-beta:** o rascunho no GitHub ainda é da `main` de 01/12 (`eb67a76`) e **não deve ser publicado** sem pedido do dono. Para refazê-lo, só depois do CI da `main` verde (ver `docs/DECISOES-RECENTES.md`).
- **Antes do próximo teste no carro:** o programa instalado no computador do dono é anterior à `main` (gravação no formato antigo, sem as correções de 03/12). O dono deve instalar a versão mais nova do CI (artefato `obd2-scanner-windows-pacotes`).
- **Ações que só o dono faz no GitHub:** dispensar o [alerta Dependabot nº 1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, só da versão Linux) como "Vulnerable code is not actually used"; pôr o rótulo `aprovado-pelo-dono` em PRs de regras, `.github/` ou verificador.
- **Linhas desta tabela:** só implemente uma linha com status `aprovada`. As `aberta` esperam a decisão do dono; o que depende de carro ou Windows está em `docs/TESTAR-NO-WINDOWS.md`. Relatórios completos das auditorias ficam fora do repositório, na pasta do projeto do dono (`obd2/analises/`).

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
| 02/12/2026 | CI | Aprovar o teste de instalação silenciosa no Windows? | Acompanhar o resultado como informativo. | aberta |
| 02/12/2026 | CI | Tornar os novos testes de Windows obrigatórios depois de uma semana verde? | Revisar os resultados após uma semana de execuções aprovadas. | aberta |
| 02/12/2026 | Alertas | Ler sempre, em ritmo lento, os parâmetros com alerta ligado (temperatura do motor, bateria) mesmo quando saem do painel? | Sim: na sessão real de 02/12 a temperatura e a bateria ficaram sem leitura e os alertas delas não tinham como avisar. | recusada |
| 02/12/2026 | Salvamento | Gravar sempre velocidade e temperatura do motor, mesmo fora do painel, como a caixa-preta faz? | Sim: a gravação real de 02/12 (17 min) ficou sem distância porque a velocidade estava fora do painel. | recusada |
| 02/12/2026 | Salvamento | Guardar a central de origem de cada leitura só quando ela muda? | Sim: a gravação real de 02/12 ficaria 55% menor (6,4 MB para 2,9 MB), sem perder informação. | feita |
| 03/12/2026 | Conexão | Bluetooth LE: quando o adaptador não usa nenhum serviço conhecido de OBD, perguntar antes de mandar comandos para um serviço desconhecido? | Sim: perguntar uma vez por aparelho e lembrar a resposta. | aberta |
| 03/12/2026 | Conexão | Fazer o simulador imitar duas centrais respondendo e o atraso que o dígito de resposta causa, para testar a volta ao modo padrão sem carro? | Sim: muda só testes e demonstração. | aberta |
| 03/12/2026 | Salvamento | Quando uma viagem salva está sem amostras, a cópia de segurança deve pular só essa viagem (e avisar qual) em vez de falhar inteira? | Sim: hoje uma única viagem danificada impede qualquer cópia com viagens. | aberta |
| 03/12/2026 | Salvamento | Limpar no início do programa o relatório temporário do PDF (contém o chassi) que sobra após uma queda? | Sim: hoje ele só é apagado no próximo PDF. | aberta |
| 03/12/2026 | Diagnóstico | Manter na tela o último resultado da mistura durante acelerada forte e freio-motor, como o manual e o código prometem, ou corrigir o manual? | Manter na tela (por até 1 minuto, como a marcha lenta e o catalisador); hoje o aviso some e volta a cada ultrapassagem. | aberta |
| 03/12/2026 | Alertas | Subir o alerta padrão de bateria alta de 15,2 V para 15,5 V? | Sim: carros com recuperação de energia na frenagem passam de 15 V por alguns segundos de propósito, e o diagnóstico automático já tolera isso. | aberta |
| 03/12/2026 | Checagem antes da estrada | Usar no alternador os mesmos limites do teste guiado da bateria? | Sim: hoje 15,1 V é "problema" numa tela e "atenção" na outra. | aberta |
| 03/12/2026 | Diagnóstico | Ajustar regras para start-stop (carência do alternador), partida no frio (abaixo de 10 °C), troca de combustível no flex, regeneração do DPF e corte de combustível no teste de sondas? | Conferir com gravações reais antes de mudar limites. | aberta |
| 03/12/2026 | Dados | Confirmar na norma J1979 a escala do PID 0x73 (pressão do escapamento, hoje 0,01 kPa por bit)? | Conferir na norma antes de mudar. | aberta |
| 03/12/2026 | Interface | Traduzir os nomes de arquivo sugeridos ao salvar (hoje sempre em português, ex.: obd2-viagem)? | Sim, para en-US/en-GB; manter os nomes que o programa reconhece ao abrir. | aberta |
| 03/12/2026 | Interface | Tema Noite: clarear o texto apagado (contraste 3,7:1, abaixo do mínimo 4,5:1)? | Clarear um pouco (ex.: #d0605a), mantendo o vermelho para a visão noturna. | aberta |
| 03/12/2026 | Interface | O resumo da viagem deve abrir sozinho e tomar o foco ao desligar o motor? | Mostrar um aviso com botão "Ver resumo" em vez de abrir por cima. | aberta |
| 03/12/2026 | Interface | Dar aos gráficos uma descrição em texto para leitor de tela (nome, último, mínimo, máximo)? | Sim, é pequeno e não muda a tela. | aberta |
| 03/12/2026 | Conexão | Lembrar o protocolo do carro entre uma abertura e outra do programa (pedir primeiro o último protocolo, com busca automática se falhar)? | Sim: no Onix, a busca automática levou 6,3 s dos 8,9 s da conexão; com o protocolo lembrado cairia para cerca de 3 s. | aberta |
| 03/12/2026 | Depuração | Gravar no diário do Modo depuração cada alerta que apareceu na tela (parâmetro, valor e limite)? | O diário mostra quando o alerta da leitura ao vivo dispara e quando o valor volta à faixa normal. | feita |
| 03/12/2026 | Relatório | Deixar fora do mínimo e do máximo do relatório os quadros com ignição ligada e motor parado? | O resumo mostra separadamente os extremos com motor parado ou em partida e com motor funcionando. | feita |

## Achados de menor potencial da auditoria

- **Quadro congelado:** o mapa de sensores de uma central secundária pode impedir a tentativa alternativa da central que registrou a falha.
- **Wi-Fi:** nomes de servidor com vários endereços só usam o primeiro IP retornado. Um endereço IP informado diretamente evita o problema.
- **Viagens salvas:** se o IndexedDB recusar uma edição de nome, anotação ou recorte, a tela pode exibir a alteração até ser reaberta sem indicar a falha.
- **Histórico local:** se a remoção de uma pasta falhar depois da remoção do metadado, podem sobrar arquivos sem uma ação de limpeza pelo histórico.
- **Depuração:** uma falha ao abrir a pasta do diário pode deixar a preferência ligada enquanto o gravador está inativo. O limite anunciado de 200 MB também não inclui as cópias automáticas do histórico local.
- **Relatórios PDF:** exportações simultâneas compartilham a pasta temporária. Uma pode apagar os arquivos temporários da outra.
- **Itens salvos para a IA:** uma fonte local danificada pode interromper a sincronização das demais cópias.
- **Varredura visual do CI:** o runner Windows falhou ao conectar ao WebView2, embora o teste de instalação e o CI obrigatório tenham passado.
- **Dependências:** o alerta [Dependabot #1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) aponta uma versão de `glib` usada pela pilha gráfica Linux. O aplicativo é distribuído para Windows e seu código não chama a API afetada diretamente.
- **Bluetooth LE:** se o adaptador sai do alcance, a queda pode só ser notada pelo tempo esgotado dos pedidos, e não na hora.
- **Velocidade da porta serial:** a detecção aceita qualquer `>` na resposta; com ruído na velocidade errada, pode escolher a velocidade errada e a conexão falha (basta tentar de novo).
- **Wi-Fi:** sem keepalive, um adaptador que some sem fechar a conexão só é notado pelo tempo esgotado.
- **Teste do adaptador:** uma falha ao devolver o adaptador ao normal depois do teste não é informada (o `ATZ` seguinte resolve).
- **Chassi (VIN):** caminhões pesados e motos da América do Norte de 2010 em diante podem ter número na 7ª posição; o ano do modelo sai 30 anos mais velho. Não afeta carros brasileiros.
- **Códigos de falha:** C0035 e C0050 mostram só o significado da lista antiga (os vizinhos C0040 e C0045 já mostram os dois); C0075 tem o texto em inglês emendado; códigos P3xxx sem descrição recebem a dica de sistema da faixa P0; as dicas "apague os códigos e veja quais voltam" poderiam lembrar de salvar o quadro congelado antes.
- **Teste de bateria:** os limites da partida (10,0 V e 9,6 V) são de bateria comum; uma AGM de carro start-stop envelhecida pode passar como boa.
- **Salvamento (03/12):** o diário de depuração exportado leva o nome do carro no nome do `.zip`; uma gravação do carro virtual pode ser importada como viagem do carro real; salvar ou copiar PNG não avisa quando a imagem não é gerada; a exportação ZIP da depuração usa um nome temporário fixo; a caixa-preta não limita gravações fixadas e lê cada arquivo inteiro para listar; no modo "substituir" da cópia de segurança, viagens e abastecimentos de carros removidos ficam órfãos (inofensivos).
- **Conexão (03/12):** uma linha de 11 bits com cabeçalho seguida de "CAN ERROR" é recusada inteira; o `Reset` do simulador não volta os cabeçalhos ao padrão; corrida rara entre duas aplicações de perfil quando o chassi troca o carro logo ao conectar.
- **Interface (03/12):** pontos onde a lentidão apareceria primeiro em PC fraco (formatador de números, busca no catálogo, gráficos); duas tabelas fora de `.table-wrap`; avisos curtos ficam atrás de janela aberta; ícone "i" sem papel acessível e pequeno; bordas de campos com pouco contraste; "Predefinições:" poderia ser "Gráficos prontos:"; textos de L/h e km/L sem número não mudam para galão/mpg; a tela não avisa que o CSV é sempre métrico; histórico do Terminal sem limite.
- **Uso real (03/12):** ao começar a gravar, o programa relê o chassi e as centrais (~0,5 s); ~1,6 s sem pedidos entre "conectado" e a leitura ao vivo; cliques entram no diário com até 1 s de atraso.
