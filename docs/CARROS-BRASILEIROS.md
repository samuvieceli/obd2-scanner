# Carros brasileiros: o que o programa conhece

Este documento resume a base de dados do programa (códigos de falha, fabricantes, parâmetros) e o que muda nos
carros vendidos no Brasil. Tudo aqui é só leitura: o programa nunca grava nada na central do carro.

## 1. Códigos de falha (DTC)

| Grupo | O que é | Quantos códigos | Em português |
| --- | --- | --- | --- |
| P0, P2, P3 (motor e câmbio) | Genéricos SAE: mesmo significado em qualquer marca | cerca de 7.350 | quase todos; faltam os de carro híbrido/elétrico e carregador (P0Axx a P0Fxx, P2Axx a P2Fxx), que aparecem em inglês |
| U0, U3 (rede entre módulos) | Genéricos SAE | cerca de 1.230 | todos |
| B0 (carroceria: airbag, conforto) | Genéricos SAE | cerca de 500 | todos |
| C0 (chassi: freio, ABS, direção) | Genéricos SAE | cerca de 750 | todos |
| P1, B1, C1, U1 (do fabricante) | Cada marca define o seu | tabelas de 11 marcas (Audi, BMW, Chevrolet, Ford, Honda, Hyundai, Kia, Mazda, Nissan, Toyota, Volkswagen) | não (inglês) |

Total: cerca de 9.930 códigos genéricos (os números da tabela são aproximados; a tela Documentação mostra a contagem exata).

**Revisão de novembro de 2026** (`tools/dtc_review.py`, conferida com o OBDex): cerca de 630 códigos corrigidos.
Textos em inglês que diziam "reservado" para códigos que hoje têm significado ganharam o título atual (U0116,
P268A...); códigos que só diferem pelo banco ou sensor ganharam o banco e o sensor no texto (P0031 a P0064...);
traduções erradas foram reescritas (comando de válvulas escrito como virabrequim em P0342 a P0394, solenoide de
pressão escrito como solenoide de mudança em P0775 a P0779...). Em cerca de 140 códigos de carroceria e chassi
(B0xxx, C0xxx) as fontes discordam do significado (uma lista genérica antiga e a lista SAE mais nova): o programa
mostra os dois e avisa que o significado varia conforme a montadora, em vez de escolher um sem ter certeza. Seis
códigos que eram cópia de outro foram retirados: o programa diz que não tem a descrição, em vez de mostrar uma
errada. Testes automáticos impedem que os dois idiomas voltem a contar histórias diferentes. Um código que não está na base ainda mostra o sistema afetado (motor, freio,
rede...), deduzido da estrutura do código.

**Chevrolet:** a tabela própria vem da lista da GM americana (DTC Database, licença MIT). Muitos Chevrolet vendidos
no Brasil usam centrais da GM com os mesmos códigos, mas alguns modelos podem usar outro significado; por isso o
programa mostra a etiqueta "Tabela CHEVROLET" ao lado do texto, para lembrar de onde ele veio.

**Lacuna conhecida:** não encontramos tabela aberta e confiável de códigos próprios de Fiat, Renault,
Peugeot/Citroën e Jeep. Carros dessas marcas mostram o significado genérico (que vale para todos). Nos códigos
próprios sem descrição confiável, a tela **Códigos de falha** e o relatório mostram o sistema afetado e um aviso: o
programa não sabe o significado exato, então vale pesquisar o código junto com a marca e o modelo, consultar o
manual de serviço ou perguntar na concessionária ou numa oficina especializada na marca (`src/dtcadvice.ts`).
Não copiamos bancos pagos.

## 2. Chassi (VIN) e fabricantes

- O programa reconhece cerca de 180 códigos de fabricante (os 3 primeiros caracteres do chassi), com foco nas fábricas
  brasileiras (prefixo 9…: 9BW Volkswagen, 9BG Chevrolet, 9BD Fiat, 988 Jeep/Fiat Goiana, 93Y Renault, 936 Peugeot,
  935 Citroën, 9BH Hyundai, 94D Nissan, 93H Honda, 9BR Toyota, 98M BMW, 99A Audi, 95P CAOA etc.), caminhões e motos
  nacionais, Argentina, México e as origens comuns de importados (Tailândia, Índia, China, Coreia, Japão, Europa).
