# Histórico de pendências

Decisões já resolvidas (`feita` ou `recusada`) e achados de menor potencial das auditorias, tirados de [PENDENCIAS.md](PENDENCIAS.md) para que as IAs leiam só o que está aberto. Só consulte quando precisar do histórico.

| Data | Tema | Decisão pedida | Recomendação | Status |
| --- | --- | --- | --- | --- |
| 02/12/2026 | Alertas | Ler sempre, em ritmo lento, os parâmetros com alerta ligado (temperatura do motor, bateria) mesmo quando saem do painel? | Sim: na sessão real de 02/12 a temperatura e a bateria ficaram sem leitura e os alertas delas não tinham como avisar. | recusada |
| 02/12/2026 | Salvamento | Gravar sempre velocidade e temperatura do motor, mesmo fora do painel, como a caixa-preta faz? | Sim: a gravação real de 02/12 (17 min) ficou sem distância porque a velocidade estava fora do painel. | recusada |
| 02/12/2026 | Salvamento | Guardar a central de origem de cada leitura só quando ela muda? | Sim: a gravação real de 02/12 ficaria 55% menor (6,4 MB para 2,9 MB), sem perder informação. | feita |
| 03/12/2026 | Depuração | Gravar no diário do Modo depuração cada alerta que apareceu na tela (parâmetro, valor e limite)? | O diário mostra quando o alerta da leitura ao vivo dispara e quando o valor volta à faixa normal. | feita |
| 03/12/2026 | Relatório | Deixar fora do mínimo e do máximo do relatório os quadros com ignição ligada e motor parado? | O resumo mostra separadamente os extremos com motor parado ou em partida e com motor funcionando. | feita |
| 03/12/2026 | Conexão | Lembrar o protocolo do carro entre uma abertura e outra do programa (pedir primeiro o último protocolo, com busca automática se falhar)? | Sim: no Onix, a busca automática levou 6,3 s dos 8,9 s da conexão; com o protocolo lembrado cairia para cerca de 3 s. | feita |
| 02/12/2026 | Viagem e pré-compra | Mostrar amarelo na pré-compra entre 12,8 e 13,2 V em carros com carga inteligente? | Sim, com uma explicação sobre carga inteligente. | recusada (substituída pela tabela única de limites da Revisão Geral, D-4: carga inteligente fica verde com observação em todas as telas) |
| 03/12/2026 | Alertas | Subir o alerta padrão de bateria alta de 15,2 V para 15,5 V? | Sim: carros com recuperação de energia na frenagem passam de 15 V por alguns segundos de propósito, e o diagnóstico automático já tolera isso. | feita (Revisão Geral, D-4) |
| 03/12/2026 | Checagem antes da estrada | Usar no alternador os mesmos limites do teste guiado da bateria? | Sim: hoje 15,1 V é "problema" numa tela e "atenção" na outra. | feita (Revisão Geral, D-4: uma tabela única para todas as telas) |
| 02/12/2026 | CI | Tornar os novos testes de Windows obrigatórios depois de uma semana verde? | Revisar os resultados após uma semana de execuções aprovadas. | feita (sem objeto: os testes no Windows já entram no "CI aprovado", que é obrigatório; Revisão Geral, L-8) |
| 03/12/2026 | CodeQL | Depois de aprovar o PR do `codeql.yml`: desligar a configuração padrão do CodeQL (Settings > Code security > CodeQL analysis) antes do merge, para não rodar duas análises. | Sim: o CodeQL passa a pular PR só de docs, cancelar execuções antigas e analisar o Rust em PR só quando o Rust mudou (~6 min a menos). Voltar atrás: apagar o arquivo e religar a padrão. | feita (sem objeto: a configuração padrão do CodeQL já está desligada e só o `codeql.yml` roda; Revisão Geral, L-8) |
| 08/12/2026 | Testes | Atualizar o `npm run qa:windows`? Dois passos falham com o programa atual: a conferência dos gráficos em 250% (o WebView2 158 não avisa a troca de escala simulada) e o botão "Relatório da última gravação", que não aparece mais onde o teste procura. | Sim: ajustar os dois passos para o teste voltar a ficar verde. A varredura de telas e a auditoria de responsividade de 08/12 passaram. | feita (os dois passos ajustados: gráficos conferidos em dois tamanhos de janela, sem depender da escala simulada; o botão que não existe mais saiu do teste; Revisão Geral, etapa 5) |

| 03/12/2026 | Otimização da conexão | Apresentar Padrão, Otimizado e Otimizar agora, com teste Básico e Completo? | Sim. Validar perfis salvos ou prontos ao aplicar. No Completo, testar mais combinações de leitura dentro dos limites existentes, com cancelamento, comparação de estabilidade e volta ao padrão se necessário. | feita |
| 03/12/2026 | Conexão | Bluetooth LE: quando o adaptador não usa nenhum serviço conhecido de OBD, perguntar antes de mandar comandos para um serviço desconhecido? | Sim: perguntar uma vez por aparelho e lembrar a resposta. | recusada |
| 03/12/2026 | Salvamento | Quando uma viagem salva está sem amostras, a cópia de segurança deve pular só essa viagem (e avisar qual) em vez de falhar inteira? | Sim: hoje uma única viagem danificada impede qualquer cópia com viagens. | feita |
| 03/12/2026 | Salvamento | Limpar no início do programa o relatório temporário do PDF (contém o chassi) que sobra após uma queda? | Sim: hoje ele só é apagado no próximo PDF. | feita |
| 02/12/2026 | CI | Aprovar o teste de instalação silenciosa no Windows? | Acompanhar o resultado como informativo. | feita |
| 02/12/2026 | Salvamento | Incluir desempenho, pré-compra e histórico de trajetos na cópia de segurança? | Incluir os três e testar a restauração. | recusada (sem objeto: a cópia de segurança saiu no PR #221 (Revisão Geral, 08/12)) |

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
