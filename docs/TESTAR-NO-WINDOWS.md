# Testar no Windows

- **Antes de qualquer roteiro, instale a versão de teste mais nova:** na página [Releases](https://github.com/samuvieceli/obd2-scanner/releases), a pré-versão "Versão de teste" (atualizada sozinha uma vez por dia a partir da `main` aprovada). Baixe o instalador e instale por cima. A versão oficial continua sendo publicada só pelo dono.
- Os itens estão juntos em **roteiros de uma saída**: faça um roteiro inteiro de uma vez. A IA manda um cartão por roteiro com sim ou não para cada item; o dono responde e ela atualiza o status aqui.
- No Windows, com as dependências do projeto, abra o terminal na pasta do código e rode `npm run qa:windows`. Para revisar a janela com seus próprios olhos, rode `npm run qa:windows -- --manual`.
- Item novo entra no fim do roteiro em que ele é feito.

## Roteiro 1: no computador, sem o carro

Instalação, telas, arquivos e acessibilidade. Dá para fazer em casa, com o simulador ou o modo Demonstração.

| Item | Como testar | Quem pediu | Status |
| --- | --- | --- | --- |
| Marcadores e excertos | No histórico de um perfil de teste, abra **Ver nos gráficos**. Salve um marcador com **M**, outro com nome pelo botão e dois excertos, um pelo botão e outro arrastando. Clique em cada item, feche e reabra para conferir a persistência. Troque de perfil e confira o isolamento. Na demonstração, confirme que a gravação e as anotações ficam indisponíveis. No carro, repita com uma gravação curta de um perfil de teste e confirme que a exclusão desse perfil remove gravação e anotações. | Melhorias da reprodução, pacote 2 | a testar |
| Markdown para análise | Com um perfil de teste, gere os arquivos de uma gravação e de um diário, primeiro separados e depois juntos, encerrando em ambas as ordens. Compare os nomes, o resumo versionado, a disponibilidade dos diagnósticos, o catálogo e os blocos de leitura. Repita com uma gravação antiga e confira se o relatório impresso exibe os percentis sem cortar a tabela. Repita em **Privado** e **Tudo liberado**. Confira que os arquivos ficam no histórico ao cancelar as cópias, voltam no backup normal, ficam fora do backup anônimo e saem ao excluir o perfil. Confira que a demonstração não gera os arquivos. No carro, grave por mais de um minuto com um evento. Compare valores, lacunas, horários de resposta e centrais do Markdown completo com o JSON. Confira a cadência de temperatura e tensão antes e depois de adicionar um quinto parâmetro e durante o teste guiado de partida. | Melhorias da reprodução, pacote 3 | a testar |
| Zoom, janelas e estatísticas da gravação | Em **Ver nos gráficos**, abra um JSON conhecido e selecione dois parâmetros. Use **+**, **−** e **Ctrl + rolagem**. Confira a numeração, os intervalos iguais e os botões **◀ ▶**. Com o gráfico em foco, teste **← → 1 2** e compare as duas linhas de estatísticas com o JSON. Confirme que as teclas funcionam normalmente com o foco na busca. No carro, repita com uma gravação real com lacunas entre leituras. | Melhorias da reprodução, pacote 1 | a testar |
| Instalar sobre a versão antiga | Instale a versão nova sobre a antiga e veja se os dados anteriores aparecem ao abrir. | Auditorias de 02/12/2026 | a testar |
| Desinstalar | Desinstale e confira se a pasta do programa e os atalhos sumiram e as configurações continuam no computador. | Auditorias de 02/12/2026 | a testar |
| Portátil em pasta com espaços e acentos | Extraia para essa pasta, abra e confira se os dados ficam junto do executável. | Auditorias de 02/12/2026 | a testar |
| Zoom do Windows em 125% e 150% | Abra as telas nos dois níveis e procure cortes ou controles fora da janela. | Auditorias de 02/12/2026 | a testar |
| Teclado e foco visual | Use Tab, Shift+Tab, Enter e Esc. Confira se dá para ver onde está o foco. | Auditorias de 02/12/2026 | a testar |
| Dicas e glossário | Passe o mouse sobre termos técnicos e localize os mesmos termos no glossário. | Auditorias de 02/12/2026 | a testar |
| Disco cheio, caminhos longos e gravações enormes | Num ambiente de teste, tente gravar e reabrir nesses cenários e confira as mensagens. | Auditorias de 02/12/2026 | a testar |
| Botão "Salvar PDF direto" | Gere um relatório, salve pelo botão e abra o arquivo gravado. Depois salve dois PDFs seguidos, sem esperar: os dois devem abrir certos. | Auditorias de 02/12/2026 | a testar |
| Leitor de tela e cores (auditoria de 03/12) | Com o Narrador do Windows ligado, provoque um erro e confira se ele é lido na hora; envie um comando no Terminal e confira se só a resposta é lida. No tema claro, veja se o menu ativo, os chips e os códigos de falha ficam legíveis. | Auditoria de interface de 03/12/2026 | a testar |
| Cilindrada, EV e turbo por perfil | Crie dois perfis. Confira os campos vazios, digite com vírgula e ponto, teste 130% com e sem turbo e salve. Reabra e alterne os perfis. Confira ficha do veículo, pré-compra, arquivo para IA e cópia de segurança. Cancele e confirme **Restaurar** e reabra uma gravação anterior. Confira os valores fictícios na demonstração e os perfis reais ao sair. | Cilindrada e EV | a testar |
| Janela em notebook pequeno ou com escala alta | Num notebook 1366×768 em 100% ou Full HD em 150%, abra o programa: ele deve abrir maximizado, sem nada atrás da barra de tarefas. Restaure a janela e arraste o canto: ela para em 944×620 e as telas continuam sem cortes. Teste também a tela dividida (Win + seta). | Auditoria de responsividade e HiDPI 08/12/2026 | a testar |
| Gráficos ao trocar de monitor | Com dois monitores em escalas diferentes (por exemplo 100% e 150%), abra **Gráficos** e um teste guiado com gráfico e arraste a janela de um monitor para o outro. As linhas e os números devem continuar nítidos, sem borrar. O teste automático não consegue simular essa troca nesta versão do WebView2. | Auditoria de responsividade e HiDPI 08/12/2026 | a testar |
| Exportações no modo Privado | Com a privacidade em **Privado**, salve uma gravação do histórico em `.json`, `.csv` e `.md`. Confira que o nome sugerido é `OBD2_<tipo>_<data>_<hora>` (sem o nome do perfil) e que o `.json` não tem o chassi. Abra esse `.json` em **Abrir arquivo externo**: o programa deve perguntar a qual carro ele pertence. Com o programa em inglês, o que foi ocultado aparece como `[hidden]`. | Revisão Geral 08/12/2026 | a testar |

## Roteiro 2: carro parado, ignição ligada e motor desligado

Conexão, adaptadores, perfis e bateria. Leve o notebook e o adaptador até o carro; não precisa ligar o motor (salvo quando o item pede).

| Item | Como testar | Quem pediu | Status |
| --- | --- | --- | --- |
| MAP e posições das sondas no Onix | Com a ignição ligada e o motor parado, confira no Painel quais canais MAP A/B respondem e compare a pressão a BARO. Em **Veículo e prontidão → Ler informações**, confira as posições declaradas com a resposta do PID 13 no diário. Grave um trecho curto e reabra para conferir os canais MAP gravados. | Auditoria do Onix de 04/12/2026 | a testar |
| Tempo do aviso de ignição desligada | Conecte com a ignição desligada e cronometre até o aviso aparecer. | Auditorias de 02/12/2026 | a testar |
| Clones antigos (v1.5 e v2.1) | Teste cada clone no perfil otimizado e confira se as leituras chegam e a conexão se recupera. | Auditorias de 02/12/2026 | a testar |
| Bluetooth LE com hardware real | Conecte, desconecte, provoque uma expiração ao abrir a conexão e tente conectar de novo. | Auditorias de 02/12/2026 | a testar |
| Confirmação de parada para apagar códigos | Em ambiente de teste, use o adaptador real para conferir a leitura de giro e velocidade com o carro parado. Faça a primeira verificação com o simulador para preservar os códigos do veículo. | Auditoria OBD2 | a testar |
| Protocolo lembrado (PR #193) | Conecte duas vezes ao Onix com o protocolo em Automático e o Modo depuração ligado antes de conectar. Na segunda vez, confira no diário que o adaptador recebeu `ATTP7` e não apareceu `SEARCHING...`, e cronometre a conexão (antes: 8,9 s). Se puder, conecte o mesmo adaptador em outro carro e confira que ele volta sozinho à busca automática. | Auditoria de uso real 03/12/2026 | a testar |
| Otimização Básica e Completa com adaptadores reais | Com o carro parado, compare os resultados por USB, Bluetooth clássico, Bluetooth LE e Wi-Fi. Confira o perfil ativo após reiniciar, o modo Padrão manual, o cancelamento e a volta ao padrão com um clone que recusa a contagem de respostas. | Proposta aprovada em 03/12/2026 | a testar |
| Conexão com a ignição desligada (busca rápida e nova tentativa sozinha) | Com o Modo depuração ligado, clique em Conectar com a ignição desligada: o aviso deve aparecer em uns 7 s, sem `ATTP1` a `ATTP9` no diário. Ligue a ignição em até 2 minutos sem clicar em nada e confira se o programa conecta sozinho. Repita após uma queda do adaptador, com a leitura ao vivo pausada. Depois, com a ignição ligada, confira se **Tentar de novo** ainda testa os protocolos um por um. | Auditoria do Compass 03/12/2026 | a testar |
| Pergunta "Qual carro é este?" (etapa 1 dos perfis) | Com o programa novo e só o "Meu carro", conecte o Onix: escolha **É o "Meu carro"** e confira que o chassi aparece no perfil. Conecte de novo: o perfil deve abrir sozinho, sem pergunta. Com o carro conectado, confira que não dá para trocar de veículo. Abra a demonstração e confira que o perfil vira **Padrão** e volta ao Onix ao desconectar. | Auditoria de dados por perfil 03/12/2026 | a testar |
| Troca de carro e gravação por perfil | Com os carros parados, teste o mesmo adaptador em dois veículos, incluindo uma leitura sem VIN se possível. Com gravação, viagem e diário ligados, simule perda do vínculo. Confira que a coleta espera a confirmação e que cada arquivo fica no perfil correto. Repita com **Não salvar nada**, feche na pergunta e confira após reabrir. Repita na demonstração e confira que as leituras aparecem na tela, com gravação, relatório e exportação indisponíveis. | Correções da auditoria de dados por perfil | a testar |
| Bateria em repouso com a ignição desligada | Em **Testes guiados → Bateria**, conecte com a ignição ligada, abra o teste e desligue a ignição na etapa 1. Confira se o adaptador continua medindo (a tensão aparece e a etapa termina). Se ele apagar, use **Medir com a ignição ligada** e confira a observação de limite 0,2 V menor. Anote o modelo do adaptador e se ele mede sem ignição. | Revisão Geral 08/12/2026 (D-6) | a testar |

## Roteiro 3: carro parado, motor ligado

Leituras com o motor funcionando, ainda parado.

| Item | Como testar | Quem pediu | Status |
| --- | --- | --- | --- |
| Descoberta de leituras da montadora no Onix (ferramenta separada) | Siga [DESCOBERTA-PIDS.md](DESCOBERTA-PIDS.md): rode `obd2-descoberta.exe --so-candidatas` com o motor em marcha lenta e confira se `22 005C` aparece como respondido. Depois rode a varredura completa (pode parar com Enter e continuar outro dia) e confira no fim que nenhum código novo apareceu. Mande `descoberta-onix.csv` e o resumo. | Plano dos PIDs do Onix, 09/12/2026 | a testar |
| Temperatura do óleo no Onix 2022 | No **Painel ao vivo → Escolher parâmetros → Parâmetros do fabricante**, escolha **Chevrolet Onix (Brasil)** e verifique os parâmetros. Confirme que a temperatura aparece com a ignição ligada, acompanhe a leitura durante o aquecimento e compare com `22 005C` no Terminal AT. Grave um trecho curto e confira a leitura ao reabri-lo. Em ano diferente, confirme que a leitura fica indisponível. | Ensaios do Onix de 05/12/2026 | a testar |
| Telas com dados reais | Com o carro parado e o adaptador conectado, abra as telas e compare as leituras esperadas. | Auditorias de 02/12/2026 | a testar |
| Perfil otimizado com a ignição desligada | Com um perfil otimizado escolhido, conecte com a ignição desligada, ligue o motor e confira se o selo volta a "otimizado" sozinho. | Auditoria de conexão 03/12/2026 | a testar |
| Leitura no carro depois da reorganização | Conecte no carro com o motor ligado, deixe o painel lendo por 5 minutos, grave 2 minutos e desligue e religue o adaptador (ou afaste o Bluetooth) no meio. Confira que a leitura volta sozinha, que a gravação continua e que um código novo ou a luz de injeção aparecem como antes. Nada deve mudar em relação à versão anterior: só os arquivos do programa foram reorganizados. | Revisão Geral 08/12/2026 (R-4) | a testar |

## Roteiro 4: na estrada

Itens que precisam de uma volta ou de um ciclo no posto. Quem dirige não mexe no programa: deixe gravando e confira depois.

| Item | Como testar | Quem pediu | Status |
| --- | --- | --- | --- |
| Alerta de LTFT só após 5 s (depois do PR #181) | Numa volta com o Onix, confira se o aviso de correção longa (LTFT) não toca nas quedas rápidas de 1 a 2 s e ainda aparece se o valor ficar fora do limite por mais tempo. | Auditoria de uso real 03/12/2026 | a testar |
| Pergunta MAP e calibração de EV | Em um veículo com MAF ou vazão direta, confirme que a pergunta nunca aparece. Em um MAP, confirme que ela só chega após leitura válida. Pule, reconecte e confira que não volta. Em diesel, confira que falta o campo turbo. Sem cilindrada, abra o atalho no painel. Salve só a cilindrada, clique em **Tanque cheio**, rode 50 km ou mais e clique em **Abasteci**. Confira que o consumo fica indisponível até calibrar e que as gravações anteriores seguem iguais. Repita em simulador com pausa, reconexão, troca de combustível, EV fora da faixa e resultado mais de 25% distante da média. Teste aceitar e descartar. No carro, confira a detecção e complete um ciclo válido no posto. | Cilindrada e EV | a testar |
