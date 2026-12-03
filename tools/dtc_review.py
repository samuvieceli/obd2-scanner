#!/usr/bin/env python3
"""Fixes contradictions in the generic trouble-code table, checked against OBDex.

Source used for checking: OBDex (https://github.com/foerbsnavi/OBDex), data
CC0-1.0 (see docs/CREDITOS.md), SAE J2012 titles reviewed one by one.

Usage:
    git clone --depth 1 https://github.com/foerbsnavi/OBDex obdex
    python3 tools/dtc_review.py obdex

What it fixes in crates/obd-core/data/dtc_descriptions.json (review of
2026-11; running it again changes nothing):

1. English text "reserved" where the code has a meaning today (the English
   came from an old list; the Portuguese was often already right): the
   English becomes the OBDex title and, when the Portuguese also said
   "reservado", the Portuguese comes from PT_FIXES below.
2. One English text shared by several codes that differ only by bank,
   sensor or letter ("HO2S Heater Control Circuit Low" for six codes), or
   an English text without the bank the Portuguese names: each gets its
   own OBDex title, which names the bank and sensor.
3. Body and chassis codes (B0xxx, C0xxx) whose two languages described
   different parts (English from an old generic list, Portuguese from the
   newer SAE list): the meaning really depends on the carmaker, so both
   meanings are shown, in both languages, instead of picking one.
4. Portuguese texts that were wrong or the same for different codes
   (P0775 "pressure control solenoid" written as "shift solenoid", bank 2
   missing, camshaft written as "virabrequim", the crankshaft...):
   rewritten in PT_FIXES.
5. Entries copied by mistake in the old list (same text as another code,
   no other source): removed, so the program says honestly that it has no
   description instead of showing the wrong one.

The rule checked afterwards by the tests in crates/obd-core/src/dtc.rs: two
codes never share a Portuguese text unless they also share the English one,
and "reserved" appears in both languages or in neither.
"""

import json
import re
import sys
from pathlib import Path

import yaml

DATA = Path(__file__).resolve().parent.parent / "crates" / "obd-core" / "data" / "dtc_descriptions.json"

RESERVED = re.compile(r"reserv", re.I)
VARIES_EN = "Meaning varies by carmaker."

# Copies of another code's text in the old list, with no other source.
REMOVE = {"C0261", "C0263", "C0264", "C0335", "C0336", "C0338",
          # Audit 2026-12-03: C0060 repeats C0050; P3263 (carmaker range) echoes a P01xx text.
          "C0060", "P3263"}

# Body/chassis codes checked by hand whose two descriptions agree (only the
# wording differs): left as they are.
AGREE = {"B0050", "B0052", "C0020", "C0075", "C0081", "C0089", "C008A"}

