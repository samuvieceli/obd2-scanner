# Como usar o OBD2 Scanner

## Antes de tudo: aviso de segurança

Na primeira vez que o programa abre, aparece a janela **Antes de usar: segurança**, com seis pontos: não usar dirigindo (um passageiro opera), testes de desempenho só em local fechado e seguro, diagnóstico é indício e não substitui um mecânico, o programa só lê (a única ação é apagar códigos de falha quando você pede), prender o adaptador e os cabos longe dos pedais, e uso por sua conta e risco (GPL-3.0, sem garantia). Dá para trocar o idioma ali mesmo. Clique em **Li e concordo** para continuar; **Não concordo** fecha o programa. A janela só volta se o texto do aviso mudar em algo importante. Para reler: **Configurações → Sobre → Aviso de segurança**.

## 1. Primeiro teste, sem carro

1. Abra o programa. A tela **Conexão** já vem com **Demonstração** selecionada.
2. Clique em **Conectar**.
3. Vá em **Painel ao vivo**. A leitura começa sozinha e os valores de um carro virtual aparecem.
4. Explore **Gráficos**, **Códigos de falha** (o carro virtual tem falhas de propósito) e **Veículo e prontidão**.

Com **Demonstração** selecionada, o botão **Conectar** aparece logo abaixo das opções de conexão. O quadro **Primeiros passos** fica mais abaixo e traz atalhos para as telas, começando por três botões grandes para os objetivos mais comuns: **Ver se tem defeito** (Códigos de falha), **Ver consumo** (Viagem) e **Checar carro usado** (Checagem pré-compra). Clique em **Entendi, esconder** para recolhê-lo. O link **Mostrar os primeiros passos** abre o quadro de novo.

**Checagem rápida ao conectar:** assim que o carro conecta e é identificado, o programa confere sozinho, em poucos segundos, os códigos de falha (cada código conta uma vez, separados em confirmados, permanentes e pendentes, com os mesmos nomes da tela Códigos de falha), a luz de injeção, a bateria (ou o alternador, com o motor ligado) e a temperatura do motor, e mostra o resultado no quadro da conexão em linguagem simples (✓ certo, ! atenção, ✗ problema ou ? não lido). Cada problema tem ao lado o botão que leva ao próximo passo: **Ver os códigos**, **Testar bateria e alternador** ou **Acompanhar a temperatura**. É a mesma checagem da **Checagem antes da estrada** (tela Viagem), com os mesmos limites; o resultado aparece nas duas telas. Ela não roda se já houver uma viagem, gravação ou teste em andamento, e só lê, não altera nada. Os dados técnicos (adaptador, protocolo e parâmetros) ficam em **Detalhes da conexão**.

**Busca:** aperte **Ctrl+F** (ou **Ctrl+K**, ou o botão **Buscar** no alto) em qualquer tela e digite o que procura, com palavras do dia a dia: uma tela ("gráficos"), um teste guiado ("bateria"), um painel pronto ("superaquecimento"), um ajuste ("preço", "unidades", "alerta"), um parâmetro ("temperatura", "sonda"), um termo do glossário ("malha fechada") ou um código de falha ("P0301"). Acentos não importam. Use ↑ ↓ e **Enter** para abrir; **Esc** fecha. O que o programa faz aparece antes das leituras com o mesmo nome. Testes, painéis e ajustes abrem direto no lugar certo; parâmetros e termos abrem no Glossário; códigos abrem a consulta na tela Códigos de falha, mesmo sem carro conectado; seções dos manuais abrem na tela Documentação.

A opção *Simular adaptador clone com defeitos (para testes)* imita um adaptador barato que responde de forma bagunçada. Serve para testar.

### Quando a leitura começa e como pausar

Conectar só abre a conversa com o adaptador; o programa ainda não fica pedindo valores ao carro. A **leitura ao vivo** (pedir os valores várias vezes por segundo) começa quando você abre o **Painel ao vivo** ou o **HUD**. Nessas duas telas fica o botão **Pausar leitura**; depois de pausar, ele vira **Retomar leitura**. Enquanto estiver pausada, abrir o Painel ou o HUD de novo não volta a ler sozinho: só o botão Retomar (ou uma nova conexão).

Depois de começar, a leitura continua ao trocar de tela, para que os **Gráficos**, o **Computador de bordo** (Trip A e Trip B), os alertas e a gravação continuem recebendo dados. Algumas funções ligam a leitura sozinhas porque não funcionam sem ela: **Gravar**, a **Mini janela**, os **Testes guiados** e os **Testes de desempenho** (estes dois devolvem a leitura como estava ao sair da tela). Se a leitura parar, **Consumo agora** mostra um traço. As viagens que estavam contando ficam **sem leitura** e mantêm os totais até receber dados de novo.

## 2. Com o carro e um adaptador Bluetooth clássico

1. Encaixe o adaptador no conector OBD do carro (normalmente embaixo do painel, perto dos pedais) e **ligue a ignição**.
2. No Windows: **Configurações → Bluetooth e dispositivos → Adicionar dispositivo → Bluetooth**. Escolha o adaptador (nomes comuns: `OBDII`, `OBD2`, `V-LINK`, `Vgate`). PIN: `1234` ou `0000`.
3. No programa, escolha **USB / Bluetooth**, clique em **Atualizar** e escolha a porta COM marcada como **Bluetooth**, que já vem primeiro na lista, com o nome do adaptador ao lado. O Windows cria duas portas para cada adaptador pareado: a outra aparece no fim como **Bluetooth de entrada, não use**, porque nunca responde.
4. Deixe a velocidade em **Automático** e clique em **Conectar**. Se o adaptador responder e o carro ficar uns 10 segundos sem responder, a tela pede para conferir se a ignição está ligada; a busca continua sozinha.

> Se o adaptador não aparecer na lista de Bluetooth do Windows, ele provavelmente é **Bluetooth LE**: veja a seção seguinte.

## 2b. Adaptador Bluetooth LE (modelos para iPhone)

Não precisa parear no Windows. Escolha **Bluetooth LE**: a busca começa sozinha e dura uns 5 segundos (**Procurar de novo** repete). Escolha o adaptador na lista (nomes comuns: `IOS-Vlink`, `OBDII`, `Vgate iCar Pro`, `Veepeak`) e clique em **Conectar**. Se ele não aparecer, ligue a ignição, aproxime o computador e feche apps do celular que possam estar conectados a ele.

**Para conferir um adaptador BLE novo** (vale a pena fazer uma vez):

1. Ligue a ignição e o adaptador; abra o programa e escolha **Bluetooth LE**.
2. Espere a busca (ou clique em **Procurar de novo**): o adaptador deve aparecer no topo da lista.
3. Conecte: deve mostrar a versão do ELM327 e o protocolo do carro.
4. Deixe o painel ao vivo aberto por 1 a 2 minutos: os valores devem atualizar sem travar.
5. Desligue e religue o adaptador (ou afaste-se): o programa deve avisar e reconectar.
6. Leia os códigos de falha (DTC) e desconecte. Se aparecer um código próprio da montadora que o programa não conhece (comum em Fiat, Renault, Peugeot/Citroën e Jeep), um aviso explica onde buscar o significado: pesquisa com marca e modelo, manual de serviço, concessionária ou oficina da marca.

## 3. Adaptador USB

Instale o driver do chip do cabo (geralmente FTDI, CH340 ou CP2102), conecte e escolha a porta COM marcada como **USB**.

## 4. Adaptador Wi-Fi

Conecte o computador à rede Wi-Fi do adaptador (ex.: `WiFi_OBDII`). Use o IP `192.168.0.10` e a porta `35000` (padrão da maioria). Alguns usam `192.168.4.1` porta `35000`. Preencha o endereço do adaptador para habilitar **Conectar**.

## 5. Head-up display (HUD)

Na tela **Head-up display (HUD)**, escolha até 4 parâmetros (eles vêm da lista do Painel ao vivo) e clique em **Tela cheia**. Os valores aparecem enormes em fundo preto, fáceis de ler de relance. **Esc** sai da tela cheia. Ative **Espelhado** se for apoiar a tela no painel do carro para refletir no para-brisa à noite (a imagem é invertida para ficar certa no reflexo). Por segurança, deixe a tela posicionada antes de sair dirigindo. Se um alerta de limite disparar (por exemplo, temperatura alta), o valor correspondente fica vermelho com uma moldura, porque a mensagem comum não aparece em tela cheia nem na mini janela.

**Mini janela:** o botão **Mini janela** no HUD encolhe o programa para uma janelinha que fica **por cima das outras** (mapa, música, chamada), com os mesmos 3 ou 4 valores escolhidos no HUD. Se a leitura estiver parada, ela começa sozinha. Mova a janela pela barra do alto; **Voltar** (ou **Esc**) devolve o tamanho e o lugar de antes.

## 6. Computador de bordo, alertas e mostradores

Alterar ou desligar uma regra encerra o aviso correspondente. O resumo distingue essa mudança da normalização da leitura. Use Tab e Enter para abrir o resumo e Esc para voltar ao botão ou à busca, se o aviso já terminou.

- No **Painel ao vivo**, o botão **Cartões / Mostradores** troca entre números grandes e mostradores com ponteiro.
- **Meus painéis:** ajuste os parâmetros (em **Escolher parâmetros** ou abrindo um painel) e clique em **Salvar painel**, em **Trocar painel**, na fileira **Meus painéis**. Dê um título, como **Mistura do Onix**; dá para criar quantos quiser, cada um com seu nome. O painel continua disponível depois de fechar o programa. Ao abrir um painel salvo, o programa tenta as leituras selecionadas que podem funcionar no carro atual, inclusive as que ainda aguardam confirmação. Se nenhuma puder ser consultada, o painel fica desativado com o motivo ao lado. **Selecionados** (em Painéis prontos) não é um painel salvo: é só o rascunho da sua última escolha manual. Se você mudar os parâmetros de um painel salvo, aparece o aviso para **Atualizar** aquele painel ou **Salvar como novo painel**. O botão **Opções** de cada painel abre **Renomear**, **Editar parâmetros**, **Duplicar** e **Excluir**. Excluir não pergunta: aparece **Desfazer** por alguns segundos. Também dá para usar as Opções sem conectar o carro. Os títulos e seleções ficam salvos localmente no perfil de uso.
- **Trocar painel:** o alto do Painel ao vivo mostra só o nome do painel em uso e para que ele serve. **Trocar painel** abre a lista com todos, cada um com uma linha de explicação; a lista fecha sozinha depois da escolha.
- **Painéis prontos** agrupam leituras por sistema, como **Motor e ignição**, **Arrefecimento** e **Bateria e alternador**. Para olhar o motor de perto há também **Marcha lenta**, **Falha de ignição**, **Purga do canister**, **Ar e borboleta** e **Aquecimento**, cada um com poucos sinais (só os que o carro confirma; no Onix entram também temperatura do óleo, tempo desde a partida e contadores de falha por cilindro). Na primeira vez que você conecta um carro, o Painel já abre com **Visão geral** (velocidade, rotação, temperatura, bateria, combustível e consumo), só com o que o carro informa. **Selecionados** restaura sua última seleção manual, mesmo depois de usar outro painel ou fechar o programa. **Completo** mostra os parâmetros OBD-II que o carro informa. **Escolher parâmetros** aguarda o mapa de suporte do carro. Em **Ao vivo (01)**, pesquise pelo nome ou pelo PID (por exemplo, `0x72`). **Todos** marca os parâmetros confirmados, inclusive os da montadora. Com **Mostrar também parâmetros sem confirmação**, dá para tentar um parâmetro cujo suporte é incerto ou desmarcar uma escolha antiga indisponível.
- **Quadro congelado (02)**, **Monitores (06)** e **Identificação (09)** aparecem no mesmo seletor. Clique em **Ler** para consultar a central naquela hora. Esses dados não entram na fila ao vivo.
- **Busca de problemas** abre uma lista de sintomas, como motor falhando, marcha lenta irregular ou motor esquentando demais. Cada opção usa somente os sinais confirmados para aquele problema. Ela fica desabilitada se faltar um sinal essencial. Os **Gráficos** ao vivo acompanham esse painel; durante a busca, pode faltar informação de consumo se os sinais correspondentes não estiverem selecionados. Use **Sair da busca de problemas** para retomar o painel e os gráficos anteriores. Iniciar uma gravação na tela **Viagem** encerra a busca para que a coleta da viagem tenha os dados necessários.
- No painel, nos gráficos e no Glossário, o código e a unidade identificam a leitura. A busca aceita a sigla de oficina ou o código (por exemplo, `STFT`, `0172` ou `22 1F9A`). Para leituras da montadora, o endereço CAN e o bit distinguem canais com nomes parecidos. O ícone de informação nos cartões e gráficos abre a descrição.
- **Sem suporte**, **Suporte não confirmado** e **Sem leitura**: o programa usa os mapas de suporte anunciados pelo carro. Se um mapa ou uma verificação de campo falhar, você pode selecionar a leitura manualmente para tentar confirmá-la. Um parâmetro suportado que deixa de responder fica no painel com **—** e abre uma lacuna no gráfico. Depois de três falhas consecutivas do parâmetro, as tentativas ficam mais espaçadas. A leitura volta sozinha quando o carro responde. Se um parâmetro ainda não confirmado parar de ser consultado, use **Pausar leitura** e **Retomar leitura** para tentar de novo. Zero aparece quando a leitura recebida vale zero.
- **Admissão e turbo** no Painel e **Turbo** em Gráficos mostram pressão do turbo medida e comandada
  (`0x70`), MAP (`0x0B`), pressão barométrica (`0x33`) e dados da wastegate (`0x72`), conforme o carro.
  MAP e pressão do turbo podem corresponder a pontos diferentes do circuito. Subtrair a pressão barométrica
  do MAP dá a pressão relativa no coletor. O modo demonstração traz um turbo virtual para experimentar os painéis.
