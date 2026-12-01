# Teste de velocidade do adaptador

Uma ferramenta **separada** do programa (não está no instalador) para descobrir se o seu adaptador fica mais rápido com um truque do ELM327.

## A ideia, em linguagem simples

Quando o programa pergunta algo ao carro (por exemplo, a rotação), duas centrais podem responder (motor e câmbio). O adaptador não sabe quantas vão responder, então espera um tempinho extra antes de entregar. O ELM327 aceita um **dígito no fim do pedido** (`010C1`) que diz quantas respostas esperar. Se a hipótese estiver certa, ele entrega assim que chegam essas respostas e cada pedido fica mais curto.

A ferramenta mede isso sem mexer no programa principal.

## O que ela faz (e não faz)

- **Só lê.** Usa apenas pedidos dos modos 01 e 09 (os mesmos parâmetros do painel ao vivo). Não apaga códigos, não escreve em central e não grava nada no adaptador (regras P1 e P2). Também **não lê o chassi**, então o relatório não traz chassi.
- Faz 5 rodadas de 30 segundos, alternadas: **A** (pedido normal), **B1** (com o dígito 1), **A**, **B2** (com o dígito 2), **A**. Repetir o A no começo, no meio e no fim mostra quanto o resultado varia sozinho.
- Mede o tempo de cada pedido (média, mediana, p95, mínimo e máximo), conta erros, "NO DATA", respostas cortadas e recusas, e compara quantas respostas vieram e os valores lidos.
- No fim devolve o adaptador ao normal (`ATD` e `ATZ`).
- Termina com um veredito: **ganhou X ms**, **sem diferença**, **piorou** ou **erro neste adaptador**. Se o dígito 1 ganhar tempo mas vierem menos respostas por pedido, o relatório avisa: o ganho pode ser só por ignorar uma das centrais.

## Como rodar (passo a passo)

1. **Baixe o programa.** No GitHub, abra a aba **Actions**, escolha a execução mais recente de **Teste de velocidade** e baixe o arquivo **obd2-teste-velocidade-windows** (um .zip). Extraia numa pasta, por exemplo `C:\Users\seu-nome\OBD2\teste`.
2. **Prepare o carro.** Adaptador no carro, ignição ligada, **carro parado** (de preferência motor em marcha lenta). Feche o OBD2 Scanner e qualquer outro programa que use o adaptador: a porta só abre para um programa por vez.
3. **Veja a porta** (opcional): abra o **Prompt de Comando** ou o PowerShell na pasta e rode `.\obd2-teste-velocidade.exe --listar`. A porta do adaptador Bluetooth aparece como `COM4`, `COM5` etc. (use a que está marcada como `bluetooth`).
4. **Rode o teste:** `.\obd2-teste-velocidade.exe` (assume `COM4` a 38400, como no seu carro). Para outra porta: `.\obd2-teste-velocidade.exe --porta COM5 --baud 38400`.
5. **Espere uns 3 minutos.** Ele mostra o andamento. Não dirija durante o teste.
6. **Leia o fim da tela**, a linha **VEREDITO**. O relatório também é gravado na mesma pasta, em `teste-velocidade-NÚMERO.txt` e `.json`. Pode me mandar esse arquivo `.txt` (ele não tem chassi).

## Opções

| Opção | O que faz |
| --- | --- |
| `--listar` | Mostra as portas COM e sai |
| `--porta COM4` | Porta do adaptador (padrão `COM4`) |
| `--baud 38400` | Velocidade da porta (padrão `38400`) |
| `--duracao 30` | Segundos de cada rodada (padrão `30`) |
| `--digitos 1,2` | Dígitos a testar (padrão `1,2`) |
| `--saida PASTA` | Onde gravar o relatório (padrão: pasta atual) |
| `--sem-pausa` | Não espera Enter no fim |
| `--simulador` | Usa um adaptador de mentira, sem carro |
| `--cenario ganha\|igual\|recusa` | Com `--simulador`: o que o adaptador falso faz |

Para ver a ferramenta funcionando sem o carro: `.\obd2-teste-velocidade.exe --simulador --duracao 3`.

## Como ler o relatório

- **Mediana**: o tempo típico de um pedido. É o número que decide o veredito.
- **p95**: 95% dos pedidos foram mais rápidos que isso (mostra os piores casos).
- **Respostas/pedido**: quantas centrais responderam em média. Se cair no B, o dígito está cortando respostas.
- **Sem dados, recusados, timeouts, cortadas**: tipos de falha. Recusado (`?`) significa que o adaptador não entende o dígito.
- O veredito só diz **ganhou** quando o B é melhor que as duas rodadas A vizinhas, por pelo menos 3 ms ou 5%.

## Para quem mexe no código

- Código em `crates/obd-teste-velocidade/` (programa `obd2-teste-velocidade`). Reaproveita o transporte serial e o protocolo ELM327 de `obd-core` sem alterá-lo.
- Todo pedido passa por um filtro (`pedido_permitido`): só modo 01 ou 09, um PID, e no máximo um dígito de 1 a 9 no fim.
- Testes com adaptador simulado: `cargo test -p obd-teste-velocidade`. O simulador imita duas centrais, com espera extra sem o dígito (`ganha`), sem espera (`igual`) ou recusando o dígito (`recusa`).
- O fluxo `.github/workflows/teste-velocidade.yml` testa e gera o `.exe` solto como arquivo da execução. Ele não toca no instalador nem no CI principal.
- Não faz parte do app: não mexe na tela, nos dados do usuário nem no modo demonstração.