# Portuguese written for this project (new texts and corrections).
PT_FIXES = {
    # Meaning in the current SAE list; the Portuguese said "reservado".
    "P000E": "Regulador de volume de combustível: limite de aprendizado ultrapassado",
    "P000F": "Válvula de alívio de sobrepressão do sistema de combustível acionada",
    "P006E": "Controle A da pressão do turbo/compressor: circuito de alimentação com tensão baixa",
    "P006F": "Controle A da pressão do turbo/compressor: circuito de alimentação com tensão alta",
    "P012F": "Temperatura do líquido de arrefecimento e do óleo do motor: divergência entre sinais (correlação)",
    "P018F": "Válvula de alívio de sobrepressão do sistema de combustível acionada com frequência",
    "P023F": "Bomba de combustível: circuito secundário aberto",
    "P0364": "Módulo de controle do conversor CC/CA: circuito de controle fora da faixa ou com desempenho ruim",
    "P041F": "Válvula A de comutação do sistema de ar secundário: circuito com sinal baixo",
    "P042E": "Controle A da EGR travado aberto",
    "P042F": "Controle A da EGR travado fechado",
    "P047F": "Válvula A de controle da pressão do escapamento travada aberta",
    "P050E": "Temperatura do escapamento baixa demais na partida a frio",
    "P050F": "Vácuo do servofreio baixo demais",
    "P069E": "Módulo da bomba de combustível pediu para acender a luz de injeção",
    "P069F": "Luz do controle do acelerador eletrônico: circuito de controle",
    "P075F": "Nível do fluido do câmbio alto demais",
    "P084F": "Interruptor de estacionamento/neutro: circuito de saída",
    "P0B0E": "Sensor B de corrente do conjunto de baterias do híbrido/elétrico: circuito",
    "P0B0F": "Sensor B de corrente do conjunto de baterias do híbrido/elétrico: circuito fora da faixa ou com desempenho ruim",
    "P204F": "Sistema do agente redutor (ARLA 32): desempenho, banco 1",
    "P205F": "Sistema do agente redutor (ARLA 32): desempenho, banco 2",
    "P206A": "Sensor de qualidade do agente redutor (ARLA 32): circuito",
    "P206B": "Sensor de qualidade do agente redutor (ARLA 32): circuito fora da faixa ou com desempenho ruim",
    "P206C": "Sensor de qualidade do agente redutor (ARLA 32): circuito com sinal baixo",
    "P206D": "Sensor de qualidade do agente redutor (ARLA 32): circuito com sinal alto",
    "P207F": "Qualidade do agente redutor (ARLA 32): desempenho",
    "P240D": "Combustível alternativo (GNV/GLP): vazamento no sistema de baixa pressão",
    "P240E": "Combustível alternativo (GNV/GLP): vazamento no sistema de alta pressão",
    "P240F": "EGR: resposta lenta",
    "P245E": "Sensor B de pressão do filtro de partículas: circuito",
    "P245F": "Sensor B de pressão do filtro de partículas: circuito fora da faixa ou com desempenho ruim",
    "P255F": "Pedido A do ar-condicionado: circuito fora da faixa ou com desempenho ruim",
    "P256F": "Pedido B do ar-condicionado: circuito fora da faixa ou com desempenho ruim",
    "U0075": "Módulo de controle: barramento de comunicação C desligado (bus off)",
    "U0076": "Módulo de controle: barramento de comunicação D desligado (bus off)",
    "U0077": "Módulo de controle: barramento de comunicação E desligado (bus off)",
    "U0078": "Módulo de controle: barramento de comunicação F desligado (bus off)",
    "U0079": "Módulo de controle: barramento de comunicação G desligado (bus off)",
    "U0080": "Barramento de comunicação F do veículo",
    "U0081": "Barramento de comunicação F do veículo: desempenho",
    "U0082": "Barramento de comunicação F do veículo, fio (+): circuito aberto",
    "U0083": "Barramento de comunicação F do veículo, fio (+): sinal baixo",
    "U0084": "Barramento de comunicação F do veículo, fio (+): sinal alto",
    "U0085": "Barramento de comunicação F do veículo, fio (−): circuito aberto",
    "U0086": "Barramento de comunicação F do veículo, fio (−): sinal baixo",
    "U0087": "Barramento de comunicação F do veículo, fio (−): sinal alto",
    "U0088": "Barramento de comunicação F do veículo: fio (−) em curto com o fio (+)",
    "U0089": "Barramento de comunicação G do veículo",
    "U0090": "Barramento de comunicação G do veículo, fio (−): sinal alto",
    "U0091": "Barramento de comunicação G do veículo: fio (−) em curto com o fio (+)",
    "U0092": "Barramento de comunicação H do veículo",
    "U0093": "Barramento de comunicação H do veículo: desempenho",
    "U0094": "Barramento de comunicação H do veículo, fio (+): circuito aberto",
    "U0095": "Barramento de comunicação H do veículo, fio (+): sinal baixo",
    "U0096": "Barramento de comunicação H do veículo, fio (+): sinal alto",
    "U0097": "Barramento de comunicação H do veículo, fio (−): circuito aberto",
    "U0098": "Barramento de comunicação H do veículo, fio (−): sinal baixo",
    "U0099": "Barramento de comunicação H do veículo, fio (−): sinal alto",
    # Wrong or not telling two codes apart.
    "P0042": "Circuito de controle do aquecedor do sensor de oxigênio, banco 1 sensor 3",
    "P0056": "Circuito de controle do aquecedor do sensor de oxigênio, banco 2 sensor 2",
    "P0062": "Circuito de controle do aquecedor do sensor de oxigênio, banco 2 sensor 3",
    # Camshaft ("comando de válvulas") written as crankshaft ("virabrequim").
    "P000A": "Posição do comando de válvulas A, banco 1: resposta lenta",
    "P000B": "Posição do comando de válvulas B, banco 1: resposta lenta",
    "P000C": "Posição do comando de válvulas A, banco 2: resposta lenta",
    "P000D": "Posição do comando de válvulas B, banco 2: resposta lenta",
    "P0342": "Sensor A de posição do comando de válvulas, banco 1 ou sensor único: circuito com sinal baixo",
    "P0343": "Sensor A de posição do comando de válvulas, banco 1 ou sensor único: circuito com sinal alto",
    "P0344": "Sensor A de posição do comando de válvulas, banco 1 ou sensor único: sinal intermitente",
    "P0345": "Sensor A de posição do comando de válvulas, banco 2: circuito",
    "P0346": "Sensor A de posição do comando de válvulas, banco 2: circuito fora da faixa ou com desempenho ruim",
    "P0347": "Sensor A de posição do comando de válvulas, banco 2: circuito com sinal baixo",
    "P0348": "Sensor A de posição do comando de válvulas, banco 2: circuito com sinal alto",
    "P0349": "Sensor A de posição do comando de válvulas, banco 2: sinal intermitente",
    "P0365": "Sensor B de posição do comando de válvulas, banco 1: circuito",
    "P0366": "Sensor B de posição do comando de válvulas, banco 1: circuito fora da faixa ou com desempenho ruim",
    "P0367": "Sensor B de posição do comando de válvulas, banco 1: circuito com sinal baixo",
    "P0368": "Sensor B de posição do comando de válvulas, banco 1: circuito com sinal alto",
    "P0369": "Sensor B de posição do comando de válvulas, banco 1: sinal intermitente",
    "P0390": "Sensor B de posição do comando de válvulas, banco 2: circuito",
    "P0391": "Sensor B de posição do comando de válvulas, banco 2: circuito fora da faixa ou com desempenho ruim",
    "P0392": "Sensor B de posição do comando de válvulas, banco 2: circuito com sinal baixo",
    "P0393": "Sensor B de posição do comando de válvulas, banco 2: circuito com sinal alto",
    "P0394": "Sensor B de posição do comando de válvulas, banco 2: sinal intermitente",
    "P041A": "Sensor B de temperatura da EGR: circuito",
    "P041C": "Sensor B de temperatura da EGR: circuito com sinal baixo",
    "P041D": "Sensor B de temperatura da EGR: circuito com sinal alto",
    "P0434": "Temperatura do catalisador aquecido abaixo do limite, banco 2",
    "P2141": "Controle da borboleta da EGR, circuito A: sinal baixo",
    "P2142": "Controle da borboleta da EGR, circuito A: sinal alto",
    "P0518": "Circuito de controle da marcha lenta: sinal intermitente",
    "P0775": "Solenoide B de controle de pressão do câmbio",
    "P0776": "Solenoide B de controle de pressão do câmbio: desempenho ruim ou travado desligado",
    "P0777": "Solenoide B de controle de pressão do câmbio: travado ligado",
    "P0778": "Solenoide B de controle de pressão do câmbio: falha elétrica",
    "P0779": "Solenoide B de controle de pressão do câmbio: sinal intermitente",
    "P0A47": "Sensor de posição do motor elétrico de tração B: circuito com sinal baixo",
    "P0A48": "Sensor de posição do motor elétrico de tração B: circuito com sinal alto",
    "P0A49": "Sensor de posição do motor elétrico de tração B: sinal intermitente",
    "P0A4A": "Sensor de posição do motor elétrico de tração B: sobrevelocidade",
    "P0A66": "Motor elétrico de tração B: corrente da fase U",
    "P0A67": "Motor elétrico de tração B: corrente da fase U baixa",
    "P0A68": "Motor elétrico de tração B: corrente da fase U alta",
    "P0B01": "Motor da bomba elétrica/auxiliar do fluido do câmbio: corrente da fase U baixa",
    "P0B02": "Motor da bomba elétrica/auxiliar do fluido do câmbio: corrente da fase U alta",
    "P0B04": "Motor da bomba elétrica/auxiliar do fluido do câmbio: corrente da fase V baixa",
    "P0B05": "Motor da bomba elétrica/auxiliar do fluido do câmbio: corrente da fase V alta",
    "P2151": "Grupo B dos bicos injetores: circuito da tensão de alimentação com sinal alto",
    "P2624": "Regulador da pressão de controle dos injetores: circuito com sinal baixo",
    "P2625": "Regulador da pressão de controle dos injetores: circuito com sinal alto",
    "P2626": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 1 sensor 1): circuito aberto",
    "P2627": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 1 sensor 1): sinal baixo",
    "P2628": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 1 sensor 1): sinal alto",
    "P2629": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 2 sensor 1): circuito aberto",
    "P2630": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 2 sensor 1): sinal baixo",
    "P2631": "Sensor de oxigênio, ajuste da corrente de bombeamento (banco 2 sensor 1): sinal alto",
    "U0165": "Perda de comunicação com o módulo de controle do ar-condicionado traseiro",
    # Audit 2026-12-03: meaning lost or wrong in Portuguese.
    "P0015": "Sincronismo do comando de escape atrasado demais (banco 1)",
    "P0017": "Correlação entre posição do virabrequim e do comando (banco 1 sensor B)",
    "P0018": "Correlação entre posição do virabrequim e do comando (banco 2 sensor A)",
    "P0019": "Correlação entre posição do virabrequim e do comando (banco 2 sensor B)",
    "P0020": "Circuito do atuador de posição do comando de admissão (banco 2)",
    "P0021": "Sincronismo do comando de admissão adiantado demais ou desempenho do sistema (banco 2)",
    "P0022": "Sincronismo do comando de admissão atrasado demais (banco 2)",
    "P0023": "Circuito do atuador de posição do comando de escape (banco 2)",
    "P0024": "Sincronismo do comando de escape adiantado demais ou desempenho do sistema (banco 2)",
    "P0025": "Sincronismo do comando de escape atrasado demais (banco 2)",
    "P0173": "Ajuste de combustível do banco 2: falha",
    "P0231": "Circuito secundário da bomba de combustível: sinal baixo",
    "P2015": "Sensor/interruptor de posição das borboletas do coletor de admissão: circuito fora da faixa ou com desempenho ruim (banco 1)",
    "P2057": "Válvula injetora do agente redutor (ARLA 32), banco 2 unidade 2: circuito com sinal baixo",
    "P2058": "Válvula injetora do agente redutor (ARLA 32), banco 2 unidade 2: circuito com sinal alto",
    "U0533": "Dados inválidos recebidos do módulo de detecção de obstáculos laterais esquerdo",
    "U0534": "Dados inválidos recebidos do módulo de detecção de obstáculos laterais direito",
    "P0670": "Módulo das velas aquecedoras (diesel): circuito de controle",
    "P0671": "Vela aquecedora do cilindro 1 (diesel): circuito",
    "P0672": "Vela aquecedora do cilindro 2 (diesel): circuito",
    "P0673": "Vela aquecedora do cilindro 3 (diesel): circuito",
    "P0674": "Vela aquecedora do cilindro 4 (diesel): circuito",
    "P0675": "Vela aquecedora do cilindro 5 (diesel): circuito",
    "P0676": "Vela aquecedora do cilindro 6 (diesel): circuito",
    "P0677": "Vela aquecedora do cilindro 7 (diesel): circuito",
    "P0678": "Vela aquecedora do cilindro 8 (diesel): circuito",
    "P0679": "Vela aquecedora do cilindro 9 (diesel): circuito",
    "P0680": "Vela aquecedora do cilindro 10 (diesel): circuito",
    "P0681": "Vela aquecedora do cilindro 11 (diesel): circuito",
    "P0682": "Vela aquecedora do cilindro 12 (diesel): circuito",
}

