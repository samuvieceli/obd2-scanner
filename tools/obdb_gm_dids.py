#!/usr/bin/env python3
"""Builds crates/obd-descoberta-did/data/candidatas_gm.json from OBDb.

The discovery tool (`obd2-descoberta`) asks these identifiers first, before
the full sweep, so the answers can be matched to names and formulas that
other Chevrolet cars already have in OBDb (https://github.com/OBDb,
CC BY-SA 4.0, see docs/CREDITOS.md). Nothing here is confirmed for the Onix:
names and formulas are hypotheses until the car's own answers confirm them.

Usage:
    for r in Chevrolet Chevrolet-Onix Chevrolet-Trax Chevrolet-Equinox; do
        git clone --depth 1 https://github.com/OBDb/$r obdb/$r
    done
    python3 tools/obdb_gm_dids.py obdb/

Only service 22 requests to the engine (DA11) and transmission (DA18)
units are kept, without diagnostic sessions or extended addressing. Only
the identifier numbers and the hypotheses are used, never OBDb's addresses.
"""

import json
import os
import sys

REPOS = ["Chevrolet", "Chevrolet-Onix", "Chevrolet-Trax", "Chevrolet-Equinox"]
UNITS = {"DA11": "motor", "DA18": "cambio"}
# OBDb's own priority/answer address (`pri`, `rax`) is ignored: the tool
# uses the 29-bit addressing the Onix answered on (18DA11F1 / 18DAF111).
SKIPPED_KEYS = {"din", "dout", "eax", "tst"}

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(
    HERE, "..", "crates", "obd-descoberta-did", "data", "candidatas_gm.json"
)


def formula(fmt):
    """The parts of an OBDb format the analysis needs, as plain numbers."""
    out = {"len": fmt.get("len", 8)}
    for key in ("bix", "mul", "div", "add", "sign", "unit"):
        if key in fmt:
            out[key] = fmt[key]
    return out


def main(root):
    found = {}
    for repo in REPOS:
        path = os.path.join(root, repo, "signalsets", "v3", "default.json")
        if not os.path.exists(path):
            print(f"skipped (not cloned): {repo}", file=sys.stderr)
            continue
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        for cmd in data.get("commands", []):
            unit = UNITS.get(cmd.get("hdr", ""))
            service = cmd.get("cmd", {})
            if unit is None or set(service) != {"22"} or SKIPPED_KEYS & set(cmd):
                continue
            did = service["22"].upper()
            if len(did) != 4:
                continue
            entry = found.setdefault(
                (cmd["hdr"], did),
                {"central": cmd["hdr"], "did": did, "hipoteses": []},
            )
            for sig in cmd.get("signals", []):
                hyp = {
                    "fonte": repo,
                    "nome": sig.get("name", sig.get("id", "")),
                    "formula": formula(sig.get("fmt", {})),
                }
                if hyp not in entry["hipoteses"]:
                    entry["hipoteses"].append(hyp)
    rows = [found[k] for k in sorted(found)]
    out = {
        "fonte": "OBDb (https://github.com/OBDb), CC BY-SA 4.0: "
        + ", ".join(REPOS),
        "aviso": "Hipóteses de outros Chevrolet; nada confirmado no Onix.",
        "candidatas": rows,
    }
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
        f.write("\n")
    per_unit = {u: sum(1 for r in rows if r["central"] == u) for u in UNITS}
    print(f"{len(rows)} candidates {per_unit} -> {os.path.relpath(OUT)}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
