# Test on Windows

- **Before any route, install the newest test build:** on the [Releases](https://github.com/samuvieceli/obd2-scanner/releases) page, the "Versão de teste" pre-release (updated automatically once a day from the approved `main`). Download the installer and install over the current one. The official version is still published only by the owner.
- Items are grouped into **one-trip routes**: do a whole route at once. The AI sends one card per route with yes or no for each item; the owner answers and the AI updates the status here.
- On Windows, with the project's dependencies installed, open a terminal in the source folder and run `npm run qa:windows`. To review the window yourself, run `npm run qa:windows -- --manual`.
- A new item goes at the end of the route where it is done.

## Route 1: at the computer, without the car

Installation, screens, files and accessibility. Can be done at home, with the simulator or Demo mode.

| Item | How to test | Requested by | Status |
| --- | --- | --- | --- |
| Markers and excerpts | In a test profile's history, open **View on charts**. Save a marker with **M**, a named marker with the button, and two excerpts using the button and a drag. Click each entry, then close and reopen to check persistence. Switch profiles to check isolation. In demo mode, check that recording and notes are unavailable. In the car, repeat with a short recording in a test profile and confirm deleting that profile removes its recording and notes. | Playback improvements, package 2 | to test |
| Markdown analysis files | In a test profile, generate files from a recording and a diary, first separately and then together, stopping in both orders. Compare the names, versioned summary, diagnostic availability, catalogue and reading blocks. Repeat with an older recording and verify that the printed report shows the percentiles without clipping the table. Repeat in **Private** and **Full access**. Confirm that the files stay in history when copies are cancelled, return from a standard backup, stay out of an anonymous backup, and leave history when the profile is deleted. Check that demo mode generates no files. In the car, record for more than a minute with a marker. Compare the values, gaps, reply times and control units in the complete Markdown with the JSON. Check the temperature and voltage rates before and after adding a fifth parameter and during the guided starting test. | Playback improvements, package 3 | to test |
| Recording zoom, windows and statistics | Open a known JSON in **View on charts** and select two parameters. Try **+**, **−**, and **Ctrl + scroll**. Check window numbering, equal ranges, and the **◀ ▶** buttons. With the chart focused, try **← → 1 2** and compare both statistics rows with the JSON. Check that keys behave normally with the search field focused. In the car, repeat with a real recording containing gaps. | Playback improvements, package 1 | to test |
| Install over an older version | Install the new version over the old one and confirm that existing data appears. | 2026-12-02 audits | to test |
| Uninstall | Uninstall and check that the program folder and shortcuts disappear and settings remain. | 2026-12-02 audits | to test |
| Portable version in a path with spaces and accents | Extract into that path, open the app, and check that data stays next to the executable. | 2026-12-02 audits | to test |
| Windows scaling at 125% and 150% | Open screens at both scales and look for clipped content or controls outside the window. | 2026-12-02 audits | to test |
| Keyboard and visible focus | Use Tab, Shift+Tab, Enter, and Esc. Check that focus is visible. | 2026-12-02 audits | to test |
| Tooltips and glossary | Hover over technical terms and find those terms in the glossary. | 2026-12-02 audits | to test |
| Full disk, long paths, and very large recordings | In a test environment, try saving and reopening in these scenarios and check the messages. | 2026-12-02 audits | to test |
| Direct Save PDF button | Generate a report, save it with the button, and open the resulting file. Then save two PDFs in a row without waiting: both must open correctly. | 2026-12-02 audits | to test |
| Screen reader and colors (2026-12-03 audit) | With Windows Narrator on, cause an error and check that it is read at once; send a command in the Terminal and check that only the reply is read. In the light theme, check that the active menu item, chips and trouble codes are easy to read. | 2026-12-03 interface audit | to test |
| Displacement, VE and turbo per profile | Create two profiles. Check the blank fields, type decimals with a comma and a dot, try 130% with and without turbo and save. Reopen and switch profiles. Check vehicle details, the pre-purchase check, an AI file and backup. Cancel and confirm **Reset**, and reopen an earlier recording. Check the sample values in demo mode and the real profiles after exiting. | Displacement and VE | to test |
| Window on a small or high-scale notebook | On a 1366×768 notebook at 100% or a Full HD one at 150%, open the program: it should open maximized, with nothing behind the taskbar. Restore the window and drag the corner: it stops at 944×620 and the screens stay unclipped. Also try split screen (Win + arrow). | Responsiveness and HiDPI audit 2026-12-08 | to test |
| Charts when changing monitors | With two monitors at different scales (for example 100% and 150%), open **Charts** and a guided test with a chart and drag the window from one monitor to the other. Lines and numbers should stay sharp, not blurred. The automated test cannot simulate this change on this WebView2 version. | Responsiveness and HiDPI audit 2026-12-08 | to test |
| Exports in Private mode | With privacy on **Private**, save a recording from History as `.json`, `.csv` and `.md`. Check that the suggested name is `OBD2_<type>_<date>_<time>` (no profile name) and that the `.json` has no VIN. Open that `.json` with **Open external file**: the program must ask which car it belongs to. With the program in English, masked text shows as `[hidden]`. | General Review 2026-12-08 | to test |

## Route 2: car parked, ignition on and engine off

Connection, adapters, profiles and battery. Take the notebook and the adapter to the car; the engine stays off (unless the item says otherwise).

| Item | How to test | Requested by | Status |
| --- | --- | --- | --- |
| MAP and oxygen sensor locations on the Onix | With ignition on and the engine stopped, check which MAP A/B channels respond on the dashboard and compare pressure with BARO. Under **Vehicle and readiness → Read information**, compare the reported locations with the PID 13 reply in the diary. Make and reopen a short recording to check the saved MAP channels. | Onix audit, 2026-12-04 | to test |
| Timing of the ignition-off warning | Connect with the ignition off and time how long the notice takes to appear. | 2026-12-02 audits | to test |
| Older clones (v1.5 and v2.1) | Test both clones with the optimized profile and check that readings arrive and the connection recovers. | 2026-12-02 audits | to test |
| Bluetooth LE with real hardware | Connect, disconnect, let a connection attempt time out, and try connecting again. | 2026-12-02 audits | to test |
| Standstill confirmation before clearing codes | In a test environment, use the actual adapter to verify RPM and speed readings while the car is stationary. Start with the simulator to preserve the car's codes. | OBD2 audit | to test |
| Remembered protocol (PR #193) | Connect to the Onix twice with the protocol on Automatic and Debug mode turned on before connecting. The second time, check in the diary that the adapter got `ATTP7` and no `SEARCHING...` appeared, and time the connection (before: 8.9 s). If possible, connect the same adapter to another car and check that it goes back to the automatic search by itself. | Real-use audit 2026-12-03 | to test |
| Basic and Complete optimization with real adapters | With the car stationary, compare the results over USB, classic Bluetooth, Bluetooth LE and Wi-Fi. Check the active profile after restarting, manual Standard mode, cancellation and the return to standard with a clone that rejects the response count. | Proposal approved on 2026-12-03 | to test |
| Connecting with the ignition off (quick search and automatic retry) | With Debug mode on, click Connect with the ignition off: the notice should appear in about 7 s, with no `ATTP1` to `ATTP9` in the diary. Turn the ignition on within 2 minutes without clicking anything and check that the app connects on its own. Repeat after an adapter drop with live reading paused. Then, with the ignition on, check that **Try again** still tries each protocol one by one. | Compass audit 03/12/2026 | to test |
| "Which car is this?" question (profiles stage 1) | With the new program and only "My car", connect the Onix: choose **It is "My car"** and check that the VIN shows in the profile. Connect again: the profile should open by itself, with no question. With the car connected, check that the vehicle cannot be switched. Open the demo and check that the profile becomes **Default** and goes back to the Onix on disconnect. | Profile data audit 2026-12-03 | to test |
| Vehicle change and per-profile recording | With both vehicles parked, try the same adapter on both and include a missing VIN read if possible. With a recording, trip and diary active, simulate a lost link. Check that collection waits for confirmation and each file goes to the correct profile. Repeat with **Do not save anything**, close during the question and check after reopening. Repeat in demo mode and check that readings appear on screen and recording, reports and exporting are unavailable. | Profile data audit fixes | to test |
| Battery at rest with the ignition off | In **Guided tests → Battery**, connect with the ignition on, open the test and turn the ignition off in step 1. Check that the adapter keeps measuring (the voltage shows and the step ends). If it goes dark, use **Measure with the ignition on** and check the note about limits 0.2 V lower. Note the adapter model and whether it measures without the ignition. | General Review 2026-12-08 (D-6) | to test |

## Route 3: car parked, engine running

Readings with the engine running, still parked.

| Item | How to test | Requested by | Status |
| --- | --- | --- | --- |
| Discovering manufacturer readings on the Onix (separate tool) | Follow [DESCOBERTA-PIDS.md](DESCOBERTA-PIDS.md): run `obd2-descoberta.exe --so-candidatas` with the engine idling and check that `22 005C` shows as answered. Then run the full sweep (Enter stops it and it carries on another day) and check at the end that no new code appeared. Send `descoberta-onix.csv` and the summary. | Onix PID plan, 2026-12-09 | to test |
| Oil temperature on the 2022 Onix | Under **Live dashboard → Choose parameters → Manufacturer parameters**, select **Chevrolet Onix (Brasil)** and check the parameters. Check that the temperature appears with ignition on, follow it during warm-up and compare it with `22 005C` in the AT terminal. Make and reopen a short recording to check the saved reading. Check that it stays unavailable for a different model year. | Onix tests, 2026-12-05 | to test |
| Screens with real car data | With the car parked and the adapter connected, open the screens and compare expected readings. | 2026-12-02 audits | to test |
| Optimized profile with the ignition off | With an optimized profile chosen, connect with the ignition off, start the engine and check that the badge goes back to "optimized" on its own. | 2026-12-03 connection audit | to test |
| Car reading after the reorganization | Connect to the car with the engine running, let the dashboard read for 5 minutes, record 2 minutes and unplug and replug the adapter (or move Bluetooth away) midway. Check that reading comes back by itself, that the recording continues and that a new code or the check-engine light show up as before. Nothing should change from the previous version: only the program files were reorganized. | General Review 2026-12-08 (R-4) | to test |

## Route 4: on the road

Items that need a drive or a fuel-station cycle. The driver does not touch the program: leave it recording and check afterwards.

| Item | How to test | Requested by | Status |
| --- | --- | --- | --- |
| LTFT alert only after 5 s (after PR #181) | On a drive with the Onix, check that the long-term trim (LTFT) alert does not fire on quick 1–2 s dips and still appears if the value stays out of limits longer. | Real-use audit 2026-12-03 | to test |
| MAP prompt and VE calibration | With MAF or direct fuel flow, check that the prompt never opens. With MAP only, check that it waits for a valid reading. Skip, reconnect and check that it stays dismissed. On diesel, check that the turbo field is omitted. With displacement empty, use the dashboard shortcut. Save displacement only, select **Tank full**, drive at least 50 km and select **Refueled**. Check that consumption stays unavailable until calibration and earlier recordings keep their values. Repeat in a simulator with a pause, reconnect, fuel change, out-of-range VE and a result more than 25% from the average. Test both accepting and discarding the fill-up. In the car, check detection and complete a valid cycle at the pump. | Displacement and VE | to test |
