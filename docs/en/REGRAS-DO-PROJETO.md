# Project rules

All the general rules of OBD2 Scanner in one place, in plain language. They apply to anyone (or any AI) who works on the program.

There are two kinds of rule:

- **Product rules**: what the program does, never does and how it presents itself to the people who use it.
- **Working rules**: how the project is developed, decided, tested and published.

> When a rule changes, change this file in the same commit (and its Portuguese original in `docs/REGRAS-DO-PROJETO.md`). It appears inside the program, under **Documentation → Project rules**.

---

## The essentials (read these first)

The 10 rules that matter most. The rest of the file explains each rule in detail.

1. **Read-only toward the car and the adapter** (P1, P2): nothing is written to the control units or to the ELM327's memory; the only action is clearing codes, with the engine off.
2. **A diagnosis is a hint, not a verdict** (P4, P5): doubtful data is marked as experimental.
3. **Works without internet** (P9) and **privacy comes first** (P18, P19): demo mode leaves no trace, exports and diagnostics default to Private, and Developer Mode starts disabled.
4. **Brazilian Portuguese and English, with documentation in both** (P12, P13, T19).
5. **A new feature only with the owner's approval** (T1, T17); once approved, it goes into `main` when CI passes (T2, T18).
6. **One AI at a time on each branch**, small changes, one per subject; a rules or CI PR waits for the owner (T10, T18).
7. **Every calculation rule has a test**, including the case where it must not fire (T8).
8. **Diagrams and manuals updated in the same commit** (T11, T12).
9. **Source and license cited** for everything that comes from other projects (P16, P17).
10. **Installer only `.exe` and portable `.zip`** (T20); **1.0.0 only when the owner asks** (T15).

---

## Part 1. Product rules

### 1.1 Safety of the car and of the people using it

| # | Rule | Why |
| --- | --- | --- |
| P1 | **Read-only.** The program reads the car and never writes anything to the control units (no coding, configuration, module reset or actuator tests). The only action allowed is **clearing trouble codes**, and only with the engine off and the car stopped. | A wrong write can lock a control unit and leave the car undrivable. |
| P2 | **The adapter is not changed permanently either.** Commands that write to the ELM327's memory (`ATPP`, `ATCV`, `ATSD`, `ATBRD` and similar ones, such as `ATBRT` and `AT@3`) are refused, and every tool that changes a temporary setting puts the adapter back as it was. **Exception:** `ATSP` (choosing the protocol) is allowed, even though the adapter keeps the chosen protocol; it is how every diagnostic program uses the adapter and it does not harm it (owner's decision, 2026-11-29). | Cheap clones can become unusable. |
| P3 | **Safety notice on opening.** Before using the program, the person reads and accepts the notice (do not use while driving, performance tests only on a closed area, results are hints, secure the adapter and cables, no warranty). If the text changes in an important way, the notice shows again for everyone. | To protect the people who use it and make the program's limits clear. |
| P4 | **A diagnosis is a hint, not a verdict.** Every automatic interpretation says what was seen and what to check, with time confirmation to avoid false alarms. | A generic OBD2 scanner does not see everything; the last word belongs to a mechanic. |
| P5 | **Unverified data is marked as experimental** (or hidden behind an "experimental" option). Manufacturer-specific codes with no reliable source show that warning instead of an invented text. | Better to say "I don't know" than to give wrong information. |
| P18 | **Demo mode leaves no trace.** Virtual car readings are for on-screen viewing. Demo mode does not create recordings, reports or debug diaries with those readings, and the interface does not allow exporting or copying them. History, trips, totals, calibration, profiles, tests, pre-purchase check and Developer Mode do not keep those readings. | Data from a fake car must never mix with data from the real car. |
| P19 | **Privacy in exports and Developer Mode.** The global privacy setting defaults to **Private** (hiding VIN, profile name, license plate and local system username) and Developer Mode starts **off**. The Debug mode diary is written on the computer only when the person turns it on, with a size limit, and it turns itself off after 7 days; while it is off, connection events stay only in memory until the recording is saved. Nothing is sent over the internet, and the user chooses when to export Markdown or debug files. The person can delete the history, the recordings and each car's profile whenever they want. | The car's data and the person's data belong to them, and they decide what to share. |

