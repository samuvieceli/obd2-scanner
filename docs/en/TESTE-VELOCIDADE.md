# Speed and connection quality tests

A **separate** tool (not part of the installer) that measures the speed and quality of the connection between the computer, the adapter and the car, and produces a full report for analysis. The tool's own output is in Brazilian Portuguese.

## What it does (and does not do)

- **Read only.** It uses mode 01 requests (the same parameters as the live panel) and `0900` (the list of mode 09 parameters). It does not clear codes, write to any control unit or write to the adapter's memory (rules P1 and P2). It **does not read the VIN**, so the report has no VIN.
- The only configuration commands used are temporary ones (`ATAT`, `ATST`, `ATS0`): `ATZ` undoes them. At the end the tool verifies the adapter reset (`ATD` and `ATZ`) and reports if it could not confirm it.
- **It detects the speed by itself**, and the port when there is only one. With several COM ports it shows the list and asks you to pick one (it never sends commands to all of them, so other devices such as a GPS or a 3D printer are left alone); without an interactive window it requires `--porta`. To force them, use `--porta` and `--baud`.

## Three modes

### Quick test (about 2.5 minutes)

`.\obd2-teste-velocidade.exe --rapido`

Finds out whether the ELM327's **number-of-answers digit** (`010C1`) speeds up each request. It runs 5 alternating rounds of 30 s: normal, digit 1, normal, digit 2, normal. Repeating "normal" shows how much the result varies by itself. It ends with a verdict: **gained X ms**, **no difference**, **got worse** or **error on this adapter**.

### Full battery (about 12 minutes) — the default

`.\obd2-teste-velocidade.exe` (or double-click the file)

Runs everything and produces the **full connection report**:

1. **Bluetooth floor:** the time of a command that does not go to the car (the voltage, `ATRV`). No request to the car can be faster than this.
2. **Who answers:** how many control units answer each request (more than one can delay the answer).
3. **Several parameters per request with digit 1:** how the app really reads (up to 6 per request).
4. **Short groups:** groups of parameters whose answer fits in a single car message (up to 7 bytes), with and without digit 1. Here the comparison is made in **readings per second**, which is what matters.
5. **Answers without spaces (`ATS0`):** fewer characters on the serial line.
6. **Aggressive adaptive wait (`ATAT2`)** and **fixed wait of 40 ms and 64 ms (`ATAT0` + `ATST`)**: alternatives to the digit.
7. **Stability** (default 3 minutes, `--estabilidade 0` turns it off): measures failures, very high times, the longest pause and whether the time drifts over the minutes.

Each test compares the normal setting (A) with the variation (B) in A-B-A and gives a verdict. If the adapter refuses a command, the test is skipped and the report says so. The battery voltage is noted at the start and at the end.

### Onix hypotheses (about 10 minutes)

`.\obd2-teste-velocidade.exe --onix`

Made for the 2022 Onix (29-bit CAN). In the 2026-12-09 recording the dashboard dropped from 7 to 3.1 rounds per second once the manufacturer readings (service 22) were added, because on every round the program switches the adapter's "address" to the engine control unit and then back to the general address. This mode reads the same dashboard in several ways and compares **rounds per second**, **readings per second** and **errors** with today's way.

First it asks, with headers on (`ATH1`), who answers each service 22 reading on the general address. Then it runs each way for 8 s, there and back (the order is reversed in the second pass, so engine warm-up favours no one):

- **With the saved profile** (Vgate + 2022 Onix: short requests that fit one message + the "1" digit), which is how the program runs today: `atual` (imitates the program), the "1" digit on service 22 too, switching only the header (without the `ATCRA` filter), several DIDs in one service 22 request (with and without the digit), **everything on the engine address** `DA11F1` including mode 01 (with and without `ATCRA`, and grouped), **service 22 on the general address** never switching (with and without the digit), **calculated boost pressure** (manifold `010B` minus barometric, without asking `22 20E3`; alone, on the engine address and on the general address), gearbox only every 5 s, **slow items every 5 s** (coolant, intake air, fuel level, oil and gearbox; alone and combined with the three most promising ideas), boost only every 1 s and mode 01 only (these two are only speed references).
- **Without the profile** (up to 6 PIDs per request, no digit): the same ideas (`sp_...`) and adapter wait settings, which only matter without the digit: aggressive adaptive wait (`ATAT2`) and a fixed 60 ms wait (`ATAT0` + `ATST0F`).

Owner rule (2026-12-09): what has inertia and changes slowly (temperatures, fuel level, gearbox) may be read less often; what is critical and changes fast (boost, rpm, load, timing, mixture, oxygen sensors) is read on every round. In every way, as in the program, coolant, intake air, fuel level, oil and gearbox are read every 1 s and the rest on every round.

