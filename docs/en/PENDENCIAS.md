# Pending project decisions

Each row contains a decision for the project owner. Set its status to `open`, `approved`, `declined`, or `done`.

## Status for whoever takes over (2026-12-03)

Summary so a new agent (Claude, Codex or another) knows what is in progress before picking up a row of the table.

- **PRs from the 2026-12-03 audits:** #174 to #180 are already on `main` (documentation, `pin-project-lite` library, interface and languages, saving, formulas and diagnosis, connection, Claude Desktop from the Microsoft Store).
- **Open PR [#181](https://github.com/samuvieceli/obd2-scanner/pull/181)** (LTFT alert only after 5 s out of limits, real Onix session): waits for the owner's OK to merge. It also adds three rows to this table (remember the protocol, alerts in the debug diary, report without engine-off frames). Do not redo that work: wait for the merge or comment on the PR itself.
- **Version 0.9.0-beta:** the GitHub draft is still from the 2026-12-01 `main` (`eb67a76`) and **must not be published** without the owner asking. Rebuild it only after `main` CI is green (see `docs/DECISOES-RECENTES.md`).
- **Before the next car test:** the program installed on the owner's computer is older than `main` (old recording format, without the 2026-12-03 fixes). The owner should install the latest CI build (artifact `obd2-scanner-windows-pacotes`).
- **Actions only the owner does on GitHub:** dismiss [Dependabot alert #1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) (`glib`, Linux build only) as "Vulnerable code is not actually used"; add the `aprovado-pelo-dono` label to PRs touching rules, `.github/` or the checker.
- **Rows of this table:** only implement a row whose status is `approved`. `open` rows wait for the owner's decision; what depends on the car or Windows is in `docs/TESTAR-NO-WINDOWS.md`. The full audit reports live outside the repository, in the owner's project folder (`obd2/analises/`).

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
| 2026-12-02 | Alerts | Always read, at a slow pace, the parameters with an alert on (engine temperature, battery) even when they leave the dashboard? | Yes: in the real session of 2026-12-02 temperature and battery went unread, so their alerts could not fire. | declined |
| 2026-12-02 | Saving | Always record speed and engine temperature, even when they are not on the dashboard, as the black box does? | Yes: the real 17-minute recording of 2026-12-02 has no distance because speed was not on the dashboard. | declined |
| 2026-12-02 | Saving | Store the source ECU of each reading only when it changes? | Yes: the real recording of 2026-12-02 would be 55% smaller (6.4 MB to 2.9 MB) with no information lost. | done |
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
| 2026-12-03 | Debug | Write each alert shown on screen (parameter, value and limit) to the Debug mode diary? | Yes: today the diary does not show whether an alert went off during the session. | open |
| 2026-12-03 | Report | Leave frames with the ignition on and the engine stopped out of the report's minimum and maximum? | Yes: in those seconds the ECU sends rest values (oxygen sensor 1.275 V, lambda 0.454) that show up as extremes. | open |

## Lower-impact audit findings

- **Freeze frame:** a secondary control unit's sensor map may prevent the fallback query to the unit that recorded the fault.
- **Wi-Fi:** hostnames with multiple addresses only use the first returned IP. Entering an IP address directly avoids the issue.
- **Saved trips:** if IndexedDB rejects a name, note, or cut edit, the screen may show the change until reopened without reporting the failure.
- **Local history:** if deleting a folder fails after deleting its metadata, files may remain without a cleanup action in history.
- **Debug mode:** failure to open the diary folder can leave the preference enabled while the recorder is inactive. The stated 200 MB limit also excludes automatic copies in local history.
- **PDF reports:** simultaneous exports share their temporary directory. Either can delete the other's temporary files.
- **Saved AI items:** one damaged local source may interrupt synchronization of the other copies.
- **CI visual scan:** the Windows runner could not connect to WebView2, even though the installer test and required CI passed.
- **Dependencies:** [Dependabot alert #1](https://github.com/samuvieceli/obd2-scanner/security/dependabot/1) identifies a version of `glib` in the Linux graphics stack. The app is distributed for Windows and its code does not directly call the affected API.
- **Bluetooth LE:** if the adapter goes out of range, the loss may only be noticed through request timeouts, not right away.
- **Serial port speed:** detection accepts any `>` in the reply; with noise at the wrong speed it may pick the wrong speed and the connection fails (trying again works).
- **Wi-Fi:** without keepalive, an adapter that disappears without closing the connection is only noticed through timeouts.
- **Adapter test:** a failure to put the adapter back to normal after the test is not reported (the next `ATZ` fixes it).
- **VIN:** North American heavy trucks and motorcycles from 2010 on may have a digit in position 7; the model year then comes out 30 years older. Brazilian cars are not affected.
- **Trouble codes:** C0035 and C0050 show only the old-list meaning (neighbours C0040 and C0045 already show both); C0075 has run-together English text; P3xxx codes without a description get the P0 range system hint; the "clear the codes and see which come back" tips could remind to save the freeze frame first.
- **Battery test:** the cranking limits (10.0 V and 9.6 V) are for a regular battery; an aged AGM battery of a start-stop car may pass as good.
- **Saving (2026-12-03):** the exported debug diary carries the car name in the `.zip` file name; a virtual-car recording can be imported as a real-car trip; saving or copying a PNG gives no notice when the image is not produced; the debug ZIP export uses a fixed temporary name; the black box does not limit pinned recordings and reads each file in full to list them; in the backup "replace" mode, trips and fill-ups of removed cars are left orphaned (harmless).
- **Connection (2026-12-03):** an 11-bit line with header followed by "CAN ERROR" is rejected as a whole; the simulator `Reset` does not restore headers to default; rare race between two profile applications when the VIN switches the car right after connecting.
- **Interface (2026-12-03):** spots where slowness would show first on a weak PC (number formatter, catalogue lookup, charts); two tables outside `.table-wrap`; toasts stay behind an open dialog; "i" icon without an accessible role and small; low-contrast field borders; "Predefinições:" could be "Gráficos prontos:"; L/h and km/L texts without a number are not converted to gallons/mpg; the screen does not say CSV is always metric; Terminal history has no limit.
- **Real use (2026-12-03):** when recording starts, the program reads the VIN and ECUs again (~0.5 s); ~1.6 s without requests between "connected" and live reading; clicks reach the diary up to 1 s late.
