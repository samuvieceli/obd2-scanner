# Descoberta de leituras da montadora (Onix)

Uma ferramenta **separada** do programa (não está no instalador) que descobre quais leituras próprias da Chevrolet a central do motor e a do câmbio do Onix respondem. É a etapa 1 do plano aprovado pelo dono em 09/12/2026. As leituras confirmadas entram depois no perfil **Chevrolet Onix (Brasil)** do programa.

## O que ela faz (e não faz)

- **Só lê.** Cada pergunta é do serviço `22` ("ler dado por identificador"), a mesma que o programa já usa para a temperatura do óleo. Ela passa pelo filtro de leitura do programa. Não apaga códigos, não abre sessão de diagnóstico, não pede senha à central e não aciona peças (regras P1 e P2).
- Por padrão só conversa com as duas centrais que o Onix 2022 respondeu: motor (`DA11`) e câmbio (`DA18`). Com `--listar-centrais` e `--central DA40` (exemplo) também pergunta às outras centrais do carro, como carroceria, direção e freios. Continua só lendo.
- Do chassi (VIN), os arquivos guardam apenas o ano-modelo. A varredura pula o identificador de chassi `F190`.
- Lê os códigos de falha no começo e no fim e avisa se apareceu algum novo. Se aparecer, **não apague**: mande o texto da tela e os arquivos para análise.
- A cada 200 perguntas, e depois de 3 silêncios seguidos, confere se o motor continua respondendo a rotação padrão. Se não responder, para sozinha. Na gravação, 3 voltas seguidas sem nenhuma leitura padrão também encerram.
- No fim reinicia o adaptador (`ATD` e `ATZ`) e avisa se não conseguiu confirmar a restauração.
- Usa o **caminho rápido** quando o adaptador aceita: o dígito `1` no fim do pedido (`22005C1`) faz o ELM327 entregar a resposta sem esperar o tempo limite. Se o adaptador não aceitar, volta sozinha ao caminho normal. `--sem-digito` desliga.

## Arquivos do ensaio

Escolha um código local, por exemplo `--ensaio teste-01`, e repita-o para continuar o mesmo ensaio no mesmo carro. Para outro carro ou ensaio, use um código diferente, mesmo que o ano-modelo seja igual. Use até 16 letras ASCII, dígitos, hífens ou sublinhados. As letras viram minúsculas. Evite dados pessoais no código e nas marcas da gravação.

Os arquivos ficam em `real/ensaio-teste-01` ou `simulador/ensaio-teste-01`, dentro da pasta atual ou da raiz escolhida em `--saida`. O cabeçalho de cada CSV identifica seu tipo, a origem real ou simulada, o ensaio e o ano-modelo (`?` se indisponível). Cada linha de DID mantém o endereço da central.

Para retomar ou gravar, o CSV deve ser de varredura e ter a mesma origem, código e ano. Um ano conhecido difere de `?`. Se o ano estiver indisponível nas duas conexões, a identificação depende do código exclusivo do ensaio. Guarde os CSVs antigos como registros. Para retomar ou gravar, faça uma nova varredura com esta versão.

### Varredura (ida 1 ao carro): quem responde?

`.\obd2-descoberta.exe --ensaio teste-01`

1. Pergunta primeiro as **~130 candidatas** do OBDb: números que outros Chevrolet já usam, com nomes que servem de pista.
2. Depois percorre a faixa de identificadores da central do motor e, em seguida, a da central do câmbio.

Para cada número, anota numa linha do arquivo `descoberta-onix.csv`: respondeu (com os bytes), não existe (recusa `31`), existe mas não respondeu agora (outra recusa, com o código) ou ficou em silêncio. Cada linha é gravada na hora. **Aperte Enter para parar** a qualquer momento: rodando de novo, a ferramenta continua de onde parou e pergunta de novo só os silêncios e os pedidos de "aguarde".

No fim, mostra e grava um resumo (`descoberta-onix.resumo.txt`) com tudo o que respondeu e o nome que o OBDb dá a cada número, quando dá.

Tempo esperado: com o caminho rápido, uns 20 minutos por central; sem ele, mais de uma hora por central. Pode dividir em vários dias.

`--so-candidatas` pergunta só as candidatas (uns 2 minutos). `--central motor` ou `--central cambio` limita a uma central. `--faixa 1000-1FFF` limita a varredura completa a uma faixa.

### Outras centrais (faróis, volante, freios, painel)

Faróis, volante e alavanca de marcha provavelmente não estão na central do motor. Para achar onde estão:

1. `.\obd2-descoberta.exe --ensaio teste-01 --listar-centrais` pergunta o identificador `F186` (sessão ativa) a cada endereço `DA00` a `DAFF`, em uns 2 minutos, e grava `centrais-onix-<número>.csv`. Cada linha traz o endereço e o tipo de resposta. `recusou_31` confirma que a central respondeu e recusou o DID.
2. `.\obd2-descoberta.exe --ensaio teste-01 --central DA40` varre uma central nova (troque `DA40` pelo endereço achado). O mesmo CSV pode receber novas centrais e faixas do mesmo ensaio. Use `--arquivo descoberta-outras.csv` para salvar em outro arquivo na pasta do ensaio ou indique um caminho absoluto.
3. Sem `--central`, a gravação usa todas as centrais presentes no CSV. Se escolheu outro arquivo na varredura, repita `--arquivo` na gravação.

### Gravação (ida 2 ao carro): como cada leitura varia

`.\obd2-descoberta.exe --ensaio teste-01 --gravar`

Lê em ciclo as leituras que responderam na varredura, junto com 12 leituras padrão (rotação, água, ar, MAP, velocidade, tensão, borboleta, carga, avanço, pressão barométrica, ar ambiente e fluxo de ar). Grava tudo em `gravacao-onix-<número>.csv`, uma linha por valor (`ms;origem;chave;valor`). Depois a comparação com as leituras padrão revela o que é cada número e a fórmula.

Marque cada etapa digitando o número e Enter:

1. Motor frio, ignição ligada sem dar partida (1 a 2 minutos).
2. Partida a frio de manhã e marcha lenta até aquecer.
3. Uso normal (um trajeto).
4. Depois do uso: marcha lenta quente, motor desligado com ignição ligada e os gestos.

Para um gesto, digite o nome e Enter, por exemplo `ar ligado`, `ar desligado`, `freio`, `volante`, `faróis`, `ré`. Para terminar, digite `fim` e Enter. **Dirigindo, não mexa no notebook**: deixe gravando no banco e marque a etapa antes de sair.

## Como rodar (passo a passo)

1. **Baixe o programa.** No GitHub, abra a aba **Actions**, escolha a execução mais recente de **Descoberta de PIDs** (com ✓ verde) e baixe **obd2-descoberta-windows** (um .zip). Extraia numa pasta.
2. **Prepare o carro.** Para a varredura: carro parado em lugar ventilado, freio de mão puxado, câmbio em P, **motor ligado em marcha lenta** (com o motor desligado, uma varredura longa descarrega a bateria). Feche o OBD2 Scanner e outros programas que usem o adaptador.
3. **Abra o PowerShell na pasta.** No Explorador de Arquivos, clique na barra de endereço, apague o caminho, digite `powershell` e aperte Enter.
4. **Rode** `.\obd2-descoberta.exe --ensaio teste-01`, trocando `teste-01` pelo seu código. Com mais de uma porta COM, diga qual com `--porta COM4` (`--listar` mostra as portas).
5. **Mande os arquivos** `descoberta-onix.csv`, `descoberta-onix.resumo.txt` e, depois da ida 2, o `gravacao-onix-....csv`.

## Se algo acontecer

- **Uma luz acendeu no painel:** aperte Enter para parar, desligue e ligue o carro. Mande o texto da tela.
- **"O carro parou de responder":** a ferramenta parou por segurança. Desligue e ligue o carro e rode de novo: ela continua de onde parou.
- **"Não consegui abrir a porta":** feche o OBD2 Scanner e confira a porta com `--listar`.

## Sem carro

`.\obd2-descoberta.exe --simulador --ensaio teste-01 --so-candidatas` usa um Onix de mentira, para conferir a ferramenta. Os testes automáticos (`cargo test -p obd-descoberta-did`) usam o mesmo simulador e conferem que só saem pedidos de leitura.

## Para quem mexe no código

- Código: `crates/obd-descoberta-did` (`lib.rs`: perguntas, centrais, varredura e gravação; `sim.rs`: Onix simulado; `main.rs`: linha de comando).
- Candidatas: `crates/obd-descoberta-did/data/candidatas_gm.json`, gerado por `tools/obdb_gm_dids.py` a partir do [OBDb](https://github.com/OBDb) (CC BY-SA 4.0). Os nomes e fórmulas do OBDb são hipóteses: nenhum está confirmado no Onix.
- O `.exe` é gerado pelo fluxo `.github/workflows/descoberta-pids.yml`, separado do CI principal.
