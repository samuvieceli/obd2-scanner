# Testar no Windows

- No Windows, com as dependências do projeto, abra o terminal na pasta do código e rode `npm run qa:windows`.
- Para revisar a janela com seus próprios olhos, rode `npm run qa:windows -- --manual`.
- Depois de testar, o dono do projeto atualiza o status e anota o resultado na linha correspondente.

| Item | Como testar | Quem pediu | Status |
| --- | --- | --- | --- |
| Instalar sobre a versão antiga | Instale a versão nova sobre a antiga e veja se os dados anteriores aparecem ao abrir. Se o acesso da IA estava ligado, confira também se o Claude Desktop continua vendo o OBD2 Scanner (a desinstalação da versão antiga pode tirar essa ligação). | Auditorias de 02/12/2026 | a testar |
| Configurar o Claude Desktop da Microsoft Store | Com o Claude Desktop instalado pela Microsoft Store (ou pelo instalador novo), abra Configurações > IA, aperte "Configurar o Claude Desktop", reinicie o Claude Desktop e veja se o OBD2 Scanner aparece nele. | Bug de 03/12/2026. O Claude Desktop da loja agora lê %LOCALAPPDATA%\Claude-Data\...; o app grava lá (PR de 03/12) | a testar |
| Desinstalar | Desinstale e confira se a pasta do programa e os atalhos sumiram e as configurações continuam no computador. | Auditorias de 02/12/2026 | a testar |
| Portátil em pasta com espaços e acentos | Extraia para essa pasta, abra e confira se os dados ficam junto do executável. | Auditorias de 02/12/2026 | a testar |
| Zoom do Windows em 125% e 150% | Abra as telas nos dois níveis e procure cortes ou controles fora da janela. | Auditorias de 02/12/2026 | a testar |
| Teclado e foco visual | Use Tab, Shift+Tab, Enter e Esc. Confira se dá para ver onde está o foco. | Auditorias de 02/12/2026 | a testar |
| Dicas e glossário | Passe o mouse sobre termos técnicos e localize os mesmos termos no glossário. | Auditorias de 02/12/2026 | a testar |
| Telas com dados reais | Com o carro parado e o adaptador conectado, abra as telas e compare as leituras esperadas. | Auditorias de 02/12/2026 | a testar |
| Disco cheio, caminhos longos e gravações enormes | Num ambiente de teste, tente gravar e reabrir nesses cenários e confira as mensagens. | Auditorias de 02/12/2026 | a testar |
| Tempo do aviso de ignição desligada | Conecte com a ignição desligada e cronometre até o aviso aparecer. | Auditorias de 02/12/2026 | a testar |
| Clones antigos (v1.5 e v2.1) | Teste cada clone no perfil otimizado e confira se as leituras chegam e a conexão se recupera. | Auditorias de 02/12/2026 | a testar |
| Botão "Salvar PDF direto" | Gere um relatório, salve pelo botão e abra o arquivo gravado. | Auditorias de 02/12/2026 | a testar |
| Bluetooth LE com hardware real | Conecte, desconecte, provoque uma expiração ao abrir a conexão e tente conectar de novo. | Auditorias de 02/12/2026 | a testar |
| Confirmação de parada para apagar códigos | Em ambiente de teste, use o adaptador real para conferir a leitura de giro e velocidade com o carro parado. Faça a primeira verificação com o simulador para preservar os códigos do veículo. | Auditoria OBD2 | a testar |
| Perfil otimizado com a ignição desligada | Com um perfil otimizado escolhido, conecte com a ignição desligada, ligue o motor e confira se o selo volta a "otimizado" sozinho. | Auditoria de conexão 03/12/2026 | a testar |
| Leitor de tela e cores (auditoria de 03/12) | Com o Narrador do Windows ligado, provoque um erro e confira se ele é lido na hora; envie um comando no Terminal e confira se só a resposta é lida. No tema claro, veja se o menu ativo, os chips e os códigos de falha ficam legíveis. | Auditoria de interface de 03/12/2026 | a testar |
| Instalar a versão mais nova antes do teste no carro | Baixe o artefato `obd2-scanner-windows-pacotes` do último CI verde da `main` e instale por cima da versão atual antes de sair com o carro. | Auditoria de uso real 03/12/2026 | a testar |
| Alerta de LTFT só após 5 s (depois do PR #181) | Numa volta com o Onix, confira se o aviso de correção longa (LTFT) não toca nas quedas rápidas de 1 a 2 s e ainda aparece se o valor ficar fora do limite por mais tempo. | Auditoria de uso real 03/12/2026 | a testar |
| Protocolo lembrado (PR #193) | Conecte duas vezes ao Onix com o protocolo em Automático e o Modo depuração ligado antes de conectar. Na segunda vez, confira no diário que o adaptador recebeu `ATTP7` e não apareceu `SEARCHING...`, e cronometre a conexão (antes: 8,9 s). Se puder, conecte o mesmo adaptador em outro carro e confira que ele volta sozinho à busca automática. | Auditoria de uso real 03/12/2026 | a testar |
| Otimização Básica e Completa com adaptadores reais | Com o carro parado, compare os resultados por USB, Bluetooth clássico, Bluetooth LE e Wi-Fi. Confira o perfil ativo após reiniciar, o modo Padrão manual, o cancelamento e a volta ao padrão com um clone que recusa a contagem de respostas. | Proposta aprovada em 03/12/2026 | a testar |
| Conexão com a ignição desligada (busca rápida e nova tentativa sozinha) | Com o Modo depuração ligado, clique em Conectar com a ignição desligada: o aviso deve aparecer em uns 7 s, sem `ATTP1` a `ATTP9` no diário. Ligue a ignição em até 2 minutos sem clicar em nada e confira se o programa conecta sozinho. Depois, com a ignição ligada, confira se **Tentar de novo** ainda testa os protocolos um por um. | Auditoria do Compass 03/12/2026 | a testar |
| Pergunta "Qual carro é este?" (etapa 1 dos perfis) | Com o programa novo e só o "Meu carro", conecte o Onix: escolha **É o "Meu carro"** e confira que o chassi aparece no perfil. Conecte de novo: o perfil deve abrir sozinho, sem pergunta. Com o carro conectado, confira que não dá para trocar de veículo. Abra a demonstração e confira que o perfil vira **Padrão** e volta ao Onix ao desconectar. | Auditoria de dados por perfil 03/12/2026 | a testar |