# Rocker arm actuators (variable valve lift): P2645-P2654 bank 1,
# P2655-P2664 bank 2 (codes count in decimal here, not hex).
ROCKER = [
    ("A", "circuito de controle aberto"),
    ("A", "desempenho ruim ou travado desligado"),
    ("A", "travado ligado"),
    ("A", "circuito de controle com sinal baixo"),
    ("A", "circuito de controle com sinal alto"),
    ("B", "circuito de controle aberto"),
    ("B", "desempenho ruim ou travado desligado"),
    ("B", "travado ligado"),
    ("B", "circuito de controle com sinal baixo"),
    ("B", "circuito de controle com sinal alto"),
]
for bank, first in ((1, 2645), (2, 2655)):
    for i, (letter, what) in enumerate(ROCKER):
        PT_FIXES[f"P{first + i}"] = f"Atuador {letter} do balancim (banco {bank}): {what}"

# Newer-list meaning written for this project where the Portuguese followed
# the old list (both meanings are then shown).
NEW_PT = {
    "C0040": "Interruptor A do pedal de freio",
    "C0045": "Sensor B de pressão do freio",
}

# Old generic list (English) → Portuguese, for the "both meanings" texts.
OLD_SUBJECT_PT = {
    "Driver Air Bag": "airbag do motorista",
    "Passenger Air Bag": "airbag do passageiro",
    "Driver-Side Air Bag": "airbag lateral do motorista",
    "Passenger-Side Air Bag": "airbag lateral do passageiro",
    "Seatbelt #1 Switch Monitor": "monitor do interruptor do cinto nº 1",
    "Seatbelt #2 Switch Monitor": "monitor do interruptor do cinto nº 2",
    "Seatbelt #1 Retract": "retrator do cinto nº 1",
    "Cooling Fan #1": "ventoinha nº 1",
    "Cooling Fan #2": "ventoinha nº 2",
    "A/C Clutch": "embreagem do compressor do ar-condicionado",
    "A/C Pressure #2": "pressão do ar-condicionado nº 2",
    "A/C Press Reference (Signal)": "referência (sinal) da pressão do ar-condicionado",
    "Outside Air Temperature": "temperatura do ar externo",
    "In Air Temp Sensor #1": "sensor de temperatura do ar interno nº 1",
    "In Air Temp Sensor #2": "sensor de temperatura do ar interno nº 2",
    "Right Hand Turn Signal": "pisca direito",
    "Headlamp Indicators": "indicadores dos faróis",
    "Tachometer": "conta-giros",
    "Fuel Level Gauge": "marcador de combustível",
    "Fasten Seatbelt Indicator": "luz de aviso do cinto de segurança",
    "Air Bag Lamp #1": "luz do airbag nº 1",
    "Device Power #1": "alimentação de dispositivos nº 1",
    "Device Power #3": "alimentação de dispositivos nº 3",
    "Device Ground #2": "massa (terra) de dispositivos nº 2",
    "Ignition 0": "ignição 0",
    "Ignition 3": "ignição 3",
    "(Clean) Battery": "bateria (alimentação estabilizada)",
    "Right front wheel speed sensor": "sensor de velocidade da roda dianteira direita",
    "Left rear wheel speed sensor": "sensor de velocidade da roda traseira esquerda",
    "Right Front Wheel Speed Sensor": "sensor de velocidade da roda dianteira direita",
    "Left Front Wheel Speed Sensor": "sensor de velocidade da roda dianteira esquerda",
    "Rear Wheel Speed Sensor": "sensor de velocidade das rodas traseiras",
    "Right Front ABS Solenoid/Meter #2": "solenoide/dosador nº 2 do ABS dianteiro direito",
    "Left Front ABS Solenoid/Meter #1": "solenoide/dosador nº 1 do ABS dianteiro esquerdo",
    "Left Front ABS Solenoid/Meter #2": "solenoide/dosador nº 2 do ABS dianteiro esquerdo",
    "Right Rear ABS Solenoid/Meter #1": "solenoide/dosador nº 1 do ABS traseiro direito",
    "Right Rear ABS Solenoid/Meter #2": "solenoide/dosador nº 2 do ABS traseiro direito",
    "Left Rear ABS Solenoid/Meter #1": "solenoide/dosador nº 1 do ABS traseiro esquerdo",
    "Pump Motor": "motor da bomba",
    "Pump Motor Relay": "relé do motor da bomba",
    "Valve Relay": "relé das válvulas",
    "Right Front TCS Solenoid/Meter #1": "solenoide/dosador nº 1 do controle de tração dianteiro direito",
    "Right Front TCS Solenoid/Meter #2": "solenoide/dosador nº 2 do controle de tração dianteiro direito",
    "Left Front TCS Solenoid/Meter #1": "solenoide/dosador nº 1 do controle de tração dianteiro esquerdo",
    "Left Front TCS Solenoid/Meter #2": "solenoide/dosador nº 2 do controle de tração dianteiro esquerdo",
    "Right Rear TCS Solenoid/Meter #2": "solenoide/dosador nº 2 do controle de tração traseiro direito",
    "Steering Solenoid": "solenoide da direção",
    "Steering Position Sensor": "sensor de posição da direção",
    "Steering Change Rate Sensor": "sensor de velocidade de giro da direção",
    "Left Front Solenoid": "solenoide dianteiro esquerdo",
    "Left Rear Solenoid": "solenoide traseiro esquerdo",
    "Right Rear Solenoid": "solenoide traseiro direito",
    "Left Front Accelerometer": "acelerômetro dianteiro esquerdo",
    "Right Front Accelerometer": "acelerômetro dianteiro direito",
    "Left Rear Accelerometer": "acelerômetro traseiro esquerdo",
    "Right Rear Accelerometer": "acelerômetro traseiro direito",
    "Left Front Position Sensor": "sensor de posição dianteiro esquerdo",
    "Right Front Position Sensor": "sensor de posição dianteiro direito",
    "Left Rear Position Sensor": "sensor de posição traseiro esquerdo",
}
OLD_WHOLE_PT = {
    "Blower motor #1 (main/primary/front) power circuit low": "motor do ventilador nº 1 (principal/dianteiro): circuito de alimentação com sinal baixo",
    "Air Flow Control #5 A/C Malfunction": "controle de fluxo de ar nº 5 (ar-condicionado): defeito",
    "Air Flow Control #6 Recirculation Malfunction": "controle de fluxo de ar nº 6 (recirculação): defeito",
    "Control Head #1 Feedback Malfunction": "painel de controle nº 1: defeito no sinal de retorno",
    "Control Head #2 Feedback Malfunction": "painel de controle nº 2: defeito no sinal de retorno",
    "Option Configuration Error": "erro de configuração de opcionais",
    "KAM Reset": "memória permanente (KAM) apagada",
    "System Voltage High": "tensão do sistema alta",
    "Wheel Speed Sensor Frequency Error": "erro de frequência do sensor de velocidade da roda",
}
OLD_SUFFIX_PT = [
    (" Circuit Malfunction", ": defeito no circuito"),
    (" Circuit Range/Performance", ": circuito fora da faixa ou com desempenho ruim"),
    (" Circuit Low Input", ": circuito com entrada baixa"),
    (" Circuit High Input", ": circuito com entrada alta"),
    (" Malfunction", ": defeito"),
    (" Low Input", ": entrada baixa"),
    (" High Input", ": entrada alta"),
    (" Range/Performance", ": fora da faixa ou desempenho ruim"),
    (" circuit", ": circuito"),
    (" Circuit", ": circuito"),
]


