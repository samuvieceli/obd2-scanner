# Mapa visual do programa

Diagramas de todos os componentes do OBD2 Scanner, em linguagem simples. O GitHub desenha os diagramas sozinho ao abrir este arquivo no site (eles são escritos em [Mermaid](https://mermaid.js.org), um formato de texto para diagramas). No VS Code, instale a extensão **Markdown Preview Mermaid Support** e use `Ctrl+Shift+V` para ver.

> **Regra do projeto:** quem mudar, criar ou remover um componente atualiza este arquivo no mesmo commit.

Sumário: [1. Visão geral](#1-visão-geral) · [2. Do carro até a tela](#2-do-carro-até-a-tela) · [3. Formas de conectar](#3-formas-de-conectar) · [4. Motor (obd-core)](#4-motor-obd-core) · [5. Saúde da conexão](#5-saúde-da-conexão-travamento-e-reconexão) · [6. Telas e módulos da interface](#6-telas-e-módulos-da-interface) · [7. Perfis e unidades](#7-perfis-de-veículos-e-unidades) · [8. Onde os dados ficam guardados](#8-onde-os-dados-ficam-guardados) · [8a. Teste de velocidade](#8a-ferramenta-de-teste-de-velocidade-fora-do-app) · [8b. Descoberta de leituras](#8b-ferramenta-de-descoberta-de-leituras-da-montadora-fora-do-app) · [9. Verificação automática (CI)](#9-verificação-automática-ci)

---

## 1. Visão geral

O programa tem três andares. Embaixo, o **motor** (Rust) sabe conversar com o adaptador e entender as respostas do carro. No meio, a **casca** (Tauri) transforma o motor num programa de Windows e leva as mensagens entre os andares. Em cima, a **interface** (as telas) mostra tudo para você. Ao lado, a **camada de análise e depuração** (`obd-ai`) gera o arquivo Markdown v3.0.1 (`Direct`) sob o filtro de privacidade global e mantém o coletor em RAM quando o Modo Desenvolvedor está ativo.

```mermaid
flowchart TB
    user(["Você"])
    subgraph UI["Interface: src/ (TypeScript)"]
        views["Telas<br/>views/"]
        logic["Cálculos da interface<br/>consumo, Trip A/B, abastecimento,<br/>desempenho, testes guiados, alertas,<br/>perfis, unidades, reprodução"]
        store["Estado compartilhado<br/>store.ts"]
    end
    subgraph APP["Casca: src-tauri/ (Rust)"]
        cmds["Comandos<br/>lib.rs, connection.rs,<br/>diagnosis.rs, recording.rs, export.rs"]
        worker["Trabalhador da conexão<br/>worker/"]
        rec["Gravação e marcas de evento<br/>recorder.rs"]
        port["Início, versão portátil<br/>e tela acesa<br/>portable.rs"]
        aiapp["Exportação Markdown, histórico<br/>e Modo Desenvolvedor<br/>analysis_export.rs, postprocess.rs, debug.rs"]
        pdfapp["Salvar PDF direto<br/>pdf.rs"]
    end
    subgraph AI["Análise e depuração: crates/obd-ai/ (Rust, sem porta nem rede)"]
        aimd["Markdown v3.0.1 (Direct)<br/>markdown/"]
        aipriv["Filtro de privacidade global<br/>privacy.rs, redact.rs"]
        aidebug["Coletor RAM e diário (Modo Dev)<br/>debug/ (collector, read, export)"]
    end
    subgraph CORE["Motor: crates/obd-core/ (Rust)"]
        elm["Conversa com o ELM327<br/>elm327/"]
        dec["Tradutores e consumo<br/>PIDs, códigos, VIN, prontidão,<br/>Modo 06, fuel.rs"]
        interp["Interpretação e relatório<br/>interpret.rs, report.rs"]
        health["Saúde da conexão<br/>health.rs"]
        trans["Transportes<br/>USB, Bluetooth, BLE, Wi-Fi, simulador"]
    end
    adapter[["Adaptador ELM327"]]
    car[("Carro")]

    user <--> views
    views <--> store
    logic <--> store
    views -- "pedidos (invoke)" --> cmds
    worker -- "eventos: dados ao vivo,<br/>estado da conexão" --> store
    cmds -- "Pedidos ao adaptador conferem conexão e revisão do vínculo" --> worker
    worker --> rec
    worker --> elm
    worker --> health
    elm --> dec
    cmds --> interp
    cmds --> aiapp
    cmds --> pdfapp
    aiapp --> aimd & aidebug
    aimd --> aipriv
    aidebug --> aipriv
    elm --> trans
    trans <--> adapter
    adapter <--> car
```

---

## 2. Do carro até a tela

Caminho de **um valor ao vivo** (por exemplo, a rotação do motor), várias vezes por segundo.

```mermaid
sequenceDiagram
    autonumber
    participant C as Carro (central)
    participant A as Adaptador ELM327
    participant T as Transporte
    participant E as elm327/
    participant W as worker/
    participant S as store.ts
    participant V as Telas
    W->>W: escolhe parâmetros da vez e prioriza as leituras rápidas
    W->>E: ler rotação (PID 0C)
    E->>T: texto "010C"
    T->>A: bytes pela porta / Bluetooth / Wi-Fi
    A->>C: pergunta no barramento (CAN, ISO...)
    C-->>A: resposta "41 0C 1A F8"
    A-->>T: texto + ">"
    T-->>E: bytes recebidos
    E->>E: limpa o texto e aplica a fórmula (1.726 rpm)
    E-->>W: valor
    W->>W: junta os valores do ciclo, grava se estiver gravando
    W-->>S: evento "live-frame" com amostras válidas por segundo
    S-->>V: avisa as telas (painel, HUD, gráficos, consumo, alertas, desempenho)
```

---

## 3. Formas de conectar

Todas as conexões seguem a mesma regra (a interface `Transport`): só levar bytes de um lado para o outro. Por isso o resto do programa não precisa saber qual está em uso.

```mermaid
flowchart LR
    elm["elm327/"] --> T{{"Transport<br/>(mesma interface para todos)"}}
    T --> serial["serial.rs<br/>cabo USB e Bluetooth clássico<br/>(aparece como porta COM)"]
    serial -. "qual porta COM<br/>é a de saída?" .-> btp["bt_ports.rs<br/>lê o registro do Windows:<br/>porta de saída x entrada<br/>e nome do adaptador"]
    T --> ble["ble.rs<br/>Bluetooth LE<br/>(iOS-Vlink, Vgate...)"]
    T --> tcp["tcp.rs<br/>Wi-Fi<br/>tenta os endereços do host no mesmo prazo"]
    T --> sim["simulator.rs<br/>carro virtual<br/>(modo demonstração)"]
    T --> scripted["scripted.rs<br/>respostas gravadas<br/>(só nos testes)"]
    T --> closed["Closed<br/>porta já fechada<br/>(durante a reconexão)"]
```

---

## 4. Motor (obd-core)

O motor não tem telas. Ele pode ser testado sozinho (`cargo test`) e reaproveitado em outro programa.

```mermaid
flowchart TB
    subgraph core["crates/obd-core/src"]
        transport["transport/<br/>mover bytes"]
        elm327["elm327/<br/>comandos AT e OBD,<br/>tolerante a clones, recover()"]
        response["response.rs<br/>limpa o texto, junta<br/>respostas longas (CAN)"]
        health["health.rs<br/>percebe travamento<br/>e queda da conexão"]
        pid["pid.rs<br/>fórmulas dos sensores"]
        dtc["dtc.rs + data/*.json<br/>códigos de falha"]
        vin["vin.rs<br/>chassi: fabricante (foco no Brasil),<br/>ano, país"]
        readiness["readiness.rs<br/>monitores de prontidão"]
        mode06["mode06.rs<br/>resultados dos autotestes"]
        interpret["interpret.rs<br/>interpretação automática (indícios)"]
        fuel["fuel.rs<br/>cálculos de combustível<br/>e consumo"]
        session["session/<br/>gravação CSV e JSON (v1–v3),<br/>recorte (slice), códigos e prontidão"]
        report["report.rs<br/>resumo da gravação para<br/>o relatório: mín/méd/máx,<br/>indícios, gráficos"]
        simulator["simulator.rs<br/>carro virtual com defeitos,<br/>falhas de clone e 2 centrais"]
        adaptertest["adapter_test.rs<br/>versão real do ELM327"]
        ecuscan["ecu_scan.rs<br/>centrais e identificação"]
        safety["safety.rs<br/>filtro só leitura<br/>do Terminal AT"]
        maker["maker.rs + catálogos de dados<br/>parâmetros do fabricante<br/>(modos 21/22)"]
    end
    adaptertest --> elm327
    ecuscan --> elm327
    elm327 --> transport
    elm327 --> response
    elm327 --> pid & dtc & vin & readiness & mode06
    maker --> elm327
    simulator -. "é um" .-> transport
    interpret --> pid
    fuel --> pid
    session --> pid
    report --> session & interpret
```

### Ferramentas de diagnóstico do adaptador e do carro

Os dois testes mudam configurações do adaptador por alguns segundos e sempre terminam com um reinício (`ATZ`) e a configuração de volta. Nenhum deles grava nada no adaptador nem na central do carro.

```mermaid
flowchart LR
    subgraph teste["Teste do adaptador (adapter_test.rs)"]
        t1["Envia comandos AT<br/>de cada versão<br/>(1.0 até 2.1)"] --> t2["Conta aceitos (✓)<br/>e recusados (?)"] --> t3["Versão real x versão anunciada<br/>→ é clone?"]
    end
    subgraph busca["Busca de centrais (ecu_scan.rs)"]
        b1["ATH1: liga os endereços<br/>nas respostas"] --> b2["0100 para todas:<br/>quem respondeu?<br/>(7E8 motor, 7E9 câmbio...)"] --> b3["Para cada uma (ATSH):<br/>nome (09 0A) e<br/>identificação UDS (22 F1xx)"]
    end
    t3 & b3 --> r["ATZ + configuração<br/>(Elm327::reconfigure)"]
```

### Parâmetros do fabricante (piloto)

Além dos parâmetros padrão, alguns modelos têm leituras estendidas da montadora, como temperatura do óleo, marcha engatada e temperatura do câmbio. O catálogo do OBDb fica em `data/maker_params.json`, gerado por `tools/obdb_import.py`. A tabela do Onix 2022, em `data/maker_chevrolet_onix.json`, vem dos ensaios do projeto. O pedido vai para uma central só, e depois o adaptador volta ao modo normal, em que o pedido vai para todas.

```mermaid
flowchart LR
    pick["Painel: Escolher parâmetros<br/>→ modo Ao vivo → modelo do carro<br/>(o chassi sugere a marca)"] --> list["Verificar lista do modelo<br/>um grupo por consulta"]
    pick --> modes["Modos 02, 06 e 09<br/>leitura sob demanda"]
    list --> keys["Parâmetros marcados<br/>entram na leitura ao vivo"]
    list --> glossary["Busca e Glossário<br/>serviço, identificador, endereço CAN e bit"]
    keys --> worker["worker/polling.rs: no fim de cada ciclo,<br/>um pedido por grupo, no ritmo<br/>da faixa (rate.rs)"]
    worker --> addr["ATSH + ATCRA<br/>(endereço de uma central)"] --> ask["21 xx ou 22 xxxx<br/>(só leitura)"] --> dec["maker.rs decodifica<br/>(bits, escala, unidade)"]
    named["Painel salvo: título e parâmetros"] --> dec
    dec --> screen["Cartões, gráficos<br/>e gravações"]
    ask --> back["Próximo pedido padrão:<br/>ATSH 7DF + ATCRA<br/>(volta ao normal)"]
```

O que o programa importa do OBDb é só leitura: pedidos 21 ou 22 direto para uma central. Pedidos que exigem abrir uma sessão de diagnóstico na central ficam de fora. Um parâmetro "conferido" foi confirmado num carro de verdade (às vezes de outro país); os "experimentais" ficam escondidos até o usuário pedir.

### Só leitura: o que nunca sai do programa

O programa só lê o carro. O Terminal AT é o único lugar onde se digita um comando livre, então cada linha passa por `safety.rs` antes de ir ao adaptador, e vai exatamente como foi conferida: sem espaços, quebras de linha ou caracteres invisíveis, para que uma linha nunca leve um segundo comando escondido. Apagar códigos tem botão próprio, que pede confirmação e confere na hora se o motor e o carro estão parados.

```mermaid
flowchart TB
    terminalCopy["Copiar conversa"] --> privacyCopy["Ocultar identificadores em Privado"] --> clipboard["Área de transferência"]
    typed["Comando digitado<br/>no Terminal AT"] --> chk{"safety.rs"}
    chk -- "AT comum (ATI, ATRV, ATSP...)<br/>ou leitura (01, 02, 03, 06, 09, 22...)" --> send["Vai ao adaptador"]
    chk -- "grava no adaptador ou abre brecha<br/>(ATPP, ATSD, ATCV, ATBRD, AT@3, ATWM, ATLP, ATCAF0)" --> no1["Recusado"]
    chk -- "apagar códigos (04, 14)" --> no2["Recusado: use o botão<br/>Apagar códigos"]
    chk -- "grava, testa peças ou reinicia<br/>central (2E, 31, 27, 11, 08...)" --> no3["Recusado"]
    chk -- "cabeçalho fora de diagnóstico, adaptador enviando sozinho<br/>(ATSH 2A0, ATFCSH, ATRTR, ATCP...) ou dois AT colados" --> no6["Recusado"]
    btn["Botão Apagar códigos"] --> confirm["Confirmação"] --> eng{"Pergunta ao carro agora:<br/>giro e velocidade, cada resposta termina em >"}
    eng -- "giro e velocidade zero no prazo<br/>uma resposta exata por linha" --> clear["Envia 04 uma vez"] --> wait04["Se a central pedir mais tempo,<br/>aguarda com prazo único e limite de respostas"] --> reread["Lê os códigos de novo<br/>e mostra se sumiram"]
    eng -- "motor girando<br/>ou carro andando" --> no4["Recusado: desligue o motor"]
    eng -- "leitura ausente ou incompleta" --> no5["Recusado: confirme a ignição ligada"]
    send -- "AT que muda a configuração<br/>(ATZ, ATH1, ATSH...)" --> mark["Anota: configuração mudou"]
    mark -- "enquanto isso" --> pause["Leitura ao vivo pausada"]
    mark -- "ao sair do Terminal" --> restore["Reconfigura o adaptador<br/>como o programa espera"]
```

Comandos como `ATZ` (reiniciar) ou `ATH1` (mostrar cabeçalhos) mudam o jeito como o adaptador responde, e o painel ao vivo não entenderia as respostas. Por isso, enquanto a configuração estiver mudada, a leitura ao vivo fica pausada (os valores poderiam vir de outra central), e ao sair do Terminal o programa reconfigura o adaptador do mesmo jeito que faz depois de uma reconexão, no protocolo já encontrado e sem busca lenta. O cabeçalho (`ATSH`) só aceita endereços de diagnóstico: outro endereço poderia chegar a um módulo que entende os bytes como uma ordem (porta, luzes, painel).

---

## 5. Saúde da conexão: travamento e reconexão

A exclusão de um perfil considera as viagens ainda em memória. A fila aguarda a gravação em curso e descarta novas tentativas do perfil excluído. A gravação de diagnóstico continua em RAM até a parada.

Cada pedido de diagnóstico guarda a conexão, a revisão do vínculo e a identificação do carro. A tela descarta respostas antigas. A checagem rápida usa apenas amostras recebidas desde o início da checagem.

Adaptadores clones às vezes travam, reiniciam sozinhos numa queda de tensão (na partida do motor) ou perdem o Bluetooth. O trabalhador da conexão (`worker/link.rs`) observa cada resposta com a ajuda de `health.rs` e reage sozinho. A tela mostra uma faixa amarela enquanto isso acontece.

```mermaid
stateDiagram-v2
    [*] --> Abrindo
    Abrindo --> Normal: tentativa vigente e central responde
    Abrindo --> AguardandoVeiculo: tentativa vigente e central sem resposta
    Abrindo --> Desconectado: cancelamento ou falha ao abrir
    Normal --> AguardandoVeiculo: três ciclos OBD sem amostra
    Normal --> VerificandoAdaptador: reinício ou falha persistente
    VerificandoAdaptador --> Normal: central confirmou resposta válida
    VerificandoAdaptador --> AguardandoVeiculo: adaptador responde
    AguardandoVeiculo --> AguardandoVeiculo: nova consulta após cinco segundos com leitura ativa (ou nos dois minutos após abrir ou reabrir o adaptador)
    AguardandoVeiculo --> Normal: resposta OBD válida
    VerificandoAdaptador --> Reconectando: adaptador inacessível
    Normal --> Reconectando: transporte caiu
    AguardandoVeiculo --> Reconectando: transporte caiu
    Reconectando --> AguardandoVeiculo: porta reaberta, central sem resposta
    Reconectando --> Normal: porta reaberta e resposta OBD válida
    Reconectando --> Desconectado: prazo de três minutos ou cancelamento
    Desconectado --> [*]
```

Ao conectar, a primeira busca é rápida: o protocolo lembrado e a busca automática do adaptador. Se o carro não responde, quase sempre é a ignição desligada, então o programa não testa os protocolos um por um nessa hora e já mostra o aviso. Nos dois minutos seguintes ele procura o carro sozinho a cada cinco segundos, mesmo sem leitura ao vivo, e conecta assim que a ignição é ligada. **Tentar de novo** faz a busca completa, com os protocolos um por um (para carro que não aparece na busca automática).

Na reconexão, o programa localiza a porta pelo número de série do USB ou pelo endereço do Bluetooth clássico. Se a identificação estiver ausente ou for ambígua (comum em cabo USB clone sem número de série), a tela avisa ao conectar que não há reconexão automática, e é preciso selecionar a porta manualmente. Se o adaptador reabrir antes de a ignição ligar, o programa procura o carro por mais dois minutos mesmo sem leitura ao vivo. Depois de reconectar, o chassi (VIN) confirma o carro. Se o chassi não vier, a tela pergunta se é o mesmo carro e a coleta espera a resposta.

Com o adaptador parado (sem leitura ao vivo), um `ATRV` silencioso a cada 10 s percebe a queda cedo. No modo demonstração dá para provocar cada falha (Conexão → "Simular falhas de adaptador clone").

### Conexão otimizada: perfil por adaptador + carro

**Otimizar agora** compara formas de leitura usando o mesmo agrupamento, intervalos e divisão de pedidos do painel ao vivo. O teste descarta o quadro interrompido. O programa guarda a escolha e o resultado para o adaptador e o carro.

```mermaid
flowchart TD
    A[Conectou ou reconectou em Padrão] --> I{Carro confirmado?}
    I -- Não --> P
    I -- Sim --> B{Otimização escolhida para este adaptador e carro?}
    B -- Não --> P[Modo padrão: até 6 parâmetros por pedido]
    B -- Sim --> C[Confere as opções do perfil no adaptador]
    C -- "Opções passaram" --> O[Modo otimizado]
    C -- "Recusado, cortado ou duas centrais" --> P
    O --> D{Resposta com o dígito veio completa?}
    D -- Sim --> O
    D -- "Não: pede de novo sem o dígito" --> E{Recusa, duas centrais ou três falhas?}
    E -- Não --> O
    E -- Sim --> P
    T[Otimizar agora] --> TB[Básico: padrão e otimizado]
    T --> TC[Completo: quatro configurações em três cargas de leitura]
    TB & TC --> V{Mesmo carro e conexão, teste concluído?}
    V -- Sim --> S[Salva o perfil e ativa a recomendação]
    V -- Não --> X[Não salva perfil]
    S --> B
    K[Otimizações prontas: embutidas no programa ou importadas de arquivo] --> M{Mesma versão do adaptador, protocolo e marca?}
    M -- "Sim: a pessoa confirma" --> S2[Copia como perfil deste adaptador e carro]
    M -- "Não: aviso antes de usar" --> S2
    S2 --> B
    F[Arquivo .obd2-conexao.json] -- "Importar: conferido, entra como Testado por outra pessoa" --> K
    S -- Exportar --> F
```

Legenda: o "dígito 1" no fim do pedido (por exemplo `010C0D1`) avisa o adaptador que só uma central vai responder, então ele não espera as outras. Só vale para pedidos cuja resposta cabe numa única mensagem do carro (até 7 bytes). Um pedido com um só parâmetro também pode ser validado. No teste, repetir o pedido sem o dígito recupera a leitura e conta como falha da otimização. Nenhum comando novo é gravado no adaptador nem no carro. As **otimizações prontas** (`linkbase.ts`) e os arquivos importados só trazem as duas opções de leitura, nunca comandos; cada uma tem um selo de confiança (*Testado por você*, *por nós*, *por outra pessoa* ou *Não testado*) e passa pela mesma conferência ao conectar.

---

## 6. Telas e módulos da interface

A busca carrega o índice local de documentos ao abrir. A tela de documentação carrega o leitor sob demanda e descarta o resultado se o usuário já mudou de tela.

A edição de regras invalida as confirmações afetadas e atualiza o resumo aberto. A taxa tem um elemento próprio. Teclado e atalhos do Terminal AT compartilham um único pedido vinculado à conexão e ao veículo.

Cada tela é um arquivo em `src/views/`. Os módulos de cálculo ficam em `src/` e trabalham com os mesmos dados ao vivo, por isso funcionam igual com o carro e com uma gravação reproduzida.

```mermaid
flowchart LR
    subgraph telas["Telas (src/views/)"]
        connection["Conexão<br/>+ teste do adaptador"]
        dashboard["Painel ao vivo"]
        findings["Quadro Interpretação<br/>dos dados: indícios e<br/>causas possíveis<br/>views/findings.ts"]
        refueldlg["Janela Abasteci<br/>views/refuel-dialog.ts"]
        safetydlg["Aviso de segurança<br/>ao abrir o programa<br/>views/safety.ts"]
        hud["HUD"]
        journey["Viagem<br/>Iniciar/Encerrar, análise<br/>de consumo, relatório<br/>views/journey.ts"]
        performance["Testes de desempenho<br/>(uma prova por vez)"]
        guided["Testes guiados<br/>bateria, sondas,<br/>mapa de correção"]
        prepurchase["Checagem pré-compra<br/>assistente em 5 etapas<br/>views/prepurchase.ts"]
        charts["Gráficos"]
        diagnostics["Códigos de falha<br/>+ Modo 06: só testes concluídos<br/>podem ser aprovados"]
        vehicle["Veículo e prontidão<br/>centrais e posições das sondas (PID 13)"]
        terminal["Terminal AT"]
        sessions["Gravações e relatórios"]
        glossary["Glossário"]
        docsview["Documentação<br/>guias, regras, diagramas,<br/>dados e licenças"]
        settings["Configurações"]
    end
    subgraph modulos["Módulos (src/)"]
        store["store.ts<br/>estado e avisos"]
        api["api.ts<br/>ponte com o Rust"]
        trip["trip.ts + trips.ts<br/>consumo, Trip A e Trip B"]
        refuel["refuel.ts<br/>ajuste pelo abastecimento"]
        cost["cost.ts + fuels.ts<br/>combustíveis por região,<br/>custo e gasolina × etanol"]
        perf["perf.ts<br/>detecção 0-100 etc."]
        battery["battery.ts<br/>etapas e limites do<br/>teste de bateria"]
        o2test["o2test.ts<br/>temperatura e cobertura das sondas<br/>antes do resultado do catalisador"]
        trims["trims.ts<br/>mapa de correção<br/>de combustível"]
        ppmod["prepurchase.ts<br/>semáforo de cada item,<br/>histórico e comparação"]
        ppreport["views/prepurchase-report.ts<br/>relatório pré-compra"]
        m06hints["mode06hints.ts<br/>indícios dos testes<br/>da central (Modo 06)"]
        m06status["mode06.ts<br/>aprovados, reprovados<br/>e pendentes"]
        dtcadvice["dtcadvice.ts<br/>aviso de código da montadora<br/>sem descrição confiável"]
        dtcpat["dtcpatterns.ts<br/>o que os códigos<br/>indicam juntos"]
        makerts["maker.ts + views/maker-picker.ts<br/>modelo do carro e parâmetros<br/>do fabricante no Painel"]
        alerts["alerts.ts<br/>alertas e bipe"]
        playback["playback.ts<br/>reprodução"]
        prefs["prefs.ts<br/>preferências e perfis"]
        units["units.ts<br/>unidades"]
        gauge["gauge.ts<br/>mostradores"]
        theme["theme.ts<br/>temas e botão dia/noite"]
        presets["presets.ts<br/>painéis por sistema, por problema e gráficos<br/>turbo e MAP separados<br/>etanol e pressão na mistura"]
        selected["store.ts<br/>salva os sinais e o painel escolhido<br/>e limita a fila durante a busca"]
        calc["calc.ts<br/>parâmetros calculados<br/>(consumo L/h e km/L)"]
        share["share.ts<br/>cartão 'Copiar imagem'"]
        warmup["warmup.ts<br/>motor frio / pronto"]
        summary["summary.ts + drive-summary.ts<br/>resumo ao desligar o motor"]
        fcover["fuel-coverage.ts<br/>quanto do tempo o consumo<br/>foi lido: inteiro, parcial ou sem total"]
        drives["drives.ts + views/drive-history.ts<br/>resumos automáticos de viagem,<br/>gasolina × etanol, totais do mês"]
        jlive["journey-live.ts<br/>grava a viagem<br/>(1 amostra por segundo)"]
        janalyze["journey.ts<br/>análise: onde o combustível<br/>foi gasto, faixas de velocidade,<br/>jeito de dirigir, dicas"]
        jstore["journey-store.ts<br/>viagens salvas (IndexedDB)"]
        storage["storage.ts<br/>lê e grava o localStorage,<br/>conferindo o formato"]
        jreport["views/journey-report.ts<br/>números da tela, relatório,<br/>CSV e cartão de imagem"]
        precheck["precheck.ts<br/>checagem antes da estrada:<br/>códigos, luz, bateria/alternador,<br/>temperatura"]
        search["search.ts + views/search.ts<br/>busca Ctrl+F / Ctrl+K"]
        mini["views/mini.ts<br/>mini janela por cima das outras"]
        safety["safety.ts<br/>versão do aviso de segurança<br/>e se já foi aceito"]
        recdiag["recording-diagnostics.ts<br/>lê códigos, prontidão e<br/>Modo 06 e aguarda a finalização"]
        reportview["views/report.ts<br/>monta o relatório HTML"]
        i18n["i18n.ts + locales/<br/>textos pt-BR, en-US e en-GB<br/>(English Europe)"]
        upresets["unit-presets.ts<br/>unidades de cada idioma"]
        docsmod["docs.ts<br/>documentos embutidos<br/>(README e docs/*.md,<br/>em cada idioma)"]
        speedcheck["speedcheck.ts<br/>descarta leitura de velocidade<br/>impossível (ex.: 255 km/h<br/>por uma leitura)"]
    end
    dashboard --> gauge & trip & alerts & presets & warmup & findings & makerts
    dashboard --> selected
    presets --> selected
    dashboard --> savedLayouts["Meus painéis<br/>criar, renomear, editar, duplicar, excluir e desfazer"] --> prefs
    diagnostics --> dtcadvice
    diagnostics --> dtcpat
    settings --> buildinfo["Sobre<br/>versão do app + revisão incorporada pelo Vite"]
    settings --> safetydlg
    safetydlg --> safety
    safetydlg --> bbintro
    reportview --> dtcadvice
    reportview --> dtcpat
    trip --> refuel
    perf & trip & summary & jlive & janalyze --> speedcheck
    dashboard --> refueldlg
    refueldlg --> refuel
    charts -- "parâmetros escolhidos<br/>também são lidos" --> store
    hud --> warmup & mini
    diagnostics & charts --> share
    charts --> presets & calc & trip
    charts -- "gravação aberta: zoom sincronizado, modo sobrepor,<br/>marcadores na timeline e linha interrompida em cada lacuna" --> playback
    store --> calc
    diagnostics --> m06hints
    diagnostics & reportview & ppmod & m06hints --> m06status
    dashboard --> summary
    summary --> trip & cost & share
    summary --> drives
    summary & janalyze & drives & jreport --> fcover
    journey --> jlive & janalyze & jstore & jreport & drives & precheck
    jlive --> trip & jstore
    jlive -- "parâmetros da viagem<br/>também são lidos" --> store
    jreport --> cost & share & reportview
    search --> glossary & diagnostics & docsview
    docsview --> docsmod & safetydlg & glossary
    settings --> docsview
    performance --> perf
    guided -- "estado do motor e<br/>leituras contínuas de tensão" --> battery
    guided --> o2test & trims
    prepurchase --> ppmod & ppreport & recdiag
    ppmod --> battery & m06hints
    sessions --> playback
    dashboard & sessions --> recdiag
    sessions --> reportview
    settings --> prefs & units & theme
    connection --> prefs
    dashboard & hud & charts & performance --> units
    telas --> store
    telas --> api
    telas --> i18n
    units & prefs --> upresets
    drives & store --> storage
    trip & alerts --> prefs
    dashboard --> cost
    cost --> prefs
```

Arquivos de apoio que não têm caixa própria no desenho, para quem procura no código:

- **Telas menores e partes de telas (`src/views/`):** `chart-image.ts` e `charts-data.ts` (figura e dados da tela Gráficos), `connection-form.ts` (formulário da Conexão), `connection-choices.ts` (conectar ao abrir e reconectar sozinho), `dashboard-panels.ts` (painéis salvos do Painel), `debug-mode.ts` (Modo Desenvolvedor), `engine-settings.ts` (dados do motor em carro só com MAP), `history.ts` (histórico unificado e cota), `link-optimization.ts` (Conexão otimizada), `parameter-modes.ts` (visões do Painel: quadro congelado, testes e identificação), `playback-fault.ts` (aviso de falha na reprodução), `quick-check.ts` (checagem rápida ao conectar, a mesma da checagem antes da estrada), `guided-last.ts` (último resultado dos testes guiados), `settings-blocks.ts` (abre as Configurações no bloco pedido pela busca) e `verify.ts` (botão Conferir: do problema ao teste guiado ou painel que o confirma); as demais telas (`charts.ts`, `connection.ts`, `glossary.ts`, `guided.ts`, `hud.ts`, `performance.ts`, `sessions.ts`, `settings.ts`, `terminal.ts`, `vehicle.ts`) têm caixa própria acima.
- **Módulos (`src/`):** `main.ts` (início do programa e diálogo de fechamento), `ui.ts` (peças de tela comuns), `recording-events.ts` (registro de eventos), `trip-pill.ts` (etiqueta **Viagem** no alto e aviso de viagem que continua), `awake.ts` (manter a tela ligada e o computador acordado), `debuglog.ts` (diário do Modo Desenvolvedor), `linkprofile.ts` (perfil da conexão otimizada), `protocolmemory.ts` (protocolo lembrado por adaptador e carro), `playback-faults.ts` (falhas na reprodução), `vin.ts` (chassi), `profile-data.ts` (exclusão de dados do perfil no histórico, mantendo o perfil se a remoção for parcial), `views/car-choice.ts` (pergunta "Qual carro é este?"), `file-dialog.ts` (janelas de abrir e salvar), `plot-size.ts` (tamanho dos gráficos), `analysis-export.ts` (exportação Markdown `Direct`), `engine-settings.ts` (validação de cilindrada e eficiência volumétrica), `fuel-calculation.ts` (cálculo da vazão de combustível), `readiness-summary.ts` (resumo da prontidão), `recording-owner.ts` (confirmação do veículo dono ao importar ou exportar), `recording-statistics.ts` (estatísticas e percentis de gravações) `extremes.ts` (mínimo e máximo ao vivo, sem as leituras de motor parado) `privacy.ts` (escolha de privacidade guardada para os nomes de arquivo) e `limits.ts` (tabela única de limites de tensão e temperatura, igual em todas as telas).
- **App em Rust (`src-tauri/src/`):** `files.rs` (abrir e salvar arquivos com permissão de uso único), `history/` (histórico unificado `historico/<uuid>/`, retenção e baselines), `postprocess.rs` (fila em segundo plano Passo 2), `analysis_export.rs` (exportação Markdown v3.0.1), `example.rs` (viagem fictícia de "Ver um exemplo", com `views/example.ts`) e `main.rs` (ponto de entrada do aplicativo).
- **Núcleo, análise e teste de velocidade:** `crates/obd-core/src/optimize.rs` (conexão otimizada) e `elm327/route.rs` (rota do motor, com nova comparação após respostas inconclusivas), `fault_watch.rs` (`FaultWatch`), `error.rs` e `transport/mod.rs` (interface comum dos transportes); `crates/obd-ai/src/markdown.rs` e `markdown/` (`metadata.rs`, `encoding.rs`), `privacy.rs`, `redact.rs` e `debug/` (`collector.rs`, `read.rs`, `export.rs`, `writer.rs`); e `crates/obd-teste-velocidade/src/` (`lib.rs`, `bateria.rs`, `hipoteses.rs`, `sim.rs`, `sim_onix.rs`, `main.rs`).

### Tela Viagem: do botão Iniciar ao relatório

```mermaid
flowchart LR
    start["Iniciar viagem"] --> live["journey-live.ts<br/>pede ao adaptador o que a<br/>análise precisa e guarda<br/>1 linha por segundo"]
    live -- "a cada 30 s" --> db[("IndexedDB<br/>(sobrevive se o programa fechar)")]
    db -- "falha ao salvar" --> retry["Avisa na janela e mantém<br/>as amostras para nova tentativa"]
    retry --> live
    close["Fechar o programa"] -- "aguarda salvar a viagem" --> db
    stop["Encerrar"] --> db
    rec["Gravação salva (.json)"] -- "Analisar uma gravação" --> db
    db --> an["journey.ts<br/>analyze()"]
    an --> screen["Tela: números, dicas,<br/>onde o combustível foi gasto,<br/>faixas de velocidade, gráficos"]
    an --> pdf["Relatório (PDF)"] & csv["Planilha (CSV)"] & img["Copiar imagem"]
    hist["Histórico automático<br/>(drives.ts)"] -- "média do carro" --> an
    cuts["Cortes escolhidos<br/>(manter / tirar um trecho)"] -- "applyCuts()" --> an
    an -- "duas viagens: compare()" --> cmp["Comparação<br/>lado a lado"]
    chk["Checagem antes da estrada"] --> pc["precheck.ts<br/>evaluate()"]
```

Os cortes ficam guardados junto com a viagem (o campo `cuts`), sem apagar as linhas originais: desfazer é só esvaziar a lista. A checagem antes da estrada pede ao adaptador, por uns segundos, rotação, temperatura e tensão (`state.extraKeys` em `store.ts`), lê os códigos de falha e a prontidão e depois devolve a leitura como estava.

O programa grava uma amostra por segundo com velocidade, rotação, carga, borboleta, temperatura, correções de combustível, malha fechada, etanol (flex) e os sinais de consumo que a análise usa. A viagem usa os ajustes do início e calcula a média com velocidade e vazão válidas no mesmo intervalo. O aviso de temperatura usa apenas amostras quentes contínuas. A leitura zero conta. Lacunas e pausas ficam fora dos totais. Trocar de perfil pausa a coleta até voltar ao perfil original.

### Checagem pré-compra: das leituras ao semáforo

```mermaid
flowchart LR
    dados["1. Dados do carro<br/>chassi do documento,<br/>km do painel"] --> off
    off["2. Motor desligado<br/>chassi da central, códigos,<br/>prontidão, contadores desde a<br/>limpeza, hodômetro, bateria,<br/>chassi de cada central"] --> idle
    idle["3. Partida e marcha lenta<br/>queda na partida (battery.ts),<br/>alternador, mistura, alertas;<br/>depois Modo 06 e códigos de novo"] --> drive
    drive["4. Volta de teste (opcional)<br/>gravação normal analisada<br/>pela interpretação automática"] --> rules
    rules["prepurchase.ts<br/>evaluate(): verde, amarelo,<br/>vermelho ou não verificado<br/>para cada item"] --> res["5. Resultado<br/>semáforo geral = pior item"]
    res -- "Uma vez por avaliação" --> hist[("Histórico no computador<br/>(até 30 checagens)")]
    res & hist --> report["Relatório de pré-compra<br/>aplica a opção de Privacidade"]
    report --> output["Prévia, HTML e PDF"]
    hist --> cmp["Comparar 2 ou 3 carros<br/>lado a lado"]
```

Cada leitura é opcional: o que o carro não responde vira "Não verificado" (cinza), nunca verde. O semáforo geral é o pior item encontrado. Para o chassi de cada central, a procura de centrais (`ecu_scan.rs`) pergunta a cada uma o chassi gravado (Modo 09, PID 02). Os contadores e o hodômetro são lidos uma vez pelo comando `read_pids`, sem mexer na leitura ao vivo.

### Documentação dentro do programa

Os documentos do projeto (este arquivo incluído) entram no programa na hora de gerar o instalador, então abrem sem internet e sempre batem com a versão instalada. Cada documento existe em português (`docs/`) e em inglês (`docs/en/`); a tela escolhe o do idioma do programa e, no inglês da Europa, aplica a grafia britânica ao texto em inglês. A tela **Documentação** mostra a lista, transforma o texto em página e desenha os diagramas com o Mermaid, que só é carregado quando um documento com diagrama é aberto, nas cores do tema escolhido. Os números da página inicial (quantos códigos de falha, fabricantes, parâmetros) vêm das próprias bases do programa, pelo comando `data_info`.

```mermaid
flowchart LR
    files["README.md e docs/*.md<br/>(inclusive as regras do projeto<br/>e as notas da versão) + cópias<br/>em inglês em docs/en/"]
    build["Geração do instalador<br/>junta os textos ao programa"]
    docsmod["docs.ts<br/>lista, títulos das seções<br/>e para onde cada link vai,<br/>por idioma"]
    view["Tela Documentação<br/>views/docs.ts"]
    marked["marked<br/>texto → página"]
    mermaid["Mermaid<br/>desenha os diagramas<br/>(carregado só quando precisa)"]
    data["Comando data_info<br/>tamanho das bases de códigos<br/>de falha e de fabricantes"]
    search["Busca Ctrl+F<br/>acha as seções"]
    files --> build --> docsmod --> view
    view --> marked & mermaid
    view --> data
    search --> docsmod
```

Links entre documentos abrem na própria tela; links para sites e para arquivos de código abrem no navegador (no GitHub). Um teste confere que todo link para uma seção de outro documento aponta para uma seção que existe e que os documentos em português e em inglês têm a mesma estrutura.

### Quando a leitura ao vivo liga e desliga

Conectar não liga a leitura. Ela começa ao abrir o Painel ao vivo ou o HUD e continua ao trocar de tela, para os gráficos, o computador de bordo e a gravação seguirem recebendo dados. O botão **Pausar leitura** desliga; depois ele vira **Retomar leitura**, e o Painel e o HUD não religam sozinhos até você retomar ou conectar de novo. Quem decide é `autoStartReading` em `views/dashboard.ts`, com a marca `readingPaused` em `store.ts`. Nos painéis salvos e em **Selecionados**, o painel e a fila de leitura usam a mesma seleção e incluem os parâmetros que ainda aguardam confirmação. O seletor é aberto na própria página. Pressionar **Esc** o recolhe e devolve o foco ao botão, depois de fechar qualquer janela sobreposta que esteja aberta.

```mermaid
stateDiagram-v2
    [*] --> Conectado: Conectar
    Conectado --> Lendo: abrir Painel ao vivo ou HUD
    Conectado --> Lendo: Iniciar leitura nos Gráficos
    Conectado --> Lendo: Gravar, Mini janela,<br/>teste guiado ou de desempenho
    Lendo --> Lendo: atualizar sensores sem alterar<br/>o modo nem o prazo do teste
    Lendo --> Lendo: encerrar teste e voltar ao modo normal<br/>se já estava lendo
    Lendo --> Lendo: trocar de tela<br/>(gráficos e trips seguem)
    Lendo --> Pausado: botão "Pausar leitura"
    Pausado --> Pausado: abrir Painel ou HUD<br/>(não religa sozinho)
    Pausado --> Lendo: "Retomar leitura" no Painel, HUD ou Gráficos,<br/>Gravar ou Mini janela
    Pausado --> Lendo: teste guiado ou de desempenho<br/>(volta a Pausado ao sair)
    Lendo --> [*]: Desconectar
    Pausado --> [*]: Desconectar
```

### Quando um parâmetro para de responder

```mermaid
flowchart LR
    support{"Suporte anunciado<br/>ou observado?"}
    read["Pedido de leitura"] --> ok{"Amostra válida?"}
    ok -->|Sim| show["Exibe valor recebido"]
    ok -->|Não| missing["Sem leitura<br/>lacuna no gráfico"]
    missing -->|Três falhas do parâmetro| support
    support -->|Sim| retry["Nova tentativa espaçada"]
    support -->|Ainda não| manual["Aguarda retomar a leitura"]
    retry & manual --> read
```

### Testes de desempenho: uma prova por vez

Na tela **Testes de desempenho** só a prova marcada em **Fazer esta prova** mede; as outras ficam apagadas. `perf.ts` acompanha a velocidade e reconhece sozinho o começo e o fim. A retomada (40–80, 80–120) só vale partindo de velocidade constante, como numa ultrapassagem de verdade. O modo normal prioriza a velocidade e alterna a leitura dos outros sensores. O modo preciso para uma prova pausa os demais sensores e retoma a leitura após resultado, descarte, cancelamento ou tempo esgotado.

```mermaid
stateDiagram-v2
    [*] --> Esperando
    Esperando --> Medindo: 0–100: carro parado e sai do lugar
    Esperando --> Constante: retomada: velocidade perto da inicial<br/>(8 abaixo a 2 acima, variando até 4 km/h)
    Constante --> Medindo: 2 s constante e acelera fundo
    Esperando --> Medindo: 100–0: passa de 100 km/h freando
    Medindo --> Resultado: cruza a velocidade final<br/>(ou para, no 100–0)
    Medindo --> Esperando: alivia o pé, 3 s sem subir<br/>ou falha de leitura (descarta)
    Resultado --> Esperando: guarda tempo, distância<br/>e aceleração média
```

---

## 7. Perfis de veículos e unidades

Cada carro tem um perfil com combustível, dados do motor, alertas e resultados de desempenho. Cilindrada e EV começam vazias. O programa reconhece o carro pelo chassi (VIN). Nada é salvo até o perfil do carro estar definido, e com o carro conectado o perfil não pode ser trocado. As unidades só mudam o que aparece na tela: por dentro tudo continua no sistema métrico do OBD2.

```mermaid
flowchart TB
    connect["Conectar"] --> vin["Ler o chassi (VIN)"]
    vin --> q1{"Algum perfil tem<br/>esse VIN?"}
    q1 -- sim --> switch["Ativa esse perfil"]
    q1 -- não --> ask{"Qual carro é este?<br/>(nada é salvo até responder)"}
    vin -- indisponível --> ask
    ask -- "criar perfil" --> learn["Cria um perfil<br/>(com o VIN, se houver)"]
    ask -- "perfil ainda sem VIN" --> adopt["Esse perfil guarda o VIN"]
    ask -- "não salvar" --> off["Mostra as leituras,<br/>não guarda nada"]
    switch & learn & adopt --> use["Consumo, alertas, desempenho e histórico<br/>usam só os dados desse carro"]
    demo["Modo demonstração"] --> padrao["Perfil Padrão em memória,<br/>descartado ao sair"]

    raw["Valor do carro<br/>(métrico: km/h, °C, kPa)"] --> conv["units.ts<br/>converte só na hora de mostrar"]
    conv --> screen["Tela: mph, °F, psi, bar,<br/>milhas, galões, mpg..."]
    raw --> files["Gravações e arquivos<br/>continuam métricos"]
```

### Combustíveis por região

Cada país vende misturas diferentes: no Brasil a gasolina tem 32% de etanol, nos EUA e na Europa quase sempre 10% (E10). Isso muda a conta de consumo, então a lista de combustíveis acompanha o idioma (dá para escolher outra região em **Configurações → Veículos**). Ao trocar, cada carro vai para o mesmo tipo de combustível vendido lá; nada é apagado.

```mermaid
flowchart LR
    lang["Troca de idioma"] --> region
    pick["Escolha manual em<br/>Configurações → Veículos"] --> region
    region{"Região dos<br/>combustíveis"}
    region -- "Português (Brasil)" --> br["Brasil<br/>gasolina E32, premium E25,<br/>etanol, diesel B15, E0"]
    region -- "English (US)" --> us["EUA<br/>regular/midgrade/premium E10,<br/>E15, E85, E0, diesel, B20"]
    region -- "English (Europe)" --> eu["Europa e Reino Unido<br/>E10, E5, E85, diesel B7,<br/>HVO100, GLP"]
    br & us & eu --> same["Cada carro vai para o<br/>combustível do mesmo papel<br/>(comum → E10, diesel → diesel)"]
    same --> calc["Consumo usa a relação<br/>ar/combustível e a densidade<br/>da mistura daquela região"]
    same --> money["Preços guardados por combustível,<br/>moeda da região (R$, $, €)"]
```

### Trocar o idioma troca as unidades

Escolher um idioma aplica as unidades usuais dele e redesenha todas as telas na hora. Os textos são escritos com valores métricos ("abaixo de 60 °C"); na hora de mostrar, `units.ts` converte esses números para as unidades escolhidas. O inglês da Europa (en-GB) não é um arquivo traduzido à parte: ele é gerado do inglês dos EUA trocando a grafia americana pela britânica (gasoline → petrol, liter → litre).

```mermaid
flowchart LR
    pick["Usuário escolhe o idioma"] --> preset{"Qual idioma?"}
    preset -- "Português (Brasil)" --> br["km/h · °C · kPa · km/L"]
    preset -- "English (US)" --> us["mph · °F · psi · mpg"]
    preset -- "English (Europe)" --> eu["km/h · °C · bar · L/100 km"]
    br & us & eu --> save["Salva as unidades<br/>(dá para ajustar depois)"]
    save --> redraw["Redesenha todas as telas<br/>e descreve de novo os códigos lidos"]
    texts["Textos com valores métricos<br/>'abaixo de 60 °C'"] --> filter["units.ts converte<br/>'abaixo de 140 °F'"] --> redraw
    us_txt["en-US.ts"] --> gb["en-GB.ts<br/>grafia britânica automática"]
```

### Como o consumo é calculado e o ajuste pelo abastecimento

O **Computador de bordo** começa desligado. Com ele ativo, `trip.ts` atualiza Trip A/B e guarda a fonte observada no perfil. `fuel-calculation.ts` fornece a leitura de vazão para os gráficos e a tela Viagem. O programa reaproveita sinais existentes e consulta o teor de etanol mais devagar. Na primeira leitura válida de um carro só com MAP, pode perguntar pelos dados do motor. Com a cilindrada preenchida, `refuel.ts` compara os litros da bomba com uma referência interna a 100% de EV. O ciclo precisa de pelo menos 50 km, leitura contínua e o mesmo combustível. Um resultado mais de 25% diferente da média exige confirmação. Para MAF, o programa calibra o fator geral existente. Uma gravação manual leva os ajustes de consumo do início para uso na reprodução e importação.

```mermaid
flowchart TB
    car["Sensores que o carro informa"] --> q1{"Vazão de combustível<br/>(PID 5E)?"}
    q1 -- sim --> pid["Consumo direto da central<br/>(sem ajuste)"]
    q1 -- não --> q2{"Sensor MAF?"}
    q2 -- sim --> maf["Ar do MAF ÷ relação ar/combustível<br/>× fator de correção (padrão 100%)"]
    q2 -- não --> map["Pressão MAP + rotação + temperatura<br/>× cilindrada × EV (ambas informadas)"]
    full["Tanque cheio"] --> sum["Soma os litros calculados<br/>e os km, só com o programa lendo"]
    sum --> fill["Abasteci: janela pede<br/>os litros da bomba"]
    fill --> check{"≥ 50 km, ≥ 3 L,<br/>sem falhas de leitura,<br/>resultado na faixa?"}
    check -- não --> ignore["Avisa e não muda nada"]
    check -- sim --> avg["Média dos últimos 5 abastecimentos<br/>(distância pondera o ajuste MAF)"]
    avg -- "carro só com MAP" --> map
    avg -- "carro com MAF (Avançado)" --> maf
    ignore & avg --> restart["Recomeça a soma<br/>(o tanque está cheio de novo)"]
```

---

## 8. Onde os dados ficam guardados

Novas viagens ao vivo recebem identificadores aleatórios. Ao excluir por perfil, a transação confere o proprietário antes de apagar metadados, linhas e lotes.

O Histórico lê a lista uma vez para montar a tela e calcular a cota. Se a consulta conjunta falhar, a interface pede apenas a lista. Em históricos grandes, os controles são criados ao expandir Ações.

```mermaid
flowchart LR
    subgraph pc["No seu computador"]
        ls[("Memória do programa<br/>(localStorage do WebView2)")]
        files[("Arquivos que você salva")]
    end
    prefs["Preferências, perfis,<br/>alertas, unidades, tema, idioma"] --> ls
    carChange["Trocar de carro"] --> resetRun["Encerrar prova e carregar a escolha"] --> perfres
    perfres["Resultados de desempenho<br/>(por perfil)"] --> ls
    fillsum["Trip A/B e soma desde o<br/>tanque cheio (por perfil)"] --> ls
    drv["Histórico de viagens<br/>e prova de desempenho escolhida"] --> ls
    conflict["Conflito ao iniciar a viagem"] --> restorePolling["Retomar leituras anteriores"]
    jrn["Viagens da tela Viagem<br/>(uma linha por segundo)"] --> idb[("Banco do programa<br/>(IndexedDB do WebView2)")]
    conn["Última conexão usada"] --> ls
    aviso["Aviso de segurança aceito<br/>(versão do texto)"] --> ls
    rec["Gravação"] -- "Passo 1 + Passo 2" --> histdir[("historico/&lt;uuid&gt;/<br/>session.json, report.json,<br/>COMPLETO_DIRETO.md")]
    histdir --> csv["CSV (Excel)"] & json["JSON (abre de novo<br/>no programa)"] & mdout["Markdown (.md)"] & report["Relatório de diagnóstico<br/>(gerado em 2º plano)"]
    chart["Gráfico"] --> png["PNG"] & mdclip["Markdown (.md)"]
    jrn --> jcsv["CSV da viagem"] & jhtml["Relatório da viagem<br/>(HTML / PDF)"]
    extjson["Arquivo .json externo<br/>(só em RAM)"] --> report
    report --> html["HTML / PDF"]
    csv & json & mdout & png & mdclip & html & jcsv & jhtml --> files
```

### Gravação e relatório

Na demonstração (e em conexões marcadas como *Não salvar*), as leituras aparecem na tela e a gravação manual fica desativada.

Ao gravar em um carro real, o programa mantém os quadros em memória (`Arc<Session>`) junto com as fotos de diagnóstico no início e no fim. Ao parar, salva imediatamente o bruto (`Passo 1`) em `historico/<uuid>/` e abre uma janela enxuta permitindo fixar a sessão no histórico ou abrir o relatório; em paralelo, uma fila em segundo plano (`Passo 2`) gera `report.json` e `COMPLETO_DIRETO.md` e grava o `baseline` em `meta.json`. Todas as exportações (`.csv`, `.json` e Markdown) saem direto do cartão da sessão no **Histórico**, e arquivos `.json` externos podem ser abertos para reprodução, gráficos ou relatório sem duplicação no histórico.

```mermaid
flowchart LR
    start(["Iniciar gravação"]) --> snap1["Lê: veículo, códigos,<br/>quadro congelado,<br/>prontidão, Modo 06"]
    start --> frames["Quadros em memória<br/>com hora de cada resposta"]
    stop(["Parar gravação"]) --> snap2["Lê de novo:<br/>códigos e prontidão"]
    snap1 & frames & snap2 --> rec[("Arc&lt;Session&gt; em memória")]
    rec -- "Passo 1" --> save["Grava meta.json e publica session.json"]
    save -- "Falha ao salvar" --> retry["Amostras ficam em memória<br/>para tentar novamente"]
    retry --> save
    save -- "Bruto salvo" --> p1[("historico/&lt;uuid&gt;/<br/>JSONL de depuração opcional")]
    p1 -- "Passo 2 (fila em 2º plano)" --> derive["Gera relatório e Markdown"]
    derive --> p2[("report.json +<br/>COMPLETO_DIRETO.md")]
    derive -- "Falha ao gerar" --> failed["Histórico mantém o bruto e<br/>oferece nova tentativa"]
    failed --> derive
    stop --> ask["Fixar no histórico?<br/>Abrir relatório?"]
    ask -- fixar --> pin["history_save()<br/>(protege da retenção)"]
    ask -- abrir relatório --> p2
    pick["Seletor de arquivo externo<br/>(.json só em RAM)"] --> validate["Validação no Rust"] --> pages["Leituras em lotes para a janela"]
    p1 & pages --> charts["Ver nos gráficos / Reproduzir"]
    p1 --> excerpt["Exportar trecho visível em Gráficos<br/>só pelo Histórico (CSV, JSON, Markdown)"]
    charts --> stats["Estatísticas do trecho visível<br/>e da gravação inteira"]
    p2 & validate --> sum["report.rs (passagem única):<br/>resumo executivo, correlação,<br/>linha ±5 s, saúde e histórico O(N)"]
    sum --> html["Relatório<br/>(Salvar PDF / imprimir / HTML)"]
    old[("Gravação de versão antiga")] -. "sem códigos<br/>e prontidão" .-> sum
```

### Salvar PDF direto

O relatório é uma página (HTML) feita na tela. Ao clicar em **Salvar PDF**, o programa pergunta onde guardar e pede ao próprio Windows (o motor WebView2, que já vem com o programa) que desenhe a mesma página em PDF, sem abrir a janela de impressão. Tudo acontece numa janela escondida e temporária, que não tem acesso ao resto do programa e some no fim. Se der erro, ou fora do Windows, o botão **Imprimir** continua servindo.

```mermaid
flowchart LR
    btn(["Botão Salvar PDF"]) --> pick["Seletor de arquivo<br/>(.pdf, autoriza só este destino)"]
    pick --> cmd["save_report_pdf<br/>pdf.rs"]
    page["Página do relatório<br/>(a mesma da tela)"] --> cmd
    cmd --> tmp[("Temporário na pasta de dados do aplicativo")]
    tmp --> hidden["Janela escondida<br/>sem scripts, mensagens da página ou acesso a objetos do Windows"]
    hidden -- "PrintToPdf<br/>A4 ou Carta" --> wv2["WebView2"]
    wv2 -- "Privacidade mantida" --> out[("PDF no destino escolhido")]
    cmd -. "no fim, ou se der erro" .-> clean["Apaga o temporário<br/>e fecha a janela"]
    cmd -. "fora do Windows" .-> print["Cai para Imprimir"]
```

### Monitoramento de falhas (`FaultWatch`)

Enquanto a leitura está ligada, `FaultChecks` (em `worker/faults.rs`) pergunta periodicamente à central se a luz de injeção acendeu e lê códigos pendentes. O `obd_core::fault_watch::FaultWatch` ignora os códigos que o carro já tinha ao conectar; se surgir um código novo ou a luz acender sem código novo, consulta códigos permanentes e quadro congelado e grava um evento (`Session.events` e `marks`) dentro da gravação ativa (se houver). Tudo é só leitura.

```mermaid
flowchart LR
    q1["A cada 5 s: luz acesa?<br/>quantos códigos? (01 01)"] --> watch{"Falha nova?<br/>(códigos antigos<br/>não contam)"}
    q2["A cada 30 s: códigos<br/>pendentes (07)"] --> watch
    alert["Alerta de leitura<br/>(record_alert_event)"] --> ev["Evento + marcador<br/>na gravação ativa"]
    watch -- sim --> lists["Lê códigos permanentes (0A)<br/>e quadro congelado (02)"]
    lists --> snap["Snapshot com link_stats"] --> ev
```

Na **versão portátil** (arquivo `portable.txt` ao lado do programa), a memória do programa fica na pasta `OBD2-Scanner-dados`, ao lado do `.exe`, em vez da pasta do usuário no Windows:

```mermaid
flowchart LR
    start(["Abrir o programa"]) --> wv{"WebView2<br/>instalado?"}
    wv -- não --> msg["Aviso com o link<br/>para baixar"]
    wv -- sim --> mk{"portable.txt ao lado<br/>e pasta gravável?"}
    mk -- sim --> here[("OBD2-Scanner-dados<br/>ao lado do programa")]
    mk -- não --> win[("Pasta do usuário<br/>no Windows")]
```

### Privacidade e geração de análises (Direct)

A política de privacidade é global (`Privado` por padrão, em `config.json`) e pode ser ajustada em **Configurações**. Ao exportar um arquivo Markdown v3.0.1 — seja pelo Histórico ou pelo recorte dos Gráficos —, `obd-ai` aplica o filtro `Redactor` e gera um formato único sem perdas em blocos de 5 minutos (`B000`): **Direct** (TSV com resumo para leitura imediata).

```mermaid
flowchart LR
    cfg["Configurações → Privacidade<br/>(Privado por padrão / Completo)"] --> redact["Redactor (privacy.rs / redact.rs)<br/>lê o diário antes de filtrar o resumo e os eventos<br/>oculta VIN, nomes atuais e anteriores do perfil e caminhos em Privado"]
    late["Diagnósticos recebidos depois da parada"] --> sess["Quadros originais + relatório atualizado"] --> gen["obd_ai::markdown (v3.0.1)"]
    gen --> redact
    redact --> direct["Direct (COMPLETO_DIRETO.md)<br/>Privacidade aplicada + MixedRle e TSV escapado"]
    direct --> regen{"Mudou revisão, privacidade, filtro,<br/>idioma ou versão do formato?"}
    regen -- sim --> gen
    regen -- não --> out(["Histórico valida e lê ou salva<br/>com o arquivo protegido"])
    out --> ask(["Perguntar a uma IA<br/>copia pergunta + Markdown para conferir"])
```

### Modo Desenvolvedor (eventos na memória e diário)

O Histórico confere os arquivos copiados antes de publicar os metadados do diário. A origem mantém o proprietário até o fim da limpeza. Ao reiniciar, o programa compara os arquivos restantes com os arquivados e conserva as duas cópias se houver divergência. A exclusão de perfil verifica gravações, diários e salvamentos pendentes antes de remover o primeiro item.

Toda conexão real mantém na memória os eventos importantes (`PreConnectRing`, 256 KiB / 512 eventos antes de conectar, e `SessionDebugCollector`, com resumos `perf` a cada 5 s); eles são guardados junto com a gravação. O **Modo depuração**, desligado por padrão e mostrado pelo **Modo Desenvolvedor** das Configurações, grava também um diário em `depuracao/` (salvo a cada segundo, até 50 MB por sessão e 200 MB no total; desliga sozinho depois de 7 dias). Na Demonstração (P18) nada é capturado nem salvo.

```mermaid
flowchart LR
    elm["Conversa com adaptador"] --> ring["PreConnectRing (256 KiB RAM)<br/>+ SessionDebugCollector (RAM)"]
    perf["Resumo perf a cada 5 s<br/>(LinkStatsTracker + LivePollGuard)"] --> ring
    ui["Telas, comandos e alertas"] --> ring
    ring --> filter["Filtro de privacidade global<br/>(privado / completo)"]
    filter --> view["Diário em depuracao/<br/>(só com o Modo depuração ligado)"]
    sessionChoice["Escolher uma sessão gravada"] --> mdSession["Exportar um arquivo Markdown"]
    view -- "Guardar no Histórico ou exportar" --> disk[("historico/&lt;uuid&gt;/ (Kind::Debug)<br/>ou arquivo .md / .jsonl")]
```

### Dados conferidos na entrada e na saída

Tudo o que o programa lê de volta é conferido antes de chegar às telas, e ele só grava onde você mandou:

```mermaid
flowchart LR
    open(["Gravação JSON aberta<br/>(sua ou de outra pessoa)"]) --> chk1{"Nome de parâmetro<br/>válido e número de<br/>verdade?"}
    chk1 -- sim --> prog["Telas, gráficos<br/>e relatório"]
    chk1 -- não --> skip["Ignorado<br/>(o resto abre normal)"]
    mem[("Memória do programa<br/>(localStorage)")] --> chk2{"storage.ts:<br/>formato certo?"}
    chk2 -- sim --> prog
    chk2 -- não --> def["Valor padrão<br/>(só o item com defeito<br/>sai da lista)"]
    save(["Salvar arquivo"]) --> chk3{"Tipo oferecido na<br/>janela de salvar?<br/>(.csv .json .html .png...)"}
    chk3 -- sim --> disk[("Arquivo")]
    chk3 -- não --> refuse["Recusado"]
```

Nada é enviado para a internet.

---

## 8a. Ferramenta de teste de velocidade (fora do app)

Programa separado, que **não entra no instalador**: mede a velocidade e a qualidade da conexão (dígito de número de respostas do ELM327, pedidos em grupo, tempos de espera, estabilidade) e gera um relatório completo. No modo `--onix`, compara maneiras de ler as leituras da montadora do Onix (serviço 22: endereço do motor, endereço geral, perguntas agrupadas, com e sem o perfil salvo). Detecta a porta e a velocidade sozinho, só lê (modos 01 e 09, e 22 no `--onix`) e devolve o adaptador ao normal no fim. Passo a passo em [TESTE-VELOCIDADE.md](TESTE-VELOCIDADE.md).

```mermaid
flowchart LR
    subgraph ferramenta["obd2-teste-velocidade (crate separada)"]
        filtro["Filtro de pedidos<br/>só modo 01 e 09"]
        rodadas["Rodadas A-B-A-B-A<br/>(sem e com o dígito)"]
        relat["Relatório .txt e .json<br/>veredito, sem chassi"]
    end
    nucleo["obd-core<br/>transporte serial + protocolo ELM327"]
    carro["Adaptador no carro<br/>(COM4, 38400)"]
    simul["Adaptador simulado<br/>(testes, sem carro)"]
    filtro --> rodadas --> relat
    rodadas --> nucleo
    nucleo --> carro
    nucleo -.-> simul
```

*Legenda: a ferramenta reaproveita o núcleo do programa sem alterá-lo; o simulador deixa testar tudo sem carro.*

---

## 8b. Ferramenta de descoberta de leituras da montadora (fora do app)

Programa separado, que **não entra no instalador**: pergunta às centrais do motor (`DA11`) e do câmbio (`DA18`) do Onix, e a outras centrais achadas com `--listar-centrais`, quais identificadores do serviço 22 existem, primeiro as candidatas do OBDb e depois todos os números, e grava as respostas para descobrir o que é cada leitura. Só lê, continua de onde parou e para sozinho se o carro deixar de responder. Passo a passo em [DESCOBERTA-PIDS.md](DESCOBERTA-PIDS.md).

```mermaid
flowchart LR
    subgraph ferramenta["obd2-descoberta (crate separada)"]
        cand["Candidatas do OBDb<br/>(candidatas_gm.json)"]
        varre["Varredura 0000-FFFF<br/>motor e câmbio"]
        grava["Gravação em ciclo<br/>com marcas das etapas"]
        lista["Listagem de centrais"]
        enderecos["CSV de centrais"]
        arq["CSV de varredura<br/>central em cada leitura"]
        confere["Confere tipo, origem,<br/>ensaio e ano-modelo"]
    end
    nucleo["obd-core<br/>read_manufacturer (só 21/22)<br/>e filtro de leitura"]
    carro["Adaptador no carro"]
    simul["Onix simulado<br/>(testes, sem carro)"]
    cand --> varre --> arq
    lista --> enderecos
    lista --> nucleo
    arq --> confere
    confere -->|Retomar| varre
    confere --> grava
    varre --> nucleo
    grava --> nucleo
    nucleo --> carro
    nucleo -.-> simul
```

*Legenda: os CSVs do carro e do simulador ficam em pastas separadas por ensaio. O cabeçalho identifica a procedência sem guardar o chassi.*

---

## 9. Verificação automática (CI)

O GitHub verifica os PRs e os commits enviados à `main`. Editar a descrição de um PR repete o checklist. O checklist usa o verificador da `main`, e um PR em rascunho precisa da ficha de passagem (T5). O Windows roda os testes e, em paralelo, monta e testa os pacotes na `main` e nos PRs que alteram o empacotamento. Os testes do núcleo só se repetem no Windows quando o núcleo muda. Uma tag ou um disparo manual na `main` prepara um rascunho com os pacotes aprovados daquele mesmo commit. O dono publica o rascunho em **Publish release**. Cada etapa tem tempo máximo, para nada ficar travado. Um PR que mexe em regras, nas instruções das IAs, nos workflows ou no verificador recebe um aviso e espera o dono, sem merge automático. Uma vez por mês, o Dependabot propõe num PR só as atualizações das ações do GitHub.

```mermaid
flowchart LR
    push["PR ou commit enviado<br/>à main"] --> linux & windows
    subgraph linux["Linux"]
        rules["Regras do projeto<br/>e testes da interface"] --> core["Testes Rust<br/>quando aplicáveis"]
    end
    subgraph windows["Windows"]
        wtest["Testes no Windows<br/>quando aplicáveis"]
        nsis["Instalador .exe e .zip<br/>em paralelo, quando empacota"]
    end
    core & wtest & nsis --> gate["CI aprovado"]
    body["PR aberto ou atualizado"] --> checklist["Checklist do PR"]
    gate & checklist --> merge["Merge autorizado"]
    tag["Tag de versão ou<br/>disparo manual na main"] --> rcheck
    gate -- "CI da main<br/>para o mesmo commit" --> rcheck
    subgraph rel["Release"]
        rcheck["Confere origem e<br/>somas dos pacotes"] --> draft["Job com acesso de escrita<br/>cria rascunho e notas"]
    end
    draft --> pub(["Você clica em<br/>Publish release"])
```

## 10. Origem da leitura e recuperação

Cada serviço de códigos informa se a resposta foi completa, parcial, indisponível ou sem suporte. Só respostas completas atualizam a referência do monitor de falhas. A passagem de pendente para confirmado conta como mudança. Acender a luz por si só não identifica a causa.

```mermaid
flowchart TD
    link["Conexão atual"] --> frame["Quadro com idade por leitura e lacunas"]
    frame --> obd["Diagnóstico por serviço e central"]
    frame --> save["Gravação e eventos"]
    save --> seek["Reprodução pelo tempo registrado"]
    seek --> cp["Restaurar ponto e avançar sem repetir avisos"]
    cp --> panels["Gráficos, alertas, mapa e resumo"]
    link --> owner{"Perfil da viagem confere?"}
    owner -- sim --> tx["Conferir revisão e retenção na transação"]
    owner -- não --> pause["Pausar até voltar ao perfil"]
    tx --> result["Salva, cópia para recuperação ou falha"]
    save --> guard["Conferir privacidade antes de concluir a exportação"]
```

Trocar a conexão invalida o tráfego anterior. Excluir a gravação invalida os consumidores vinculados a ela. O diário e a configuração persistida precisam confirmar o modo completo antes de liberar os dados.