- **Injeção e combustível** no Painel e **Mistura (injeção)** em Gráficos incluem teor de etanol (`0x52`) e pressão de
  alimentação de combustível (`0x0A`) quando o carro informa esses parâmetros.
- **Pressão do rail de combustível** tem três referências na lista: relativa ao coletor (`0x22`), relativa à atmosfera (`0x23`) e absoluta (`0x59`).
- **Parâmetros do fabricante (piloto)**. Em **Escolher parâmetros**, selecione o modelo do carro. O chassi sugere a marca. Clique em **Verificar parâmetros da montadora** para conferir o catálogo no carro conectado. Depois marque as leituras que quiser acompanhar nos cartões, gráficos e gravações. A lista de modelos CAN está em [Carros brasileiros](CARROS-BRASILEIROS.md). Para a temperatura do óleo no Onix, escolha **Chevrolet Onix (Brasil)**. A leitura fica disponível para o ano-modelo 2022 informado pelo chassi após a verificação no carro conectado. A etiqueta **experimental** sinaliza que o catálogo carece de validação para o veículo ou ano. Ative **Mostrar parâmetros experimentais** para incluir essas leituras na verificação. Cada grupo de leituras da montadora é um pedido extra ao veículo. Você pode cancelar a verificação. No modo demonstração, escolha **Toyota Corolla** e verifique **Temperatura do óleo do motor** ou **Temperatura do câmbio, cárter**.
- Ao lado do título aparece o selo **Motor frio** (líquido abaixo de 60 °C), **Aquecendo** (60 a 80 °C, ou óleo abaixo de 70 °C quando o carro informa) ou **Motor pronto**. Com o motor frio, evite acelerar forte. O mesmo selo aparece no canto do HUD.
- O quadro **Computador de bordo** começa desligado. Clique em **Ativar computador de bordo** no **Painel ao vivo** para acompanhar o consumo e retomar Trip A e Trip B. Desativar mantém os totais salvos. A tela **Viagem** e os gráficos de **Consumo** solicitam suas leituras quando usados. O programa reaproveita parâmetros que já estão sendo lidos e prefere a **vazão de combustível** informada pela central (OBD2 `01 5E`), depois a estimativa pelo **sensor MAF** e, por último, a estimativa pelo **sensor MAP** com rotação, temperatura do ar, cilindrada e eficiência volumétrica. Confira o combustível e a cilindrada em **Configurações → Veículos (perfis)**.
- **Ajuste pelo abastecimento** (carros só com MAP; em carros com MAF fica dentro de **Avançado**, para um sensor MAF sujo ou velho): corrige o consumo calculado comparando com a bomba.
  **Importante:** nas duas vezes, complete o tanque e pare no **primeiro desarme da bomba**, sem completar depois. Se um dos abastecimentos for parcial ou tiver "chorinho", o tanque não fica no mesmo nível e a comparação sai errada. O programa lembra disso ao clicar nos botões.
  1. Complete o tanque, parando no primeiro desarme da bomba, e clique em **Tanque cheio** no computador de bordo. O programa começa a somar os litros que ele calcula.
  2. Rode normalmente com o programa lendo o carro, de preferência 200 km ou mais. O que for rodado com o programa desligado fica fora da conta e estraga a comparação.
  3. No próximo abastecimento, complete o tanque de novo, parando no primeiro desarme, e clique em **Abasteci**. Uma janela mostra os km e os litros calculados desde o tanque cheio e pede os litros da bomba.
  4. O programa compara os dois. Exemplo: bomba 20 L, programa 18 L, ele estava 11% abaixo e passa a corrigir isso. Em carros só com MAP, o que muda é a eficiência volumétrica; em carros com MAF, um fator de correção.
  Em carros só com MAP, a primeira leitura válida do motor, com o carro parado, abre uma pergunta sobre a cilindrada, a eficiência volumétrica (EV) e o turbo. Você pode pular a pergunta ou deixar campos vazios. Ela aparece uma vez por perfil. Em diesel, o programa omite a pergunta sobre turbo e só mostra consumo quando a central informa a vazão.

  Com cilindrada informada, **Tanque cheio** e **Abasteci** calibram a EV mesmo se ela estiver vazia. Até o primeiro ajuste, o consumo MAP fica indisponível. Depois, o programa calcula a média dos últimos cinco abastecimentos aceitos com o mesmo combustível. Digitar a EV novamente reinicia a média. O programa descarta ciclos de menos de 50 km, com interrupção da leitura ou troca de combustível. Se o resultado estiver dentro da faixa de EV e diferir mais de 25% da média, o programa pede confirmação. Após cada **Abasteci**, a contagem do próximo tanque começa. O ajuste avançado do MAF continua usando a média ponderada pela distância.
- O computador de bordo tem duas viagens independentes, **Trip A** e **Trip B**, como no painel do carro. Elas já começam contando ao ativar o computador de bordo e cada uma tem os botões **Pausar**, **Iniciar** (quando pausada) e **Zerar** (zerar pede confirmação), mostrando consumo médio, velocidade média, distância, combustível gasto, tempo, custo e a fonte do cálculo (vazão da central, MAF ou MAP). Elas contam com o computador de bordo ativo e o carro enviando dados, ficam salvas ao fechar o programa e são separadas por perfil. Com a chave ligada e o motor desligado por mais de 3 minutos, com o carro parado, o tempo não conta (senão a velocidade média cai sem o carro andar); paradas mais curtas com o motor desligado, como o start-stop no semáforo, continuam contando. Para isso o computador de bordo lê também a rotação. O consumo médio usa somente trechos com velocidade e vazão conhecidas. Ao reproduzir ou importar uma gravação, o programa usa as leituras e os ajustes gravados. Sem os ajustes, a vazão registrada pela central ainda pode ser usada, assim como o zero quando a rotação confirma que o motor está desligado.
- Combustíveis disponíveis, com as misturas em vigor em novembro de 2026. A lista muda com a região, que acompanha o idioma e pode ser trocada em **Configurações → Veículos (perfis) → Combustíveis de**:
  - **Brasil**: **gasolina comum ou aditivada** (32% de etanol), **gasolina premium** (25% de etanol), **etanol comum ou aditivado**, **diesel S10 ou S500** (15% de biodiesel) e **gasolina sem etanol** (para carros usados fora do Brasil).
  - **Estados Unidos**: gasolina **regular**, **midgrade** e **premium** (87, 89 e 91 a 93 octanas, todas E10, com até 10% de etanol), **E15** ("Unleaded 88"), **E85 / Flex Fuel** (51% a 83% de etanol conforme a estação; o cálculo usa 75%), **gasolina sem etanol (E0)**, **diesel** (até 5% de biodiesel) e **biodiesel B20**.
  - **Europa e Reino Unido**: **E10** (95 octanas, a gasolina padrão), **E5 super** (97 a 99 octanas), **E85** (França, Suécia e outros; 75% no cálculo), **diesel B7** (até 7% de biodiesel), **HVO100** (diesel renovável) e **GLP / autogás**.
  - Em todas, **flex automático**: usa a porcentagem de etanol informada pelo carro e, se o carro não informar, considera a gasolina comum da região. Aditivos e octanagem não mudam o cálculo (só a quantidade de etanol ou biodiesel muda).
  - **Corte de combustível:** nos carros que não informam a vazão, o consumo vem do ar que entra no motor. Na desaceleração engatada (carga abaixo de 10% com mais de 1.400 rpm) a injeção corta o combustível, e o programa passa a contar 0 L/h nesses trechos; para isso ele também lê a carga do motor.
  - **Diesel**: o consumo só aparece quando o carro informa a vazão de combustível. O motor diesel trabalha com muito mais ar do que o combustível precisa, então a conta pelo ar (MAF ou MAP) erraria pela metade ou mais, e por isso não é feita.
  - Ao trocar de região (ou de idioma), cada carro passa para o combustível do mesmo tipo vendido lá: gasolina comum vira regular E10 nos EUA e E10 na Europa, diesel continua diesel, flex continua flex. Se não houver equivalente (GLP no Brasil), o carro fica com o que tinha. Nenhum perfil é apagado.
- **Resumo da viagem**: quando o motor fica desligado por 1 minuto (carros com start-stop desligam o motor nos semáforos sem encerrar a viagem) ou a conexão termina, depois de pelo menos 2 minutos de motor ligado, aparece um aviso no alto da janela, sem interromper o que você está fazendo. **Ver resumo** abre o quadro com o tempo em movimento e parado com motor ligado, distância, velocidade média e máxima, rotação máxima, temperatura máxima do motor, menor tensão da bateria com o motor ligado (média de 10 s, com o veredito da mesma tabela do teste de bateria), combustível, consumo, custo e os valores que saíram da faixa de alerta. Se o consumo só foi lido em parte do tempo com o motor ligado (por exemplo, o computador de bordo foi ativado no meio do trajeto ou o carro deixou de responder por um tempo, inclusive parado), os litros e o custo aparecem com **(parcial)** e um aviso, porque o gasto real foi maior; se quase nada foi lido, eles não aparecem. **Copiar imagem** manda o resumo pelo WhatsApp. O último resumo pode ser aberto de novo pelo botão **Ver resumo da última viagem** no computador de bordo (até fechar o programa).
- **Resumos automáticos de viagem**: quando o motor é desligado ou a conexão termina, o programa guarda o resumo do trajeto com pelo menos dois minutos de motor ligado e leituras ao vivo, se o perfil permitir gravar. Os resumos ficam em **Viagem → Resumos automáticos de viagem**, separado por carro (perfil), com o combustível escolhido nas Configurações. A tabela compara o consumo médio real com gasolina e com etanol (no flex com sensor de etanol, a porcentagem lida decide o grupo). Há também os **totais por mês** (distância, litros, consumo e custo; os meses com viagem de consumo lido só em parte levam **\*\***) e a lista das viagens, cada uma com o botão **Apagar**. Reproduzir uma gravação não entra no histórico.
- **Custo da viagem**: em **Configurações → Preço dos combustíveis**, informe um preço maior que zero na unidade indicada. Deixe o campo em branco para apagar o preço. Cada região tem os seus campos de preço e a sua moeda (R$ no Brasil, $ nos EUA, € na Europa e Reino Unido); os preços de uma região ficam guardados quando você troca para outra. O computador de bordo passa a mostrar o custo da viagem e, em carros a gasolina, etanol ou flex, quanto a mesma viagem custaria com a gasolina comum e com o etanol da região (E85 nos EUA e na Europa). A comparação mantém a mesma energia: um litro de etanol tem cerca de 70% da energia de um litro de gasolina comum (E32), daí a regra "etanol compensa até 70% do preço da gasolina" (E85 contra E10 dá cerca de 75%). Motores rendem um pouco melhor com etanol, então é uma estimativa. No flex automático, o preço do tanque é a mistura dos dois conforme a porcentagem de etanol que o carro informa.
- **Alertas** (em **Configurações**): avisam com mensagem e som quando, por exemplo, a temperatura passa de 110 °C ou a bateria fica abaixo de 11,8 V com o motor ligado. Você pode mudar os limites e incluir outros parâmetros. O aviso exige duas leituras seguidas fora do limite. Com um alerta ativo, a etiqueta vermelha no alto abre a lista, e **Conferir** leva de cada alerta ao teste ou painel que ajuda a confirmar a causa. A correção de longo prazo (LTFT) precisa ficar fora por 5 segundos, porque alguns carros (GM, por exemplo) mostram o valor da faixa de carga do momento, que pula por um ou dois segundos mesmo com o motor bom.

## 6a. Viagem: analisar o consumo de um trecho

Se a lista de dados mudar durante a exclusão de um perfil, confira a nova confirmação. Em caso de falha parcial, a tela informa as remoções concluídas e as viagens que continuam em memória para uma tentativa ao fechar.

A viagem em andamento salva os dados a cada 30 segundos de coleta. Ajustar o relógio do Windows não altera o tempo percorrido. Ao importar, a análise fica temporária se a viagem estiver fora das 30 mais recentes ou tiver terminado há mais de 30 dias. O limite considera todos os perfis. O arquivo original permanece intacto.

A tela **Viagem** serve para entender quanto um trajeto custou e por quê, sem precisar montar painel nem escolher parâmetros.

1. Conecte no carro, abra **Viagem** e aperte **Iniciar viagem** ao sair. O programa passa a ler sozinho o que a análise precisa, inclusive a tensão da bateria (assim o resumo da viagem sempre consegue dizer se o alternador está carregando), e guarda uma linha por segundo. Pode usar as outras telas à vontade: a etiqueta **Viagem**, no alto, mostra que ela está contando, e um clique traz de volta a esta tela. Se fechar o programa sem encerrar a viagem e conectar de novo em até 12 horas, ela continua, e um aviso conta isso. Se trocar o perfil do carro, a coleta pausa e continua quando você voltar ao perfil original. O intervalo pausado fica fora da análise.
2. Ao chegar, aperte **Encerrar viagem**. A distância, o tempo, o consumo e o custo aparecem no alto da tela e a análise completa abre logo abaixo. Ao concluir no botão, ela entra em **Viagens iniciadas manualmente ou importadas** se houver pelo menos 60 amostras (cerca de um minuto de dados).
3. A análise começa pelos números. Se faltar o preço do combustível, o campo aparece ali mesmo e o custo é calculado na hora. No fim da página, dê um nome e uma anotação, se quiser (ex.: "Ida para a praia", "ar-condicionado ligado").

**Qual usar?** **Viagem** para saber quanto um trajeto gastou e custou; **Gravação** para investigar um defeito ou guardar todas as leituras; **resumo automático** para acompanhar o dia a dia sem apertar nada; **Trip A e Trip B** para medir de um ponto a outro, como de um abastecimento ao próximo. Cada tela traz essa frase no começo.

