# Adapter speed test

A **separate** tool (not part of the installer) to find out whether your adapter gets faster with an ELM327 trick.

## The idea, in plain language

When the program asks the car something (for example the engine speed), two control units may answer (engine and transmission). The adapter does not know how many will answer, so it waits a little extra before handing the answer over. The ELM327 accepts a **digit at the end of the request** (`010C1`) saying how many answers to expect. If the hypothesis is right, it hands the answer over as soon as that many arrive and every request gets shorter.

The tool measures this without touching the main program.

## What it does (and does not do)

- **Read only.** It uses only mode 01 and 09 requests (the same parameters as the live panel). It does not clear codes, write to any control unit or write to the adapter (rules P1 and P2). It also **does not read the VIN**, so the report has no VIN.
- It runs 5 rounds of 30 seconds, alternating: **A** (normal request), **B1** (digit 1), **A**, **B2** (digit 2), **A**. Repeating A at the start, middle and end shows how much the result varies by itself.
- It measures each request's time (mean, median, p95, min and max), counts errors, "NO DATA", cut answers and refusals, and compares how many answers came back and the values read.
- At the end it puts the adapter back to normal (`ATD` and `ATZ`).
- It ends with a verdict: **gained X ms**, **no difference**, **got worse** or **error on this adapter**. If digit 1 saves time but fewer answers per request come back, the report warns that the gain may only come from ignoring one of the control units.

## How to run (step by step)

1. **Download the tool.** On GitHub open the **Actions** tab, pick the latest **Teste de velocidade** run and download **obd2-teste-velocidade-windows** (a .zip). Extract it to a folder, for example `C:\Users\your-name\OBD2\teste`.
2. **Prepare the car.** Adapter plugged in, ignition on, **car stopped** (engine idling is best). Close OBD2 Scanner and any other program using the adapter: a port opens for one program at a time.
3. **Find the port** (optional): open Command Prompt or PowerShell in the folder and run `.\obd2-teste-velocidade.exe --listar`. The Bluetooth adapter port appears as `COM4`, `COM5` and so on (use the one marked `bluetooth`).
4. **Run the test:** `.\obd2-teste-velocidade.exe` (assumes `COM4` at 38400). For another port: `.\obd2-teste-velocidade.exe --porta COM5 --baud 38400`.
5. **Wait about 3 minutes.** It shows progress. Do not drive during the test.
6. **Read the end of the screen**, the **VEREDITO** (verdict) line. The report is also saved in the same folder as `teste-velocidade-NUMBER.txt` and `.json`. You can send that `.txt` file (it has no VIN).

## Options

| Option | What it does |
| --- | --- |
| `--listar` | Lists the COM ports and exits |
| `--porta COM4` | Adapter port (default `COM4`) |
| `--baud 38400` | Port speed (default `38400`) |
| `--duracao 30` | Seconds per round (default `30`) |
| `--digitos 1,2` | Digits to test (default `1,2`) |
| `--saida FOLDER` | Where to save the report (default: current folder) |
| `--sem-pausa` | Do not wait for Enter at the end |
| `--simulador` | Uses a fake adapter, no car needed |
| `--cenario ganha\|igual\|recusa` | With `--simulador`: what the fake adapter does |

To see the tool working without the car: `.\obd2-teste-velocidade.exe --simulador --duracao 3`. The tool's text output is in Brazilian Portuguese.

## How to read the report

- **Mediana** (median): the typical time of one request. It decides the verdict.
- **p95**: 95% of requests were faster than this (shows the worst cases).
- **Respostas/pedido** (answers per request): how many control units answered on average. If it drops in B, the digit is cutting answers.
- **Sem dados, recusados, timeouts, cortadas**: kinds of failure. Refused (`?`) means the adapter does not understand the digit.
- The verdict says **gained** only when B beats both neighbouring A rounds by at least 3 ms or 5%.

## For people who edit the code

- Code in `crates/obd-teste-velocidade/` (program `obd2-teste-velocidade`). It reuses the serial transport and ELM327 protocol of `obd-core` without changing it.
- Every request goes through a filter (`pedido_permitido`): only mode 01 or 09, one PID, and at most one digit from 1 to 9 at the end.
- Tests with a simulated adapter: `cargo test -p obd-teste-velocidade`. The simulator imitates two control units, with an extra wait without the digit (`ganha`), no wait (`igual`) or refusing the digit (`recusa`).
- The workflow `.github/workflows/teste-velocidade.yml` tests and builds the loose `.exe` as a run artifact. It does not touch the installer or the main CI.
- It is not part of the app: no screen, no user data and no demo mode involved.
