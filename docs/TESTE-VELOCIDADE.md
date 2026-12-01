# Testes de velocidade e qualidade da conexão

Uma ferramenta **separada** do programa (não está no instalador) para medir a velocidade e a qualidade da conexão entre o computador, o adaptador e o carro, e gerar um relatório completo para análise.

## O que ela faz (e não faz)

- **Só lê.** Usa pedidos do modo 01 (os mesmos parâmetros do painel ao vivo) e o `0900` (lista de parâmetros do modo 09). Não apaga códigos, não escreve em central e não grava nada na memória do adaptador (regras P1 e P2). **Não lê o chassi**, então o relatório não traz chassi.
- Os únicos comandos de configuração usados são temporários (`ATAT`, `ATST`, `ATS0`): o `ATZ` desfaz. No fim o adaptador é restaurado (`ATD` e `ATZ`).
- **Detecta a velocidade sozinha** e a porta quando só há uma. Havendo mais de uma porta COM, mostra a lista e pede para você escolher (nunca manda comandos a todas, para não mexer em outros aparelhos como GPS ou impressora 3D); sem janela interativa exige `--porta`. Se quiser forçar, use `--porta` e `--baud`.

## Dois modos

### Teste rápido (uns 2,5 minutos)

`.\obd2-teste-velocidade.exe --rapido`

Descobre se o **dígito de número de respostas** do ELM327 (`010C1`) acelera cada pedido. Faz 5 rodadas de 30 s alternadas: normal, dígito 1, normal, dígito 2, normal. Repetir o "normal" mostra quanto o resultado varia sozinho. Termina com um veredito: **ganhou X ms**, **sem diferença**, **piorou** ou **erro neste adaptador**.

### Bateria completa (uns 12 minutos) — é o padrão

`.\obd2-teste-velocidade.exe` (ou dois cliques no arquivo)

Roda tudo e gera o **relatório completo da conexão**:

1. **Piso do Bluetooth:** o tempo de um comando que não vai ao carro (a tensão, `ATRV`). Nenhum pedido ao carro pode ser mais rápido que isso.
2. **Quem responde:** quantas centrais respondem a cada pedido (mais de uma pode atrasar a resposta).
3. **Vários parâmetros por pedido com o dígito 1:** é como o app lê de verdade (até 6 por pedido).
4. **Grupos curtos:** grupos de parâmetros cuja resposta cabe em uma única mensagem do carro (até 7 bytes), com e sem o dígito 1. Aqui a comparação é feita em **leituras por segundo**, que é o que importa.
5. **Respostas sem espaços (`ATS0`):** menos caracteres na linha serial.
6. **Espera adaptativa agressiva (`ATAT2`)** e **espera fixa de 40 ms e de 64 ms (`ATAT0` + `ATST`)**: alternativas ao dígito.
7. **Estabilidade** (padrão 3 minutos, `--estabilidade 0` desliga): mede falhas, tempos muito altos, a maior pausa e se o tempo muda com o passar dos minutos.

Cada teste compara a configuração normal (A) com a variação (B) em A-B-A e dá o veredito. Se o adaptador recusar um comando, o teste é pulado e o relatório diz isso. A tensão da bateria é anotada no início e no fim.

## Como rodar (passo a passo)

1. **Baixe o programa.** No GitHub, abra a aba **Actions**, escolha a execução mais recente de **Teste de velocidade** (a mais recente, com ✓ verde) e baixe **obd2-teste-velocidade-windows** (um .zip). Extraia numa pasta.
2. **Prepare o carro.** Adaptador no carro. O ideal é **motor ligado em marcha lenta, carro parado**, freio de mão puxado, câmbio em P ou ponto morto e em local ventilado. Só com a ignição ligada também funciona. Feche o OBD2 Scanner e qualquer outro programa que use o adaptador: a porta só abre para um programa por vez.
3. **Abra o PowerShell na pasta.** No Explorador de Arquivos, clique na barra de endereço, apague o caminho, digite `powershell` e aperte Enter.
4. **Rode:** `.\obd2-teste-velocidade.exe` (ou dê dois cliques no `.exe`: ele já faz a bateria completa).
5. **Espere.** Ele mostra o andamento. Não dirija durante o teste.
6. **Mande os arquivos.** São gravados na mesma pasta: `relatorio-conexao-NÚMERO.txt` (leitura), `.json` (completo) e `.csv` (todos os pedidos, para planilha). Nenhum traz chassi.