Se o salvamento falhar durante a viagem, aparece um aviso na janela. O programa mantém as amostras na memória para a próxima tentativa. Ao fechar normalmente, ele espera o salvamento. Em caso de falha, escolha **Tentar salvar novamente** ou **Manter aberto**.

O que a análise mostra:

- **Números principais**: distância, tempo com o motor ligado, litros, consumo médio, custo na moeda da região (com o preço informado ali ou em Configurações), a mesma viagem com gasolina e com etanol (flex), velocidade média e máxima e a comparação com a média do carro (do histórico, com o mesmo combustível, a partir de 3 viagens e 20 km). A cobertura do consumo é medida em **tempo com o motor ligado**, não em distância: se a leitura faltou durante parte da viagem (inclusive parado em marcha lenta), litros e custo ganham **(parcial)** e um aviso, e ficam de fora da comparação entre viagens; se quase nada foi lido, não aparecem. Uma vazão igual a zero (corte de combustível) conta como leitura; só a falta de valor conta como lacuna.
- **O que a viagem mostra**: dicas em português simples, por exemplo tempo parado com o motor ligado, consumo pior acima de 110 km/h, acelerações fortes, rotação alta, motor frio e mistura fora do normal.
- **Onde o combustível foi gasto**: parado com o motor ligado, cidade (até 60 km/h) e estrada (acima de 60 km/h), com tempo, distância, litros e consumo de cada parte.
- **Consumo por faixa de velocidade**: uma barra para cada faixa de 10 km/h; a verde é a mais econômica.
- **Jeito de dirigir**: acelerações e freadas fortes, tempo em rotação alta e tempo desacelerando engatado (freio-motor, quando a injeção corta o combustível).
- **Motor e mistura**: temperatura na saída, tempo para esquentar, quanto foi gasto com o motor frio, temperatura máxima e a correção média da mistura com o motor quente.
- **Gráficos**: velocidade, consumo minuto a minuto e temperatura do motor.

Botões: **Relatório (PDF)** (botão *Salvar PDF*: você escolhe onde guardar e o arquivo é gravado na hora; *Imprimir* continua disponível), **Planilha (CSV)** (dados segundo a segundo; em português com `;` e vírgula decimal) e **Copiar imagem** (para o WhatsApp).

**Cortar a viagem**: na análise, abra **Cortar a viagem**, escolha um trecho com os controles **Início** e **Fim** (o trecho aparece destacado no gráfico da velocidade) e clique em **Manter só este trecho** (analisa só ele) ou **Tirar este trecho** (deixa de fora, por exemplo, a parada no posto). As partes cortadas ficam cinza no gráfico; **Desfazer cortes** volta à viagem inteira, porque os dados originais continuam guardados. Relatório, planilha e imagem seguem os cortes.

**Comparar duas viagens**: na lista **Viagens iniciadas manualmente ou importadas**, marque duas viagens e clique em **Comparar as duas marcadas**. A tabela mostra os números lado a lado (consumo, custo por km, tempo parado, cidade e estrada, acelerações fortes a cada 100 km, rotação alta, freio-motor, motor frio, mistura) e qual foi melhor em cada um. A segunda tabela mostra o rendimento em cada faixa de velocidade. As duas tabelas informam a cobertura dos dados de consumo. Se a cobertura for insuficiente em uma das viagens, o rendimento do trecho medido aparece sem indicação de vencedor.

**Checagem antes da estrada**: com o carro conectado, o botão ao lado de **Iniciar viagem** confere em uns 10 segundos os códigos de falha, a luz de injeção, a bateria (motor desligado e ignição ligada: 12,2 V ou mais é carregada) ou o alternador (motor ligado: 13,2 a 15,0 V; 12,6 a 13,2 V também é normal em carros com carga inteligente; logo depois da partida ele espera uns 20 s, porque o alternador repõe a carga da partida perto de 15 V) e a temperatura do motor (108 °C ou mais: atenção; 115 °C ou mais: problema). Os limites são os mesmos em todas as telas: diagnóstico ao vivo, teste da bateria, pré-compra e esta checagem. É a mesma checagem que roda sozinha ao conectar (veja *Checagem rápida ao conectar*); o último resultado do carro conectado aparece aqui também. Cada item aparece como ✓ certo, ! atenção, ✗ problema ou ? não lido. Só lê, não altera nada. O OBD2 não vê pneus, óleo, água, freios e luzes: confira por fora também.

**Analisar uma gravação** abre um arquivo `.json` salvo em **Gravações e relatórios** e analisa como uma viagem, usando o combustível e a calibração guardados no início da gravação.

Cuidados: deixe o notebook na tomada do carro e com a tampa aberta (ou configure o Windows para não suspender ao fechar a tampa). O que for rodado com o programa parado ou sem conexão fica fora da conta. Se o programa fechar no meio, a viagem continua quando ele abrir de novo. O consumo fica mais certo depois da calibração no posto (**Tanque cheio** / **Abasteci**). As viagens ficam guardadas no computador, dentro da pasta de dados do programa (na versão portátil, em `OBD2-Scanner-dados`).

## 6f. Checagem pré-compra

A tela **Checagem pré-compra** ajuda a olhar um carro usado antes de comprar. Ela junta as leituras que revelam um carro "maquiado" para a venda e termina com um semáforo: **verde** (nada de errado no que o OBD vê), **amarelo** (pontos de atenção) ou **vermelho** (problemas). O que o carro não responde aparece como **Não verificado**, nunca como verde. Se a conexão mudar durante a checagem, inicie outra ou consulte o resultado parcial do carro anterior. A avaliação guardada fica ligada ao **chassi do carro avaliado**. Você pode concluir a checagem e ver o resultado sem salvar. Para guardar, informe ou leia um chassi válido e permita a gravação dos dados da conexão. Se comprar o carro, **Comprei este carro** (na lista de avaliações) cria o perfil dele com esse chassi.

1. **Dados do carro**: um apelido, o chassi (VIN) do documento e a quilometragem do painel. Tudo opcional, mas o chassi e a quilometragem permitem duas conferências importantes.
2. **Motor desligado** (ignição ligada): o programa lê o chassi gravado na central, os códigos (confirmados, pendentes e permanentes), os autotestes de prontidão, os contadores desde a última limpeza de códigos, os km rodados com a luz de injeção acesa, o hodômetro (quando o carro informa), a bateria em repouso, a temperatura da água e o chassi gravado em cada central. Água acima de 50 °C antes da partida deixa o item **Partida a frio** amarelo: o motor já estava quente quando você chegou, e isso esconde partida difícil, marcha lenta irregular no frio e fumaça. Se puder, volte outro dia e peça para não ligar o carro antes.
3. **Partida e marcha lenta**: dê a partida quando o programa pedir e deixe 3 minutos em marcha lenta. Ele mede a queda de tensão na partida, o alternador, a mistura de combustível e os alertas da interpretação automática; no fim, lê os testes da central (Modo 06) e os códigos de novo. Momentos com o carro andando ficam fora da conta da mistura. Um alternador entre 12,6 e 13,2 V em marcha lenta fica **verde** com uma nota: é o que fazem de propósito os carros com carga inteligente quando a bateria está cheia. No modo de demonstração, o carro virtual fica parado em marcha lenta durante esta etapa.
4. **Volta de teste** (opcional): o programa grava a volta e analisa a gravação como qualquer outra. Quem dirige não mexe no computador. Se a conexão cair ou o carro for desligado no meio, a gravação continua valendo: toque em **Terminar a volta** do mesmo jeito.
5. **Resultado**: no topo, o semáforo, **Pergunte ao vendedor** (até cinco itens com problema ou atenção) e **Negociar, seguir ou desistir**, com o próximo passo. Embaixo, cada item explicado: os com problema ou atenção ficam abertos e os demais (verdes e não verificados) ficam recolhidos em uma linha por grupo, que abre com um clique; **Relatório (PDF)** e a checagem salva no histórico. No início da tela, marque dois ou três carros para comparar lado a lado.

Ao abrir o relatório pelo resultado ou pelo histórico, a opção de **Privacidade** das Configurações vale para a prévia, a impressão e os arquivos HTML e PDF. Em **Privado**, o relatório omite o apelido e os números dos chassis. Você ainda pode consultar esses dados na avaliação dentro do programa. Em **Tudo liberado**, o relatório inclui o apelido e os números disponíveis. O nome de arquivo sugerido usa a data e a hora da exportação. Se mudar a privacidade antes de terminar de salvar, reabra o relatório e salve de novo.

| Sinal | O que quer dizer |
| --- | --- |
| Poucos km, aquecimentos ou horas desde a última limpeza (menos de 300 km, 10 aquecimentos ou 8 h) | Códigos apagados ou bateria desligada há pouco tempo. Pode ser inocente; pergunte ao vendedor. |
| 2 ou mais autotestes incompletos | Mesmo sinal: os autotestes recomeçam quando os códigos são apagados. Um incompleto sozinho é comum. |
| Código permanente sem o código confirmado igual | Os códigos foram apagados, mas o defeito continua (vermelho). |
| Km com a luz de injeção acesa | Um defeito ficou sem conserto por um tempo. |
| Chassi da central diferente do documento | Confira o chassi digitado contra o documento. Se a divergência persistir, investigue a origem (vermelho). Divergência em outra central recebe atenção (amarelo). |
| Hodômetro da central diferente do painel (mais de 50 km ou 2 %) | Quilometragem alterada ou painel trocado (vermelho). Só funciona nos carros que informam o hodômetro. |
| Bateria, partida e alternador | Mesmos limites do teste guiado de bateria. |
| Mistura em marcha lenta (correção curta + longa) | Até ±10 % normal, até ±20 % atenção, acima disso problema. |

**Limites:** a maioria dos carros não informa o hodômetro real; o OBD comum vê basicamente o motor e às vezes o câmbio (airbag, ABS e carroceria ficam de fora); batidas, enchente e leilão não ficam nas centrais. Sempre consulte a placa, faça vistoria cautelar e leve a um mecânico de confiança.

## 6b. Testes de desempenho

Abra **Testes de desempenho** e dirija: o programa reconhece sozinho cada teste e guarda o resultado (tempo, distância e aceleração média):

| Teste | Como fazer | Quando começa e termina |
| --- | --- | --- |
| 0–100 km/h | Pare o carro meio segundo e acelere. | Começa no instante em que o carro sai do lugar (não conta o tempo de reação); termina ao cruzar 100 km/h. |
| 100–0 km/h | Passe de 100 km/h e freie até parar. | Começa ao cruzar 100 km/h freando; termina quando o carro para. Mostra a distância de frenagem. |
| 40–80 e 80–120 km/h | Mantenha velocidade constante perto da inicial (até 8 km/h abaixo ou 2 km/h acima, variando no máximo 4 km/h) por 2 segundos e então acelere fundo. | Começa ao cruzar a velocidade inicial (ou na própria acelerada, se você já estava nela); termina ao cruzar a final. |

Por que a retomada exige velocidade constante antes: numa ultrapassagem de verdade o carro está "embalado" numa marcha longa e o motor em giro baixo. Se a medição valesse quando a velocidade só passa por 40 ou 80 km/h no meio de uma acelerada que já vinha de antes, o câmbio já estaria numa marcha mais curta, o motor em giro alto e, nos motores turbo, a pressão do turbo já cheia, e o tempo sairia irrealmente curto. Por isso uma mesma acelerada de 35 a 120 km/h conta só o 40–80.

Um teste por vez: marque **Fazer esta prova** no cartão da prova que vai fazer (0–100 vem escolhido de início). Só ela fica ativa; as outras ficam apagadas e não medem nada. Trocar de prova descarta uma medição em andamento. A escolha fica salva por carro (perfil). Trocar de carro interrompe a prova e carrega a escolha e os resultados do outro carro. Renomear o mesmo carro mantém a prova em andamento.

O programa mostra o motivo do descarte, por exemplo se a velocidade muda no sentido contrário, deixa de avançar por três segundos ou faltam leituras. Ele estima o cruzamento das velocidades entre duas amostras e mostra a frequência real de leitura da velocidade. Com poucas leituras, o tempo é aproximado.

No modo normal, a velocidade, a rotação, o acelerador, a pressão do coletor (turbo), a carga e, no Onix, as pressões do turbo da montadora são lidos em toda leitura; os outros sensores selecionados continuam sendo lidos em rodízio. **Modo preciso para uma prova** lê só a velocidade. Aperte antes da manobra. Se a prova não começar em 45 segundos, as outras leituras voltam. Elas também voltam quando a prova termina ou é descartada, quando você cancela ou quando sai da tela. Uma gravação ativa conserva a velocidade e marca a interrupção dos demais sensores. **Faça testes só em local fechado e seguro, nunca em via pública.** Ao reproduzir uma gravação, o programa também pode estimar a prova com as leituras de velocidade disponíveis.

## 6c. Testes guiados

A tela **Testes guiados** faz verificações passo a passo e mostra o resultado como uma indicação (Bom, Atenção, Problema provável). O programa avança sozinho conforme percebe o que você fez; os botões **Pular etapa** e **Recomeçar** ficam embaixo. O último resultado dos testes de bateria e de sondas fica na tela até você fechar o programa, mesmo que você saia dela, só para o carro em que foi medido; **Copiar imagem** leva o resultado para o mecânico.

Aberto pelo botão de um problema do alternador (**Testar bateria e alternador** ou **Conferir**), o teste de bateria começa pela etapa do alternador, porque o motor já está ligado, e deixa o repouso e a partida para depois.

**Bateria e alternador** (precisa do carro conectado, não funciona com gravação):

