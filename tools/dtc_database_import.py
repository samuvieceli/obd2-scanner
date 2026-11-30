#!/usr/bin/env python3
"""Adds trouble codes from Wal33D/dtc-database to the program's code tables.

Source: https://github.com/Wal33D/dtc-database (Waleed Judah), MIT license
(see docs/CREDITOS.md). The repository ships an SQLite file,
data/dtc_codes.db, with English descriptions.

Usage:
    git clone --depth 1 https://github.com/Wal33D/dtc-database dtc-database
    python3 tools/dtc_database_import.py dtc-database/data/dtc_codes.db

What is taken, and why (checked by hand in 2026-11):
* Manufacturer tables (crates/obd-core/data/dtc_brands.json): only codes
  that are NOT generic (P1xxx etc.) and not in the table yet. Texts already
  in the table are never replaced, because some codes mean different things
  in different model years and the current text was kept on purpose.
  - GM → new table "chevrolet" (GM shares one list among its US brands;
    the cleanest copy is the one labelled GM).
  - Volkswagen, Ford, Honda, Kia, Mazda, Nissan, Toyota → added to the
    existing tables.
* Generic table (crates/obd-core/data/dtc_descriptions.json): the newer SAE
  body codes B3A00-B3A5B (air conditioning valves, active aerodynamics),
  which were missing. Portuguese texts are built below from fixed phrases.

What is left out:
* Brands with no Brazilian match or a risky match: Jeep/Chrysler/Dodge (the
  US tables are for older US engines; Brazilian Jeeps use Fiat-based
  engines), Mercedes-Benz (the Brazilian VIN code is mostly trucks),
  Mitsubishi/Suzuki (one Brazilian factory builds both), Subaru, Acura,
  Lexus, Infiniti, Jaguar and old US brands.
* "Audi" rows: they list possible causes of generic codes, not meanings.
* "Other" rows: codes of unnamed brands mixed together.
* Generic codes already in the program (its texts come from SAE-based
  sources and stay as they are).
"""

import json
import re
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from tempfile import NamedTemporaryFile

DATA = Path(__file__).resolve().parent.parent / "crates" / "obd-core" / "data"

# Source label → table key used by the program (crates/obd-core/src/dtc.rs BRANDS).
BRAND_MAP = {
    "GM": "chevrolet",
    "VOLKSWAGEN": "volkswagen",
    "FORD": "ford",
    "HONDA": "honda",
    "KIA": "kia",
    "MAZDA": "mazda",
    "NISSAN": "nissan",
    "TOYOTA": "toyota",
}


def is_generic(code: str) -> bool:
    """Same rule as is_generic() in crates/obd-core/src/dtc.rs."""
    k, d = code[0], code[1]
    if k == "P" and d in "02":
        return True
    if k == "P" and d == "3":
        return code[2] >= "4"
    if k == "U" and d in "03":
        return True
    if k in "BC" and d == "3":
        return True
    return d == "0"


def write_tables(tables: list[tuple[Path, dict]]) -> None:
    """Stage both tables before replacing either output file."""
    staged = []
    try:
        for path, data in tables:
            with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                    prefix=f".{path.name}-", suffix=".tmp", delete=False) as f:
                staged.append((Path(f.name), path))
                ordered = {k: data[k] for k in sorted(data)}
                json.dump(ordered, f, indent=0, ensure_ascii=False)
        for temp, path in staged:
            temp.replace(path)
    finally:
        for temp, _ in staged:
            temp.unlink(missing_ok=True)


# --- Portuguese for B3Axx -------------------------------------------------

AC_PARTS = [
    (r"A/C Refrigerant Distribution Valve (?:Actuator )?([A-D])(?: Actuator)?",
     "atuador {0} da válvula de distribuição do gás refrigerante do ar-condicionado"),
    (r"A/C Refrigerant Expansion Valve Actuator",
     "atuador da válvula de expansão do ar-condicionado"),
    (r"Active Aerodynamic Feature Control Module ([A-D])",
     "módulo de controle {0} da aerodinâmica ativa (defletores/aletas móveis)"),
    (r"Active Aerodynamic Feature ([A-D]) Actuator",
     "atuador da aerodinâmica ativa {0}"),
    (r"Active Aerodynamic Feature ([A-D])",
     "aerodinâmica ativa {0}"),
]