## Opções

| Opção | O que faz |
| --- | --- |
| `--bateria` | Bateria completa (já é o padrão) |
| `--rapido` | Só o teste rápido do dígito de respostas |
| `--listar` | Mostra as portas COM e sai |
| `--porta COM3` | Porta do adaptador (padrão: usa a única porta, ou pergunta qual) |
| `--baud 38400` | Velocidade da porta (padrão: detecta sozinho) |
| `--duracao 30` | Segundos de cada rodada (padrão 30; na bateria, 15) |
| `--estabilidade 3` | Minutos do teste de estabilidade (0 desliga) |
| `--digitos 1,2` | Dígitos do teste rápido (padrão `1,2`) |
| `--saida PASTA` | Onde gravar os relatórios (padrão: pasta atual) |
| `--sem-pausa` | Não espera Enter no fim |
| `--simulador` | Usa um adaptador de mentira, sem carro |
| `--cenario ganha\|igual\|recusa` | Com `--simulador`: o que o adaptador falso faz |

Para ver a ferramenta funcionando sem o carro: `.\obd2-teste-velocidade.exe --simulador --duracao 2 --estabilidade 0.3`.

## O que o relatório traz

- **Dados da conexão:** porta, velocidade (e se foi detectada), versão e protocolo do adaptador, se parece clone, tensão no início e no fim, parâmetros suportados.
- **Por rodada:** número de pedidos, pedidos e leituras por segundo, tempo (mediana, média, p95, mínimo, máximo), faixas de tempo (histograma), mediana a cada segundo, falhas por tipo e exemplos do texto recebido nas falhas.
- **Conclusões em frases simples** no fim do `.txt`.

## Como ler

- **Mediana:** o tempo típico de um pedido. É o número que decide o veredito.
- **p95:** 95% dos pedidos foram mais rápidos que isso (mostra os piores casos).
- **Leituras/s:** parâmetros lidos por segundo; um pedido em grupo traz vários.
- **Respostas/pedido:** quantas centrais responderam em média. Se cair no B, a variação está cortando respostas.
- **Sem dados, recusados, timeouts, cortadas:** tipos de falha. Recusado (`?`) significa que o adaptador não entende o comando.
- O veredito só diz **ganhou** quando B é melhor que as duas rodadas A vizinhas, por pelo menos 3 ms ou 5%.

## Para quem mexe no código

- Código em `crates/obd-teste-velocidade/` (programa `obd2-teste-velocidade`). Reaproveita o transporte serial e o protocolo ELM327 de `obd-core` sem alterá-lo.
- Todo pedido passa por um filtro (`pedido_permitido`: modo 01 com 1 a 6 PIDs, ou só `0900`, e no máximo um dígito de 1 a 9 no fim) e todo comando AT por outro (`at_permitido`: só `ATRV`, `ATS0/1`, `ATAT0/1/2` e `ATST` com 2 dígitos hexadecimais).
- Testes com adaptador simulado: `cargo test -p obd-teste-velocidade`. O simulador imita duas centrais, com espera extra sem o dígito (`ganha`), sem espera (`igual`) ou recusando o dígito (`recusa`).
- O fluxo `.github/workflows/teste-velocidade.yml` testa e gera o `.exe` solto como arquivo da execução. Ele não toca no instalador nem no CI principal.
- Não faz parte do app: não mexe na tela, nos dados do usuário nem no modo demonstração.