| Etapa | O que fazer | Como o programa avalia |
| --- | --- | --- |
| 1. Bateria em repouso | Ignição desligada, motor desligado: o adaptador mede a bateria sozinho pela tomada OBD (comando ATRV), sem nada puxando corrente. Se o adaptador apagar sem a ignição, **Medir com a ignição ligada** mede com a chave ligada. | Mediana de 3 s de tensão estável. 12,4 V ou mais: boa; 12,0 a 12,4 V: carga baixa; menos de 12,0 V: descarregada. Com a ignição ligada as centrais puxam corrente e os limites ficam 0,2 V menores (12,2 e 11,8 V); o mesmo vale quando a tensão vem da central do motor. Acima de 12,9 V avisa que é "carga de superfície" da última viagem. |
| 2. Partida | Ligue a ignição e dê a partida. | Menor tensão enquanto o motor de partida gira. 10,0 V ou mais: boa; 9,6 a 10,0 V: desgaste; menos de 9,6 V: perdendo força. Se a queda não foi vista, a etapa termina sozinha quando a rotação mostra o motor funcionando (não é preciso tocar em **Pular**). |
| 3. Alternador | Marcha lenta; depois faróis ligados e perto de 2.000 rpm. | 13,2 a 15,0 V: normal; 12,6 a 13,2 V: normal com observação (muitos carros novos ficam aí de propósito, por terem carga inteligente); abaixo de 12,6 V: não carrega; acima de 15,0 V: atenção; acima de 15,5 V: regulador com defeito. |

A tensão vem do próprio adaptador (comando `ATRV`, medida no pino 16, ligado direto na bateria). O programa lê a rotação em repouso e nas duas medições do alternador. Na partida, lê primeiro só a tensão para captar a queda e acrescenta a rotação após 5 segundos se a queda não aparecer. Com a ignição desligada, quando o carro não informa a rotação, confirme na tela que o motor e a ignição estão desligados. Se medir com a ignição ligada, aguarde a leitura de 0 rpm. Muitos adaptadores simples reiniciam na partida porque a tensão cai também para eles: nesse caso a etapa da partida fica sem valor e o programa explica o motivo. Adaptadores diferem em 0,1 a 0,3 V, então use o resultado como indicação; para um laudo, faça um teste de carga num eletricista. No modo de demonstração, botões na própria tela desligam e dão partida no motor virtual.

A medição em repouso e as duas do alternador reiniciam após uma interrupção da conexão ou um intervalo acima de 1,5 segundo entre leituras de tensão. A tela mostra o motivo.

Na etapa do alternador, o programa registra a tensão em marcha lenta e em rotação elevada. Ao testar um carro real, confira se os faróis estão ligados durante a medição em rotação elevada. Na demonstração, aguarde o motor virtual variar a rotação sozinho.

**Sondas e catalisador** (funciona também com uma gravação reproduzida):

1. Rode uns 10 minutos para o catalisador esquentar e pare o carro em lugar aberto.
2. Com o líquido de arrefecimento a pelo menos 80 °C, acelere e segure entre 2.000 e 3.000 rpm por 20 segundos. Em marcha lenta até uma sonda boa oscila devagar, por isso o teste é feito mais alto.
3. O gráfico mostra as duas sondas sobrepostas e o resultado aparece sozinho.

O resultado mostra quantas leituras cada sonda forneceu e a frequência de cada uma. O teste precisa confirmar a temperatura ao longo da medição. Cada sonda precisa fornecer pelo menos 10 leituras, sem lacunas maiores que 2,5 segundos durante a janela. Para avaliar oscilações, a sonda de banda estreita precisa de ao menos 4 leituras por segundo e intervalos de até 0,75 segundo entre leituras. Se faltarem dados, a tela mostra a condição inconclusiva. Com amostragem suficiente da sonda da frente, ela ainda pode ser avaliada quando faltarem dados da traseira.

| O que o programa vê | Indicação |
| --- | --- |
| Sonda da frente oscila entre pobre e rico; a de trás fica estável | Catalisador funcionando |
| A sonda de trás oscila quase tanto quanto a da frente (copia a da frente) | Catalisador com baixa eficiência (o caso do código P0420) |
| Sonda da frente quase parada (pobre, rica ou no meio) | Problema de mistura ou sonda; aí o catalisador não pode ser avaliado |
| Sonda de trás baixa e parada | Vazamento no escapamento ou sonda com defeito, não necessariamente o catalisador |

O programa conta quantas vezes cada sonda cruza o meio da escala (com uma margem, para o ruído não contar) e compara o tamanho da oscilação das duas, em vez de exigir uma faixa fixa de tensão. Carros com sonda de banda larga na frente (lê o fator lambda, perto de 1,00) têm só a sonda de trás avaliada. Embaixo, a tela mostra o **monitor do catalisador** e os **km desde que os códigos foram apagados**: são o melhor sinal de que alguém apagou um defeito antes de vender o carro. Os testes da própria central (Modo 06) são mais confiáveis que o gráfico, porque a sonda responde em milissegundos, mais rápido do que o adaptador consegue ler.

**Mapa de correção de combustível** (funciona também com uma gravação reproduzida):

O mapa mostra a correção total que a central aplica na mistura (curto prazo + longo prazo) em 9 faixas: 3 de rotação (abaixo de 1.300, 1.300 a 2.500 e acima de 2.500 rpm) por 3 de carga (abaixo de 30%, 30 a 60% e acima de 60%). Ele se preenche sozinho enquanto você dirige, mesmo fora desta tela, porque o painel ao vivo já lê esses valores. Com o mapa aberto, uma **Viagem** ou o **Computador de bordo** continuam contando. Os outros testes guiados são com o carro parado e leem só os próprios valores: se houver uma viagem em andamento, o programa avisa. Cada faixa mostra a média depois de 20 segundos de leituras nela (pelo menos 10 leituras), para um pulo rápido da correção não virar diagnóstico: verde até ±10%, amarelo de 10 a 20%, vermelho acima de 20%.

Só contam as leituras em **malha fechada** (PID 03, quando a central corrige a mistura usando a sonda). Com o motor frio, o acelerador no fundo ou em desaceleração a correção fica parada e estragaria as médias. Se o carro não informa a malha, o programa usa só leituras com o motor acima de 70 °C.

| Padrão | Indicação |
| --- | --- |
| Pobre (positivo) só em marcha lenta, normal com carga | Entrada falsa de ar (mangueira de vácuo, junta do coletor, respiro do óleo). Em motores com sensor MAP, comuns nos flex, o sinal é mais fraco. |
| Pobre só com carga alta | Falta de combustível quando o motor pede mais (bomba fraca, filtro entupido, bicos sujos). |
| Pobre em tudo | Flex ainda aprendendo a mistura depois de abastecer, combustível ruim, sensor de ar sujo, pressão baixa, vazamento no escapamento antes da sonda. |
| Rica (negativo) só em marcha lenta | Válvula do cânister presa aberta, bico pingando. |
| Rica em tudo | Bico vazando, pressão de combustível alta, sonda com leitura errada, combustível no óleo. |

## 6d. Interpretação automática

O quadro **Interpretação dos dados** do painel analisa sozinho os parâmetros que estão sendo lidos e mostra **indícios**, sempre com o que verificar. Não é diagnóstico: é uma pista para levar ao mecânico ou conferir. Nos primeiros 30 segundos de leitura ele mostra **Ainda avaliando**, porque algumas conferências precisam desse tempo; e enquanto um alerta estiver ativo ele diz qual valor está fora do limite, em vez de dizer que está tudo normal. Quando o programa tem como confirmar o indício, aparece nele o botão **Conferir**, que abre o teste guiado ou o painel certo (por exemplo, **Bateria e alternador** ou **Arrefecimento**).

Para evitar alarme falso, cada regra:

- só usa parâmetros que o carro informa e que estão no painel agora (um valor sem atualização há mais de 5 s é ignorado);
- ignora leituras impossíveis, que só uma resposta com defeito dá: rotação de 16.383 rpm (o topo da escala) e tensão de 0 V;
- só vale nas condições certas: mistura e sondas com motor quente, em malha fechada e fora do corte de combustível na desaceleração; marcha lenta com motor quente, carro parado e pé fora do acelerador; carga do alternador só 20 s depois da partida;
- precisa se repetir por alguns segundos antes de aparecer (uma leitura estranha sozinha não conta);
- some só quando o valor volta com folga (por exemplo, a mistura pobre aparece acima de +10% e some abaixo de +8%), para não ficar piscando;
- compara sensores entre si só depois de 3 min de motor ligado (o sensor de temperatura externa, no para-choque, esquenta no sol e engana logo depois da partida).

### Causas possíveis (hipóteses)

Quase todo indício pode ter mais de uma causa. Por isso, embaixo dele aparece **Causa incerta: N hipóteses**: clique para ver a lista, **da mais provável para a menos provável**, cada uma com o que verificar. Quando há mais de uma, o programa avisa que **não dá para cravar a causa só com esses dados**; a ordem é só a frequência com que cada causa costuma aparecer, ajustada pelo que os outros parâmetros mostram. Esses ajustes aparecem como pistas acima da lista, por exemplo:

- **Mistura pobre só em marcha lenta** (e normal andando): sobe a entrada falsa de ar. **Pobre que piora andando:** sobe a falta de combustível (bomba, filtro) e o sensor de ar.
- **Mistura rica só em marcha lenta:** sobem cânister, combustível no óleo e bico pingando. **Rica com o cânister sendo purgado:** pode ser normal em dia quente ou com tanque cheio.
- **Um banco só** (motor em V): a causa deve estar daquele lado. **Os dois bancos iguais:** algo que eles compartilham.
- **Superaquecimento parado** no trânsito: a ventoinha é a primeira suspeita. **Andando**, com vento no radiador: nível, válvula termostática e bomba.
- **Tensão baixa em marcha lenta que sobe acelerando:** alternador cansado ou muito consumo, mais que alternador morto.
- **Marcha lenta alta ou irregular junto com mistura pobre:** reforça a entrada falsa de ar.
- **Sonda lambda parada:** parada em pobre, em rico ou no meio (sonda fria) aponta causas diferentes.

Nos indícios de bateria e alternador sempre aparece também o **erro de medida**: o adaptador mede no conector OBD e alguns clones erram alguns décimos de volt; confirme com um multímetro nos polos da bateria. Os relatórios (gravação e pré-compra) trazem as mesmas hipóteses.

| Indício | Quando aparece | Parâmetros usados |
| --- | --- | --- |
| Superaquecimento | Motor ligado: 115 °C ou mais por 5 s (crítico); 108 °C ou mais por 10 s (atenção). Até 105 °C é normal em muitos carros parados no trânsito. Com o motor desligado a temperatura sobe um pouco por alguns minutos (normal) e não gera aviso. Sem a rotação, o motor conta como desligado quando a carga fica em 0% com o carro parado ou o tempo de motor ligado está em zero; se nada disso é lido, o aviso continua valendo. | Temp. motor, rotação (ou carga, tempo de motor ligado) |
| Válvula termostática aberta | Abaixo de 70 °C depois de 15 min ligado, ou temperatura que cai abaixo de 75 °C andando acima de 40 km/h depois de ter passado de 85 °C. | Temp. motor, velocidade, tempo ligado |
| Sensor de temperatura com defeito | Marca −40 °C (fio solto), 140 °C ou mais (curto: a água ferveria antes) ou fica 10 °C abaixo da temperatura externa com o motor ligado há 3 min. | Temp. motor, temp. ambiente |
| Sensor de temperatura do ar com defeito | Marca −40 °C (fio solto) ou fica 15 °C abaixo da temperatura externa com o motor ligado há 3 min. | Temp. do ar, temp. ambiente |
| Mistura pobre ou rica | Correção total (média do curto prazo em 10 s + longo prazo) acima de ±10% (informação) ou ±20% (atenção), com motor quente há pelo menos 1 min e em malha fechada. Em carro flex, logo após trocar de combustível pode ser só o aprendizado. | STFT, LTFT, malha, rotação, carga |
| Bateria e alternador | Motor desligado (com a ignição ligada, porque a central responde): abaixo de 11,8 V (fraca) ou de 12,2 V (parcial). Na partida: queda abaixo de 9,6 V. Motor ligado: abaixo de 12,6 V por 20 s (não carrega), 12,6–13,2 V (pode ser carga inteligente), acima de 15,0 V por 30 s ou de 15,5 V por 10 s (regulador; carros que recuperam energia na frenagem passam de 15 V por alguns segundos de propósito). Sem a rotação no painel não há avaliação, porque não dá para saber se o motor está ligado. | Tensão, rotação |
| Marcha lenta alta, baixa ou irregular | Motor quente e carro parado: acima de 1.150 rpm ou abaixo de 500 rpm por 10 s, ou rotação pulando para cima e para baixo (mais de 250 rpm) em 15 s. Um degrau só, como o do ar-condicionado ligando, não conta, nem acelerar parado (acima de 1.800 rpm). A rotação alta só conta com carga do motor abaixo de 35% (híbrido carregando a bateria não é marcha lenta alta). | Rotação, velocidade, borboleta |
| Vácuo fraco em marcha lenta | Pressão do coletor acima de 70% da externa por 15 s. Só em motor a gasolina/etanol (o programa reconhece pela correção de combustível ou pela sonda lambda sendo lidas): motor diesel não tem vácuo. | MAP, pressão barométrica |
| Sensor MAP incoerente | Motor desligado há 60 s e MAP diferente da pressão externa em mais de 10 kPa por 10 s (logo depois de desligar, o coletor ainda guarda vácuo). | MAP, pressão barométrica |
| Sensor MAF sem sinal | Menos de 0,5 g/s com o motor acima de 600 rpm. | MAF, rotação |
| Ar de admissão quente | Andando acima de 40 km/h por 30 s e ar 30 °C acima do externo (ou acima de 65 °C sem temp. externa). Parado, ar quente é normal. | Temp. do ar, temp. ambiente, velocidade |
| Sonda lambda parada | Sonda dianteira variando menos de 0,3 V em 20 s, motor quente, malha fechada. | Sonda B1S1 |
| Catalisador fraco | Rotação estável, motor quente há 5 min: a sonda traseira cruza o meio da escala pelo menos 70% das vezes que a dianteira. Uma janela de 20 s só informa; vira alerta quando outra janela, separada, mostra o mesmo. | Sondas B1S1 e B1S2 |
| Sonda traseira parada em pobre | Abaixo de 0,2 V por 1 min enquanto a dianteira oscila normal, motor quente há 5 min e sem corte de combustível nos últimos 100 s (depois do corte o catalisador fica cheio de oxigênio por um tempo). | Sondas B1S1 e B1S2 |
| Catalisador muito quente | Acima de 950 °C por 10 s. Perto de 900 °C pode ser normal com carga alta por muito tempo, e em muitos carros esse valor é calculado pela central. | Temp. do catalisador |
| Sem sinal de velocidade | Motor acima de 1.800 rpm e com carga acima de 40% por 30 s, mas velocidade 0 km/h. Acelerar parado em ponto morto dá carga baixa e não conta. Híbrido carregando a bateria e diesel regenerando o filtro de partículas (DPF) também forçam o motor parados: se o carro informa o pedal do acelerador, ele precisa estar pisado; sem o pedal, a rotação precisa variar e carros que mostram bateria híbrida ou DPF não são avaliados. | Velocidade, rotação, carga, pedal |