PROBLEMS = [
    ("Stuck/Open", "travado aberto"),
    ("Control Circuit/Open", "circuito de controle aberto"),
    ("Control Circuit Low", "circuito de controle com sinal baixo"),
    ("Control Circuit High", "circuito de controle com sinal alto"),
    ("Control Circuit Driver Current/Temperature Too High",
     "corrente ou temperatura do estágio de acionamento muito alta"),
    ("Control Circuit Performance", "desempenho do circuito de controle"),
    ("Temperature Range/Performance", "temperatura fora da faixa/desempenho"),
    ("Power Mode Circuit High Voltage", "circuito de modo de energia com tensão alta"),
    ("Power Mode Circuit Low Voltage", "circuito de modo de energia com tensão baixa"),
    ("Power Mode Circuit/Open", "circuito de modo de energia aberto"),
    ("Power Mode Circuit Performance", "desempenho do circuito de modo de energia"),
    ("Position Sensor Not Learned", "sensor de posição não aprendido (falta calibração)"),
    ("Performance", "desempenho"),
    ("Temperature Not Plausible", "temperatura não plausível"),
    ("Temperature Too High", "temperatura muito alta"),
    ("Temperature Too Low", "temperatura muito baixa"),
    ("Position Not Plausible", "posição não plausível"),
    ("Position Sensor 1 Circuit High Voltage", "circuito do sensor de posição 1 com tensão alta"),
    ("Position Sensor 1 Circuit Low Voltage", "circuito do sensor de posição 1 com tensão baixa"),
    ("Position Sensor 2 Circuit High Voltage", "circuito do sensor de posição 2 com tensão alta"),
    ("Position Sensor 2 Circuit Low Voltage", "circuito do sensor de posição 2 com tensão baixa"),
    ("", "falha"),
]

WHOLE = {
    "A/C Condenser Efficiency Below Threshold": "Eficiência do condensador do ar-condicionado abaixo do limite",
    "A/C Condenser Efficiency Above Threshold": "Eficiência do condensador do ar-condicionado acima do limite",
    "A/C System Pressure - Too High": "Pressão do sistema de ar-condicionado muito alta",
    "A/C System Temperature - Too High": "Temperatura do sistema de ar-condicionado muito alta",
    "Battery Charger B": "Carregador da bateria B (carro elétrico/híbrido)",
    "Battery Charger A Ground Performance": "Carregador da bateria A (carro elétrico/híbrido): desempenho do aterramento",
    "Battery Charger B Ground Performance": "Carregador da bateria B (carro elétrico/híbrido): desempenho do aterramento",
}


def portuguese(en: str) -> str | None:
    if en in WHOLE:
        return WHOLE[en]
    for pattern, pt_part in AC_PARTS:
        m = re.match(pattern + r"(?: (.*))?$", en)
        if not m:
            continue
        rest = (m.groups()[-1] or "").strip()
        for en_p, pt_p in PROBLEMS:
            if rest == en_p:
                part = pt_part.format(*m.groups()[:-1])
                return f"{part[0].upper()}{part[1:]}: {pt_p}"
    return None


def main(db_path: str) -> None:
    brands_path = DATA / "dtc_brands.json"
    brands = json.loads(brands_path.read_text(encoding="utf-8"))
    desc_path = DATA / "dtc_descriptions.json"
    desc = json.loads(desc_path.read_text(encoding="utf-8"))
    added: dict[str, int] = {}
    generic = 0
    database = Path(db_path).resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(database, uri=True)) as con:
        rows = con.execute("SELECT code, manufacturer, description FROM dtc_definitions WHERE locale = 'en'")
        for code, maker, description in rows:
            if not isinstance(code, str):
                continue
            code = code.strip().upper()
            if not re.fullmatch(r"[PCBU][0-3][0-9A-F]{3}", code):
                continue
            if not isinstance(description, str):
                continue
            text = " ".join(description.split())
            if not text:
                continue
            key = BRAND_MAP.get(maker)
            if key and not is_generic(code):
                table = brands.setdefault(key, {})
                if code not in table:
                    table[code] = text
                    added[key] = added.get(key, 0) + 1
            elif maker == "GENERIC" and code.startswith("B3A") and code not in desc:
                pt = portuguese(text)
                if pt is None:
                    sys.exit(f"no Portuguese text for {code} {text!r}: add it to this script")
                desc[code] = {"en": text, "pt": pt}
                generic += 1
    for key in brands:
        brands[key] = dict(sorted(brands[key].items()))
    write_tables([(brands_path, brands), (desc_path, desc)])

    print("brand tables:", ", ".join(f"{k} +{n}" for k, n in sorted(added.items())))
    print("generic B3Axx codes added:", generic)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
