# Test on Windows

- On Windows, with the project's dependencies installed, open a terminal in the source folder and run `npm run qa:windows`.
- To review the window yourself, run `npm run qa:windows -- --manual`.
- After testing, the project owner updates the status and records the result in the corresponding row.

| Item | How to test | Requested by | Status |
| --- | --- | --- | --- |
| Install over an older version | Install the new version over the old one and confirm that existing data appears. If AI access was on, also check that Claude Desktop still sees OBD2 Scanner (uninstalling the old version may remove that link). | 2026-12-02 audits | to test |
| Set up Microsoft Store Claude Desktop | With Claude Desktop installed from the Microsoft Store (or the new installer), open Settings > AI, press "Set up Claude Desktop", restart Claude Desktop and check that OBD2 Scanner shows up in it. | 2026-12-03 bug. The Store Claude Desktop now reads %LOCALAPPDATA%\Claude-Data\...; the app writes there (PR of 12-03) | to test |
| Uninstall | Uninstall and check that the program folder and shortcuts disappear and settings remain. | 2026-12-02 audits | to test |
| Portable version in a path with spaces and accents | Extract into that path, open the app, and check that data stays next to the executable. | 2026-12-02 audits | to test |
| Windows scaling at 125% and 150% | Open screens at both scales and look for clipped content or controls outside the window. | 2026-12-02 audits | to test |
| Keyboard and visible focus | Use Tab, Shift+Tab, Enter, and Esc. Check that focus is visible. | 2026-12-02 audits | to test |
| Tooltips and glossary | Hover over technical terms and find those terms in the glossary. | 2026-12-02 audits | to test |
| Screens with real car data | With the car parked and the adapter connected, open the screens and compare expected readings. | 2026-12-02 audits | to test |
| Full disk, long paths, and very large recordings | In a test environment, try saving and reopening in these scenarios and check the messages. | 2026-12-02 audits | to test |
| Timing of the ignition-off warning | Connect with the ignition off and time how long the notice takes to appear. | 2026-12-02 audits | to test |
| Older clones (v1.5 and v2.1) | Test both clones with the optimized profile and check that readings arrive and the connection recovers. | 2026-12-02 audits | to test |
| Direct Save PDF button | Generate a report, save it with the button, and open the resulting file. | 2026-12-02 audits | to test |
| Bluetooth LE with real hardware | Connect, disconnect, let a connection attempt time out, and try connecting again. | 2026-12-02 audits | to test |
| Standstill confirmation before clearing codes | In a test environment, use the actual adapter to verify RPM and speed readings while the car is stationary. Start with the simulator to preserve the car's codes. | OBD2 audit | to test |
| Optimized profile with the ignition off | With an optimized profile chosen, connect with the ignition off, start the engine and check that the badge goes back to "optimized" on its own. | 2026-12-03 connection audit | to test |
| Screen reader and colors (2026-12-03 audit) | With Windows Narrator on, cause an error and check that it is read at once; send a command in the Terminal and check that only the reply is read. In the light theme, check that the active menu item, chips and trouble codes are easy to read. | 2026-12-03 interface audit | to test |
| Install the latest build before the car test | Download the `obd2-scanner-windows-pacotes` artifact from the latest green `main` CI and install it over the current version before driving. | Real-use audit 2026-12-03 | to test |
| LTFT alert only after 5 s (after PR #181) | On a drive with the Onix, check that the long-term trim (LTFT) alert does not fire on quick 1–2 s dips and still appears if the value stays out of limits longer. | Real-use audit 2026-12-03 | to test |
| Remembered protocol (PR #193) | Connect to the Onix twice with the protocol on Automatic and Debug mode turned on before connecting. The second time, check in the diary that the adapter got `ATTP7` and no `SEARCHING...` appeared, and time the connection (before: 8.9 s). If possible, connect the same adapter to another car and check that it goes back to the automatic search by itself. | Real-use audit 2026-12-03 | to test |
| Basic and Complete optimization with real adapters | With the car stationary, compare the results over USB, classic Bluetooth, Bluetooth LE and Wi-Fi. Check the active profile after restarting, manual Standard mode, cancellation and the return to standard with a clone that rejects the response count. | Proposal approved on 2026-12-03 | to test |
| Connecting with the ignition off (quick search and automatic retry) | With Debug mode on, click Connect with the ignition off: the notice should appear in about 7 s, with no `ATTP1` to `ATTP9` in the diary. Turn the ignition on within 2 minutes without clicking anything and check that the app connects on its own. Then, with the ignition on, check that **Try again** still tries each protocol one by one. | Compass audit 03/12/2026 | to test |
| "Which car is this?" question (profiles stage 1) | With the new program and only "My car", connect the Onix: choose **It is "My car"** and check that the VIN shows in the profile. Connect again: the profile should open by itself, with no question. With the car connected, check that the vehicle cannot be switched. Open the demo and check that the profile becomes **Default** and goes back to the Onix on disconnect. | Profile data audit 2026-12-03 | to test |
| Vehicle change and per-profile recording | With both vehicles parked, try the same adapter on both and include a missing VIN read if possible. With a recording, trip and diary active, simulate a lost link. Check that collection waits for confirmation and each file goes to the correct profile. Repeat with **Do not save anything**, close during the question and check after reopening. Repeat in demo mode and check that readings appear on screen and recording, reports and exporting are unavailable. | Profile data audit fixes | to test |