- **Dígito verificador:** no Brasil a 9ª posição do chassi não é dígito de conferência (só é obrigatória na América do
  Norte e na China). Por isso o programa só confere esse dígito em chassis de lá; em carro brasileiro a linha não
  aparece, em vez de dizer "não confere".
- O ano-modelo vem da 10ª posição, que segue a mesma tabela no Brasil.

## 3. Normas OBD no Brasil

A central informa a norma que segue pelo PID 1C, e a tela **Veículo** mostra isso em "Norma OBD declarada":

| Norma | Época (aproximada) | O que muda na prática |
| --- | --- | --- |
| OBDBr-1 | 2007 a 2010 (PROCONVE L4/L5) | Vigia sobretudo defeitos elétricos de sensores e atuadores. Muitos carros usam protocolo próprio e respondem pouco aos pedidos padrão. |
| OBDBr-2 | a partir de 2010/2011 (PROCONVE L5/L6) | Passa a vigiar também a eficiência do catalisador e da sonda lambda e a falha de combustão, como o OBD-II americano. Conector e protocolos padrão: é o caso típico deste programa. |
| OBDBr-3 | fase PROCONVE L7 (a partir de 2022) | Requisitos baseados nas normas americanas e na ISO 15031, para motores a gasolina/flex e diesel. |

Alguns carros, principalmente importados, informam a norma europeia (EOBD) ou americana (OBD-II): tudo funciona igual.

Fases do PROCONVE para carros leves: L6 de 2014 a 2015, L7 a partir de 2022 (adiada até meados de 2022 pela falta de
peças), L8 a partir de 2025, com metas médias por fabricante até 2029/2031.

## 4. Flex e etanol

- A norma não tem código de "flex" no PID 51 (tipo de combustível). Um flex pode aparecer como gasolina, etanol ou
  bicombustível; a tela **Veículo** mostra o que a central disser, com essa explicação.
- O teor de etanol informado pela central (PID 52) aparece no **Painel** quando disponível. Em **flex automático**, o cálculo usa essa leitura. No Brasil, a estimativa distingue o etanol anidro da gasolina e o etanol hidratado vendido na bomba.
- A conta de consumo usa as misturas atuais do Brasil (gasolina E32, premium E25, etanol hidratado, diesel B15):
  ver `src/fuels.ts`. A lista de combustíveis acompanha o idioma (EUA e Europa/Reino Unido têm as suas misturas) e
  as porcentagens precisam ser conferidas de tempos em tempos.
- A vazão padronizada (`01 5E`) tem prioridade no consumo. Os sinais de vazão de montadora no catálogo piloto ainda precisam de validação e ficam fora desse cálculo.

## 5. Parâmetros ao vivo (PIDs)

O catálogo tem mais de 120 leituras do Modo 01 (padrão SAE J1979), incluindo canais adicionais de temperatura,
turbo, filtro de partículas, ARLA 32 e bateria de tração. O painel usa a indicação de suporte do veículo.

Em **Painel ao vivo → Busca de problemas**, cada opção depende dos sinais confirmados na conexão. Por exemplo, o painel de eficiência do catalisador exige a sonda antes e depois do catalisador no mesmo banco. O catálogo de parâmetros por montadora pode oferecer dados extras em **Escolher parâmetros**.

### Parâmetros do fabricante (piloto)

Alguns modelos têm também leituras próprias da montadora (Modo 21/22), como temperatura do óleo, marcha engatada,
temperatura do câmbio e estado da bateria. O catálogo reúne dados da base aberta OBDb (CC BY-SA 4.0) e de
testes do projeto em carros vendidos no Brasil.

| Modelo | Parâmetros | Conferidos em algum ano |
| --- | --- | --- |
| Peugeot 208 | 265 | 255 (confirmados num 2021) |
| Jeep Renegade | 16 | 12 (a maior parte dos dados do Renegade pede sessão de diagnóstico e ficou de fora) |
| Honda HR-V | 93 | 85 |
| Honda Civic | 227 | 204 |
| Toyota Yaris | 701 | 517 |
| Toyota Corolla | 1.031 | 577 (inclui o híbrido) |
| Toyota RAV4 Hybrid XA50 (A25A-FXS) | 9 | 9 (amostras de 2023 e 2025) |
| Chevrolet Onix (Brasil) | 22 | 13 (conferidos em um 2022; os outros 9 são experimentais) |
| Ford Ranger | 215 | 153 (não conferidos para 2005 a 2018, outra geração) |
| Mitsubishi L200 Triton | 200 | 126 |

