# Pending project decisions

Each row contains a decision for the project owner. Set its status to `open`, `approved`, `declined`, or `done`.

## Status for whoever takes over

Summary so a new agent (Claude, Codex or another) knows what is in progress before picking up a row of the table.

- **In progress:** what an AI is working on right now is the open draft PRs (each with its handoff card, T5). List them with the command in `AGENTS.md`, section "Trabalho em paralelo, créditos e retomada". This file does not keep that list, so it never goes stale.
- **Version 0.9.0-beta:** the GitHub draft is still from the 2026-12-01 `main` (`eb67a76`) and **must not be published** without the owner asking. Rebuild it only after `main` CI is green (see `docs/DECISOES-RECENTES.md`).
- **Before the next car test:** the program installed on the owner's computer is older than `main` (old recording format, without the 2026-12-03 fixes). The owner should install the latest CI build (artifact `obd2-scanner-windows-pacotes`).
- **Actions only the owner does on GitHub:** dismiss [Dependabot alert #1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, Linux build only) as "Vulnerable code is not actually used"; add the `aprovado-pelo-dono` label to PRs touching rules, `.github/` or the checker.
- **Rows of this table:** add new rows only at the end. Only implement a row whose status is `approved`. `open` rows wait for the owner's decision; what depends on the car or Windows is in `docs/TESTAR-NO-WINDOWS.md`. The full audit reports live outside the repository, in the owner's project folder (`obd2/analises/`).

| Date | Topic | Decision requested | Recommendation | Status |
| --- | --- | --- | --- | --- |
| 2026-12-02 | Connection | Add a “Turn on the ignition” notice after about 10 seconds? | Yes, if the timing is verified on Windows and in the car. | open |
| 2026-12-02 | Connection | Explain why a USB adapter without a serial number cannot reconnect on its own? | Show why and explain how to reconnect from the Connection screen. | open |
| 2026-12-02 | Connection | Ask for confirmation when the adapter reconnects and the car does not report its VIN? | Ask before tying the connection to a profile. | open |
| 2026-12-02 | Connection | Accept clones that do not reply “OK” to some commands? | Accept them when another response confirms the command worked. | open |
| 2026-12-02 | Connection | Support keyboard selection, avoid preselecting incoming Bluetooth, and validate missing Wi-Fi details? | Apply all three changes and check focus on Windows. | open |
| 2026-12-02 | Connection | Close the Bluetooth LE connection when opening times out? | Test with a real adapter before deciding. | open |
| 2026-12-02 | Trips and pre-purchase | Show amber between 12.8 and 13.2 V in the pre-purchase check for cars with smart charging? | Yes, with an explanation of smart charging. | open |
| 2026-12-02 | Trips and pre-purchase | Should the battery test's start step wait for the Skip button? | Yes, let the person choose when to skip. | open |
| 2026-12-02 | Trips and pre-purchase | Should time with the engine off count toward trip A/B? | Count it in the total and distinguish it from engine-on time. | open |
| 2026-12-02 | Data | Confirm the formula for PID 0x54 in J1979? | Check the standard before changing the formula. | open |
| 2026-12-02 | Data | When should the “speed unavailable” warning appear in a hybrid or during DPF regeneration? | Check real examples before deciding when to warn. | open |
| 2026-12-02 | Data | Filter invalid values such as 16383 RPM and 0 V? | Ignore readings confirmed invalid and indicate when data is missing. | open |
| 2026-12-02 | Data | Warn about overheating with the engine off and no RPM reading? | Decide after testing with valid temperature data. | open |
| 2026-12-02 | Data | Add `fuel_low` and `mixture_unverified` to the manual's table? | Yes, with a plain-language explanation. | open |
| 2026-12-02 | Saving | Include performance, pre-purchase results, and trip history in backups? | Include all three and test restoration. | open |
| 2026-12-02 | Interface | Confirm that the first-run safety notice opens at the top with focus on the title? | Verify the fix from PR #159 on Windows. | open |
| 2026-12-02 | CI | Approve the silent installation test on Windows? | Track the result as an informational check. | open |
| 2026-12-02 | CI | Make the new Windows tests required after a week of passing runs? | Review the results after a week of passing runs. | open |
| 2026-12-03 | Connection | Bluetooth LE: when the adapter uses no known OBD service, ask before sending commands to an unknown service? | Yes: ask once per device and remember the answer. | open |
| 2026-12-03 | Connection | Make the simulator imitate two control units answering and the delay the response digit causes, to test the return to standard mode without a car? | Yes: it only changes tests and the demo. | open |
| 2026-12-03 | Saving | When a saved trip has no samples, should the backup skip only that trip (and say which) instead of failing as a whole? | Yes: today one damaged trip blocks any backup that includes trips. | open |
| 2026-12-03 | Saving | Clear at startup the temporary PDF report (it holds the VIN) left behind after a crash? | Yes: today it is only removed at the next PDF. | open |
| 2026-12-03 | Diagnosis | Keep the last mixture result on screen during hard acceleration and engine braking, as the manual and code comments promise, or fix the manual? | Keep it (for up to 1 minute, like idle and catalyst); today the notice disappears and comes back at every overtake. | open |
| 2026-12-03 | Alerts | Raise the default high-battery alert from 15.2 V to 15.5 V? | Yes: cars with brake energy recovery go above 15 V for a few seconds on purpose, and the automatic diagnosis already allows for it. | open |
| 2026-12-03 | Pre-trip check | Use the same alternator limits as the guided battery test? | Yes: today 15.1 V is "problem" on one screen and "attention" on the other. | open |
| 2026-12-03 | Diagnosis | Adjust rules for start-stop (alternator grace period), cold starts (below 10 °C), fuel change on flex cars, DPF regeneration and fuel cut in the O2 sensor test? | Check against real recordings before changing limits. | open |
| 2026-12-03 | Data | Confirm in J1979 the scaling of PID 0x73 (exhaust pressure, today 0.01 kPa per bit)? | Check the standard before changing it. | open |
| 2026-12-03 | Interface | Translate the file names suggested when saving (today always Portuguese, e.g. obd2-viagem)? | Yes, for en-US/en-GB; keep the names the program recognizes when opening. | open |
| 2026-12-03 | Interface | Night theme: lighten the dim text (contrast 3.7:1, below the 4.5:1 minimum)? | Lighten it a little (e.g. #d0605a), keeping the red for night vision. | open |
| 2026-12-03 | Interface | Should the trip summary open by itself and take the focus when the engine is turned off? | Show a notice with a "See summary" button instead of opening on top. | open |
| 2026-12-03 | Interface | Give charts a text description for screen readers (name, last, minimum, maximum)? | Yes, it is small and does not change the screen. | open |
| 2026-12-03 | Connection | Remember the car's protocol between program launches (ask for the last protocol first, with the automatic search if it fails)? | Yes: on the Onix, the automatic search took 6.3 s of the 8.9 s connection; with the remembered protocol it would drop to about 3 s. | open |
| 2026-12-03 | CodeQL | After approving the `codeql.yml` PR: turn off GitHub's default CodeQL setup (Settings > Code security > CodeQL analysis) before merging, so two scans do not run. | Yes: CodeQL will skip docs-only PRs, cancel stale runs and scan Rust in PRs only when Rust changed (~6 min faster). To undo: delete the file and turn the default setup back on. | open |
| 2026-12-03 | Connection optimization | Offer Standard, Optimized, and Optimize now, with Basic and Complete tests? | Yes. Validate saved or ready-made profiles before applying them. In the Complete test, try more reading combinations within existing limits, with cancellation, stability comparisons and a return to standard when needed. | open |

Rows with status `done` or `declined` and the lower-impact audit findings live in `docs/en/PENDENCIAS-HISTORICO.md`. When a row is settled, move it there.