def tidy_old(text: str) -> str:
    """The old list's typos: "ABSSolenoid", "A/ C", "Range/ Performance"."""
    text = re.sub(r"(ABS|TCS)(Solenoid)", r"\1 \2", text)
    return re.sub(r"/ ", "/", text)


def old_pt(text: str) -> str:
    if text in OLD_WHOLE_PT:
        return OLD_WHOLE_PT[text]
    for suffix, pt in OLD_SUFFIX_PT:
        if text.endswith(suffix):
            return OLD_SUBJECT_PT[text[: -len(suffix)]] + pt
    raise KeyError(f"no Portuguese for old text: {text}")


def first_lower(text: str) -> str:
    """Lower-cases the first letter unless it starts an acronym (ABS, EGR)."""
    return text if text[:2].isupper() else text[:1].lower() + text[1:]


def words(text: str) -> set[str]:
    stop = {"a", "the", "of", "and", "or", "to", "in", "with", "circuit", "sensor", "bank", "b",
            "1", "2", "3", "4", "range", "performance", "low", "high", "open", "control",
            "malfunction", "input"}
    return set(re.findall(r"[a-z0-9]+", text.lower())) - stop


def load_obdex(root: Path) -> dict[str, str]:
    titles = {}
    for f in sorted((root / "data" / "generic").glob("*.yaml")):
        for e in yaml.safe_load(f.read_text(encoding="utf-8")):
            titles[e["code"]] = e["title"]["en"]
    return titles