Como funciona: em **Painel ao vivo → Escolher parâmetros → Parâmetros do fabricante**, escolha o modelo (o chassi
sugere a marca). **Verificar parâmetros da montadora** consulta os grupos definidos para o modelo. Os que respondem
entram na lista principal. A opção **Mostrar parâmetros experimentais** inclui na verificação os grupos marcados no
catálogo como experimentais. Só funciona em carros com protocolo CAN. O decodificador foi conferido contra as
cerca de 46 mil respostas gravadas nos testes do próprio OBDb.

No RAV4 Hybrid XA50, o catálogo pede o ano-modelo 2023 ou 2025 pelo chassi. A seleção inclui pressão do óleo do motor, velocidade de cada roda e leituras das baterias de tração e de 12 V. Consulte os veículos e as capturas em [Fontes e licenças](CREDITOS.md).

Cuidados:

- "Conferido" quer dizer confirmado num carro de verdade, que pode ser de outro país ou ter outro motor (o Renegade
  do OBDb é diesel, por exemplo). Compare com um valor conhecido antes de confiar.
- Só entram pedidos de leitura (serviços 21 e 22) enviados direto a uma central. Pedidos que exigem abrir uma sessão
  de diagnóstico ficaram de fora, para o programa continuar só lendo.
- Cada parâmetro do fabricante é um pedido a mais por ciclo, então escolher muitos deixa a leitura mais lenta.
- Ainda sem dados no OBDb: Fiat (Strada, Argo, Mobi, Toro, Cronos), Chevrolet Onix e Montana, VW Nivus, Renault
  Kwid, Ford Ka, Citroën C3. VW Polo, Virtus e T-Cross, Renault, Nissan e Hyundai HB20 têm dados, mas quase todos
  não conferidos; podem entrar depois.
- O OBDb pede que quem lança um produto com esses dados avise antes (support@clutch.engineering).

### Onix, Onix Plus e Tracker 1.0 Turbo Flex

Os materiais de oficina estudados descrevem o **Onix Plus 1.0 Turbo 2020–2021**, com injeção indireta e
central **Bosch/GMPT-E64**. O manual Simplo também lista a E64 no Onix e no Onix Plus 1.0 turbo 2020–2024
e na Tracker 1.0 turbo 2021–2024. Ano-modelo, motor e versão da central ajudam a identificar a aplicação.

- **Turbo:** no Onix Plus estudado, um sensor acompanha a pressão na saída do intercooler, antes da borboleta.
  O MAP mede a pressão no coletor, depois da borboleta. No painel **Admissão e turbo** e no gráfico **Turbo**,
  compare as leituras separadamente. O MAP pode vir pelo PID `010B` ou pelos canais A e B do PID `0187`, que a central do Onix 2022 anunciou. Para obter a pressão do coletor em relação
  à atmosfera, subtraia a leitura barométrica (`0133`) do MAP. Compare alvo e pressão real no mesmo canal do PID `0170` quando disponível.
- **Injeção:** o sensor de teor de etanol envia um sinal à central e o sistema tem um sensor de pressão de
  alimentação de combustível. O painel **Injeção e combustível** e o gráfico **Mistura (injeção)** mostram o teor de etanol
  (`0152`) e a pressão de alimentação (`010A`) quando o carro informa cada leitura pelo OBD-II.
- **Conexão:** Onix e Tracker dessas gerações usam CAN FD no diagnóstico avançado. Se o ELM327 mostrar
  parâmetros padrão, isso confirma a comunicação para essas leituras. O acesso aos módulos e sinais estendidos
  depende da interface e do protocolo. As leituras abaixo foram testadas diretamente em um Onix 2022 brasileiro.

- **Óleo do motor:** o perfil **Chevrolet Onix (Brasil)** oferece a temperatura informada pela central do motor
  (`22 005C`) quando o chassi indica ano-modelo 2022. A leitura coincidiu com `22 1154` a frio,
  após desligar o motor e ao fim de um trajeto, de 23 a 81 °C. No ensaio, a central respondeu por CAN de 29 bits
  com o ELM327. Selecione o perfil e verifique os parâmetros da montadora no carro conectado.