Quando a regra deixa de valer por um instante (uma acelerada, uma freada), o último resultado de mistura, marcha lenta e catalisador continua na tela enquanto o motor estiver ligado.

## 6e. Gráficos

Na tela **Gráficos**, cada parâmetro ganha um gráfico próprio, todos com o mesmo eixo de tempo sincronizado. Você também pode ativar o modo **Sobrepor** para desenhar vários parâmetros no mesmo quadro e comparar curvas juntas.

Com o veículo conectado, use **Iniciar leitura** se ainda não houver coleta. Se a leitura foi pausada, os gráficos mostram o histórico disponível e oferecem **Retomar leitura**. **Congelar** segura apenas a imagem dos gráficos para você examinar os valores.

- **Predefinições:** um clique escolhe um grupo pronto: **Do painel** (os mesmos do Painel ao vivo), **Mistura (injeção)**, **Temperaturas**, **Elétrica**, **Consumo**, **Aceleração** e **Turbo**. Só entra o que o carro informa. Acione a predefinição ativa de novo para voltar a **Do painel**. Ao abrir uma gravação, o segundo acionamento volta aos quatro primeiros sinais disponíveis.
- **Escolher parâmetros:** abre a lista completa, por categoria e com busca. Dá para escolher qualquer parâmetro que o carro informa, mesmo que não esteja no Painel: o programa passa a lê-lo também (e ele entra nas gravações). Para tirar um gráfico, clique no nome dele (com ✕).
- **Calculados pelo programa:** o consumo instantâneo em **L/h** e em **km/L** (ou L/100 km / mpg, conforme as Unidades) não vem do carro: é calculado como no computador de bordo e pode ser desenhado como qualquer outro parâmetro.
- Quanto mais parâmetros lidos, mais devagar cada um atualiza.
- Ao vivo, cada parâmetro guarda as últimas 6.000 leituras. Em **Tudo**, quando as mais antigas saem, um aviso diz quantos minutos aparecem; para ver a viagem inteira, grave e abra a gravação.

Com uma gravação aberta, a lista mostra os parâmetros que existem nela, mais os calculados a partir deles. O cabeçalho mostra a duração e o trecho visível, com os **marcadores na timeline** exibidos sobre o eixo de tempo. Arraste sobre um gráfico ou escolha uma **Janela de tempo** para ajustar todos juntos. Use **Trecho anterior**, **Próximo trecho** e **Ver gravação inteira** para navegar. As pausas longas e as ausências de leitura aparecem como espaços na curva na resolução do gráfico.

Em **L/100 km**, a tabela de consumo converte cada leitura válida antes de calcular a média, os percentis e o desvio. A média das leituras pode diferir do consumo da viagem, calculado pelo combustível total e pela distância percorrida.

Para **Exportar trecho**, abra a gravação do **Histórico** em **Gráficos**, selecione o intervalo e abra **Marcar e exportar trecho**, abaixo dos botões de janela. Você pode visualizar arquivos JSON externos, mas a exportação de trechos fica desativada.

## 7. Testes da central (Modo 06)

Em **Códigos de falha → Testes da central**, clique em **Ler testes**. Cada linha é um autoteste da central com o valor medido e os limites aceitos. Um teste **reprovado** costuma indicar o componente com problema antes mesmo de aparecer um código de falha. Um teste **não concluído** (valor e limites zerados) ainda não rodou. Isso pode acontecer logo depois de apagar os códigos ou desligar a bateria. O resumo calcula as aprovações e reprovações entre os testes concluídos e mostra os pendentes em uma contagem separada. Embaixo dos limites, uma linha com um ponto mostra onde o valor ficou entre o mínimo e o máximo (sem a linha quando o teste só tem limite mínimo). Um teste aprovado a menos de 10% de um limite ganha a etiqueta **Perto do limite** e entra na contagem acima da tabela: vale ler de novo daqui a algumas semanas, porque um valor que se aproxima do limite costuma indicar desgaste antes de virar código. Limite "aberto" (o menor ou o maior número que a central consegue mandar) não conta, então zero falhas de combustão nunca aparece como perto do limite. Disponível em carros com rede CAN (a maioria a partir de 2008–2010).

Acima da tabela, **O que os testes indicam** resume os padrões conhecidos, sempre como indício:

| Indício | Quando aparece |
| --- | --- |
| Falha de combustão em um cilindro | Um cilindro com contagem de falhas (média ponderada dos últimos 10 ciclos de condução ≥ 5 ou contagem do ciclo atual ou mais recente ≥ 10) pelo menos 3 vezes maior que a dos outros. Aponta vela, bobina, cabo ou bico daquele cilindro. |
| Falha de combustão em vários cilindros | Vários cilindros acima desses números. Aponta algo comum: combustível, pressão, entrada de ar, bobina única. |
| Catalisador reprovado / perto do limite | Teste do catalisador reprovado, ou aprovado a menos de 10% do limite superior (só quando o limite começa em zero). |
| Sonda lambda ou aquecedor reprovado | Algum teste daquela sonda ou do aquecedor dela fora dos limites. |

Como no painel, cada indício traz as **causas possíveis**, da mais provável para a menos provável. Se a central também contou falhas de combustão, o catalisador reprovado põe a **falha de combustão em primeiro lugar**: ela danifica o catalisador e precisa ser resolvida antes de trocá-lo.

Valores sem escala conhecida (marcados com *) não entram nessas conclusões.

## 7a. O que os códigos indicam juntos

Cada código de falha já vem com a descrição. Algumas **combinações** dizem mais que cada código sozinho; quando aparecem, a tela **Códigos de falha** mostra o quadro **O que os códigos indicam juntos**, com as causas possíveis em ordem (como nos indícios do painel). Elas também entram no **Copiar imagem** e no relatório da gravação.

| Combinação | O que indica |
| --- | --- |
| P0171 + P0174 (pobre nos dois bancos) ou P0172 + P0175 (rica nos dois) | Algo comum aos dois lados: entrada de ar, sensor de ar, pressão de combustível. Com código do MAF junto, o MAF sobe na lista. |
| Mistura pobre + falha de combustão | A mistura pobre pode causar as falhas: resolva a mistura antes de trocar velas ou bobinas. |
| P0300 ou falha em vários cilindros | Algo que os cilindros compartilham (combustível, entrada de ar, bobina única, sincronismo). Com código de sincronismo junto, ele sobe na lista. |
| Falha em um cilindro só | Peças daquele cilindro: vela, bobina, bico, compressão. |
| Catalisador (P0420/P0430) + falha, mistura ou sonda | Esses defeitos estragam ou imitam o catalisador: resolva-os antes de trocar o catalisador. |
| Dois ou mais sensores com "circuito alto/baixo" (MAP, temperatura, borboleta, pedal, MAF...) | É raro vários sensores quebrarem juntos: suspeite da alimentação de 5 V que eles dividem (um sensor em curto derruba os outros), do terra ou do chicote. O MAF junto com o sensor de temperatura do ar não conta como dois sensores: muitas vezes são uma peça só, com o mesmo conector. |
| Dois ou mais códigos U (comunicação) | Tensão baixa, bateria desligada há pouco, fiação da rede ou alimentação de um módulo, antes de cada módulo com defeito. |
| P0562/P0563 (tensão do sistema) + outros | Tensão fora do normal faz módulos registrarem códigos sem defeito real: resolva a parte elétrica, apague e veja quais voltam. |
| P0016/P0017/P0018/P0019, dois ou mais | Mais de um comando fora de sincronia: corrente ou correia. Evite rodar até verificar. |
| P0128 + código do sensor de temperatura | O sensor pode ser a causa, não a válvula termostática. |
| Aquecedores de duas ou mais sondas | Fusível ou relé que eles compartilham. |

## 7b. Ler e apagar códigos de falha

Na tela **Códigos de falha**, clique em **Ler códigos**. Eles aparecem em três listas:

- **Confirmados**: falhas que a central confirmou; normalmente acendem a luz de injeção.
- **Pendentes**: detectados uma vez; viram confirmados se o problema se repetir.
- **Permanentes**: só somem sozinhos depois que a central confirma o reparo; não podem ser apagados.

Cada código vem com a descrição em português. Códigos próprios de uma montadora sem fonte confiável aparecem sem descrição inventada, com uma orientação de onde pesquisar. Se houver código confirmado, o programa lê junto o quadro congelado, que é o que a central anotou quando a falha aconteceu, e conta em uma frase no próprio código (por exemplo: "Aconteceu a 80 km/h, com o motor a 3.200 rpm, motor quente (92 °C)"). A tabela com todos os valores fica em **Quadro congelado**; **Ler quadro congelado** consulta de novo. Em **Consultar um código** você digita qualquer código (ex.: P0301) para ver o significado, mesmo sem carro. **Copiar imagem** monta um cartão com os códigos para mandar por WhatsApp.

Quando a central não responde, a lista fica indisponível. O programa só confirma que a lista ficou vazia depois de uma nova leitura válida.

