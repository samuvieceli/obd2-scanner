# Discovering manufacturer readings (Onix)

A **separate** tool (not part of the installer) that finds out which Chevrolet-specific readings the Onix engine and transmission control units answer. It is stage 1 of the plan the owner approved on 2026-12-09. Confirmed readings are added later to the program's **Chevrolet Onix (Brasil)** profile. The tool's own output is in Brazilian Portuguese.

## What it does (and does not do)

- **Read only.** Every question uses service `22` ("read data by identifier"), the same one the program already uses for the oil temperature. It goes through the program's read-only filter. It does not clear codes, open a diagnostic session, ask the control unit for a password or drive any part (rules P1 and P2).
- By default it only talks to the two control units the 2022 Onix answered on: engine (`DA11`) and transmission (`DA18`). With `--listar-centrais` and `--central DA40` (an example) it also asks the car's other control units, such as body, steering and brakes. It still only reads.
- **It does not keep the VIN.** The files only carry the model year.
- It reads the trouble codes at the start and at the end and warns when a new one appears. If one does, **do not clear it**: send the screen text and the files for analysis.
- Every 200 questions, and after 3 silent answers in a row, it checks that the engine still answers the standard RPM reading. If it does not, the tool stops by itself. In recording mode, 3 rounds in a row without any standard reading also end it.
- At the end it resets the adapter (`ATD` and `ATZ`) and reports if it could not confirm the reset.
- It uses the **fast path** when the adapter accepts it: the digit `1` at the end of the request (`22005C1`) makes the ELM327 hand over the answer without waiting for the timeout. If the adapter refuses it, the tool goes back to the normal path by itself. `--sem-digito` turns it off.

## Two modes

### Sweep (trip 1 to the car): who answers?

`.\obd2-descoberta.exe` (or double-click the file)

1. It first asks the **~130 candidates** from OBDb: numbers other Chevrolet cars already use, with names that serve as hints.
2. Then it asks **all 65,536 numbers** of the engine unit, followed by those of the transmission unit.

For each number it writes one line to `descoberta-onix.csv`: answered (with the bytes), does not exist (refusal `31`), exists but did not answer now (another refusal, with its code) or silent. Each line is saved right away. **Press Enter to stop** at any time: run it again and the tool carries on where it stopped, asking again only the silent ones and the "please wait" answers.

At the end it shows and saves a summary (`descoberta-onix.resumo.txt`) with everything that answered and the name OBDb gives each number, when there is one.

Expected time: with the fast path, about 20 minutes per unit; without it, more than an hour per unit. It can be split over several days.

`--so-candidatas` asks only the candidates (about 2 minutes). `--central motor` or `--central cambio` limits it to one unit. `--faixa 1000-1FFF` limits the full sweep to a range.

### Other control units (lights, steering, brakes, cluster)

Lights, steering and the gear lever are probably not on the engine control unit. To find where they are:

1. `.\obd2-descoberta.exe --listar-centrais` asks identifier `F186` (active session, which every diagnostic control unit has) at each address `DA00` to `DAFF`, in about 2 minutes, and writes `centrais-onix.csv` with who answered. **Only the address and the kind of answer are kept, never the bytes.**
2. `.\obd2-descoberta.exe --central DA40 --arquivo descoberta-outras.csv` sweeps all 65,536 numbers of a new control unit (replace `DA40` with the address found). The file is separate so it does not mix with the engine's.
3. Recording reads the readings from any file: `.\obd2-descoberta.exe --gravar --arquivo descoberta-outras.csv`. Without `--central`, it uses every control unit in the file.

### Recording (trip 2 to the car): how each reading changes

`.\obd2-descoberta.exe --gravar`

It reads in a loop the readings that answered in the sweep, together with 12 standard readings (RPM, coolant, intake air, MAP, speed, voltage, throttle, load, timing, barometric pressure, ambient air and air flow). Everything goes to `gravacao-onix-<number>.csv`, one line per value (`ms;origem;chave;valor`). Comparing with the standard readings then shows what each number is and its formula.

Mark each stage by typing its number and Enter:

1. Cold engine, ignition on without starting (1 to 2 minutes).
2. Cold start in the morning and idle until warm.
3. Normal use (one drive).
4. After use: warm idle, engine off with the ignition on, and the gestures.

For a gesture, type its name and Enter, for example `ar ligado`, `ar desligado`, `freio`, `volante`, `faróis`, `ré`. To finish, type `fim` and Enter. **While driving, do not touch the laptop**: leave it recording on the seat and mark the stage before you set off.

## How to run it (step by step)

1. **Download the program.** On GitHub, open the **Actions** tab, pick the latest run of **Descoberta de PIDs** (with a green ✓) and download **obd2-descoberta-windows** (a .zip). Extract it to a folder.
2. **Prepare the car.** For the sweep: car parked in a ventilated place, parking brake on, gearbox in P, **engine idling** (with the engine off a long sweep drains the battery). Close OBD2 Scanner and any other program that uses the adapter.
3. **Open PowerShell in the folder.** In File Explorer, click the address bar, delete the path, type `powershell` and press Enter.
4. **Run:** `.\obd2-descoberta.exe`. With more than one COM port, say which with `--porta COM4` (`--listar` shows the ports).
5. **Send the files** `descoberta-onix.csv`, `descoberta-onix.resumo.txt` and, after trip 2, `gravacao-onix-....csv`.

## If something happens

- **A warning light came on:** press Enter to stop, turn the car off and on. Send the screen text.
- **"O carro parou de responder" (the car stopped answering):** the tool stopped for safety. Turn the car off and on and run it again: it carries on where it stopped.
- **"Não consegui abrir a porta" (could not open the port):** close OBD2 Scanner and check the port with `--listar`.

## Without a car

`.\obd2-descoberta.exe --simulador` uses a pretend Onix to check the tool. The automated tests (`cargo test -p obd-descoberta-did`) use the same simulator and check that only read requests go out.

## For people who work on the code

- Code: `crates/obd-descoberta-did` (`lib.rs`: questions, sweep and recording; `sim.rs`: simulated Onix; `main.rs`: command line).
- Candidates: `crates/obd-descoberta-did/data/candidatas_gm.json`, built by `tools/obdb_gm_dids.py` from [OBDb](https://github.com/OBDb) (CC BY-SA 4.0). OBDb's names and formulas are hypotheses: none is confirmed on the Onix.
- The `.exe` is built by the `.github/workflows/descoberta-pids.yml` workflow, separate from the main CI.