Each way gets a verdict: **MELHOR** (better: at least 10% more rounds per second, reading everything, no errors), **igual** (same), **pior** (worse), **reference only** (reads boost less often; owner decision of 2026-12-09: boost always stays at the speed of the other readings, only the gearbox may be read slowly), **CONFERIR** (check: a service 22 value differs from today's, another unit may have answered) or **NÃO SERVE** (no good: a reading was missing or more than 2% errors). A fast item read on fewer than 80% of rounds counts as missing, and failed AT commands count as errors. A recommendation closes the report; the calculated boost pressure only appears as an alternative until the calculation (`010B` minus `0133`, printed in the report) is checked against the control unit's `22 20E3`. If the connection drops midway, the report is saved with what was already measured. Nothing changes in the main program: fixes come later, with the results.

## How to run (step by step)

1. **Download the tool.** On GitHub open the **Actions** tab, pick the latest **Teste de velocidade** run (the latest one, with a green check) and download **obd2-teste-velocidade-windows** (a .zip). Extract it to a folder.
2. **Prepare the car.** Adapter plugged in. Best is **engine idling, car stopped**, handbrake on, gear in P or neutral, in a ventilated place. Ignition on alone also works. Close OBD2 Scanner and any other program using the adapter: a port opens for one program at a time.
3. **Open PowerShell in the folder.** In File Explorer click the address bar, delete the path, type `powershell` and press Enter.
4. **Run:** `.\obd2-teste-velocidade.exe` (or double-click the `.exe`: it already runs the full battery).
5. **Wait.** It shows progress. Do not drive during the test.
6. **Send the files.** They are saved in the same folder: `relatorio-conexao-NUMBER.txt` (to read), `.json` (complete) and `.csv` (every request, for a spreadsheet). None has a VIN. In `--onix` mode: `teste-onix-NUMBER.txt` and `.json`.

## Options

| Option | What it does |
| --- | --- |
| `--bateria` | Full battery (already the default) |
| `--rapido` | Only the quick test of the answers digit |
| `--onix` | Onix hypotheses for service 22, with and without the saved profile |
| `--passadas 2` | With `--onix`: how many passes (there and back) per way, 1 to 6 |
| `--listar` | Lists the COM ports and exits |
| `--porta COM3` | Adapter port (default: uses the only port, or asks which one) |
| `--baud 38400` | Port speed (default: detects it) |
| `--duracao 30` | Seconds per round (default 30; in the battery, 15; in `--onix`, 8) |
| `--estabilidade 3` | Minutes of the stability test (0 turns it off) |
| `--digitos 1,2` | Digits of the quick test (default `1,2`) |
| `--saida FOLDER` | Where to save the reports (default: current folder) |
| `--sem-pausa` | Do not wait for Enter at the end |
| `--simulador` | Uses a fake adapter, no car needed |
| `--cenario ganha\|igual\|recusa` | With `--simulador`: what the fake adapter does |

To see the tool working without the car: `.\obd2-teste-velocidade.exe --simulador --duracao 2 --estabilidade 0.3` (or `--onix --simulador --duracao 1`).

## What the report contains

- **Connection data:** port, speed (and whether it was detected), adapter version and protocol, whether it looks like a clone, voltage at the start and end, supported parameters.
- **Per round:** number of requests, requests and readings per second, time (median, mean, p95, min, max), time ranges (histogram), median for each second, failures by type and examples of the text received on failures.
- **Conclusions in plain sentences** at the end of the `.txt`.

## How to read it

- **Mediana** (median): the typical time of one request. It decides the verdict.
- **p95**: 95% of requests were faster than this (shows the worst cases).
- **Leituras/s** (readings/s): parameters read per second; a grouped request brings several.
- **Respostas/pedido** (answers per request): how many control units answered on average. If it drops in B, the variation is cutting answers.
- **Sem dados, recusados, timeouts, cortadas**: kinds of failure. Refused (`?`) means the adapter does not understand the command.
- The verdict says **gained** only when B beats both neighbouring A rounds by at least 3 ms or 5%.

## For people who edit the code

- Code in `crates/obd-teste-velocidade/` (program `obd2-teste-velocidade`). It reuses the serial transport and ELM327 protocol of `obd-core` without changing it.
- Every request goes through a filter (`pedido_permitido`: mode 01 with 1 to 6 PIDs, or only `0900`, and at most one digit from 1 to 9 at the end) and every AT command through another (`at_permitido`: only `ATRV`, `ATS0/1`, `ATAT0/1/2` and `ATST` with 2 hexadecimal digits).
- In `--onix` (`src/hipoteses.rs`), every command goes through the core filter and through `comando_permitido`: mode 01 with 1 to 6 PIDs, service 22 with 1 to 3 DIDs (each request with at most one digit), `ATSH` only to `DB33F1`, `DA11F1` and `DA18F1`, `ATCRA` (empty, `18DAF111` or `18DAF118`), `ATH0/1`, `ATAT0/1/2` and `ATST` with 2 digits. The simulated Onix (`src/sim_onix.rs`) imitates both control units, the general address, the filter and the waits, and has the bad cases (silent general address, grouped request refused).
- Tests with a simulated adapter: `cargo test -p obd-teste-velocidade`. The simulator imitates two control units, with an extra wait without the digit (`ganha`), no wait (`igual`) or refusing the digit (`recusa`).
- The workflow `.github/workflows/teste-velocidade.yml` tests and builds the loose `.exe` as a run artifact. It does not touch the installer or the main CI.
- It is not part of the app: no screen, no user data and no demo mode involved.