- **Leituras da viagem de descoberta (09/12/2026):** a [ferramenta de descoberta](DESCOBERTA-PIDS.md) gravou o Onix 2022
  em quatro situações (ignição ligada a frio, partida a frio, uso normal, motor quente parado). Entraram como
  **conferidas**, por baterem com os PIDs padrão ou com o painel: tensão da ignição (`22 1141`), tempo desde a
  partida (`22 11A1`), marcha engatada (`22 3201`), vazão de combustível (`22 009D`), vida útil do óleo (`22 4DC0`,
  85 % igual ao painel) e, depois de uma gravação de 27 minutos, tempo de injeção (`22 12C3`, bate com o ar que entra por rotação),
  pressão de admissão desejada (`22 328A`, acompanha a pressão do coletor) e pressão do turbo acima da atmosférica (`22 20E3`). Depois de uma viagem de 31 minutos com gestos, passaram a conferidas a temperatura do câmbio (`22 1940`, a central do câmbio e a do motor dão o mesmo valor) e a pressão do gás do ar-condicionado (`22 1564`, subiu de 43 para 87–97 ao ligar o ar). Depois de uma análise dos mesmos dados, entraram também o torque real do motor (`22 0062` em % do torque de referência de 159 N·m, `22 0063`; a potência que resulta é de 0,93 kW por g/s de ar, como a energia do combustível prevê) e a vazão dos gases de escape (`22 009E`, igual ao ar mais o combustível). Em duas gravações com o carro parado (11/12/2026), a marcha à ré (`22 281F` na central do câmbio, `3F` = ré engatada, `BF` = fora da ré, lida a cada 1 s) bateu duas vezes com as marcas e entrou como conferida; P e N não se distinguem. O torque pedido (`22 0061`) entra como experimental. Ficam como **experimentais** (só aparecem com **Mostrar parâmetros experimentais**):
  a segunda temperatura do câmbio (`22 280D`, na central do câmbio, a cada 5 s),
  teor de
  etanol (`22 0052`), nível de combustível (`22 002F`), ventoinha (`22 13AF`, `FF` = velocidade baixa; `00` = desligada ou forte, os dois não se distinguem), vida do filtro de ar (`22 36A7`) e
  falhas de ignição por cilindro (`22 1201` a `22 1203`). Nenhuma delas gera alertas ou entra no diagnóstico.
  `22 1154` repete `22 005C` e `22 000D`, `0010` e `0042` repetem PIDs padrão, por isso ficaram de fora.

[Fontes e licenças](CREDITOS.md) registra os guias de oficina e as referências de aplicação e conexão.

## 6. Fontes

| Fonte | Licença | Uso |
| --- | --- | --- |
| [OBDex](https://github.com/foerbsnavi/OBDex) | dados CC0-1.0 (domínio público) | títulos em inglês de ~6.250 códigos genéricos novos; os textos em português foram escritos para este projeto |
| [Wikibooks: WMI](https://en.wikibooks.org/wiki/Vehicle_Identification_Numbers_(VIN_codes)/World_Manufacturer_Identifier_(WMI)) | CC BY-SA 4.0 | códigos de fabricante e faixas de país do chassi |
| [Wikipedia: OBD-II PIDs](https://en.wikipedia.org/wiki/OBD-II_PIDs) | CC BY-SA 4.0 | tabelas dos PIDs 1C (normas, incluindo OBDBr-1/2/3) e 51 (combustível) |
| [TransportPolicy.net](https://www.transportpolicy.net/standard/brazil-light-duty-emissions/) e [DieselNet](https://dieselnet.com/standards/br/ld.php) | consulta | datas do PROCONVE e da norma OBDBr-3 (IN IBAMA 23/2020) |
| [OBDb](https://github.com/OBDb) | CC BY-SA 4.0 | parâmetros do fabricante (Modo 21/22) de 8 modelos; nomes traduzidos para o português neste projeto |
| pyOBD, AndrOBD, Libre Diagnostic | GPL/AGPL | base anterior (ver `docs/CREDITOS.md`) |