**Apagar códigos** pede confirmação, mostra a lista do que vai ser apagado, com **Copiar imagem antes** para guardar os códigos, e só funciona com o carro parado, o motor desligado e a ignição ligada (veja o [§14](#14-só-leitura-segurança)). Apague só depois do reparo: isso também apaga o quadro congelado e zera os monitores de prontidão.

## 8. Gravar, reproduzir e gerar o relatório

**Gravar:** clique em **Gravar** no Painel ao vivo (o mesmo botão vira **Parar gravação**) ou em **Iniciar gravação** na tela **Gravações e relatórios**. Se a leitura estiver parada ou pausada, ela começa junto com a gravação. Se você pausar a leitura no meio, a gravação fica sem dados até retomar (a tela Gravações e relatórios avisa). A gravação guarda os parâmetros que estão sendo lidos (os do Painel e os escolhidos a mais nos Gráficos) e, junto, uma leitura de diagnóstico no começo e outra no fim (veja *O que a gravação guarda*, em **Arquivos exportados**). Ao iniciar, o programa lê os dados do veículo, os códigos e o Modo 06 por cerca de 2 segundos; nesse tempo os valores ao vivo ficam parados (um aviso aparece na tela). Enquanto grava, **Marcar evento** (ou a tecla **Espaço**) marca o momento de um tranco ou barulho.

Desconectar, confirmar outro veículo ou encerrar uma reconexão sem sucesso fecha a gravação e a deixa pronta para exportar. A gravação é pausada durante a reconexão. Se o chassi não for lido ou mudar, a coleta espera sua confirmação.

**Reproduzir ou inspecionar arquivo externo:** em **Gravações e relatórios → Abrir arquivo externo (JSON)**, escolha um arquivo JSON recebido ou arquivado fora do programa para **Reproduzir gravação**, **Ver nos gráficos** ou **Abrir relatório** sem adicioná-lo ao histórico. O painel, o HUD, os gráficos e a interpretação mostram a gravação como se fosse ao vivo, com pausa, velocidade (até 8×) e barra de posição no topo. A barra mostra o tempo escolhido enquanto você arrasta. Com a barra em foco, as setas pulam um segundo. **Fechar gravação** volta ao normal.

**Ver um exemplo:** em **Conexão → Primeiros passos** ou em **Gravações e relatórios**, o botão **Ver um exemplo** reproduz uma viagem de 4 minutos de um carro fictício, sem carro nem adaptador. Na barra do alto, **Ver o relatório do exemplo** mostra como fica um relatório. É só para ver: nada é salvo, e o exemplo não pode ser exportado nem entra no histórico.

Em **Ver nos gráficos**, ajuste o zoom com **+**, **−** ou **Ctrl + rolagem** sobre o gráfico. Cada nível divide a gravação em janelas iguais. O cabeçalho mostra a janela e seu intervalo. Use **◀** e **▶** ou, com o gráfico em foco, **←** e **→** para trocar de janela. As teclas **1** e **2** movem a janela em 10% da largura. A tabela de cada parâmetro compara a janela visível com a gravação inteira e mostra a quantidade de leituras válidas, mínimo, máximo, média, mediana, desvio padrão populacional e percentis p5 e p95.

Ao abrir uma gravação do **Histórico**, aponte para o instante desejado e aperte **M** com o gráfico em foco ou clique em **Marcar e exportar trecho → Adicionar marcador** para criar marcadores na timeline. O nome é opcional. Use **Salvar esta janela como excerto** ou arraste sobre o gráfico para guardar um intervalo específico como excerto. Clique no marcador ou no excerto para voltar a ele. O histórico guarda os nomes e horários junto da gravação no perfil do carro. Anotar mantém a gravação no histórico, e excluir a gravação ou o veículo também apaga essas anotações.

Ao finalizar uma gravação real, o programa salva os dados brutos imediatamente (`session.json` + `meta.json`) na pasta unificada de **Histórico** e inicia o processamento em segundo plano para gerar o relatório (`report.json`) e o arquivo Markdown v3.0.1 (`COMPLETO_DIRETO.md`: leitura direta com tabela TSV escapada, em blocos de 5 minutos). Se a gravação tiver sido combinada com uma captura do **Modo Desenvolvedor**, os eventos de depuração acompanham a análise. Nos **Gráficos**, também é possível exportar o recorte selecionado diretamente em **`.csv`** ou **`.md`**. O arquivo Markdown respeita a configuração global de **Privacidade** (`Privado` por padrão) e são regenerados automaticamente quando o idioma, o nível de privacidade ou a versão do formato mudam. O histórico mostra a cota usada (limite de 30 dias ou 1 GiB) e oferece ações para copiar ou salvar o arquivo e excluir sessões.

**Monitoramento automático de falhas (`FaultWatch`):** enquanto a leitura está ligada, o programa acompanha periodicamente a luz de injeção (a cada 5 s) e os códigos pendentes (a cada 30 s). Códigos que o carro já tinha ao conectar são ignorados. Se surgir uma falha nova ou um alerta de limite configurado durante uma gravação, o momento vira uma marca (`★`) e um evento dentro da própria gravação, acompanhado de códigos permanentes e quadro congelado quando disponíveis. Na demonstração, **Criar falha nova** (em *Simular falhas de adaptador clone*) testa a detecção em memória sem gravar nada em disco.

Na reprodução, o programa pausa quando chega a uma falha detectada e mostra **Sensores na falha**. Cada valor traz a idade da última amostra disponível até a detecção. Quando o código corresponde, o quadro congelado da central aparece em uma seção própria. Use **Falha anterior**, **Próxima falha** ou os marcadores/checkpoints na timeline dos gráficos para pular entre momentos importantes. **Reproduzir** continua do ponto em que parou. As marcações manuais de arquivos antigos continuam disponíveis. A leitura do adaptador e as gravações em andamento continuam durante a reprodução.

**Relatório:** gerado automaticamente no **Histórico** ao encerrar cada gravação (e também disponível sob demanda para arquivos `.json` externos em **Abrir arquivo externo (JSON) → Abrir relatório**). Detalhes em **Arquivos exportados**, logo abaixo.

## 9. Temas

Em **Configurações** há 8 temas. O **Noturno** (vermelho no preto) não ofusca dirigindo à noite; o **Alto contraste** ajuda sob sol forte ou com baixa visão. Os botões **☀ Dia** e **☾ Noite** no canto de cima de todas as telas trocam para esses dois temas com um clique; clicar de novo no botão ativo volta ao tema escolhido nas Configurações.

## 10. Vários carros (perfis)

Em **Configurações → Veículos (perfis)**, clique em **Novo veículo** para cada carro e informe nome e combustível. Depois da primeira leitura, o perfil mostra como o consumo desse carro é calculado (vazão de combustível, sensor MAF ou sensor MAP). A cilindrada, a eficiência volumétrica (EV) e a opção de motor turbo aparecem em todos os veículos. Informe apenas os dados que souber e clique em **Salvar dados do motor**. O sensor MAP usa a cilindrada e a EV para estimar o consumo. Enquanto faltar um desses dados, o consumo MAP fica indisponível. **Restaurar**, ao lado dos dados do motor, apaga a EV e seu histórico de calibração após confirmação. A cilindrada e as gravações antigas ficam como estavam. Cada perfil tem os seus próprios alertas e resultados de desempenho. Ao conectar, o programa lê o chassi (VIN) e **ativa sozinho** o perfil correspondente. Para um chassi novo, ou um carro que não informa o chassi, ele pergunta **Qual carro é este?**: **criar um perfil** para ele, dizer que é um perfil seu **ainda sem chassi** (como o "Meu carro" antes da primeira conexão, que então guarda o chassi) ou **Não salvar nada desta conexão** (você vê as leituras, mas nada fica guardado). Até a resposta, nada é salvo. Um chassi pertence a um só perfil. Para um carro sem chassi, a central do motor (código de calibração, nome e parâmetros que ela responde) pode sugerir um perfil. Confirme o carro antes de guardar dados. Com um carro conectado, o perfil fica fixo: para trocar na caixa do canto inferior esquerdo ou nas Configurações, desconecte antes. O perfil **Padrão** é só do modo demonstração.

## 10a. Privacidade e histórico unificado

Cada gravação mostra **Abrir relatório** e **Ver nos gráficos**; os outros comandos (reproduzir, exportar, perguntar a uma IA, abrir a pasta, fixar e apagar) ficam em **Ações**. Com o teclado, use Tab e Enter.

Em **Configurações → Privacidade**, a opção começa em **Privado** (recomendado): ela oculta chassi (VIN), nome do perfil do veículo, placa e caminhos locais nos relatórios gerados no app, nos arquivos Markdown e JSON exportados e nos registros de depuração do Modo Desenvolvedor; o que foi ocultado aparece como `[oculto]` (ou `[hidden]` com o programa em inglês). No Privado, o nome sugerido para salvar um arquivo também fica sem o nome do perfil (`OBD2_<tipo>_<data>_<hora>`). Uma gravação `.json` salva no Privado não leva o chassi: ao abri-la de novo, o programa pergunta a qual carro ela pertence. Ao alternar para **Completo**, essas informações voltam a aparecer nos relatórios e novas exportações (os arquivos Markdown do histórico são atualizados sob demanda na próxima abertura ou exportação).

Cada gravação real é guardada em `historico/<uuid>/`, com retenção automática de **30 dias ou 1 GiB** (itens fixados ficam protegidos contra limpeza automática). Um banner em **Gravações e relatórios → Histórico** avisa quando o uso chega a 80% ou 100% da cota. **Excluir** um veículo (somente desconectado) remove todos os seus dados associados — incluindo as gravações e baselines dele no histórico unificado — após confirmação. O chassi de um perfil não pode ser esquecido nem trocado depois de associado.

## 11. Idioma e unidades

O idioma fica em **Configurações → Aparência e idioma** e também na caixa no canto inferior esquerdo da janela. São três:

| Idioma | Unidades que entram junto |
|---|---|
| **Português (Brasil)** | km/h, °C, kPa, km, litros, km/L |
| **English (US)** (inglês dos EUA) | mph, °F, psi, milhas, galões americanos, mpg (EUA), lb·ft |
| **English (Europe)** (inglês britânico, para quem usa o sistema métrico europeu) | km/h, °C, bar, km, litros, L/100 km |

Ao trocar o idioma, a tela inteira muda na hora, sem reiniciar, e as unidades e os combustíveis passam a ser os daquele idioma, mesmo que você tenha mudado alguma unidade antes. Depois é só ajustar o que quiser em **Unidades**. Códigos de falha já lidos são descritos de novo no idioma novo. Os preços de combustível seguem a unidade de volume (por litro ou por galão; o valor guardado é o mesmo, só muda a forma de mostrar) e a moeda da região dos combustíveis.

Em **Configurações → Unidades**, escolha um padrão (**Brasil**, **Europa**, **EUA**, **Reino Unido**) ou cada unidade separadamente: velocidade (km/h ou mph), temperatura (°C ou °F), pressão (kPa, bar ou psi), distância (km ou milhas), volume (litros ou galões), consumo (km/L, L/100 km, mpg) e torque. A troca vale para o painel, mostradores, HUD, gráficos, alertas, computador de bordo, ajuste pelo abastecimento, interpretação dos dados, valores típicos do glossário e relatório. As gravações e os arquivos exportados continuam no sistema métrico, que é o padrão do OBD2.

## 12. Reconexão automática

A checagem rápida desaparece enquanto o programa confirma o carro. Se faltar uma leitura nova, o item fica sem avaliação. Confira os itens e repita a checagem quando a leitura voltar.

**Conectar sozinho ao abrir o programa** (na tela Conexão e em **Configurações → Conexão**) vem desligado. Ligado, o programa tenta uma vez, ao abrir, o último adaptador que funcionou. Se não der certo, ele mostra o motivo e não insiste: conecte quando quiser. Nunca abre a demonstração sozinho.

Com **Reconectar automaticamente se a conexão cair** ligada, o programa tenta voltar por até três minutos, com esperas de 1, 2, 3, 5, 8 e depois 10 segundos. A faixa amarela mostra a tentativa e o tempo até a próxima. A seleção de parâmetros é preservada. Se o adaptador já voltou e a ignição ainda está desligada, o programa procura o carro por até dois minutos, mesmo com a leitura ao vivo pausada. A gravação continua quando o chassi (VIN) confirma o mesmo carro. Se o carro não informa o chassi, o programa pergunta se é o mesmo carro: **Sim** mantém a gravação, a viagem e o perfil; **Não** encerra a gravação e a viagem e pergunta qual carro é este (ou não salvar nada); até a resposta, nada é salvo. A gravação e a coleta de viagem ficam pausadas enquanto a pergunta está aberta. Ao conectar manualmente com uma viagem aberta, a coleta espera a confirmação do veículo. **Parar e desconectar** interrompe a reconexão. **Cancelar**, na tela Conexão, interrompe uma abertura em andamento.

Em USB e Bluetooth clássico, o programa confirma a identidade do adaptador antes de reabrir a COM. Se o Windows mudar o número da porta, o programa procura o mesmo número de série USB ou endereço Bluetooth. Se a identificação estiver ausente ou for ambígua, escolha a porta novamente na tela Conexão. Isso é comum em cabos USB clones sem número de série: a tela Conexão avisa logo ao conectar que a reconexão automática não está disponível com aquele cabo, porque o programa não teria como saber se a porta nova é o mesmo cabo.

**Protocolo lembrado.** Com o protocolo em **Automático** (Opções avançadas), o programa lembra o protocolo que funcionou da última vez com o mesmo adaptador (porta, Bluetooth ou endereço Wi-Fi) e o mesmo perfil de carro. Na conexão seguinte ele pede esse protocolo primeiro e evita a busca automática, que no Onix levava cerca de 6 segundos. Se o carro não responder nesse protocolo (outro carro no mesmo adaptador, por exemplo), o programa volta sozinho à busca automática de sempre. Nada fica gravado no adaptador nem no carro. O modo demonstração não lembra nada.

A tela **Conexão** mostra a abertura do adaptador, a busca do protocolo e a identificação do veículo. Se a identificação falhar, use **Tentar de novo**. O programa aguarda a confirmação do perfil para salvar os dados.

Se aparecer **Adaptador conectado · aguardando o veículo**, o adaptador respondeu, mas a central ainda está sem comunicação. Ligue a ignição. Nos dois primeiros minutos depois de conectar, o programa procura o carro sozinho a cada cinco segundos e conecta assim que a ignição é ligada, sem precisar de clique. Com a leitura ativa, o programa consulta o protocolo conhecido em intervalos de cinco segundos e retoma o painel e a gravação quando recebe uma resposta válida. Na tela Conexão, **Tentar de novo** antecipa essa consulta. Uma falha na comunicação deixa uma lacuna nos gráficos ao vivo.

O total de **amostras válidas por segundo** aparece em **Conexão → Detalhes da conexão** e ao passar o mouse em **Lendo dados**, no alto. Um pedido em CAN pode trazer várias amostras. Rotação e velocidade entram cedo em cada ciclo. A temperatura do motor e do óleo, o nível de combustível e outros parâmetros lentos têm intervalo mínimo de 1 segundo. Para a tensão medida pelo adaptador, o mínimo é 250 ms. Para o teor de etanol, são 5 segundos. Esses intervalos valem mesmo com poucos parâmetros na fila. Os testes guiados dão aos parâmetros do teste a maior frequência que a conexão permite, com o mesmo intervalo para o teor de etanol. Leituras selecionadas que chegam no mesmo pedido são aproveitadas juntas. A taxa efetiva depende do adaptador, da central e dos pedidos na fila.

## 12a. Conexão otimizada (Otimizar agora)

O programa pode aprender a ler os dados mais rápido com **o seu adaptador no seu carro**. Em um teste (Vgate iCar Pro 2S e Chevrolet Onix 2022), a taxa passou de 85 para 119 leituras por segundo.

- **Padrão** usa as leituras habituais. **Otimizado** permite escolher um perfil salvo ou pronto. A escolha vale para o adaptador e o carro conectados e fica salva localmente por perfil. A conexão começa em Padrão e o programa confere a otimização depois de identificar o carro.
- Na primeira conexão de um carro, o programa pergunta se você quer otimizar, só se o carro já estiver parado. Com o carro andando, com uma viagem em andamento ou depois de **Decidir depois**, aparece só um aviso com **Ver opções**: nenhuma janela abre no semáforo.
- **Otimizar agora** oferece o **Teste básico** (cerca de 30 segundos) e o **Teste completo** (cerca de 1 a 2 minutos). O Básico compara o padrão com uma configuração otimizada. O Completo compara o padrão, grupos curtos, uma resposta validada e a combinação em cargas de leitura rápida, mista e ampla. Ele usa o agrupamento e os intervalos do painel ao vivo para medir taxa de leituras, perdas, repetições e a latência de 95% dos pedidos. Mantenha o carro parado e o motor em marcha lenta.
- Ao concluir, o programa salva o perfil e ativa a otimização que passou nos critérios. Caso contrário, o par testado fica no modo padrão. Os dados do Completo podem ser revistos em **Configurações → Conexão otimizada**. Se houver gravação ou viagem em andamento, o programa avisa que ela fica sem dados novos durante o teste. A leitura recomeça com um quadro novo. Cancelar mantém o perfil anterior.
- O aviso **Modo otimizado ativo** ou **Modo padrão** aparece na tela Conexão e nas Configurações.
- **Onix 2022:** quando o painel tem um parâmetro do fabricante do **Chevrolet Onix (Brasil)**, o programa lê tudo (inclusive os parâmetros comuns) pelo endereço da central do motor, sem trocar de endereço a cada volta. No teste em carro, isso levou o painel de 3,5 para cerca de 8,5 voltas por segundo, com o turbo lido em todas as voltas. Não há nada para ligar: se o adaptador recusar esse endereço, o programa volta sozinho ao jeito de sempre.
- **Otimizações prontas** (**Configurações → Conexão otimizada**): perfis medidos em carros reais que vêm com o programa (por enquanto, Vgate iCar Pro 2S + Chevrolet Onix 2022) ou que você importou. **Usar neste carro** liga um deles para o adaptador e o carro conectados; se ele foi medido com outro adaptador ou carro, o programa avisa antes.
- **Selos de confiança:** *Testado por você* (medido neste computador), *Testado por nós* (medido num carro real por quem faz o programa), *Testado por outra pessoa* (veio de um arquivo) e *Não testado* (ninguém mediu num carro real; fica escondido, a menos que você marque para mostrar).
- **Exportar** (ao lado de um perfil seu) salva um arquivo pequeno `.obd2-conexao.json` para usar em outro computador ou mandar a alguém com o mesmo adaptador e carro. Antes de salvar você confere o nome do adaptador, a marca e o modelo, e vê o conteúdo inteiro do arquivo: ele não leva chassi (VIN), nome do perfil, porta nem dados seus.
- **Importar otimização** abre um desses arquivos. Ele é conferido antes de entrar na lista (campos desconhecidos, textos longos ou números fora do normal fazem o arquivo ser recusado) e sempre entra como *Testado por outra pessoa*. O arquivo só tem duas opções de leitura, nunca comandos para o carro ou o adaptador, e nada é enviado pela internet.

É só leitura: nada é gravado no carro nem no adaptador. Ao conectar, o programa confere o perfil com algumas leituras; se o adaptador recusar, se uma resposta vier cortada ou se duas centrais responderem, ele volta sozinho ao modo padrão e explica o motivo. Desligar a ignição ou dar a partida (o carro fica um instante sem responder) não desliga o perfil. O perfil não guarda o chassi (VIN). Repita o teste de vez em quando: o resultado varia um pouco entre um dia e outro.

## 13. Teste do adaptador e centrais do carro

- **Testar compatibilidade do adaptador** (tela **Conexão**, com o adaptador conectado): descobre até qual versão do ELM327 o adaptador funciona de verdade. Clones costumam dizer "v2.1" e funcionar como v1.3. Só usa comandos que leem algo ou que o reinício desfaz; nada é gravado no adaptador.
- **Centrais eletrônicas** (tela **Veículo e prontidão**): lista as centrais que respondem pelo OBD (motor, câmbio, sistema híbrido) e lê a identificação de cada uma (nome, número da peça, fornecedor, versão do software), quando o carro informa. Só leitura. ABS, airbag e carroceria usam endereços próprios de cada fabricante e não aparecem.

## 13a. Norma OBD, combustível e chassi

Na tela **Veículo e prontidão**, depois de **Ler informações**, aparecem também:

- **Norma OBD declarada**: o que a central diz seguir. Carros brasileiros costumam mostrar **OBDBr-1** (2007 a 2010), **OBDBr-2** (a partir de 2010/2011) ou **OBDBr-3** (a partir de 2022). Importados podem mostrar EOBD (Europa) ou OBD-II (EUA). Tudo funciona igual.
- **Combustível informado**: o que a central diz usar. A norma não tem código para carro flex, então um flex pode aparecer como gasolina, etanol ou bicombustível.
- **Dígito verificador** do chassi: só aparece em chassis da América do Norte e da China, onde ele existe. No Brasil a 9ª posição do chassi é um caractere comum.

Detalhes sobre a base de códigos e as particularidades brasileiras: [CARROS-BRASILEIROS.md](CARROS-BRASILEIROS.md).

## 13b. Tela acesa durante a leitura

Enquanto a leitura ao vivo estiver ligada, uma gravação estiver em andamento ou a tela **HUD** estiver aberta, o programa pede ao Windows para não apagar a tela nem suspender o computador. Ao parar, o Windows volta ao normal. Assim a conexão não cai no meio de uma viagem.

## 13c. Documentação

Em **Configurações → Sobre**, confira a versão, o canal da compilação e a revisão curta. **Copiar identificação** reúne esses dados em um texto para colar em um relato de problema. O canal **CI (GitHub Actions)** identifica a compilação usada nos pacotes e a revisão corresponde ao início do commit que aparece nas notas da versão de teste. Um mesmo pacote do CI pode ser usado na versão de teste e na oficial. Compilações locais aparecem como **Local**, com revisão indeterminada. A consulta e a cópia funcionam sem internet.

A tela **Documentação** (no menu, logo abaixo do Glossário) reúne, sem precisar de internet:

- **Início:** atalhos e os **dados do programa** (quantos parâmetros, códigos de falha, tabelas de marcas e fabricantes ele conhece).
- **Como usar** (este manual), **Sobre o projeto**, **Novidades da versão** e as **Regras do projeto** (o que o programa sempre faz e nunca faz).
- **Carros brasileiros**, **Mapa visual** (os diagramas de todas as partes do programa, nas cores do tema), **Fontes e licenças**, **Arquitetura** e o **Guia do código para iniciantes**.

Todos os documentos existem nos três idiomas do programa e aparecem no idioma escolhido em **Configurações → Aparência e idioma** (o inglês da Europa usa a grafia britânica). Use **Ir para a seção…** para pular dentro de um documento. Diagramas largos aparecem encolhidos: clique para ver no tamanho real e de novo para encolher. Também dá para chegar aqui por **Configurações → Sobre → Documentação, fontes e licenças**.

## 13d. Exportação Markdown para IA

Em **Gravações e relatórios → Histórico** (e nos recortes da tela **Gráficos**), você pode exportar suas gravações em formato Markdown (`v3.0.1`), pronto para colar ou anexar na conversa com a IA de sua preferência (Claude, ChatGPT, Gemini...):

1. O arquivo é um só (**Direto**): tabelas TSV escapadas em blocos de 5 minutos, com compressão sem perdas, que a IA lê direto no chat.
2. Escolha a **Privacidade** em **Configurações**. Em **Privado** (padrão), chassi (VIN), nome do perfil e caminhos locais ficam ocultos. Datas, marca, ano e leituras dos sensores permanecem no Markdown.
3. Clique em **Copiar MD** ou **Salvar MD** (`.md`) no histórico ou no recorte de **Gráficos**. O histórico atualiza o Markdown ao copiar ou salvar se os dados da gravação, a privacidade, o idioma ou a versão do formato tiverem mudado.

A opção **Perguntar a uma IA**, no histórico e no relatório da gravação, copia uma pergunta pronta seguida da gravação em Markdown. A pergunta pede que a IA cite medições, aponte lacunas e explique como testar cada hipótese.

Antes de compartilhar, abra o arquivo `.md` que pretende anexar ou cole o texto copiado em um editor de texto. Confira a linha **Privacidade aplicada** no início da gravação e revise o conteúdo que quer compartilhar. Se precisar mudar a privacidade, ajuste a opção em **Configurações** e copie ou salve novamente. Confira o serviço, a conta e a conversa de destino antes de colar ou anexar.

Os arquivos são totalmente offline e **só leitura**: nada envia dados sozinho para a internet. As conclusões da IA são indícios, como as do próprio programa: confirme no carro.

## 13e. Modo Desenvolvedor e Modo depuração

Para investigar quando algo dá errado: o adaptador não conecta, a conexão cai ou um sensor não aparece. Vem **desligado**.

1. Em **Configurações**, ative **Modo Desenvolvedor**. Ele mostra o **Modo depuração** nas Configurações e o botão **Iniciar depuração** na barra superior.
2. Clique em **Iniciar depuração** (ou marque **Ligar o modo depuração**) e use o programa até o problema aparecer.
3. Volte às Configurações, escolha uma sessão em **Sessões gravadas** e clique em **Exportar (.md)**. O arquivo pode ser entregue a uma IA para achar a causa. **Abrir pasta** mostra os arquivos, e **Apagar sessões** apaga todos.

O que fica anotado: comandos enviados ao adaptador e as respostas, com o tempo que levaram, a conexão, os erros, as telas abertas, as configurações e as versões.

- **Onde fica:** enquanto está ligado, o programa grava um diário no seu computador (pasta `depuracao/`), para não perder nada se fechar ou travar. Cada sessão guarda até 50 MB e a pasta toda até 200 MB; passando disso, as sessões mais antigas saem primeiro. Continua ligado quando o programa reabre e desliga sozinho depois de 7 dias.
- **Nada é enviado pela internet.** O diário usa a opção global de **Privacidade** ([10a](#10a-privacidade-e-histórico-unificado)). No **Privado** (padrão), chassi, placa, nome do perfil, usuário do Windows e o final do endereço Bluetooth ficam escondidos.
- Na Demonstração, nada é anotado.

Mesmo com o Modo depuração desligado, cada gravação guarda junto alguns eventos importantes da conexão (como quedas e reconexões), mantidos na memória até a gravação ser salva.

## 13f. Veículo e prontidão

Para consultar as **Posições das sondas lambda**, use **Ler informações**. O programa lista os bancos e sensores declarados pela central no PID 13, quando esse dado está disponível. Para ver a pressão do coletor pelo PID 87, procure **MAP A** ou **MAP B** em **Painel ao vivo → Escolher parâmetros**. Cada canal aparece conforme a disponibilidade informada pela central.

Na tela **Veículo e prontidão**, a prontidão é lida ao abrir a tela e começa com um resumo: **pronto para inspeção**, **ainda não** (com os testes que faltam e o que fazer) ou **não está pronto** (luz acesa ou códigos). É um indício; cada inspeção tem suas regras. **Ler informações** mostra o chassi (VIN) e o que ele diz (fabricante, país, ano-modelo), o adaptador, o protocolo, a tensão da bateria e o que está no [§13a](#13a-norma-obd-combustível-e-chassi). **Ler prontidão** mostra a **luz de injeção** (acesa ou apagada), quantos códigos confirmados há e os **monitores de prontidão**: os autotestes que a central faz nos sistemas de emissão (catalisador, sondas, EGR...). Eles ficam **incompletos** depois que os códigos são apagados ou a bateria é desligada, e voltam a **completo** após alguns dias de uso normal. Inspeções veiculares costumam exigir que estejam completos; na compra de um usado, muitos incompletos podem indicar códigos apagados há pouco.

## 13g. Terminal AT

O terminal aguarda uma resposta por vez. Você pode escrever o próximo comando enquanto espera. Envie-o quando os botões forem liberados.

Para usuários avançados: a tela **Terminal AT** envia comandos direto ao adaptador (ex.: `ATRV` para a tensão, `010C` para a rotação) e mostra a resposta crua. Os **comandos rápidos** têm os mais úteis. Respostas como `NO DATA` ou `?` ganham uma linha de explicação em português simples, e **Copiar conversa** oculta identificadores reconhecidos e respostas de consulta do chassi em modo Privado. Confira a cópia antes de compartilhá-la. Pause a leitura ao vivo para ver só os seus comandos. Comandos que gravariam no carro ou na memória do adaptador são recusados com uma explicação. Se algum comando mudar a configuração do adaptador (ex.: `ATZ`, `ATH1`, `ATSH`), a leitura ao vivo espera, e ao sair da tela o programa reconfigura o adaptador; se não conseguir (carro desligado), avisa, e **Tentar de novo** na tela Conexão refaz.

## 13h. Glossário

A tela **Glossário** explica cada parâmetro (o que é, unidade e valores típicos), os termos técnicos e os monitores de prontidão. Digite na busca para filtrar. A mesma explicação curta aparece ao passar o mouse sobre um valor no Painel e nas outras telas.

## 14. Só leitura (segurança)

O programa nunca grava nada nas centrais do carro. Os parâmetros do fabricante também só leem (serviços 21 e 22). No **Terminal AT**, comandos que gravariam no carro ou na memória do adaptador são recusados com uma explicação. **Apagar códigos** só funciona com o carro parado, o motor desligado e a ignição ligada. O programa exige respostas completas e recentes com giro e velocidade iguais a zero antes de apagar. Se não conseguir confirmar a parada, o apagamento é recusado. Depois de apagar, ele lê os códigos de novo e avisa se algum voltou, sinal de que o defeito continua. Códigos *permanentes* só somem sozinhos, depois de alguns ciclos de uso sem o defeito. No modo demonstração, use **Desligar motor** em *Simular falhas* (tela Conexão).

## Adaptadores clones

A maioria dos adaptadores baratos é clone do ELM327 (costumam se apresentar como "v1.5" ou "v2.1", versões que o fabricante original nunca lançou). O programa já trata os defeitos mais comuns: não exige `OK`, aceita eco ligado, aguarda resets lentos, repete uma vez pedidos perdidos ou interrompidos (`STOPPED`, `BUFFER FULL`) e segue sem os comandos que o clone recusa. Na tela **Conexão** aparece "provável clone" e a lista de comandos recusados.

### Quando o clone trava

Clones costumam travar de três jeitos, e o programa percebe e resolve cada um sozinho:

| O que acontece | Como o programa percebe | O que ele faz |
| --- | --- | --- |
| Para de responder ao carro, mas ainda responde a comandos AT. | 3 pedidos seguidos sem resposta (cada um já repetido uma vez), ou só `STOPPED` / `BUFFER FULL` / lixo. | Confere se o adaptador está vivo (`ATI`), reinicia (`ATZ`), configura de novo e volta no mesmo protocolo de antes (sem a busca lenta). Leva poucos segundos. |
| Reinicia sozinho numa queda de tensão (comum na partida do motor) e perde as configurações. | A resposta traz o texto de início (`ELM327 v1.5`) ou `LV RESET`. | Configura de novo na hora. |
| Congela por completo ou a conexão cai. | Nem o `ATI` responde, ou a porta dá erro. Parado, um teste silencioso a cada 10 s percebe a queda. | Fecha e reabre a conexão (reconexão automática). |

Se o adaptador responde mas o carro não (ignição desligada), o programa avisa e tenta de novo a cada 5 segundos, sem ficar reiniciando o adaptador.

**Se nada disso resolver:** tire o adaptador da tomada OBD por 10 segundos e coloque de novo (isso desliga e religa o adaptador, que é o único jeito de destravar alguns clones). Se travar com frequência: em **Opções avançadas**, desligue a **leitura rápida** e aumente o tempo de espera por comando; leia menos parâmetros ao mesmo tempo; e, se possível, troque por um adaptador com chip original (ou um clone de boa qualidade, como OBDLink, Vgate iCar Pro ou Veepeak).

No **modo demonstração**, a tela Conexão tem **Simular falhas de adaptador clone**: botões que fazem o adaptador virtual travar, reiniciar, congelar ou perder o Bluetooth, para você ver a recuperação funcionando. A demonstração usa o perfil **Padrão**, criado limpo ao entrar e apagado ao sair; o que você mudar nele não chega ao perfil do seu carro. O carro virtual **não deixa rastro**: viagens e totais por mês, hodômetros parciais A/B, calibração do consumo, chassi do perfil, histórico unificado, Modo Desenvolvedor, histórico de 0–100 e da checagem pré-compra ignoram os dados dele. As leituras aparecem na tela. Gravações, relatórios, a gravação da volta de pré-compra, a cópia de leituras e a exportação ficam indisponíveis na demonstração.

## Versão portátil (sem instalar)

O arquivo `OBD2-Scanner-...-Windows-portatil.zip` traz o programa pronto para usar, sem instalação:

1. Descompacte o `.zip` numa pasta qualquer, até num pendrive.
2. Abra `OBD2-Scanner.exe`. O Windows pode mostrar o mesmo aviso de "editor desconhecido": **Mais informações → Executar assim mesmo**.

Enquanto o arquivo `portable.txt` estiver ao lado do programa, as configurações, perfis e resultados ficam na pasta `OBD2-Scanner-dados`, ali mesmo; em **Configurações → Sobre** aparece o caminho. Apague o `portable.txt` para usar a pasta normal do Windows. As gravações e relatórios continuam sendo salvos onde você escolher.

Diferenças em relação ao instalador: não aparece no menu Iniciar (crie um atalho se quiser) e não há desinstalação, basta apagar a pasta. O programa precisa do **Microsoft Edge WebView2**, que já vem no Windows 10 e 11; o instalador o coloca sozinho quando falta, a versão portátil apenas avisa e mostra o link para baixar. Se a pasta não permitir gravação (por exemplo, dentro de "Arquivos de Programas"), o programa usa a pasta normal do Windows.

## Desinstalar

Em **Configurações do Windows → Aplicativos**, escolha **OBD2 Scanner → Desinstalar**. O desinstalador remove o programa, os atalhos e as entradas do registro.

Há uma caixa **"Excluir os dados do aplicativo"**, desmarcada por padrão. Marcada, apaga o histórico local (`historico/`), sessões de depuração salvas e as configurações guardadas pelo programa. Suas gravações e relatórios exportados manualmente em outras pastas **nunca** são apagados. Na versão portátil basta apagar a pasta.

## Problemas comuns

| Sintoma | O que fazer |
| --- | --- |
| "O adaptador não respondeu a tempo" | Porta errada ou adaptador sem energia. Confira a porta COM. Em *Opções avançadas*, aumente o tempo de espera do reset ATZ. |
| "Adaptador OK, veículo sem resposta" | Ligue a ignição (ou o motor): nos dois primeiros minutos o programa conecta sozinho. Se a ignição já estava ligada, clique em **Tentar de novo**: ele testa os protocolos um por um. Em carro mais antigo (em geral antes de 2008, protocolos ISO 9141/KWP), muitos clones baratos não têm o circuito da "linha K": troque por um adaptador de boa qualidade. |
| "A porta não existe agora" | O cabo USB foi tirado ou o pareamento Bluetooth foi removido. Clique em **Atualizar** e escolha a porta de novo (pareie de novo se precisar). |
| "A porta está sendo usada por outro programa" | Feche outros apps de OBD e outras janelas deste programa; desconecte o adaptador do celular. |
| "O Windows não alcançou o adaptador Bluetooth" | Adaptador fora do carro, ignição desligada, longe ou conectado a um celular. Clássico: se continuar, remova o pareamento no Windows e pareie de novo (PIN `1234` ou `0000`). |
| Bluetooth LE não aparece na busca | Confira se o Bluetooth do Windows está ligado e se o adaptador não está conectado a um celular. Não precisa parear; se pareou antes e não funciona, remova o pareamento. |
| Leituras lentas | Selecione menos parâmetros no Painel ou diminua o tempo de espera por comando. |
| Faixa amarela "Reiniciando o adaptador" ou "Tentando reconectar" | Normal com clones: o programa está se recuperando sozinho. Se durar mais de um minuto, tire o adaptador da tomada por 10 segundos. Veja *Quando o clone trava*. |
| Valores pulando ou travando com adaptador clone | Em *Opções avançadas*, desligue a **leitura rápida** e aumente o tempo de espera por comando. |
| Consumo calculado muito diferente do real | Confira o combustível (e, em carros só com MAP, a cilindrada) em **Configurações → Veículos (perfis)**. Depois use o **ajuste pelo abastecimento** no computador de bordo (em carros com MAF, dentro de **Avançado**). |
| Um parâmetro some do painel | O carro parou de responder a ele; o programa o retira automaticamente. |
| Aviso "precisa do Microsoft Edge WebView2" | Instale o *WebView2 Runtime* pelo link do aviso, ou use o instalador em vez da versão portátil. |
| Dados estranhos | Veja o **Registro de comunicação** na tela Conexão ou use o **Terminal AT** (ex.: `ATI`, `ATRV`, `0100`). |

## Arquivos exportados

Ao parar uma gravação manual, os dados brutos são gravados automaticamente no histórico (`Passo 1`) e uma janela oferece fixar a sessão (para não expirar) ou abrir o relatório. Todas as exportações (`.csv`, `.json` e Markdown) ficam no cartão da sessão em **Histórico**. Depois que os dados brutos forem salvos, **Sair agora** deixa a geração pendente do relatório e do Markdown para a próxima abertura. Se a geração falhar, o cartão indica a etapa que falhou e oferece **Tentar processar novamente**. Os dados brutos continuam disponíveis para reproduzir, ver nos gráficos ou exportar.

Em **Gravações e relatórios → Histórico**, escolha o veículo para abrir relatórios, reproduzir gravações, ver nos gráficos ou exportar CSV, JSON, arquivos Markdown e sessões de depuração salvas. O histórico guarda até **30 dias ou 1 GiB** (excluindo itens fixados e a sessão recém-encerrada); ao atingir 80% ou 100% da cota, um aviso aparece na tela. Arquivos `.json` abertos de fora em **Abrir arquivo externo (JSON)** rodam diretamente na memória sem criar entradas no histórico.

O histórico separa os carros pelo chassi e pelo perfil (ou agrupa em *Sem identificação* quando o carro não informa chassi nem tem perfil associado) e mostra sempre o nome atual do carro, mesmo depois de renomear. Se um chassi ainda não tiver perfil, o programa pergunta ao conectar. Com **Não salvar nada desta conexão**, a gravação manual fica desativada. Cada item exibe início, fim, duração e tamanho, com o botão **Abrir pasta** (que mostra `historico/<uuid>/` no Explorador de Arquivos). Depois de salvar um PDF ou HTML na janela do relatório, **Abrir pasta do arquivo salvo** mostra onde ele ficou.

O histórico e o nome sugerido para exportação usam o nome atual do perfil vinculado ao item. Em um carro real, as leituras ficam compactadas em RAM durante a coleta e passam para o disco quando a gravação termina. Se o salvamento falhar ao fechar a janela, as amostras continuam em memória. Escolha **Tentar salvar novamente**, **Manter aberto** ou confirme **Descartar gravação e sair** para encerrar e perder as amostras. A captura de depuração é opcional e pode faltar mesmo com os dados brutos salvos. O modo Demonstração desativa a gravação e nunca grava arquivos. Escolha os arquivos de importação ou exportação pelo seletor do programa em um disco local.

**Marcar evento:** enquanto grava, aperte o botão vermelho **Marcar evento** (no Painel e no HUD) ou a tecla **Espaço** no momento em que notar um tranco, falha ou barulho. Nos **Gráficos** de uma gravação aberta, cada marca aparece como uma linha vermelha tracejada (★1, ★2...) e um botão que aproxima os gráficos daquele momento. Na reprodução, **Próximo marcador** pula para 5 segundos antes do evento. No CSV, a coluna `mark` vale 1 na primeira leitura depois de cada marca.

- **Copiar imagem** (telas **Códigos de falha** e **Gráficos**): monta um cartão claro com a data, os códigos (e o quadro congelado, se lido) ou os gráficos com mínimo e máximo, e copia para a área de transferência. O cartão omite o VIN e o nome do perfil. Ao compartilhar uma gravação, usa a data dela. Cole com **Ctrl+V** no WhatsApp, Telegram ou e-mail para mandar a um mecânico. Se o Windows não aceitar a cópia, a imagem é salva como PNG.
- **Planilha CSV (Excel em português)**: separador `;` e vírgula decimal. Abre com dois cliques no Excel brasileiro.
- **CSV padrão**: separador `,` e ponto decimal.
- **JSON**: gravação completa exportada pelo **Histórico**, pode ser reaberta no programa (**Gravações e relatórios → Abrir arquivo externo (JSON)**) ou direto pelo próprio **Histórico**, preservando marcadores na timeline e excertos salvos.
- **Markdown (`.md`)**: exportação num formato único (tabela TSV + resumo para leitura imediata por IA, inclusive direto dos **Gráficos** por recorte), filtrada pela política de **Privacidade** ativa.
- **PNG**: imagem dos gráficos.
- **Relatório de diagnóstico**: gerado automaticamente para toda gravação no **Histórico** (`report.json`) e também disponível para arquivos externos em **Gravações e relatórios → Abrir arquivo externo (JSON) → Abrir relatório**. O relatório abre na tela, com os botões *Salvar PDF* (grava o arquivo direto, no lugar que você escolher, com o mesmo visual da tela), *Imprimir* (abre a janela de impressão do Windows) e *Salvar relatório (HTML)*. Ele abre com um **Resumo**: o que é grave, o que merece atenção e quantos códigos há (confirmados e pendentes, cada um contado uma vez). Depois traz os dados do veículo e do adaptador, a comparação dos códigos de falha lidos no início e no fim, com aviso se alguma consulta estiver indisponível ou incompleta, o quadro congelado, a prontidão, o Modo 06, os indícios encontrados no trajeto todo (com o momento em que apareceram), gráficos dos principais parâmetros com os eventos marcados e uma tabela com a média geral e os extremos separados por fase do motor, quando a rotação permite identificar a fase. Gravações feitas em versões antigas também funcionam, mas sem códigos, prontidão e Modo 06. O relatório também separa alertas do scanner de códigos, agrupa os trechos seguidos com os mesmos sensores e mostra a central de origem e as provas de desempenho registradas. O Modo 06 e a prontidão indicam quando foram lidos. Se faltarem leituras ou condições para avaliar a mistura, o relatório avisa junto da conclusão dos indícios.

**O que a gravação guarda:** os parâmetros lidos (os do Painel ao vivo e os escolhidos a mais nos Gráficos) e, junto, uma leitura de diagnóstico no começo (veículo, códigos de falha com quadro congelado, prontidão e Modo 06) e outra no fim (códigos, prontidão e Modo 06: os contadores de falha de combustão e o teste do catalisador desta viagem só ficam prontos durante ela). O relatório mostra o Modo 06 mais recente. Essas leituras só consultam o carro, nunca apagam nem alteram nada. Se o carro não responder a alguma delas, a gravação continua normalmente e o relatório avisa o que faltou.

## Quando uma leitura ou um salvamento fica incompleto

- Em **Diagnóstico**, um serviço pode trazer alguns códigos e ainda ficar incompleto. Repita a leitura com conexão estável antes de concluir que nenhum outro código existe. Na pré-compra, veja se um código pendente passou a confirmado. Se duas centrais informarem chassis diferentes, confira ambos em **Veículo**.
- Para **apagar códigos**, confirme na conexão atual. Se a leitura de rotação ou velocidade for ambígua, o programa bloqueia o pedido. Depois de uma reconexão, confira o veículo e comece de novo.
- Em **Viagem**, volte ao perfil que iniciou a coleta para retomá-la ou encerrá-la. Resolva viagens interrompidas antes de iniciar outra. Uma viagem fora do limite das 30 mais recentes pode aparecer como cópia para recuperação. Abra e exporte essa cópia antes de excluí-la. Se a edição falhar, confira o valor salvo e tente novamente.
- O custo usa o combustível efetivo da viagem. Ao recortar, confira a mistura e os métodos de consumo do trecho restante. Desfazer o recorte refaz os cálculos.
- Em **Configurações**, se a confirmação da privacidade ficar pendente, confirme o modo privado novamente. Aguarde a confirmação e reveja o conteúdo antes de compartilhar.
- Ao mudar a posição de uma reprodução, espere o recálculo dos achados. Um resultado indisponível deixa a análise em aberto. Ao excluir a gravação, o gráfico vinculado também é fechado.