def main(root: Path) -> None:
    obdex = load_obdex(root)
    db = json.loads(DATA.read_text(encoding="utf-8"))
    changed = {"reserved": 0, "specific": 0, "both": 0, "pt": 0, "removed": 0}

    for code in REMOVE:
        changed["removed"] += db.pop(code, None) is not None

    # 3. Body and chassis codes with two different meanings.
    for code, e in db.items():
        new = obdex.get(code)
        if code[:2] not in ("B0", "C0") or code in AGREE or not new or e["en"].startswith(VARIES_EN):
            continue
        a, b = words(e["en"]), words(new)
        if len(a & b) / max(1, len(a | b)) >= 0.34:
            continue
        old = tidy_old(e["en"])
        new_pt = NEW_PT.get(code, e.get("pt"))
        e["en"] = f"{VARIES_EN} Newer list: {new}. Older generic list: {old}."
        e["pt"] = (
            "O significado varia conforme a montadora. "
            f"Lista mais nova: {first_lower(new_pt)}. Lista genérica antiga: {old_pt(old)}."
        )
        changed["both"] += 1

    # 1. "Reserved" in English while the code has a meaning.
    for code, e in db.items():
        new = obdex.get(code)
        if RESERVED.search(e["en"]) and new and not RESERVED.search(new):
            e["en"] = new
            changed["reserved"] += 1

    # 2. One English text for several codes.
    by_text: dict[str, list[str]] = {}
    for code, e in db.items():
        by_text.setdefault(e["en"], []).append(code)
    for codes in by_text.values():
        if len(codes) < 2:
            continue
        for code in codes:
            new = obdex.get(code)
            if new and new != db[code]["en"]:
                db[code]["en"] = new
                changed["specific"] += 1

    # 2b. Portuguese names the bank, English does not.
    for code, e in db.items():
        new = obdex.get(code)
        if (
            new
            and re.search(r"\b(banco|bloco) \d", e.get("pt", ""), re.I)
            and not re.search(r"bank", e["en"], re.I)
            and re.search(r"bank", new, re.I)
        ):
            e["en"] = new
            changed["specific"] += 1

    # 4. Portuguese written for this project.
    for code, pt in PT_FIXES.items():
        if code in db and db[code].get("pt") != pt:
            db[code]["pt"] = pt
            changed["pt"] += 1

    DATA.write_text(
        json.dumps(dict(sorted(db.items())), ensure_ascii=False, indent=0),
        encoding="utf-8",
    )
    print(changed)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