### 1.2 Platform and connection

| # | Rule |
| --- | --- |
| P6 | **Windows (10 and 11) for now.** A phone version (Android/iOS) was discussed and left for later. |
| P7 | **Genuine ELM327 adapters, clones and simulators**, over **Bluetooth classic** (COM port), **Bluetooth LE**, **USB/serial** and **Wi-Fi**, as well as **demo mode** (a virtual car). |
| P8 | **Clone-tolerant.** The program expects the usual clone defects (missing answers, refused commands, freezes) and recovers by itself, telling what happened. |
| P9 | **Works without internet.** Databases, charts and documentation come inside the program; nothing is loaded from websites. |

### 1.3 Interface and texts

| # | Rule |
| --- | --- |
| P10 | **Simple, complete and modern**, with clear technical terms. |
| P11 | **Every piece of technical information has a short explanation**: a tooltip on hover and the **Glossary** with all the terms. |
| P12 | **Three languages:** Portuguese (Brazil), English (US) and English (Europe). **Units follow the language** (km/h and km/L in Brazil, mph and mpg in the USA, L/100 km and bar in Europe) and can be adjusted in Settings. New texts are written in pt-BR and en-US; European English is generated from American English. |
| P13 | **Real Brazilian Portuguese** (no "ecrã", "ficheiro", "utilizador"). |
| P14 | **Focus on the cars sold in Brazil** in the last 15 years, domestic and imported (OBDBr standards, flex fuel, fuel blends under Brazilian law). The ethanol percentages in gasoline change by law and must be checked from time to time. |

### 1.4 Data and files

| # | Rule |
| --- | --- |
| P15 | **Save in common formats:** CSV (including the Brazilian Excel format), JSON, PNG image and PDF (report, written directly by the **Save PDF** button, with no print window). |
| P16 | **Every database and every piece of code reused from another project has its source and license cited** in [CREDITOS.md](CREDITOS.md) (in the program: Documentation → Sources and licenses). Only material with a license compatible with the GPL-3.0 is accepted. |
| P17 | **Open source, GPL-3.0-or-later license.** Anyone can see, study and improve the program. |

---

## Part 2. Working rules

### 2.1 Who decides what

