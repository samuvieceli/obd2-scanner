# Visual map of the program

Diagrams of all the components of OBD2 Scanner, in plain language. GitHub draws the diagrams by itself when you open this file on the website (they are written in [Mermaid](https://mermaid.js.org), a text format for diagrams). In VS Code, install the **Markdown Preview Mermaid Support** extension and use `Ctrl+Shift+V` to see them.

> **Project rule:** whoever changes, creates or removes a component updates this file in the same commit (and its Portuguese original, `docs/DIAGRAMAS.md`).

Contents: [1. Overview](#1-overview) · [2. From the car to the screen](#2-from-the-car-to-the-screen) · [3. Ways to connect](#3-ways-to-connect) · [4. Engine (obd-core)](#4-engine-obd-core) · [5. Connection health](#5-connection-health-freezes-and-reconnection) · [6. Screens and interface modules](#6-screens-and-interface-modules) · [7. Profiles and units](#7-vehicle-profiles-and-units) · [8. Where the data is stored](#8-where-the-data-is-stored) · [8a. Speed test tool](#8a-speed-test-tool-outside-the-app) · [8b. Reading discovery](#8b-manufacturer-reading-discovery-tool-outside-the-app) · [9. Automatic checks (CI)](#9-automatic-checks-ci)

---

## 1. Overview

The program has three floors. At the bottom, the **engine** (Rust) knows how to talk to the adapter and understand the car's answers. In the middle, the **shell** (Tauri) turns the engine into a Windows program and carries messages between the floors. On top, the **interface** (the screens) shows everything to you. On the side, the **analysis and debug layer** (`obd-ai`) builds the Markdown v3.0.1 file (`Direct`) under the global privacy filter and runs the RAM collector when Developer Mode is enabled.

```mermaid
flowchart TB
    user(["You"])
    subgraph UI["Interface: src/ (TypeScript)"]
        views["Screens<br/>views/"]
        logic["Interface calculations<br/>consumption, Trip A/B, refueling,<br/>performance, guided tests, alerts,<br/>profiles, units, playback"]
        store["Shared state<br/>store.ts"]
    end
    subgraph APP["Shell: src-tauri/ (Rust)"]
        cmds["Commands<br/>lib.rs, connection.rs,<br/>diagnosis.rs, recording.rs, export.rs"]
        worker["Connection worker<br/>worker/"]
        rec["Recording and event marks<br/>recorder.rs"]
        port["Start-up, portable version<br/>and screen kept on<br/>portable.rs"]
        aiapp["Markdown export, history<br/>and Developer Mode<br/>analysis_export.rs, postprocess.rs, debug.rs"]
        pdfapp["Save PDF directly<br/>pdf.rs"]
    end
    subgraph AI["Analysis and debug: crates/obd-ai/ (Rust, no port or network)"]
        aimd["Markdown v3.0.1 (Direct)<br/>markdown/"]
        aipriv["Global privacy filter<br/>privacy.rs, redact.rs"]
        aidebug["RAM collector & diary (Dev Mode)<br/>debug/ (collector, read, export)"]
    end
    subgraph CORE["Engine: crates/obd-core/ (Rust)"]
        elm["Talking to the ELM327<br/>elm327/"]
        dec["Translators and fuel<br/>PIDs, codes, VIN, readiness,<br/>Mode 06, fuel.rs"]
        interp["Interpretation and report<br/>interpret.rs, report.rs"]
        health["Connection health<br/>health.rs"]
        trans["Transports<br/>USB, Bluetooth, BLE, Wi-Fi, simulator"]
    end
    adapter[["ELM327 adapter"]]
    car[("Car")]

    user <--> views
    views <--> store
    logic <--> store
    views -- "requests (invoke)" --> cmds
    worker -- "events: live data,<br/>connection state" --> store
    cmds -- "Adapter requests check connection and link revision" --> worker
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

## 2. From the car to the screen

The path of **one live value** (for example, the engine RPM), several times per second.

```mermaid
sequenceDiagram
    autonumber
    participant C as Car (control unit)
    participant A as ELM327 adapter
    participant T as Transport
    participant E as elm327/
    participant W as worker/
    participant S as store.ts
    participant V as Screens
    W->>W: select due parameters and prioritize fast readings
    W->>E: read RPM (PID 0C)
    E->>T: text "010C"
    T->>A: bytes over the port / Bluetooth / Wi-Fi
    A->>C: question on the bus (CAN, ISO...)
    C-->>A: answer "41 0C 1A F8"
    A-->>T: text + ">"
    T-->>E: received bytes
    E->>E: cleans the text and applies the formula (1,726 rpm)
    E-->>W: value
    W->>W: gathers the cycle's values, records if recording
    W-->>S: "live-frame" event with valid samples per second
    S-->>V: notifies the screens (dashboard, HUD, charts, consumption, alerts, performance)
```

---

## 3. Ways to connect

All connections follow the same rule (the `Transport` interface): just carry bytes from one side to the other. That is why the rest of the program does not need to know which one is in use.

```mermaid
flowchart LR
    elm["elm327/"] --> T{{"Transport<br/>(same interface for all)"}}
    T --> serial["serial.rs<br/>USB cable and classic Bluetooth<br/>(shows up as a COM port)"]
    serial -. "which COM port<br/>is the outgoing one?" .-> btp["bt_ports.rs<br/>reads the Windows registry:<br/>outgoing x incoming port<br/>and the adapter's name"]
    T --> ble["ble.rs<br/>Bluetooth LE<br/>(iOS-Vlink, Vgate...)"]
    T --> tcp["tcp.rs<br/>Wi-Fi<br/>tries the host addresses within one deadline"]
    T --> sim["simulator.rs<br/>virtual car<br/>(demo mode)"]
    T --> scripted["scripted.rs<br/>recorded answers<br/>(tests only)"]
    T --> closed["Closed<br/>port already closed<br/>(during reconnection)"]
```

---

## 4. Engine (obd-core)

The engine has no screens. It can be tested on its own (`cargo test`) and reused in another program.

```mermaid
flowchart TB
    subgraph core["crates/obd-core/src"]
        transport["transport/<br/>moving bytes"]
        elm327["elm327/<br/>AT and OBD commands,<br/>clone-tolerant, recover()"]
        response["response.rs<br/>cleans the text, joins<br/>long answers (CAN)"]
        health["health.rs<br/>notices freezes<br/>and dropped connection"]
        pid["pid.rs<br/>sensor formulas"]
        dtc["dtc.rs + data/*.json<br/>trouble codes"]
        vin["vin.rs<br/>VIN: manufacturer (Brazil focus),<br/>year, country"]
        readiness["readiness.rs<br/>readiness monitors"]
        mode06["mode06.rs<br/>self-test results"]
        interpret["interpret.rs<br/>automatic interpretation (hints)"]
        fuel["fuel.rs<br/>fuel and consumption<br/>calculations"]
        session["session/<br/>CSV and JSON recording (v1–v3),<br/>slice, codes and readiness"]
        report["report.rs<br/>summary of the recording for<br/>the report: min/avg/max,<br/>hints, charts"]
        simulator["simulator.rs<br/>virtual car with faults,<br/>clone failures and 2 control units"]
        adaptertest["adapter_test.rs<br/>real ELM327 version"]
        ecuscan["ecu_scan.rs<br/>control units and identification"]
        safety["safety.rs<br/>read-only filter<br/>for the AT terminal"]
        maker["maker.rs + data catalogs<br/>manufacturer parameters<br/>(modes 21/22)"]
    end
    adaptertest --> elm327
    ecuscan --> elm327
    elm327 --> transport
    elm327 --> response
    elm327 --> pid & dtc & vin & readiness & mode06
    maker --> elm327
    simulator -. "is a" .-> transport
    interpret --> pid
    fuel --> pid
    session --> pid
    report --> session & interpret
```

### Diagnostic tools for the adapter and the car

Both tests change the adapter's settings for a few seconds and always end with a restart (`ATZ`) and the configuration put back. Neither of them writes anything to the adapter or to the car's control unit.

```mermaid
flowchart LR
    subgraph teste["Adapter test (adapter_test.rs)"]
        t1["Sends the AT commands<br/>of each version<br/>(1.0 up to 2.1)"] --> t2["Counts accepted (✓)<br/>and refused (?)"] --> t3["Real version x announced version<br/>→ is it a clone?"]
    end
    subgraph busca["Control unit search (ecu_scan.rs)"]
        b1["ATH1: turns on the addresses<br/>in the answers"] --> b2["0100 to all:<br/>who answered?<br/>(7E8 engine, 7E9 transmission...)"] --> b3["For each one (ATSH):<br/>name (09 0A) and<br/>UDS identification (22 F1xx)"]
    end
    t3 & b3 --> r["ATZ + configuration<br/>(Elm327::reconfigure)"]
```

### Manufacturer parameters (pilot)

Besides the standard parameters, some models have extended manufacturer readings such as oil temperature, gear engaged and transmission temperature. The OBDb catalog is in `data/maker_params.json`, generated by `tools/obdb_import.py`. The 2022 Onix table, in `data/maker_chevrolet_onix.json`, comes from project testing. The request goes to a single control unit, and then the adapter goes back to normal mode, where the request goes to all of them.

```mermaid
flowchart LR
    pick["Dashboard: Choose parameters<br/>→ Live mode → car model<br/>(the VIN suggests the brand)"] --> list["Check the model's list<br/>one group per request"]
    pick --> modes["Modes 02, 06 and 09<br/>read on demand"]
    list --> keys["Ticked parameters<br/>enter the live reading"]
    list --> glossary["Search and Glossary<br/>service, identifier, CAN address and bit position"]
    keys --> worker["worker/polling.rs: at the end of each cycle,<br/>one request per group, at the pace<br/>of its band (rate.rs)"]
    worker --> addr["ATSH + ATCRA<br/>(one control unit's address)"] --> ask["21 xx or 22 xxxx<br/>(read-only)"] --> dec["maker.rs decodes<br/>(bits, scale, unit)"]
    named["Saved layout: title and parameters"] --> dec
    dec --> screen["Cards, charts<br/>and recordings"]
    ask --> back["Next standard request:<br/>ATSH 7DF + ATCRA<br/>(back to normal)"]
```

What the program imports from OBDb is read-only: 21 or 22 requests straight to a control unit. Requests that require opening a diagnostic session in the control unit are left out. A "verified" parameter was confirmed on a real car (sometimes from another country); the "experimental" ones stay hidden until the user asks.

### Read-only: what never leaves the program

The program only reads the car. The AT terminal is the only place where a free command is typed, so every line goes through `safety.rs` before going to the adapter, and goes exactly as it was checked: with no spaces, line breaks or invisible characters, so a line never carries a hidden second command. Clearing codes has its own button, which asks for confirmation and checks on the spot that the engine and car are stopped.

```mermaid
flowchart TB
    terminalCopy["Copy conversation"] --> privacyCopy["Hide identifiers in Private mode"] --> clipboard["Clipboard"]
    typed["Command typed<br/>in the AT terminal"] --> chk{"safety.rs"}
    chk -- "plain AT (ATI, ATRV, ATSP...)<br/>or reading (01, 02, 03, 06, 09, 22...)" --> send["Goes to the adapter"]
    chk -- "writes to the adapter or opens a loophole<br/>(ATPP, ATSD, ATCV, ATBRD, AT@3, ATWM, ATLP, ATCAF0)" --> no1["Refused"]
    chk -- "clear codes (04, 14)" --> no2["Refused: use the<br/>Clear codes button"]
    chk -- "writes, tests parts or restarts a<br/>control unit (2E, 31, 27, 11, 08...)" --> no3["Refused"]
    chk -- "non-diagnostic header, adapter sending on its own<br/>(ATSH 2A0, ATFCSH, ATRTR, ATCP...) or two ATs glued" --> no6["Refused"]
    btn["Clear codes button"] --> confirm["Confirmation"] --> eng{"Asks the car now:<br/>RPM and speed, each reply ends in >"}
    eng -- "zero RPM and speed within the deadline<br/>one exact response per line" --> clear["Sends 04 once"] --> wait04["If the ECU needs more time,<br/>wait with one deadline and a reply limit"] --> reread["Reads the codes again<br/>and shows whether they went away"]
    eng -- "engine turning<br/>or car moving" --> no4["Refused: switch the engine off"]
    eng -- "a reading is missing or incomplete" --> no5["Refused: check that the ignition is on"]
    send -- "AT that changes the configuration<br/>(ATZ, ATH1, ATSH...)" --> mark["Notes: configuration changed"]
    mark -- "meanwhile" --> pause["Live reading paused"]
    mark -- "on leaving the terminal" --> restore["Reconfigures the adapter<br/>as the program expects"]
```

Commands like `ATZ` (restart) or `ATH1` (show headers) change the way the adapter answers, and the live dashboard would not understand the answers. So, while the configuration is changed, live reading is paused (values could come from another control unit), and when leaving the Terminal the program reconfigures the adapter the same way it does after a reconnection, on the protocol already found and without the slow search. The header (`ATSH`) only accepts diagnostic addresses: any other address could reach a module that takes the bytes as an order (door, lights, instrument cluster).

---

## 5. Connection health: freezes and reconnection

Profile deletion includes trips still in memory. The queue waits for the current write and discards retries for the deleted profile. Diagnostic recordings remain in RAM until stopped.

Each diagnostic request tracks the connection, link revision and vehicle identity. The screen discards stale replies. The quick check only uses samples received since the check started.

Clone adapters sometimes freeze, restart by themselves on a voltage drop (when the engine starts) or lose Bluetooth. The connection worker (`worker/link.rs`) watches every answer with the help of `health.rs` and reacts by itself. The screen shows a yellow bar while this happens.

```mermaid
stateDiagram-v2
    [*] --> Opening
    Opening --> Normal: current attempt and valid control unit reply
    Opening --> WaitingForVehicle: current attempt, no control unit reply
    Opening --> Disconnected: cancellation or failure to open
    Normal --> WaitingForVehicle: three OBD cycles without a sample
    Normal --> CheckingAdapter: restart or persistent failure
    CheckingAdapter --> Normal: valid control unit reply
    CheckingAdapter --> WaitingForVehicle: adapter responds
    WaitingForVehicle --> WaitingForVehicle: retry after five seconds while reading is active (or in the two minutes after opening or reopening the adapter)
    WaitingForVehicle --> Normal: valid OBD reply
    CheckingAdapter --> Reconnecting: adapter unreachable
    Normal --> Reconnecting: transport lost
    WaitingForVehicle --> Reconnecting: transport lost
    Reconnecting --> WaitingForVehicle: port reopened, no control unit reply
    Reconnecting --> Normal: port reopened and valid OBD reply
    Reconnecting --> Disconnected: three-minute deadline or cancellation
    Disconnected --> [*]
```

When connecting, the first search is quick: the remembered protocol and the adapter's automatic search. If the car does not answer, it is almost always the ignition still off, so the app does not try each protocol one by one at that point and shows the notice right away. For the next two minutes it looks for the car on its own every five seconds, even without live reading, and connects as soon as the ignition is turned on. **Try again** runs the full search, with each protocol one by one (for a car the automatic search does not find).

Reconnection locates the COM port by USB serial number or classic Bluetooth address. If that identity is missing or ambiguous (common on clone USB cables without a serial number), the screen says when connecting that there is no automatic reconnection, and the port must be selected manually. If the adapter reopens before the ignition is switched on, the app looks for the car for another two minutes even without live reading. After reconnecting, the VIN confirms the car. If the VIN does not arrive, the screen asks whether it is the same car and collection waits for the answer.

With the adapter idle (no live reading), a silent `ATRV` every 10 s notices the drop early. In demo mode each failure can be provoked (Connection → "Simulate clone adapter failures").

### Optimized connection: profile per adapter + car

**Optimize now** compares ways of reading with the same grouping, intervals and request splitting as the live dashboard. The test discards the interrupted frame. The app keeps the choice and the result for that adapter and car.

```mermaid
flowchart TD
    A[Connected or reconnected in Standard] --> I{Car confirmed?}
    I -- No --> P
    I -- Yes --> B{Optimization selected for this adapter and car?}
    B -- No --> P[Standard mode: up to 6 parameters per request]
    B -- Yes --> C[Check the profile options on this adapter]
    C -- "Options passed" --> O[Optimized mode]
    C -- "Refused, cut or two units" --> P
    O --> D{Answer with the digit complete?}
    D -- Yes --> O
    D -- "No: ask again without the digit" --> E{Refusal, two units or three failures?}
    E -- No --> O
    E -- Yes --> P
    T[Optimize now] --> TB[Basic: standard and optimized]
    T --> TC[Complete: four configurations across three reading workloads]
    TB & TC --> V{Same car and connection, test complete?}
    V -- Yes --> S[Saves the profile and activates the recommendation]
    V -- No --> X[Does not save a profile]
    S --> B
    K[Ready-made optimizations: built into the program or imported from a file] --> M{Same adapter version, protocol and make?}
    M -- "Yes: the person confirms" --> S2[Copied as the profile of this adapter and car]
    M -- "No: warning before use" --> S2
    S2 --> B
    F[File .obd2-conexao.json] -- "Import: checked, enters as Tested by someone else" --> K
    S -- Export --> F
```

Caption: the "digit 1" at the end of a request (for example `010C0D1`) tells the adapter that only one control unit will answer, so it does not wait for the others. It is only used for requests whose answer fits in a single message from the car (up to 7 bytes). A request with a single parameter can also be validated. During the test, retrying without the digit recovers the reading and counts as an optimization failure. No new command is written to the adapter or to the car. The **ready-made optimizations** (`linkbase.ts`) and imported files only carry the two reading options, never commands; each one has a trust label (*Tested by you*, *by us*, *by someone else* or *Not tested*) and goes through the same check when connecting.

---

## 6. Screens and interface modules

Search loads the local document index on opening. The documentation view loads the reader on demand and discards the result if the user has navigated away.

Editing rules invalidates affected confirmations and refreshes the open summary. The rate has its own element. AT terminal shortcuts and keyboard share a single request bound to the connection and vehicle.

Each screen is a file in `src/views/`. The calculation modules live in `src/` and work with the same live data, which is why they work the same with the car and with a recording played back.

```mermaid
flowchart LR
    subgraph telas["Screens (src/views/)"]
        connection["Connection<br/>+ adapter test"]
        dashboard["Live dashboard"]
        findings["Data interpretation<br/>box: hints and<br/>possible causes<br/>views/findings.ts"]
        refueldlg["Refueled window<br/>views/refuel-dialog.ts"]
        safetydlg["Safety notice<br/>when the program opens<br/>views/safety.ts"]
        hud["HUD"]
        journey["Trip<br/>Start/End, consumption<br/>analysis, report<br/>views/journey.ts"]
        performance["Performance tests<br/>(one test at a time)"]
        guided["Guided tests<br/>battery, sensors,<br/>trim map"]
        prepurchase["Pre-purchase check<br/>5-step assistant<br/>views/prepurchase.ts"]
        charts["Charts"]
        diagnostics["Trouble codes<br/>+ Mode 06: only completed<br/>tests can pass"]
        vehicle["Vehicle & readiness<br/>control units and oxygen sensor locations (PID 13)"]
        terminal["AT terminal"]
        sessions["Recordings & reports"]
        glossary["Glossary"]
        docsview["Documentation<br/>guides, rules, diagrams,<br/>data and licenses"]
        settings["Settings"]
    end
    subgraph modulos["Modules (src/)"]
        store["store.ts<br/>state and notices"]
        api["api.ts<br/>bridge to Rust"]
        trip["trip.ts + trips.ts<br/>consumption, Trip A and Trip B"]
        refuel["refuel.ts<br/>calibration from refueling"]
        cost["cost.ts + fuels.ts<br/>fuels by region,<br/>cost and gasoline × ethanol"]
        perf["perf.ts<br/>0-100 detection etc."]
        battery["battery.ts<br/>steps and limits of the<br/>battery test"]
        o2test["o2test.ts<br/>temperature and sensor coverage<br/>before the catalyst result"]
        trims["trims.ts<br/>fuel trim<br/>map"]
        ppmod["prepurchase.ts<br/>traffic light of each item,<br/>history and comparison"]
        ppreport["views/prepurchase-report.ts<br/>pre-purchase report"]
        m06hints["mode06hints.ts<br/>hints from the control unit<br/>tests (Mode 06)"]
        m06status["mode06.ts<br/>passed, failed<br/>and pending tests"]
        dtcadvice["dtcadvice.ts<br/>notice for a carmaker code<br/>with no reliable description"]
        dtcpat["dtcpatterns.ts<br/>what the codes<br/>suggest together"]
        makerts["maker.ts + views/maker-picker.ts<br/>car model and manufacturer<br/>parameters on the Dashboard"]
        alerts["alerts.ts<br/>alerts and beep"]
        playback["playback.ts<br/>playback"]
        prefs["prefs.ts<br/>preferences and profiles"]
        units["units.ts<br/>units"]
        gauge["gauge.ts<br/>dials"]
        theme["theme.ts<br/>themes and day/night button"]
        presets["presets.ts<br/>system and troubleshooting panels and charts<br/>separate boost and MAP<br/>ethanol and fuel pressure in mixture"]
        selected["store.ts<br/>saves the signals and chosen layout<br/>and limits polling during troubleshooting"]
        calc["calc.ts<br/>calculated parameters<br/>(consumption L/h and km/L)"]
        share["share.ts<br/>'Copy image' card"]
        warmup["warmup.ts<br/>engine cold / ready"]
        summary["summary.ts + drive-summary.ts<br/>summary when the engine stops"]
        fcover["fuel-coverage.ts<br/>how much of the time fuel was read:<br/>whole, partial or no total"]
        drives["drives.ts + views/drive-history.ts<br/>automatic drive summaries,<br/>gasoline × ethanol, monthly totals"]
        jlive["journey-live.ts<br/>records the trip<br/>(1 sample per second)"]
        janalyze["journey.ts<br/>analysis: where the fuel<br/>went, speed bands,<br/>driving style, tips"]
        jstore["journey-store.ts<br/>saved trips (IndexedDB)"]
        storage["storage.ts<br/>reads and writes localStorage,<br/>checking the shape"]
        jreport["views/journey-report.ts<br/>screen numbers, report,<br/>CSV and image card"]
        precheck["precheck.ts<br/>pre-trip check:<br/>codes, light, battery/alternator,<br/>temperature"]
        search["search.ts + views/search.ts<br/>Ctrl+F / Ctrl+K search"]
        mini["views/mini.ts<br/>mini window on top of the others"]
        safety["safety.ts<br/>safety notice version<br/>and whether it was accepted"]
        recdiag["recording-diagnostics.ts<br/>reads codes, readiness and<br/>Mode 06 and waits for finalization"]
        reportview["views/report.ts<br/>builds the HTML report"]
        i18n["i18n.ts + locales/<br/>texts pt-BR, en-US and en-GB<br/>(English Europe)"]
        upresets["unit-presets.ts<br/>units of each language"]
        docsmod["docs.ts<br/>embedded documents<br/>(README and docs/*.md,<br/>in each language)"]
        speedcheck["speedcheck.ts<br/>drops impossible speed<br/>readings (e.g. 255 km/h<br/>for one reading)"]
    end
    dashboard --> gauge & trip & alerts & presets & warmup & findings & makerts
    dashboard --> selected
    presets --> selected
    dashboard --> savedLayouts["My layouts<br/>create, rename, edit, duplicate, delete and undo"] --> prefs
    diagnostics --> dtcadvice
    diagnostics --> dtcpat
    settings --> buildinfo["About<br/>app version + revision embedded by Vite"]
    settings --> safetydlg
    safetydlg --> safety
    safetydlg --> bbintro
    reportview --> dtcadvice
    reportview --> dtcpat
    trip --> refuel
    perf & trip & summary & jlive & janalyze --> speedcheck
    dashboard --> refueldlg
    refueldlg --> refuel
    charts -- "chosen parameters<br/>are also read" --> store
    hud --> warmup & mini
    diagnostics & charts --> share
    charts --> presets & calc & trip
    charts -- "open recording: synchronized zoom, overlay mode,<br/>timeline pins and line breaks at every gap" --> playback
    store --> calc
    diagnostics --> m06hints
    diagnostics & reportview & ppmod & m06hints --> m06status
    dashboard --> summary
    summary --> trip & cost & share
    summary --> drives
    summary & janalyze & drives & jreport --> fcover
    journey --> jlive & janalyze & jstore & jreport & drives & precheck
    jlive --> trip & jstore
    jlive -- "the trip's parameters<br/>are also read" --> store
    jreport --> cost & share & reportview
    search --> glossary & diagnostics & docsview
    docsview --> docsmod & safetydlg & glossary
    settings --> docsview
    performance --> perf
    guided -- "engine state and<br/>continuous voltage readings" --> battery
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


Supporting files that have no box of their own in the drawing, for anyone searching the code:

- **Smaller screens and screen parts (`src/views/`):** `chart-image.ts` and `charts-data.ts` (picture and data of the Charts screen), `connection-choices.ts` (connect on opening and reconnect by itself), `connection-form.ts` (Connection form), `dashboard-panels.ts` (Dashboard saved panels), `debug-mode.ts` (Developer Mode), `engine-settings.ts` (engine settings dialog for MAP-only cars), `history.ts` (unified history and quota), `link-optimization.ts` (Optimized connection), `parameter-modes.ts` (Dashboard views: freeze frame, tests and identification), `playback-fault.ts` (playback fault notice), `quick-check.ts` (quick check on connecting, the same as the pre-trip check) and `guided-last.ts` (last result of the guided tests), `settings-blocks.ts` (opens Settings on the block the search asked for), `verify.ts` (Check button: from a problem to the guided test or panel that confirms it); the remaining screens (`charts.ts`, `connection.ts`, `glossary.ts`, `guided.ts`, `hud.ts`, `performance.ts`, `sessions.ts`, `settings.ts`, `terminal.ts`, `vehicle.ts`) have their own boxes above.
- **Modules (`src/`):** `main.ts` (program start and closing progress dialog), `ui.ts` (shared screen pieces), `recording-events.ts` (event recording), `trip-pill.ts` (**Trip** pill at the top and notice of a trip that goes on), `awake.ts` (keep the screen on and the computer awake), `debuglog.ts` (Developer Mode diary), `linkprofile.ts` (optimized connection profile), `protocolmemory.ts` (protocol remembered per adapter and car), `playback-faults.ts` (playback faults), `vin.ts` (VIN), `profile-data.ts` (removing profile data from history, keeping the profile if deletion is incomplete), `views/car-choice.ts` ("Which car is this?" question), `file-dialog.ts` (open and save windows), `plot-size.ts` (chart size), `analysis-export.ts` (`Direct` Markdown export), `engine-settings.ts` (displacement and volumetric efficiency validation), `fuel-calculation.ts` (fuel-flow calculation), `readiness-summary.ts` (readiness summary), `recording-owner.ts` (confirming the owning vehicle on import or export), `recording-statistics.ts` (recording statistics and percentiles) `extremes.ts` (live minimum and maximum, without engine-stopped readings) `privacy.ts` (privacy choice kept for file names) and `limits.ts` (single table of voltage and temperature limits, the same on every screen).
- **Rust app (`src-tauri/src/`):** `files.rs` (open and save files with one-time permission), `history/` (unified `historico/<uuid>/` history, retention and baselines), `postprocess.rs` (Step 2 background queue), `analysis_export.rs` (Markdown v3.0.1 export), `example.rs` (made-up drive of "See an example", with `views/example.ts`) and `main.rs` (executable entry point).
- **Core, analysis and speed test tool:** `crates/obd-core/src/optimize.rs` (optimized connection) and `elm327/route.rs` (engine route, with a new comparison after inconclusive replies), `fault_watch.rs` (`FaultWatch`), `error.rs` and `transport/mod.rs` (shared transport interface); `crates/obd-ai/src/markdown.rs` and `markdown/` (`metadata.rs`, `encoding.rs`), `privacy.rs`, `redact.rs` and `debug/` (`collector.rs`, `read.rs`, `export.rs`, `writer.rs`); and `crates/obd-teste-velocidade/src/` (`lib.rs`, `bateria.rs`, `hipoteses.rs`, `sim.rs`, `sim_onix.rs`, `main.rs`).
### Trip screen: from the Start button to the report

```mermaid
flowchart LR
    start["Start trip"] --> live["journey-live.ts<br/>asks the adapter for what the<br/>analysis needs and keeps<br/>1 line per second"]
    live -- "every 30 s" --> db[("IndexedDB<br/>(survives if the program closes)")]
    db -- "save failed" --> retry["Show a warning and keep<br/>the samples for another attempt"]
    retry --> live
    close["Close the app"] -- "wait for the trip to save" --> db
    stop["End"] --> db
    rec["Saved recording (.json)"] -- "Analyze a recording" --> db
    db --> an["journey.ts<br/>analyze()"]
    an --> screen["Screen: numbers, tips,<br/>where the fuel went,<br/>speed bands, charts"]
    an --> pdf["Report (PDF)"] & csv["Spreadsheet (CSV)"] & img["Copy image"]
    hist["Automatic history<br/>(drives.ts)"] -- "the car's average" --> an
    cuts["Chosen cuts<br/>(keep / take out a stretch)"] -- "applyCuts()" --> an
    an -- "two trips: compare()" --> cmp["Side-by-side<br/>comparison"]
    chk["Pre-trip check"] --> pc["precheck.ts<br/>evaluate()"]
```

The cuts are saved together with the trip (the `cuts` field), without deleting the original lines: undoing is just emptying the list. The pre-trip check asks the adapter, for a few seconds, for RPM, temperature and voltage (`state.extraKeys` in `store.ts`), reads the trouble codes and readiness and then puts the reading back as it was.

The program records one sample per second with speed, RPM, load, throttle, temperature, fuel trims, closed loop, ethanol content (flex) and the fuel signals the analysis uses. The trip uses the settings captured at the start and calculates fuel economy from valid speed and fuel flow in the same interval. The temperature warning uses only continuous hot samples. Zero readings count. Gaps and pauses are left out of the totals. Switching profiles pauses recording until the original profile is active again.

### Pre-purchase check: from the readings to the traffic light

```mermaid
flowchart LR
    dados["1. Car details<br/>VIN from the document,<br/>km from the dashboard"] --> off
    off["2. Engine off<br/>control unit VIN, codes,<br/>readiness, counters since the<br/>clearing, odometer, battery,<br/>VIN of each control unit"] --> idle
    idle["3. Start and idle<br/>drop at starting (battery.ts),<br/>alternator, mixture, alerts;<br/>then Mode 06 and codes again"] --> drive
    drive["4. Test drive (optional)<br/>normal recording analyzed<br/>by the automatic interpretation"] --> rules
    rules["prepurchase.ts<br/>evaluate(): green, yellow,<br/>red or not checked<br/>for each item"] --> res["5. Result<br/>overall traffic light = worst item"]
    res -- "Once per check" --> hist[("History on the computer<br/>(up to 30 checks)")]
    res & hist --> report["Pre-purchase report<br/>applies the Privacy setting"]
    report --> output["Preview, HTML and PDF"]
    hist --> cmp["Compare 2 or 3 cars<br/>side by side"]
```

Each reading is optional: what the car does not answer becomes "Not checked" (gray), never green. The overall traffic light is the worst item found. For the VIN of each control unit, the control unit search (`ecu_scan.rs`) asks each one for its stored VIN (Mode 09, PID 02). The counters and the odometer are read once by the `read_pids` command, without touching the live reading.

### Documentation inside the program

The project's documents (this file included) go into the program when the installer is built, so they open with no internet and always match the installed version. Each document exists in Portuguese (`docs/`) and in English (`docs/en/`); the screen picks the one for the program's language, and for English (Europe) it applies British spelling to the English text. The **Documentation** screen shows the list, turns the text into a page and draws the diagrams with Mermaid, which is only loaded when a document with a diagram is opened, in the colors of the chosen theme. The numbers on the start page (how many trouble codes, manufacturers, parameters) come from the program's own databases, through the `data_info` command.

```mermaid
flowchart LR
    files["README.md and docs/*.md<br/>(project rules and release notes<br/>included) + English copies<br/>in docs/en/"]
    build["Installer build<br/>adds the texts to the program"]
    docsmod["docs.ts<br/>list, section titles<br/>and where each link goes,<br/>by language"]
    view["Documentation screen<br/>views/docs.ts"]
    marked["marked<br/>text → page"]
    mermaid["Mermaid<br/>draws the diagrams<br/>(loaded only when needed)"]
    data["data_info command<br/>size of the trouble code<br/>and manufacturer databases"]
    search["Ctrl+F search<br/>finds the sections"]
    files --> build --> docsmod --> view
    view --> marked & mermaid
    view --> data
    search --> docsmod
```

Links between documents open on the same screen; links to websites and to code files open in the browser (on GitHub). A test checks that every link to a section of another document points to a section that exists, and that the Portuguese and English documents have the same structure.

### When live reading turns on and off

Connecting does not turn reading on. It starts when you open the Live dashboard or the HUD and continues when you change screens, so the charts, the trip computer and the recording keep receiving data. The **Pause reading** button turns it off; after that it becomes **Resume reading**, and the Dashboard and the HUD do not turn it back on by themselves until you resume or connect again. What decides this is `autoStartReading` in `views/dashboard.ts`, with the `readingPaused` mark in `store.ts`. For saved layouts and **Selected**, the dashboard and polling queue use the same selection, including parameters still awaiting confirmation. The picker opens within the page. Press **Esc** to collapse it and return focus to its button after closing any open dialog.

```mermaid
stateDiagram-v2
    [*] --> Connected: Connect
    Connected --> Reading: open Live dashboard or HUD
    Connected --> Reading: Start reading in Charts
    Connected --> Reading: Record, Mini window,<br/>guided or performance test
    Reading --> Reading: refresh sensors without changing<br/>the test mode or deadline
    Reading --> Reading: end test and resume normal mode<br/>if reading was already on
    Reading --> Reading: change screen<br/>(charts and trips carry on)
    Reading --> Paused: "Pause reading" button
    Paused --> Paused: open Dashboard or HUD<br/>(does not turn back on by itself)
    Paused --> Reading: "Resume reading" in Dashboard, HUD or Charts,<br/>Record or Mini window
    Paused --> Reading: guided or performance test<br/>(goes back to Paused on leaving)
    Reading --> [*]: Disconnect
    Paused --> [*]: Disconnect
```

### When a parameter stops responding

```mermaid
flowchart LR
    support{"Reported or<br/>observed support?"}
    read["Reading request"] --> ok{"Valid sample?"}
    ok -->|Yes| show["Show the received value"]
    ok -->|No| missing["No reading<br/>chart gap"]
    missing -->|Three failures for this parameter| support
    support -->|Yes| retry["Wait before retrying"]
    support -->|Still unconfirmed| manual["Wait for reading to resume"]
    retry & manual --> read
```

### Performance tests: one test at a time

On the **Performance tests** screen only the test ticked in **Do this test** measures; the others are grayed out. `perf.ts` follows the speed and recognizes the start and end by itself. The rolling test (40–80, 80–120) only counts when starting from a steady speed, like in a real passing maneuver. The normal mode prioritizes speed and cycles through the other sensors. The one-run precise mode pauses other sensors and restores them after a result, a discard, cancellation or timeout.

```mermaid
stateDiagram-v2
    [*] --> Waiting
    Waiting --> Measuring: 0–100: car stopped and moves off
    Waiting --> Steady: rolling: speed close to the starting one<br/>(8 below to 2 above, varying up to 4 km/h)
    Steady --> Measuring: 2 s steady and accelerates fully
    Waiting --> Measuring: 100–0: passes 100 km/h while braking
    Measuring --> Result: crosses the final speed<br/>(or stops, in 100–0)
    Measuring --> Waiting: lifts off, 3 s without rising<br/>or reading failure (discards)
    Result --> Waiting: keeps time, distance<br/>and average acceleration
```

---

## 7. Vehicle profiles and units

Each car has a profile (fuel, engine size, alerts, performance results). The program recognizes the car by its VIN. Nothing is saved until the car's profile is settled, and while the car is connected the profile cannot be switched. The units only change what appears on the screen: inside, everything stays in the OBD2 metric system.

```mermaid
flowchart TB
    connect["Connect"] --> vin["Read the VIN"]
    vin --> q1{"Does a profile have<br/>this VIN?"}
    q1 -- yes --> switch["Activates that profile"]
    q1 -- no --> ask{"Which car is this?<br/>(nothing saved until answered)"}
    vin -- unavailable --> ask
    ask -- "create profile" --> learn["Creates a profile<br/>(with the VIN, if any)"]
    ask -- "profile without VIN yet" --> adopt["That profile keeps the VIN"]
    ask -- "do not save" --> off["Shows the readings,<br/>keeps nothing"]
    switch & learn & adopt --> use["Consumption, alerts, performance and history<br/>use only that car's data"]
    demo["Demo mode"] --> padrao["Default profile in memory,<br/>discarded on exit"]

    raw["Value from the car<br/>(metric: km/h, °C, kPa)"] --> conv["units.ts<br/>converts only when displaying"]
    conv --> screen["Screen: mph, °F, psi, bar,<br/>miles, gallons, mpg..."]
    raw --> files["Recordings and files<br/>stay metric"]
```

### Fuels by region

Each country sells different blends: in Brazil gasoline has 32% ethanol, in the USA and Europe almost always 10% (E10). This changes the consumption calculation, so the list of fuels follows the language (another region can be chosen in **Settings → Vehicles**). When it changes, each car moves to the same kind of fuel sold there; nothing is deleted.

```mermaid
flowchart LR
    lang["Language change"] --> region
    pick["Manual choice in<br/>Settings → Vehicles"] --> region
    region{"Fuel<br/>region"}
    region -- "Português (Brasil)" --> br["Brazil<br/>gasoline E32, premium E25,<br/>ethanol, diesel B15, E0"]
    region -- "English (US)" --> us["USA<br/>regular/midgrade/premium E10,<br/>E15, E85, E0, diesel, B20"]
    region -- "English (Europe)" --> eu["Europe and UK<br/>E10, E5, E85, diesel B7,<br/>HVO100, LPG"]
    br & us & eu --> same["Each car moves to the<br/>fuel with the same role<br/>(regular → E10, diesel → diesel)"]
    same --> calc["Consumption uses the air/fuel<br/>ratio and the density<br/>of that region's blend"]
    same --> money["Prices stored per fuel,<br/>the region's currency (R$, $, €)"]
```

### Changing the language changes the units

Choosing a language applies its usual units and redraws all the screens at once. The texts are written with metric values ("below 60 °C"); when displaying, `units.ts` converts these numbers to the chosen units. European English (en-GB) is not a separately translated file: it is generated from US English by swapping American spelling for British (`gasoline` → `petrol`, `liter` → `litre`).

```mermaid
flowchart LR
    pick["User chooses the language"] --> preset{"Which language?"}
    preset -- "Português (Brasil)" --> br["km/h · °C · kPa · km/L"]
    preset -- "English (US)" --> us["mph · °F · psi · mpg"]
    preset -- "English (Europe)" --> eu["km/h · °C · bar · L/100 km"]
    br & us & eu --> save["Saves the units<br/>(can be adjusted later)"]
    save --> redraw["Redraws all the screens<br/>and describes the codes read again"]
    texts["Texts with metric values<br/>'below 60 °C'"] --> filter["units.ts converts<br/>'below 140 °F'"] --> redraw
    us_txt["en-US.ts"] --> gb["en-GB.ts<br/>automatic British spelling"]
```

### How consumption is calculated and the calibration from refueling

The **Trip computer** starts off. Once enabled, `trip.ts` updates Trip A/B and saves the observed source in the profile. `fuel-calculation.ts` supplies fuel flow for Charts and the Trip screen. The program reuses existing signals and samples ethanol content less often. The first valid reading on a MAP-only car can prompt for engine details. With displacement entered, `refuel.ts` compares the pump volume with an internal reference at 100% VE. The cycle needs at least 50 km, uninterrupted readings and the same fuel. A result more than 25% from the mean needs confirmation. For MAF, the program calibrates the existing overall factor. A manual recording carries the fuel settings from the start for replay and import.

```mermaid
flowchart TB
    car["Sensors the car reports"] --> q1{"Fuel flow rate<br/>(PID 5E)?"}
    q1 -- yes --> pid["Consumption straight from the control unit<br/>(no calibration)"]
    q1 -- no --> q2{"MAF sensor?"}
    q2 -- yes --> maf["MAF air ÷ air/fuel ratio<br/>× correction factor (default 100%)"]
    q2 -- no --> map["MAP pressure + RPM + temperature<br/>× displacement × VE (both entered)"]
    full["Tank full"] --> sum["Adds up the calculated liters<br/>and the km, only with the program reading"]
    sum --> fill["Refueled: window asks for<br/>the pump's liters"]
    fill --> check{"≥ 50 km, ≥ 3 L,<br/>no reading failures,<br/>result in range?"}
    check -- no --> ignore["Warns and changes nothing"]
    check -- yes --> avg["Average of the last 5 fill-ups<br/>(weighted by km)"]
    avg -- "MAP-only car" --> map
    avg -- "MAF car (Advanced)" --> maf
    ignore & avg --> restart["Restarts the sum<br/>(the tank is full again)"]
```

---

## 8. Where the data is stored

New live trips receive random identifiers. On profile deletion the transaction checks ownership before deleting metadata, rows and batches.

History reads one list for the screen and quota. If the combined request fails, the interface requests just the list. Long histories create controls when Actions expands.

```mermaid
flowchart LR
    subgraph pc["On your computer"]
        ls[("Program memory<br/>(WebView2 localStorage)")]
        files[("Files you save")]
    end
    prefs["Preferences, profiles,<br/>alerts, units, theme, language"] --> ls
    carChange["Switch cars"] --> resetRun["End run and load the selected test"] --> perfres
    perfres["Performance results<br/>(per profile)"] --> ls
    fillsum["Trip A/B and sum since the<br/>full tank (per profile)"] --> ls
    drv["Trip history<br/>and the chosen performance test"] --> ls
    conflict["Conflict on the first save"] --> restorePolling["Restore previous readings"]
    jrn["Trips of the Trip screen<br/>(one line per second)"] --> idb[("Program database<br/>(WebView2 IndexedDB)")]
    conn["Last connection used"] --> ls
    aviso["Safety notice accepted<br/>(text version)"] --> ls
    rec["Recording"] -- "Step 1 + Step 2" --> histdir[("historico/&lt;uuid&gt;/<br/>session.json, report.json,<br/>COMPLETO_DIRETO.md")]
    histdir --> csv["CSV (Excel)"] & json["JSON (reopens<br/>in the program)"] & mdout["Markdown (.md)"] & report["Diagnostic report<br/>(built in background)"]
    chart["Chart"] --> png["PNG"] & mdclip["Markdown (.md)"]
    jrn --> jcsv["Trip CSV"] & jhtml["Trip report<br/>(HTML / PDF)"]
    extjson["External .json file<br/>(RAM only)"] --> report
    report --> html["HTML / PDF"]
    csv & json & mdout & png & mdclip & html & jcsv & jhtml --> files
```

### Recording and report

In demo mode (and on connections set to *Do not save*), readings are shown on screen and manual recording is disabled.

When recording on a real car, the program keeps frames in memory (`Arc<Session>`) together with start and end diagnostic snapshots. On stop, it writes raw files immediately (`Step 1`) under `historico/<uuid>/` and opens a compact dialog to pin the session in history or open its report; meanwhile a background worker queue (`Step 2`) builds `report.json` and `COMPLETO_DIRETO.md` and saves the `baseline` inside `meta.json`. All exports (`.csv`, `.json`, and Markdown) live directly on each session card in **History**, and external `.json` files can be opened for playback, charts, or a report without duplicating them into history.

```mermaid
flowchart LR
    start(["Start recording"]) --> snap1["Reads: vehicle, codes,<br/>freeze frame,<br/>readiness, Mode 06"]
    start --> frames["Frames in memory<br/>with each reply time"]
    stop(["Stop recording"]) --> snap2["Reads again:<br/>codes and readiness"]
    snap1 & frames & snap2 --> rec[("Arc&lt;Session&gt; in memory")]
    rec -- "Step 1" --> save["Writes meta.json and publishes session.json"]
    save -- "Save fails" --> retry["Samples stay in memory<br/>so saving can be retried"]
    retry --> save
    save -- "Raw data saved" --> p1[("historico/&lt;uuid&gt;/<br/>Optional debug JSONL")]
    p1 -- "Step 2 (background queue)" --> derive["Builds report and Markdown"]
    derive --> p2[("report.json +<br/>COMPLETO_DIRETO.md")]
    derive -- "Processing fails" --> failed["History keeps the raw recording<br/>and offers a retry"]
    failed --> derive
    stop --> ask["Pin in History?<br/>Open report?"]
    ask -- pin --> pin["history_save()<br/>(spares from retention)"]
    ask -- open report --> p2
    pick["External file picker<br/>(.json stays in RAM)"] --> validate["Rust validates"] --> pages["Batched readings for the window"]
    p1 & pages --> charts["View on charts / Replay"]
    p1 --> excerpt["Export the range shown in Charts<br/>from History only (CSV, JSON, Markdown)"]
    charts --> stats["Statistics for visible window<br/>and full recording"]
    p2 & validate --> sum["report.rs (single pass):<br/>executive summary, correlation,<br/>±5 s timeline, link health and O(N) history"]
    sum --> html["Report<br/>(Save PDF / print / HTML)"]
    old[("Recording from an old version")] -. "without codes<br/>and readiness" .-> sum
```

### Save PDF directly

The report is a page (HTML) built on screen. When you click **Save PDF**, the program asks where to keep it and asks Windows itself (the WebView2 engine that already comes with the program) to draw the same page as a PDF, without opening the print window. Everything happens in a hidden, temporary window that has no access to the rest of the program and disappears at the end. If it fails, or outside Windows, the **Print** button still works.

```mermaid
flowchart LR
    btn(["Save PDF button"]) --> pick["File picker<br/>(.pdf, allows only this destination)"]
    pick --> cmd["save_report_pdf<br/>pdf.rs"]
    page["Report page<br/>(same as on screen)"] --> cmd
    cmd --> tmp[("Temporary file in the app data folder")]
    tmp --> hidden["Hidden window<br/>scripts, web messages and host objects disabled"]
    hidden -- "PrintToPdf<br/>A4 or Letter" --> wv2["WebView2"]
    wv2 -- "Privacy setting unchanged" --> out[("PDF at the chosen destination")]
    cmd -. "at the end, or on error" .-> clean["Deletes the temporary file<br/>and closes the window"]
    cmd -. "outside Windows" .-> print["Falls back to Print"]
```

### Fault monitoring (`FaultWatch`)

While reading is on, `FaultChecks` (in `worker/faults.rs`) periodically asks the control unit whether the check-engine light turned on and reads pending codes. `obd_core::fault_watch::FaultWatch` ignores codes the car already had when connecting; if a new fault or warning light appears, it reads permanent codes and the freeze frame and attaches an event (`Session.events` and `marks`) inside the active recording (if any). Everything is read-only.

```mermaid
flowchart LR
    q1["Every 5 s: light on?<br/>how many codes? (01 01)"] --> watch{"New fault?<br/>(old codes<br/>do not count)"}
    q2["Every 30 s: pending<br/>codes (07)"] --> watch
    alert["Live reading alert<br/>(record_alert_event)"] --> ev["Event + marker<br/>in active recording"]
    watch -- yes --> lists["Reads permanent codes (0A)<br/>and freeze frame (02)"]
    lists --> snap["Snapshot with link_stats"] --> ev
```

In the **portable version** (a `portable.txt` file next to the program), the program's memory stays in the `OBD2-Scanner-dados` folder, next to the `.exe`, instead of the user folder in Windows:

```mermaid
flowchart LR
    start(["Open the program"]) --> wv{"WebView2<br/>installed?"}
    wv -- no --> msg["Notice with the link<br/>to download it"]
    wv -- yes --> mk{"portable.txt next to it<br/>and folder writable?"}
    mk -- yes --> here[("OBD2-Scanner-dados<br/>next to the program")]
    mk -- no --> win[("User folder<br/>in Windows")]
```

### Privacy and analysis export (Direct)

Privacy is a global setting (`Private` by default, stored in `config.json`) configurable under **Settings**. When exporting a v3.0.1 Markdown file — either from History or from a Charts slice — `obd-ai` applies `Redactor` and writes lossless 5-minute `B000` blocks in a single format: **Direct** (TSV with summary for immediate reading).

```mermaid
flowchart LR
    cfg["Settings → Privacy<br/>(Private by default / Full)"] --> redact["Redactor (privacy.rs / redact.rs)<br/>reads the diary before filtering the summary and events<br/>masks VIN, current and previous profile names and paths in Private"]
    late["Diagnostics received after recording stops"] --> sess["Original frames + updated report"] --> gen["obd_ai::markdown (v3.0.1)"]
    gen --> redact
    redact --> direct["Direct (COMPLETO_DIRETO.md)<br/>Privacy applied + MixedRle and escaped TSV"]
    direct --> regen{"Revision, privacy, filter, language<br/>or format version changed?"}
    regen -- yes --> gen
    regen -- no --> out(["History validates and reads or saves<br/>with the file protected"])
    out --> ask(["Ask an AI<br/>copies question + Markdown for review"])
```

### Developer Mode (events in memory and diary)

History checks the copied files before publishing diary metadata. The source retains its owner until cleanup ends. On restart, the program compares remaining files with the archived copies and keeps both if they differ. Profile deletion checks recordings, diaries and pending saves before removing the first item.

Every real connection keeps the important events in memory (`PreConnectRing`, 256 KiB / 512 events before connecting, and `SessionDebugCollector`, with 5 s `perf` summaries); they are kept along with the recording. **Debug mode**, off by default and shown by **Developer Mode** in Settings, also writes a diary to `depuracao/` (saved every second, up to 50 MB per session and 200 MB in total; it turns itself off after 7 days). In Demo mode (P18) nothing is captured or written.

```mermaid
flowchart LR
    elm["Conversation with adapter"] --> ring["PreConnectRing (256 KiB RAM)<br/>+ SessionDebugCollector (RAM)"]
    perf["5 s perf summary<br/>(LinkStatsTracker + LivePollGuard)"] --> ring
    ui["Screens, commands and alerts"] --> ring
    ring --> filter["Global privacy filter<br/>(private / full)"]
    filter --> view["Diary in depuracao/<br/>(only with Debug mode on)"]
    sessionChoice["Choose one recorded session"] --> mdSession["Export one Markdown file"]
    view -- "Keep in History or export" --> disk[("historico/&lt;uuid&gt;/ (Kind::Debug)<br/>or .md / .jsonl file")]
```

### Data checked on the way in and out

Everything the program reads back is checked before it reaches the screens, and it only writes where you told it to:

```mermaid
flowchart LR
    open(["JSON recording opened<br/>(yours or someone else's)"]) --> chk1{"Valid parameter<br/>name and a real<br/>number?"}
    chk1 -- yes --> prog["Screens, charts<br/>and report"]
    chk1 -- no --> skip["Skipped<br/>(the rest opens normally)"]
    mem[("Program memory<br/>(localStorage)")] --> chk2{"storage.ts:<br/>right shape?"}
    chk2 -- yes --> prog
    chk2 -- no --> def["Default value<br/>(only the damaged entry<br/>leaves the list)"]
    save(["Save file"]) --> chk3{"Type offered in<br/>the save window?<br/>(.csv .json .html .png...)"}
    chk3 -- yes --> disk[("File")]
    chk3 -- no --> refuse["Refused"]
```

Nothing is sent to the internet.

---

## 8a. Speed test tool (outside the app)

A separate program that is **not in the installer**: it measures the speed and quality of the connection (the ELM327 number-of-answers digit, grouped requests, wait times, stability) and produces a full report. In `--onix` mode it compares ways of reading the Onix manufacturer readings (service 22: engine address, general address, grouped requests, with and without the saved profile). It detects the port and speed by itself, is read only (modes 01 and 09, plus 22 in `--onix`), and puts the adapter back to normal at the end. Step by step in [TESTE-VELOCIDADE.md](TESTE-VELOCIDADE.md).

```mermaid
flowchart LR
    subgraph ferramenta["obd2-teste-velocidade (separate crate)"]
        filtro["Request filter<br/>mode 01 and 09 only"]
        rodadas["Rounds A-B-A-B-A<br/>(without and with the digit)"]
        relat["Report .txt and .json<br/>verdict, no VIN"]
    end
    nucleo["obd-core<br/>serial transport + ELM327 protocol"]
    carro["Adapter in the car<br/>(COM4, 38400)"]
    simul["Simulated adapter<br/>(tests, no car)"]
    filtro --> rodadas --> relat
    rodadas --> nucleo
    nucleo --> carro
    nucleo -.-> simul
```

*Caption: the tool reuses the program's core without changing it; the simulator lets everything be tested without a car.*

---

## 8b. Manufacturer reading discovery tool (outside the app)

A separate program that is **not in the installer**: it asks the Onix engine (`DA11`) and transmission (`DA18`) units, and other units found with `--listar-centrais`, which service 22 identifiers exist, first the OBDb candidates and then every number, and records the answers to work out what each reading is. It is read only, carries on where it stopped and stops by itself if the car stops answering. Step by step in [DESCOBERTA-PIDS.md](DESCOBERTA-PIDS.md).

```mermaid
flowchart LR
    subgraph ferramenta["obd2-descoberta (separate crate)"]
        cand["OBDb candidates<br/>(candidatas_gm.json)"]
        varre["Sweep 0000-FFFF<br/>engine and transmission"]
        grava["Loop recording<br/>with stage marks"]
        lista["Control unit listing"]
        enderecos["Control unit CSV"]
        arq["Sweep CSV<br/>control unit on each reading"]
        confere["Checks type, source,<br/>trial and model year"]
    end
    nucleo["obd-core<br/>read_manufacturer (21/22 only)<br/>and read-only filter"]
    carro["Adapter in the car"]
    simul["Simulated Onix<br/>(tests, no car)"]
    cand --> varre --> arq
    lista --> enderecos
    lista --> nucleo
    arq --> confere
    confere -->|Resume| varre
    confere --> grava
    varre --> nucleo
    grava --> nucleo
    nucleo --> carro
    nucleo -.-> simul
```

*Legend: car and simulator CSVs go into separate trial directories. The header identifies the source without storing the VIN.*

---

## 9. Automatic checks (CI)

GitHub checks PRs and commits pushed to `main`. Editing a PR description reruns the checklist. The checklist uses the checker from `main`, and a draft PR needs the handoff card (T5). Windows runs the tests and, in parallel, builds and checks the packages on `main` and for PRs that change packaging. The core tests only repeat on Windows when the core changes. A tag or a manual run on `main` prepares a draft with the approved packages for that exact commit. The owner publishes the draft with **Publish release**. Every step has a time limit, so nothing stays stuck. A PR that changes rules, AI instructions, workflows or the rule checker gets a warning and waits for the owner, with no auto-merge. Once a month, Dependabot proposes the GitHub Actions updates in a single PR.

```mermaid
flowchart LR
    push["PR or commit<br/>pushed to main"] --> linux & windows
    subgraph linux["Linux"]
        rules["Project rules<br/>and interface tests"] --> core["Rust tests<br/>when applicable"]
    end
    subgraph windows["Windows"]
        wtest["Windows tests<br/>when applicable"]
        nsis[".exe and .zip installer<br/>in parallel, when packaging"]
    end
    core & wtest & nsis --> gate["CI aprovado"]
    body["PR opened or updated"] --> checklist["Checklist do PR"]
    gate & checklist --> merge["Authorized merge"]
    tag["Version tag or<br/>manual run on main"] --> rcheck
    gate -- "main CI run<br/>for the same commit" --> rcheck
    subgraph rel["Release"]
        rcheck["Checks provenance<br/>and package hashes"] --> draft["Job with write access<br/>creates draft and notes"]
    end
    draft --> pub(["You click<br/>Publish release"])
```

## 10. Reading origin and recovery

Each code service reports a complete, partial, unavailable or unsupported response. Only complete responses update the fault monitor baseline. A pending code becoming confirmed counts as a change. The warning light alone cannot identify a cause.

```mermaid
flowchart TD
    link["Current connection"] --> frame["Frame with sample ages and gaps"]
    frame --> obd["Diagnostics by service and ECU"]
    frame --> save["Recording and events"]
    save --> seek["Playback using recorded time"]
    seek --> cp["Restore checkpoint and advance without repeating alerts"]
    cp --> panels["Charts, alerts, map and summary"]
    link --> owner{"Trip profile matches?"}
    owner -- yes --> tx["Check revision and retention in one transaction"]
    owner -- no --> pause["Pause until the owner returns"]
    tx --> result["Saved, recovery copy or failure"]
    save --> guard["Check privacy before completing export"]
```

Changing connections invalidates previous traffic. Deleting a recording invalidates its linked consumers. Both the diary and saved settings must confirm full mode before releasing data.