| # | Rule |
| --- | --- |
| T1 | **A new feature only with the project owner's approval.** Proposals arrive explained in plain language, with the options and the recommended one. |
| T2 | **Authorized work continues through merge.** Features, data expansions and fixes within the approved scope go into `main` through the T18 workflow. Approval covers the entire scope. |
| T3 | **Read-only audit.** Check each finding against the code and report the result. Reviewers can work in parallel. A confirmed fix can proceed when it is within the authorized work. A proposal that expands the scope follows T17. |
| T4 | **Big decisions become a notification**, explained for a layperson, even when the project owner is away. The rest carries on by itself. |
| T5 | **Work always saved and resumable.** The AI gets no warning that its credits are running out, so it saves without waiting for one: commit and push after every finished step. On a long task (more than ~30 minutes or ~8 files), it also pushes every ~20 minutes of editing and, on the first push, opens a draft PR with the handoff card (owner, approved scope, done, next, checks, waiting on). A short task opens the PR ready, with no draft or card. The AI that stopped has priority for 6 hours after its last push; after that, any AI may take over without asking, on its own branch, if the card exists and the scope is approved, and it tells the owner (owner's decision, 2026-12-03). Details in `AGENTS.md`. |
| T17 | **Proposals ready for the owner and another AI.** A new feature or scope expansion requires approval before implementation. The proposal includes (1) a plain-language summary with options and a recommendation and (2) a self-contained technical section for a second review, with context, files, risks and planned tests. |
| T18 | **Isolated edits and integration by Pull Request.** Each task that changes files gets its own working directory and branch, with one writer responsible and the AI's prefix (`claude/`, `codex/`, `gemini/`, `copilot/`). Before starting, the AI checks the open PRs so it does not change the same files. The PR documents scope, tests and outstanding work. Merging into `main` is **squash** only (one commit per PR) and requires **CI aprovado** and **Checklist do PR** for the current version of the PR. The branch does not need to be up to date with `main`; the full CI runs on `main` after every merge. Authorized work uses auto-merge, and the AI does not poll CI in a loop. **Exceptions:** (1) a PR that changes rules, recent decisions, AI instructions, `.github/`, the checker, the list of forbidden commands (`crates/obd-core/src/safety.rs`), the app's protections and permissions (`src-tauri/tauri.conf.json`, `src-tauri/capabilities/`), third-party libraries (`Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`), the installer (`packaging/`, installer scripts) or the draft-release publishing script (`tools/atualizar-rascunho.mjs`), or that marks an open item as `aprovada`, waits for the owner to add the `aprovado-pelo-dono` label and does not use auto-merge; merging is manual. (2) a PR that changes `crates/obd-core/src/` or more than 500 lines (not counting `Cargo.lock` and `package-lock.json`) is reviewed by **another** AI before merging, recorded in the PR with the line `Revisão de outra IA: <who reviewed> — <result>`. |

### 2.2 Quality

| # | Rule |
| --- | --- |
| T6 | **Modern, fast and solid technology:** Rust + Tauri 2 in the program, TypeScript in the interface, stable and up-to-date dependencies. |
| T7 | **Code that explains itself:** organized, short and with comments that say why, so it works as documentation. |
| T8 | **Every calculation or diagnosis rule has a test**, including cases where it must **not** fire. |
| T9 | **Checks proportional to risk.** For vehicle safety, privacy or distribution changes, test normal use and relevant refusals and failures. Agents use simulators and synthetic data. Flag any real-car validation that depends on the owner. After major stages, look for general and screen issues, compare with other scanners and test as a beginner and as an advanced user. |
| T10 | **Small changes, one per subject** (one change request per topic), to make them easier to review and undo. |

### 2.3 Documentation

| # | Rule |
| --- | --- |
| T11 | **Visual map always up to date:** whoever creates, changes or removes a part of the program updates [DIAGRAMAS.md](DIAGRAMAS.md) in the same commit, with captions in plain language. |
| T12 | **Manual updated together with the feature:** [COMO-USAR.md](COMO-USAR.md) explains each screen; [CARROS-BRASILEIROS.md](CARROS-BRASILEIROS.md) says what the program knows about cars in Brazil and where the gaps are. |
| T13 | **Beginner's guide** in [GUIA-INICIANTE.md](GUIA-INICIANTE.md): how to see, change, test and publish the code without knowing much about programming. |
| T14 | **The documents appear inside the program** (Documentation screen). A new document for users also goes into that screen's list (`src/docs.ts`). |
| T19 | **Documentation in all the program's languages:** every document exists in Portuguese (Brazil) in `docs/` and in English in `docs/en/` (same file names). Whoever changes one updates the other in the same commit. The Documentation screen shows the version in the chosen language, and the English (Europe) version is the American text with British spelling, with no extra file. |

### 2.4 Versions

| # | Rule |
| --- | --- |
| T15 | **Version 1.0.0 is only published when the project owner asks**, after testing it in their own car. |
| T16 | **Publishing in two steps.** The `vX.Y.Z` tag or a manual run on `main` prepares a draft with the notes from `docs/release-notes/`. The workflow uses the installer and portable ZIP from the successful CI run for that commit on `main`. The project owner checks it and clicks "Publish release". |
| T20 | **Windows installer: only `.exe` (installer) and portable `.zip`.** The `.msi` format was dropped. |

### 2.5 AI agents

| # | Rule | Why |
| --- | --- | --- |
| T21 | **AIs read the rules before working, on demand:** `AGENTS.md` is the single source for agents; `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` and `.cursor/rules/` only point to it, without copying rules. The AI always reads `AGENTS.md`, "The essentials" and the recent decisions; of the other rules, it reads the ones for the area it will change, using the table in `AGENTS.md`, and lists them in the PR on the `Regras lidas:` line. | Avoids duplicated rules that go out of date, and reading only what is needed costs less and keeps attention on what matters. |
| T22 | **CI checks the mechanical rules.** The `tools/check-rules.mjs` checker covers document copies, Portugal-only terms, installer configuration, external resources in `index.html`, references to rules, adapter-writing commands in the interface and files that point to `AGENTS.md`. Every PR includes all items from `.github/pull_request_template.md`, with reading checked and the remaining items ticked as applicable, plus the `Regras lidas:` line with the rules for the area changed (T21). The checker compares rule identifiers in both languages, coverage of the table below and whether the commands cited in P2 are mentioned in `safety.rs`. The reviewer checks that both language versions mean the same thing. | A rule the computer checks does not depend on the AI's memory. |
| T23 | **Waits and silence.** A long command freezes the AI's turn and leaves the owner without an answer. So: answer before waiting; do not wait on CI (turn on auto-merge or subscribe to the PR and end the turn); run long commands in the background; more than **5 minutes** without talking to the owner while the thread is working is a failure (owner's decision, 2026-12-01). Details in `AGENTS.md`. | Avoids stalled threads and unanswered questions. |
| T24 | **AI model and effort.** Start on the cheapest step that works and move up one step only when stuck. Opus 5.5 high, GPT-6.2 Sol high and more expensive models only with the owner's approval; never `xhigh`, `max` or `ultra`. Each AI's ladder is in `docs/ia/` (`claude.md`, `codex.md`, `gemini.md`, `copilot.md`), and each AI reads only its own (owner's decision, 2026-12-01). | Spend only what is needed and keep the owner in control of cost. |
| T25 | **Disk on the owner's PC.** On the owner's PC (SSD), AIs keep one clone of the project, at most 3 working copies, drafts only in `%TEMP%`, one `.zip` per hand-off (only the latest 2), delete build leftovers (`target`, `node_modules`) from their copies when done, and never delete unpushed work without a backup in `Documents\ARQUIVO-PROJETOS`. Details in `docs/ia/armazenamento.md` (owner's decision, 2026-12-18). | Leftover copies and builds had filled about 300 GB of the SSD. |

---

## Who checks each rule

Not every rule is watched by a robot. This table says what is really guaranteed (**CI** = the GitHub robot blocks the PR; **Test** = an automated test fails; **Review** = someone has to look; **Owner** = your decision).

| Rules | Who checks |
| --- | --- |
| P1, P2 | **Test** (`crates/obd-core/src/safety.rs` refuses the commands) and **CI** (`check-rules`: the interface sends no write commands) |
| P3, P4, P5, P10, P11, P14 | **Review** |
| P6, P7, P8 | Simulator **test** and **Review** |
| P9 | **CI** (`check-rules`: `index.html` has no external resources) |
| P12, P13 | **Test** (`locales.test.ts`: texts in the languages; `docs.test.ts`: documents) and **CI** (Portugal-only terms) |
| P15 | **Test** |
| P16, P17 | **Review** |
| P18, P19 | **Test** (Rust and interface) and **Review** |
| T1, T4, T15, T17 | **Owner** |
| T2, T3, T6, T7, T9, T10, T13, T14 | **Review** |
| T5 | **CI** (a draft without the handoff card is rejected) and **Review** |
| T8 | **Review** (every PR brings its test) |
| T11, T12 | **Review** and the PR checklist |
| T16 | **CI** (packages from the approved commit) and **Owner** (publication) |
| T18 | **GitHub** (protection for `main`: squash only, **CI aprovado** and **Checklist do PR** required), **CI** (warning, and a block until the `aprovado-pelo-dono` label, on PRs that change rules, CI, forbidden commands, permissions, libraries, the installer or approve an open item; "Revisão de outra IA" line on core or large PRs) and **Review** (scope and isolation) |
| T19 | **CI** (files and identifiers), **Test** (`docs.test.ts`, structure) and **Review** (meaning of translations) |
| T20 | **CI** (`check-rules`: no `.msi`) |
| T21 | **CI** (`check-rules`: the pointer files exist and the PR lists the rules for the area changed) |
| T22 | **CI** (template items present and reading checked, using the checker from `main`) and **Review** (applicable items and evidence) |
| T23 | **Review** (the coordinator chases stalled threads) and **Owner** |
| T24 | **Owner** (approval of the expensive step) and **Review** |
| T25 | **Review** and **Owner** |

---

## Rules under discussion

A space for new rules that have been proposed but not agreed yet. When they are approved, they move to the right part above.

- *(none at the moment)*
