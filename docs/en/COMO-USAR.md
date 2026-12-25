# How to use OBD2 Scanner

## First of all: the safety notice

The first time the program opens, the window **Before you start: safety** appears, with six points: do not use it while driving (a passenger operates it), performance tests only in a closed and safe place, a diagnosis is a hint and does not replace a mechanic, the program only reads (the only action is clearing trouble codes when you ask), secure the adapter and cables away from the pedals, and use at your own risk (GPL-3.0, no warranty). You can switch the language right there. Click **I have read and agree** to continue; **I do not agree** closes the program. The window only comes back if the text of the notice changes in something important. To read it again: **Settings → About → Safety notice**.

## 1. First test, without a car

1. Open the program. The **Connection** screen already has **Demo** selected.
2. Click **Connect**.
3. Go to **Live dashboard**. Reading starts by itself and the values of a virtual car appear.
4. Explore **Charts**, **Trouble codes** (the virtual car has faults on purpose) and **Vehicle & readiness**.

With **Demo** selected, the **Connect** button appears just below the connection options. The **First steps** box is farther down and contains shortcuts to the screens, starting with three large buttons for the most common goals: **Check for faults** (Trouble codes), **See fuel use** (Trip) and **Check a used car** (Pre-purchase check). Click **Got it, hide** to collapse it. The **Show the first steps** link opens it again.

**Quick check on connecting:** as soon as the car connects and is identified, the program checks by itself, in a few seconds, the trouble codes (each code counts once, split into confirmed, permanent and pending, with the same names as the Trouble codes screen), the check engine light, the battery (or the alternator, with the engine running) and the engine temperature, and shows the result in the connection box in plain language (✓ fine, ! attention, ✗ problem or ? not read). Each problem has beside it the button for the next step: **See the codes**, **Test battery and alternator** or **Watch the temperature**. It is the same check as the **Pre-trip check** (Trip screen), with the same limits; the result shows on both screens. It does not run when a trip, recording or test is already in progress, and it only reads, it changes nothing. The technical data (adapter, protocol and parameters) are under **Connection details**.

**Search:** press **Ctrl+F** (or **Ctrl+K**, or the **Search** button at the top) on any screen and type what you are looking for, in everyday words: a screen ("charts"), a guided test ("battery"), a ready-made panel ("overheating"), a setting ("price", "units", "alert"), a parameter ("temperature", "sensor"), a glossary term ("closed loop") or a trouble code ("P0301"). Accents don't matter. Use ↑ ↓ and **Enter** to open; **Esc** closes. What the app does comes before readings with the same name. Tests, panels and settings open right at the place; parameters and terms open in the Glossary; codes open the lookup on the Trouble codes screen, even with no car connected; sections of the manuals open on the Documentation screen.

The option *Simulate a quirky clone adapter (for testing)* imitates a cheap adapter that answers in a messy way. It is for testing.

### When reading starts and how to pause

Connecting only opens the conversation with the adapter; the program does not yet keep asking the car for values. **Live reading** (asking for the values several times per second) starts when you open the **Live dashboard** or the **HUD**. On these two screens there is the **Pause reading** button; after pausing, it becomes **Resume reading**. While it is paused, opening the Dashboard or the HUD again does not start reading by itself: only the Resume button (or a new connection) does.

Once started, reading continues when you change screens, so the **Charts**, the **Trip computer** (Trip A and Trip B), the alerts and the recording keep receiving data. Some functions turn reading on by themselves because they do not work without it: **Record**, the **Mini window**, the **Guided tests** and the **Performance tests** (these two put reading back as it was when you leave the screen). If reading stops, **Consumption now** shows a dash. Trips that were counting show **no readings** and retain their totals until data comes in again.

## 2. With the car and a classic Bluetooth adapter

1. Plug the adapter into the car's OBD connector (usually under the dashboard, near the pedals) and **turn the ignition on**.
2. In Windows: **Settings → Bluetooth & devices → Add device → Bluetooth**. Choose the adapter (common names: `OBDII`, `OBD2`, `V-LINK`, `Vgate`). PIN: `1234` or `0000`.
3. In the program, choose **USB / Bluetooth**, click **Refresh** and choose the COM port marked **Bluetooth**, which already comes first in the list, with the adapter's name beside it. Windows creates two ports for each paired adapter: the other one appears at the end as **incoming Bluetooth, do not use**, because it never answers.
4. Leave the speed on **Automatic** and click **Connect**. If the adapter answers and the car stays silent for about 10 seconds, the screen asks you to check that the ignition is on; the search goes on by itself.

> If the adapter does not appear in Windows' Bluetooth list, it is probably **Bluetooth LE**: see the next section.

## 2b. Bluetooth LE adapter (iPhone models)

No need to pair in Windows. Choose **Bluetooth LE**: the search starts by itself and lasts about 5 seconds (**Search again** repeats it). Choose the adapter in the list (common names: `IOS-Vlink`, `OBDII`, `Vgate iCar Pro`, `Veepeak`) and click **Connect**. If it does not appear, turn the ignition on, bring the computer closer and close any phone apps that may be connected to it.

**To check a new BLE adapter** (worth doing once):

1. Turn the ignition and the adapter on; open the program and choose **Bluetooth LE**.
2. Wait for the search (or click **Search again**): the adapter should appear at the top of the list.
3. Connect: it should show the ELM327 version and the car's protocol.
4. Leave the live dashboard open for 1 to 2 minutes: the values should update without freezing.
5. Switch the adapter off and on again (or move away): the program should warn you and reconnect.
6. Read the trouble codes (DTC) and disconnect. If a manufacturer-specific code that the program does not know appears (common in Fiat, Renault, Peugeot/Citroën and Jeep), a notice explains where to look for its meaning: a search with make and model, the service manual, the dealership or a brand workshop.

## 3. USB adapter

Install the driver of the cable's chip (usually FTDI, CH340 or CP2102), plug it in and choose the COM port marked **USB**.

## 4. Wi-Fi adapter

Connect the computer to the adapter's Wi-Fi network (e.g. `WiFi_OBDII`). Use the IP `192.168.0.10` and port `35000` (the default for most). Some use `192.168.4.1` port `35000`. Enter the adapter address to enable **Connect**.

## 5. Head-up display (HUD)

On the **Head-up display (HUD)** screen, choose up to 4 parameters (they come from the Live dashboard list) and click **Full screen**. The values appear huge on a black background, easy to read at a glance. **Esc** leaves full screen. Turn on **Mirrored** if you will rest the screen on the car's dashboard to reflect on the windshield at night (the image is flipped so it reads correctly in the reflection). For safety, place the screen before you drive off. If a limit alert fires (for example, high temperature), the matching value turns red with a frame, because the usual message does not show in full screen or in the mini window.

**Mini window:** the **Mini window** button on the HUD shrinks the program into a small window that stays **on top of the others** (map, music, call), with the same 3 or 4 values chosen on the HUD. If reading is stopped, it starts by itself. Move the window by the bar at the top; **Back** (or **Esc**) restores the previous size and place.

## 6. Trip computer, alerts and dials

Changing or disabling a rule ends its alert. The summary distinguishes rule changes from normal readings. Use Tab and Enter to open the summary and Esc to return to the button or to search if the alert ended.

- On the **Live dashboard**, the **Cards / Dials** button switches between big numbers and dials with a needle.
- **My layouts:** adjust the parameters (in **Choose parameters** or by opening a layout) and click **Save layout** under **Change layout**, in the **My layouts** row. Enter a title such as **Onix fuel mixture**; you can create as many as you like, each with its own name. The layout stays available after you close the app. Opening a saved layout tries the selected readings that may work on the current car, including readings still awaiting confirmation. If none can be requested, the layout is disabled with the reason next to it. **Selected** (in Ready layouts) is not a saved layout: it is only the draft of your last manual choice. If you change the parameters of a saved layout, a notice offers to **Update** that layout or **Save as new layout**. Each layout's **Options** button opens **Rename**, **Edit parameters**, **Duplicate** and **Delete**. Delete asks no question: **Undo** appears for a few seconds. Options also work while disconnected. Titles and selections are kept locally in your profile preferences.
- **Change layout:** the top of the Live dashboard shows only the name of the layout in use and what it is for. **Change layout** opens the list with all of them, each with a line of explanation; the list closes by itself after you choose.
- **Ready layouts** group readings by system, such as **Engine and ignition**, **Cooling system**, and **Battery and alternator**. For a close look at the engine there are also **Idle**, **Misfire**, **Canister purge**, **Air and throttle**, and **Warm-up**, each with only a few signals (only what the car confirms; on the Onix they also include oil temperature, time since start, and per-cylinder misfire counters). The first time you connect a car, the Dashboard opens with **Overview** (speed, RPM, temperature, battery, fuel and fuel use), only with what the car reports. **Selected** restores your last manual selection, even after using another layout or closing the app. **Full** shows the OBD-II parameters the car reports. **Choose parameters** waits for the car's support map. In **Live (01)**, search by name or PID (for example, `0x72`). **All** selects confirmed parameters, including manufacturer readings. With **Also show unconfirmed parameters**, you can try a parameter whose support is uncertain or uncheck an unavailable previous selection.
- **Freeze frame (02)**, **Monitors (06)** and **Identification (09)** appear in the same picker. Click **Read** to query the control unit on demand. These results stay out of the live polling queue.
- **Troubleshoot a problem** opens a list of symptoms, such as engine misfires, rough idle, and overheating. Each option polls only the signals confirmed for that problem. It is disabled when an essential signal is missing. Live **Charts** follow that panel; while troubleshooting, some fuel economy data may be unavailable if the needed signals are unselected. Select **Exit troubleshooting** to restore the previous dashboard and charts. Starting a recording on the **Trip** screen exits troubleshooting so the trip can collect the data it needs.
- The dashboard, charts and Glossary show the code and unit for each reading. Search by workshop abbreviation or code, such as `STFT`, `0172` or `22 1F9A`. Manufacturer readings also show the CAN address and bit position to identify channels with similar names. The information icon on cards and charts opens the description.
- **Unsupported**, **Support unconfirmed** and **No reading**: the app uses the support maps reported by the car. If a map or field check fails, you can select the reading manually to try to confirm it. A supported parameter that stops responding stays on the dashboard with **—** and leaves a gap in the chart. After three consecutive failures for that parameter, attempts are spaced out. Live values return automatically when the car responds. If the app stops requesting an unconfirmed parameter, use **Pause reading** and **Resume reading** to try again. Zero appears when the received reading is zero.
- **Intake and turbo** on the Dashboard and **Turbo** in Charts show actual and commanded boost pressure
  (`0x70`), MAP (`0x0B`), barometric pressure (`0x33`) and wastegate data (`0x72`), depending on the car.
  MAP and boost pressure can refer to different points in the intake system. Subtract barometric pressure
  from MAP to get manifold pressure relative to atmosphere. Demo mode includes a simulated turbo for trying these layouts.
- **Fuel and injection** on the Dashboard and **Mixture (fuel)** in Charts include ethanol content (`0x52`) and fuel
  supply pressure (`0x0A`) when the car reports those parameters.
- **Fuel rail pressure** has three references in the list: relative to manifold pressure (`0x22`), relative to atmosphere (`0x23`), and absolute (`0x59`).
- **Manufacturer parameters (pilot)**. In **Choose parameters**, select the car's model. The VIN suggests the brand. Click **Check manufacturer parameters** to verify the catalog on the connected car. Then tick the readings you want on cards, charts and recordings. See [Brazilian cars](CARROS-BRASILEIROS.md) for the CAN models. For oil temperature on the Onix, select **Chevrolet Onix (Brasil)**. The reading is available when the VIN indicates model year 2022 and the connected car passes the check. The **experimental** label means the catalog lacks validation for the vehicle or model year. Select **Show experimental parameters** to include those readings in the check. Each group of manufacturer readings adds a request to the vehicle. You can cancel the check. In demo mode, choose **Toyota Corolla** and check **Engine oil temperature** or **Transmission temperature, sump**.
- Beside the title appears the badge **Engine cold** (coolant below 60 °C), **Warming up** (60 to 80 °C, or oil below 70 °C when the car reports it) or **Engine ready**. With a cold engine, avoid accelerating hard. The same badge appears in the corner of the HUD.
- The **Trip computer** starts off. Click **Enable trip computer** on the **Live dashboard** for live fuel use and to resume Trip A and Trip B. Disabling it retains the saved totals. The **Trip** screen and **Consumption** charts request their readings when used. The program reuses parameters already being read and prefers the **fuel flow rate** reported by the ECU (OBD2 `01 5E`), then a **MAF sensor** estimate, then a **MAP sensor** estimate using RPM, intake air temperature, engine displacement and volumetric efficiency. Check the fuel and engine displacement in **Settings → Vehicles (profiles)**.
- **Calibrate at the pump** (MAP-only cars; on MAF cars it is inside **Advanced**, for a dirty or old MAF sensor): corrects the calculated consumption by comparing it with the pump.
  **Important:** both times, fill the tank and stop at the **first click-off of the pump**, without topping up. If one of the fill-ups is partial or has a "dribble", the tank is not at the same level and the comparison comes out wrong. The program reminds you of this when you click the buttons.
  1. Fill the tank, stopping at the first click-off of the pump, and click **Tank full** on the trip computer. The program starts adding up the liters it calculates.
  2. Drive normally with the program reading the car, preferably 200 km or more. Whatever is driven with the program off stays out of the calculation and spoils the comparison.
  3. At the next fill-up, fill the tank again, stopping at the first click-off, and click **Refueled**. A window shows the km and the liters calculated since the full tank and asks for the pump's liters.
  4. The program compares the two. Example: pump 20 L, program 18 L, it was 11% low and starts correcting that. On MAP-only cars, what changes is the volumetric efficiency; on MAF cars, a correction factor.
  On MAP-only cars, the first valid engine reading, with the car stopped, opens a question about displacement, volumetric efficiency (VE) and turbo. You can skip it or leave fields blank. The question appears once per profile. For diesel, the question omits turbo and the trip computer only shows fuel consumption if the ECU reports the flow rate.

  Once displacement is entered, **Tank full** and **Refueled** can calibrate VE while that field is blank. MAP fuel consumption is unavailable until the first accepted cycle. The program then averages the last five accepted fill-ups with the same fuel. Entering VE again restarts the average. Cycles under 50 km, with interrupted readings or after a fuel change are discarded. A result within the VE range but more than 25% away from the average needs confirmation. After **Refueled**, the next tank starts counting. The advanced MAF correction still uses a distance-weighted average.
- The trip computer has two independent trips, **Trip A** and **Trip B**, as on the car's dashboard. They start counting as soon as the trip computer is turned on and each has the buttons **Pause**, **Start** (when paused) and **Reset** (reset asks for confirmation), showing average fuel economy, average speed, distance, fuel used, time, cost and the calculation source (ECU fuel flow, MAF or MAP). They count while the trip computer is on and the car is sending data, are saved when you close the program, and are separate for each profile. With the key on and the engine off for more than 3 minutes, with the car stopped, the time does not count (otherwise the average speed drops without the car moving); shorter stops with the engine off, such as start-stop at a traffic light, still count. For this the trip computer also reads the RPM. Fuel economy uses intervals with known speed and fuel flow. When replaying or importing a recording, the program uses the readings and the settings in the recording. Without those settings, it can still use the recorded ECU fuel flow and count zero when RPM confirms the engine is off.
- Available fuels, with the blends in force in November 2026. The list changes with the region, which follows the language and can be changed under **Settings → Vehicles (profiles) → Fuels of**:
  - **Brazil**: **regular or additive gasoline** (32% ethanol), **premium gasoline** (25% ethanol), **regular or additive ethanol**, **diesel S10 or S500** (15% biodiesel) and **ethanol-free gasoline** (for cars used outside Brazil).
  - **United States**: **regular**, **midgrade** and **premium** gasoline (87, 89 and 91 to 93 octane, all E10, with up to 10% ethanol), **E15** ("Unleaded 88"), **E85 / Flex Fuel** (51% to 83% ethanol depending on the season; the calculation uses 75%), **ethanol-free gasoline (E0)**, **diesel** (up to 5% biodiesel) and **B20 biodiesel**.
  - **Europe and UK**: **E10** (95 octane, the standard gasoline), **E5 super** (97 to 99 octane), **E85** (France, Sweden and others; 75% in the calculation), **B7 diesel** (up to 7% biodiesel), **HVO100** (renewable diesel) and **LPG / autogas**.
  - In all of them, **automatic flex**: uses the ethanol percentage reported by the car and, if the car does not report it, assumes the region's regular gasoline. Additives and octane rating do not change the calculation (only the amount of ethanol or biodiesel does).
  - **Fuel cut-off:** in cars that do not report the fuel rate, consumption is worked out from the air entering the engine. While slowing down in gear (load below 10% above 1,400 rpm) the injection is cut, and the program counts 0 L/h for those stretches; it also reads the engine load for this.
  - **Diesel**: consumption only shows when the car reports the fuel rate. A diesel engine runs with much more air than the fuel needs, so working it out from the air flow (MAF or MAP) would be off by half or more, and it is not done.
  - When changing region (or language), each car moves to the fuel of the same kind sold there: regular gasoline becomes regular E10 in the USA and E10 in Europe, diesel stays diesel, flex stays flex. If there is no equivalent (LPG in Brazil), the car keeps what it had. No profile is deleted.
- **Trip summary**: when the engine stays off for 1 minute (start-stop cars switch the engine off at traffic lights without ending the trip) or the connection ends, after at least 2 minutes with the engine on, a notice appears at the top of the window, without interrupting what you are doing. **See summary** opens the box with the time moving and stopped with the engine on, distance, average and maximum speed, maximum RPM, maximum engine temperature, lowest battery voltage with the engine on (10 s average, with the verdict from the same table as the battery test), fuel, consumption, cost and the values that went out of the alert range. If the fuel flow was read for only part of the time with the engine on (for example, the trip computer was switched on halfway, or the car stopped answering for a while, even when stopped), liters and cost show **(partial)** with a note, because the real use was higher; if almost nothing was read, they are not shown. **Copy image** sends the summary through WhatsApp. The last summary can be opened again with the **See the last trip summary** button on the trip computer (until you close the program).
- **Automatic drive summaries**: when the engine stops or the connection ends, the app keeps a summary for a drive with at least two minutes of engine running time and live readings, if the profile allows saving. Summaries are kept on the **Trip → Automatic drive summaries** screen, separated by car (profile), with the fuel chosen in Settings. The table compares the real average consumption with gasoline and with ethanol (on a flex car with an ethanol sensor, the percentage read decides the group). There are also **monthly totals** (distance, liters, consumption and cost; months with a drive whose fuel was read for only part of the time carry **\*\***) and the list of trips, each with a **Delete** button. Playing back a recording does not enter the history.
- **Trip cost**: under **Settings → Fuel prices**, enter a price above zero in the unit shown. Leave the field blank to clear a price. Each region has its own price fields and its own currency (R$ in Brazil, $ in the USA, € in Europe and the UK); the prices of a region stay saved when you switch to another. The trip computer then shows the trip cost and, on gasoline, ethanol or flex cars, how much the same trip would cost with the region's regular gasoline and with ethanol (E85 in the USA and Europe). The comparison keeps the same energy: a liter of ethanol has about 70% of the energy of a liter of regular gasoline (E32), hence the rule "ethanol pays off up to 70% of the gasoline price" (E85 against E10 gives about 75%). Engines do a little better on ethanol, so it is an estimate. On automatic flex, the tank's price is the mix of the two according to the ethanol percentage the car reports.
- **Alerts** (in **Settings**): warn with a message and a sound when, for example, the temperature goes above 110 °C or the battery drops below 11.8 V with the engine on. You can change the limits and include other parameters. The warning needs two readings in a row outside the limit. With an active alert, the red pill at the top opens the list, and **Check** leads from each alert to the test or panel that helps confirm the cause. The long-term fuel trim (LTFT) must stay outside for 5 seconds, because some cars (GM, for example) report the value of the current load range, which jumps for a second or two even on a healthy engine.

## 6a. Trip: analyzing the fuel use of a journey

If data changes during profile deletion, review the new confirmation. On partial failure the screen lists completed removals and trips still in memory for a retry at close.

An active trip saves data every 30 seconds of sampling. Changing the Windows clock does not change elapsed time. Imported trips outside the 30 most recent trips or ending more than 30 days ago are shown temporarily. The limit applies across profiles. The original file is kept intact.

The **Trip** screen is for understanding how much a route cost and why, without having to build a dashboard or choose parameters.

1. Connect to the car, open **Trip** and press **Start trip** when you set off. The program starts reading by itself what the analysis needs, including the battery voltage (so the trip summary can always tell whether the alternator is charging), and keeps one line per second. You can use the other screens freely: the **Trip** pill at the top shows that it is counting, and a click brings you back here. If you close the program without ending the trip and connect again within 12 hours, it goes on and a notice says so. If you switch vehicle profiles, recording pauses and resumes when you switch back to the original profile. The paused interval is left out of the analysis.
2. When you arrive, press **End trip**. The distance, time, fuel use and cost show at the top of the screen and the full analysis opens right below. When ended with the button, it appears in **Manually started or imported trips** if there are at least 60 samples (about one minute of data).
3. The analysis starts with the numbers. If the fuel price is missing, its field appears right there and the cost is calculated at once. At the end of the page, give the trip a name and a note, if you like (e.g. "Trip to the beach", "air conditioning on").

**Which one to use?** **Trip** to find out how much a drive used and cost; **Recording** to investigate a fault or keep every reading; **automatic summary** to keep track of everyday drives with no button; **Trip A and Trip B** to measure from one point to another, such as from one fill-up to the next. Each screen shows this sentence at the top.

If saving fails during the trip, a warning appears in the window. The app keeps the samples in memory for the next attempt. When you close the app normally, it waits for the save. If saving fails, choose **Retry saving** or **Keep app open**.

What the analysis shows:

- **Main numbers**: distance, time with the engine on, liters, average consumption, cost in the region's currency (with the price entered there or in Settings), the same trip with gasoline and with ethanol (flex), average and maximum speed and the comparison with the car's average (from the history, with the same fuel, from 3 trips and 20 km). Fuel coverage is measured in **time with the engine on**, not in distance: if the reading was missing for part of the trip (even when stopped and idling), liters and cost show **(partial)** with a note and are left out of the comparison between trips; if almost nothing was read, they are not shown. A flow of exactly zero (fuel cut-off) counts as a reading; only a missing value counts as a gap.
- **What the trip shows**: tips in plain language, for example time stopped with the engine on, worse consumption above 110 km/h, hard accelerations, high RPM, a cold engine and an abnormal mixture.
- **Where the fuel went**: stopped with the engine on, city (up to 60 km/h) and road (above 60 km/h), with the time, distance, liters and consumption of each part.
- **Economy by speed band**: one bar for each 10 km/h band; the green one is the most economical.
- **Driving style**: hard accelerations and braking, time at high RPM and time slowing down in gear (engine braking, when the injection cuts the fuel).
- **Engine and mixture**: temperature at departure, time to warm up, how much was used with a cold engine, maximum temperature and the average mixture correction with a warm engine.
- **Charts**: speed, consumption minute by minute and engine temperature.

Buttons: **Report (PDF)** (the *Save PDF* button: you choose where to keep it and the file is written at once; *Print* is still available), **Spreadsheet (CSV)** (second-by-second data; in Portuguese with `;` and a decimal comma) and **Copy image** (for WhatsApp).

**Cut the trip**: in the analysis, open **Cut the trip**, choose a stretch with the **Start** and **End** controls (the stretch is highlighted on the speed chart) and click **Keep only this stretch** (analyzes only it) or **Take this stretch out** (leaves it out, for example the stop at the gas station). The cut parts turn gray on the chart; **Undo cuts** goes back to the whole trip, because the original data is still kept. The report, spreadsheet and image follow the cuts.

**Compare two trips**: in the **Manually started or imported trips** list, tick two trips and click **Compare the two ticked trips**. The table shows the numbers side by side (consumption, cost per km, time stopped, city and road, hard accelerations per 100 km, high RPM, engine braking, cold engine, mixture) and which was better in each. The second table shows economy in each speed band. Both tables show fuel economy data coverage. If either trip lacks enough coverage, the measured segment's economy appears without a winner.

**Pre-trip check**: with the car connected, the button beside **Start trip** checks in about 10 seconds the trouble codes, the check engine light, the battery (engine off, ignition on: 12.2 V or more is charged) or the alternator (engine on: 13.2 to 15.0 V; 12.6 to 13.2 V is also normal in cars with smart charging; right after a start it waits about 20 s, because the alternator replaces the start's charge at around 15 V) and the engine temperature (108 °C or more: attention; 115 °C or more: problem). The limits are the same on every screen: live diagnosis, battery test, pre-purchase and this check. It is the same check that runs by itself on connecting (see *Quick check on connecting*); the last result for the connected car shows here too. Each item appears as ✓ fine, ! attention, ✗ problem or ? not read. It only reads, it changes nothing. OBD2 does not see tires, oil, water, brakes and lights: check them by eye too.

**Analyze a recording** opens a `.json` file saved in **Recordings & reports** and analyzes it like a trip, using the car's current fuel and calibration.

Cautions: keep the laptop plugged into the car's socket and with the lid open (or set Windows not to sleep when the lid closes). What is driven with the program stopped or without a connection stays out of the calculation. If the program closes in the middle, the trip continues when it opens again. Consumption is more accurate after calibrating at the pump (**Tank full** / **Refueled**). The trips are kept on the computer, inside the program's data folder (on the portable version, in `OBD2-Scanner-dados`).

## 6f. Pre-purchase check

The **Pre-purchase check** screen helps you look at a used car before buying it. It brings together the readings that reveal a car "dressed up" for sale and ends with a traffic light: **green** (nothing wrong in what OBD sees), **yellow** (points of attention) or **red** (problems). What the car does not answer appears as **Not checked**, never as green. If the connection changes during the check, start a new one or view the previous vehicle’s partial result. A saved check belongs to the **VIN of the car being checked**. You can finish the check and preview the result without saving. To keep it, enter or read a valid VIN and allow the connection to save data. If you buy the car, **I bought this car** (in the list of checks) creates its profile with that VIN.

1. **Car details**: a nickname, the VIN from the document and the mileage on the dashboard. All optional, but the VIN and the mileage allow two important checks.
2. **Engine off** (ignition on): the program reads the VIN stored in the control unit, the codes (confirmed, pending and permanent), the readiness self-tests, the counters since the last code clearing, the km driven with the check engine light on, the odometer (when the car reports it), the battery at rest, the coolant temperature and the VIN stored in each control unit. Coolant above 50 °C before the start turns the **Cold start** item yellow: the engine was already warm when you arrived, which hides a hard start, a rough cold idle and smoke. If you can, come back another day and ask that the car not be started before.
3. **Start and idle**: start the engine when the program asks and leave it idling for 3 minutes. It measures the voltage drop at starting, the alternator, the fuel mixture and the automatic interpretation alerts; at the end, it reads the control unit tests (Mode 06) and the codes again. Moments with the car moving are left out of the mixture. An alternator between 12.6 and 13.2 V at idle is **green** with a note: cars with smart charging do this on purpose when the battery is full. In demo mode, the virtual car stays parked at idle during this step.
4. **Test drive** (optional): the program records the drive and analyzes the recording like any other. Whoever drives does not touch the computer. If the connection drops or the car is switched off midway, the recording still counts: press **Finish the drive** as usual.
5. **Result**: at the top, the traffic light, **Ask the seller** (up to five items with a problem or point of attention) and **Negotiate, go ahead or walk away**, with the next step. Below, each item explained: those with a problem or point of attention stay open and the rest (green and not checked) fold into one line per group that opens with a click; **Report (PDF)** and the check saved in the history. At the top of the screen, tick two or three cars to compare side by side.

When you open the report from the result or history, the **Privacy** setting applies to the preview, printing, and the HTML and PDF files. In **Private** mode, the report omits the nickname and VINs. You can still see those details in the check inside the app. In **Everything** mode, the report includes the nickname and available VINs. The suggested file name uses the export date and time. If you change privacy settings before saving finishes, reopen the report and save it again.

| Sign | What it means |
| --- | --- |
| Few km, warm-ups or hours since the last clearing (under 300 km, 10 warm-ups or 8 h) | Codes cleared or the battery disconnected a short time ago. It may be innocent; ask the seller. |
| 2 or more incomplete self-tests | The same sign: the self-tests restart when the codes are cleared. One incomplete on its own is common. |
| Permanent code with no matching confirmed code | The codes were cleared, but the fault is still there (red). |
| Km with the check engine light on | A fault was left unrepaired for a while. |
| Control unit VIN different from the document | Check the VIN you entered against the document. If the mismatch remains, investigate its cause (red). A mismatch in another control unit calls for attention (yellow). |
| Control unit odometer different from the dashboard (more than 50 km or 2 %) | Mileage tampered with or dashboard replaced (red). Only works on cars that report the odometer. |
| Battery, starting and alternator | The same limits as the guided battery test. |
| Mixture at idle (short + long trim) | Up to ±10 % normal, up to ±20 % attention, above that a problem. |

**Limits:** most cars do not report the real odometer; plain OBD basically sees the engine and sometimes the transmission (airbag, ABS and body are left out); crashes, flooding and auction history are not in the control units. Always check the number plate records, get an independent inspection and take it to a trusted mechanic.

## 6b. Performance tests

Open **Performance tests** and drive: the program recognizes each test by itself and keeps the result (time, distance and average acceleration):

| Test | How to do it | When it starts and ends |
| --- | --- | --- |
| 0–100 km/h | Stop the car for half a second and accelerate. | Starts the instant the car moves off (reaction time is not counted); ends on crossing 100 km/h. |
| 100–0 km/h | Pass 100 km/h and brake until stopped. | Starts on crossing 100 km/h while braking; ends when the car stops. It shows the braking distance. |
| 40–80 and 80–120 km/h | Hold a steady speed close to the starting one (up to 8 km/h below or 2 km/h above, varying at most 4 km/h) for 2 seconds and then accelerate fully. | Starts on crossing the starting speed (or at the acceleration itself, if you were already at it); ends on crossing the final one. |

Why the rolling test needs a steady speed first: in a real passing maneuver the car is "rolling" in a long gear with the engine at low RPM. If the measurement counted when the speed merely passes 40 or 80 km/h in the middle of an acceleration that started earlier, the gearbox would already be in a shorter gear, the engine at high RPM and, on turbo engines, the boost pressure already full, and the time would come out unrealistically short. That is why a single acceleration from 35 to 120 km/h only counts for the 40–80.

One test at a time: tick **Do this test** on the card of the test you will do (0–100 is chosen at the start). Only that one is active; the others are grayed out and measure nothing. Changing test discards a measurement in progress. The choice is saved per car (profile). Changing cars ends the current run and loads the other car’s test and results. Renaming the same car keeps the run going.

The program shows why it discards a run, for example if speed reverses, stops making progress for three seconds or readings are lost. It estimates the speed crossings between samples and shows the actual speed sample rate. With only a few readings, treat the time as approximate.

In normal mode, speed, rpm, throttle, manifold pressure (boost), load and, on the Onix, the manufacturer turbo pressures are read every time; the other selected sensors are still read in turn. **Precise mode for one run** reads speed alone. Press it before the maneuver. If the test does not start within 45 seconds, the other readings resume. They also resume when the run finishes or is discarded, when you cancel or when you leave the screen. An active recording keeps the speed and marks the interruption of the other sensors. **Do tests only in a closed and safe place, never on public roads.** A recording can also be played back to estimate a run from the speed samples it contains.

## 6c. Guided tests

The **Guided tests** screen does step-by-step checks and shows the result as an indication (Good, Attention, Probable problem). The program moves on by itself as it notices what you did; the **Skip step** and **Start over** buttons are at the bottom. The last result of the battery and sensor tests stays on the screen until you close the program, even if you leave it, only for the car it was measured on; **Copy image** takes the result to the mechanic.

Opened from the button of an alternator problem (**Test battery and alternator** or **Check**), the battery test begins at the alternator step, because the engine is already running, and leaves rest and start for later.

**Battery and alternator** (needs the car connected, does not work with a recording):

| Step | What to do | How the program evaluates |
| --- | --- | --- |
| 1. Battery at rest | Ignition off, engine off: the adapter measures the battery alone through the OBD socket (ATRV command), with nothing drawing current. If the adapter goes dark without the ignition, **Measure with the ignition on** measures with the key on. | Median of 3 s of stable voltage. 12.4 V or more: good; 12.0 to 12.4 V: low charge; under 12.0 V: discharged. With the ignition on the control units draw current and the limits are 0.2 V lower (12.2 and 11.8 V); the same applies when the voltage comes from the engine computer. Above 12.9 V it warns that it is "surface charge" from the last trip. |
| 2. Start | Turn the ignition on and start the engine. | Lowest voltage while the starter motor turns. 10.0 V or more: good; 9.6 to 10.0 V: wear; under 9.6 V: losing strength. If the drop was not seen, the step ends by itself when the RPM shows the engine running (no need to press **Skip**). |
| 3. Alternator | Idle; then headlights on and around 2,000 rpm. | 13.2 to 15.0 V: normal; 12.6 to 13.2 V: normal with a note (many new cars stay there on purpose, because of smart charging); below 12.6 V: not charging; above 15.0 V: attention; above 15.5 V: faulty regulator. |

The voltage comes from the adapter itself (the `ATRV` command, measured on pin 16, connected straight to the battery). The program reads engine speed at rest and in both alternator measurements. During cranking, it reads voltage first to catch the dip and adds engine speed after 5 seconds if no dip appears. With the ignition off, confirm on screen that the engine and ignition are off if the car gives no RPM reading. When measuring with the ignition on, wait for a 0 rpm reading. Many simple adapters restart at starting because the voltage drops for them too: in that case the start step has no value and the program explains why. Adapters differ by 0.1 to 0.3 V, so use the result as an indication; for a formal report, get a load test at an auto electrician. In demo mode, buttons on the screen itself turn the virtual engine off and start it.

The rest measurement and both alternator measurements restart if the connection is interrupted or voltage readings are more than 1.5 seconds apart. The screen shows why.

In the alternator step, the program records voltage at idle and at higher engine speed. When testing a real car, check that the headlights are on during the higher-speed measurement. In demo mode, wait for the virtual engine speed to change by itself.

**O2 sensors and catalyst** (also works with a recording played back):

1. Drive for about 10 minutes so the catalytic converter warms up and stop the car in an open place.
2. With the coolant at or above 80 °C, accelerate and hold between 2,000 and 3,000 rpm for 20 seconds. At idle even a good sensor swings slowly, which is why the test is done higher.
3. The chart shows the two sensors overlaid and the result appears by itself.

The result shows each sensor's reading count and rate. The test needs to confirm the coolant temperature throughout the measurement. Each sensor needs at least 10 readings, with no gaps longer than 2.5 seconds during the window. A narrowband sensor needs at least 4 readings per second and gaps of at most 0.75 seconds to assess switching. If the data is insufficient, the screen explains why the result is inconclusive. A front sensor with sufficient readings can still be assessed when there is insufficient rear sensor data.

| What the program sees | Indication |
| --- | --- |
| The front sensor swings between lean and rich; the rear one stays steady | Catalytic converter working |
| The rear sensor swings almost as much as the front one (copies the front one) | Catalytic converter with low efficiency (the case of code P0420) |
| Front sensor almost still (lean, rich or in the middle) | Mixture or sensor problem; then the catalytic converter cannot be assessed |
| Rear sensor low and still | Exhaust leak or faulty sensor, not necessarily the catalytic converter |

The program counts how many times each sensor crosses the middle of the scale (with a margin, so noise does not count) and compares the size of the swing of the two, instead of demanding a fixed voltage range. Cars with a wide-band sensor at the front (reads the lambda factor, close to 1.00) only have the rear sensor assessed. At the bottom, the screen shows the **catalyst monitor** and the **km since the codes were cleared**: they are the best sign that someone cleared a fault before selling the car. The control unit's own tests (Mode 06) are more reliable than the chart, because the sensor answers in milliseconds, faster than the adapter can read.

**Fuel trim map** (also works with a recording played back):

The map shows the total correction the control unit applies to the mixture (short term + long term) in 9 bands: 3 of RPM (below 1,300, 1,300 to 2,500 and above 2,500 rpm) by 3 of load (below 30%, 30 to 60% and above 60%). It fills in by itself while you drive, even outside this screen, because the live dashboard already reads these values. With the map open, a **Trip** or the **Trip computer** keeps counting. The other guided tests are done with the car parked and read only their own values: if a trip is in progress, the program says so. Each band shows the average after 20 seconds of readings in it (at least 10 readings), so a quick jump of the correction does not become a diagnosis: green up to ±10%, yellow from 10 to 20%, red above 20%.

Only readings in **closed loop** count (PID 03, when the control unit corrects the mixture using the sensor). With a cold engine, full throttle or deceleration the correction stands still and would spoil the averages. If the car does not report the loop, the program uses only readings with the engine above 70 °C.

| Pattern | Indication |
| --- | --- |
| Lean (positive) only at idle, normal under load | A false air leak (vacuum hose, manifold gasket, oil breather). On engines with a MAP sensor, common in flex cars, the signal is weaker. |
| Lean only under high load | A lack of fuel when the engine asks for more (weak pump, clogged filter, dirty injectors). |
| Lean everywhere | A flex car still learning the mixture after refueling, bad fuel, dirty air sensor, low pressure, an exhaust leak before the sensor. |
| Rich (negative) only at idle | Canister valve stuck open, dripping injector. |
| Rich everywhere | A leaking injector, high fuel pressure, a sensor reading wrongly, fuel in the oil. |

## 6d. Automatic interpretation

The **Data interpretation** box on the dashboard analyzes by itself the parameters being read and shows **hints**, always with what to check. It is not a diagnosis: it is a clue to take to the mechanic or to check. In the first 30 seconds of reading it shows **Still checking**, because some checks need that time; and while an alert is active it says which value is outside the limit, instead of saying all is normal. When the app has a way to confirm the hint, it shows the **Check** button, which opens the right guided test or layout (for example, **Battery and alternator** or **Cooling system**).

To avoid false alarms, each rule:

- only uses parameters that the car reports and that are on the dashboard right now (a value not updated for more than 5 s is ignored);
- ignores impossible readings that only a faulty answer gives: 16,383 rpm (the top of the scale) and 0 V;
- only applies in the right conditions: mixture and sensors with a warm engine, in closed loop and outside the fuel cut on deceleration; idle with a warm engine, the car stopped and the foot off the accelerator; alternator charging only 20 s after starting;
- has to repeat for a few seconds before it appears (one odd reading on its own does not count);
- goes away only when the value comes back with some margin (for example, a lean mixture appears above +10% and goes away below +8%), so it does not flicker;
- compares sensors with each other only after the engine has run for 3 min (the outside-temperature sensor, in the bumper, heats up in the sun and misleads right after starting).

### Possible causes (hypotheses)

Almost every hint can have more than one cause. So below it there is **Uncertain cause: N hypotheses**: click to see the list, **most likely first**, each with what to check. When there is more than one, the program warns that **these readings cannot pin down the cause**; the order is just how often each cause usually shows up, adjusted by what the other parameters show. These adjustments appear as clues above the list, for example:

- **Lean mixture only at idle** (and normal while driving): a vacuum leak moves up. **Lean that gets worse while driving:** a fuel shortage (pump, filter) and the air sensor move up.
- **Rich mixture only at idle:** canister, fuel in the oil and a dripping injector move up. **Rich while the canister is being purged:** may be normal on a hot day or with a full tank.
- **Only one bank** (V engines): the cause is likely on that side. **Both banks the same:** something they share.
- **Overheating while stopped** in traffic: the fan is the first suspect. **While driving**, with air through the radiator: coolant level, thermostat and pump.
- **Low voltage at idle that rises when revving:** a tired alternator or too much load, rather than a dead alternator.
- **High or rough idle together with a lean mixture:** supports a vacuum leak.
- **Stuck lambda sensor:** stuck lean, rich or in the middle (cold sensor) points to different causes.

Battery and alternator hints always include **measurement error** too: the adapter measures at the OBD socket and some clones are off by a few tenths of a volt; confirm with a multimeter on the battery posts. The reports (recording and pre-purchase) carry the same hypotheses.

| Hint | When it appears | Parameters used |
| --- | --- | --- |
| Overheating | Engine on: 115 °C or more for 5 s (critical); 108 °C or more for 10 s (attention). Up to 105 °C is normal in many cars stopped in traffic. With the engine off the temperature rises a little for a few minutes (normal) and gives no warning. Without the RPM, the engine counts as off when the load stays at 0% with the car stopped or the engine run time is zero; if none of these is read, the warning still applies. | Engine temp., RPM (or load, run time) |
| Thermostat stuck open | Below 70 °C after 15 min running, or a temperature that drops below 75 °C while driving above 40 km/h after having passed 85 °C. | Engine temp., speed, run time |
| Faulty temperature sensor | Reads −40 °C (loose wire), 140 °C or more (short: the coolant would boil first) or stays 10 °C below the outside temperature with the engine on for 3 min. | Engine temp., ambient temp. |
| Faulty air temperature sensor | Reads −40 °C (loose wire) or stays 15 °C below the outside temperature with the engine on for 3 min. | Air temp., ambient temp. |
| Lean or rich mixture | Total correction (10 s average of the short term + long term) above ±10% (information) or ±20% (attention), with the engine warm for at least 1 min and in closed loop. On a flex car, right after changing fuel it may be just the learning. | STFT, LTFT, loop, RPM, load |
| Battery and alternator | Engine off (ignition on, since the computer answers): below 11.8 V (weak) or 12.2 V (partial). At starting: a drop below 9.6 V. Engine on: below 12.6 V for 20 s (not charging), 12.6–13.2 V (may be smart charging), above 15.0 V for 30 s or 15.5 V for 10 s (regulator; cars that recover energy when braking go above 15 V for a few seconds on purpose). Without the RPM on the dashboard there is no evaluation, because it cannot be known whether the engine is running. | Voltage, RPM |
| High, low or rough idle | Warm engine and car stopped: above 1,150 rpm or below 500 rpm for 10 s, or RPM jumping up and down (more than 250 rpm) within 15 s. A single step, like the A/C switching on, does not count, and neither does revving while stopped (above 1,800 rpm). High RPM only counts with engine load below 35% (a hybrid charging its battery is not a high idle). | RPM, speed, throttle |
| Weak vacuum at idle | Manifold pressure above 70% of the outside pressure for 15 s. Petrol/ethanol engines only (the program recognizes them by the fuel trims or the oxygen sensor being read): a diesel engine has no vacuum. | MAP, barometric pressure |
| Inconsistent MAP sensor | Engine off for 60 s and MAP differs from the outside pressure by more than 10 kPa for 10 s (right after stopping, the manifold still holds vacuum). | MAP, barometric pressure |
| MAF sensor with no signal | Less than 0.5 g/s with the engine above 600 rpm. | MAF, RPM |
| Hot intake air | Driving above 40 km/h for 30 s and air 30 °C above the outside (or above 65 °C with no outside temp.). Stopped, hot air is normal. | Air temp., ambient temp., speed |
| Stuck lambda sensor | Front sensor varying less than 0.3 V in 20 s, warm engine, closed loop. | Sensor B1S1 |
| Weak catalytic converter | Steady RPM, engine warm for 5 min: the rear sensor crosses the middle of the scale at least 70% as often as the front one. One 20 s window is only information; it becomes a warning when another, separate window shows the same. | Sensors B1S1 and B1S2 |
| Rear sensor stuck lean | Below 0.2 V for 1 min while the front one switches normally, engine warm for 5 min and no fuel cut in the last 100 s (after a cut the converter stays full of oxygen for a while). | Sensors B1S1 and B1S2 |
| Catalytic converter too hot | Above 950 °C for 10 s. Around 900 °C can be normal under long heavy load, and on many cars this value is calculated by the control unit. | Catalyst temp. |
| No speed signal | Engine above 1,800 rpm with load above 40% for 30 s, but speed 0 km/h. Revving in neutral gives a low load and does not count. A hybrid charging its battery and a diesel regenerating its particulate filter (DPF) also load the engine while stopped: if the car reports the accelerator pedal, it must be pressed; without the pedal, the RPM must vary and cars that show a hybrid battery or a DPF are not judged. | Speed, RPM, load, pedal |

When the rule stops applying for a moment (a burst of acceleration, braking), the last result for mixture, idle and catalytic converter stays on the screen while the engine is running.

## 6e. Charts

On the **Charts** screen, each parameter gets its own chart, all with the same synchronized time axis. You can also turn on **Overlay** mode to draw multiple parameters in one chart and compare curves together.

With the vehicle connected, use **Start reading** if the program has yet to collect data. If reading was paused, the charts show the available history and offer **Resume reading**. **Freeze** holds the charts in place so you can examine the values.

- **Presets:** one click chooses a ready-made group: **From dashboard** (the same as the Live dashboard), **Mixture (fuel)**, **Temperatures**, **Electrical**, **Economy**, **Acceleration** and **Turbo**. Only what the car reports is included. Activate the current preset again to return to **From dashboard**. With a recording open, the second activation returns to the first four available signals.
- **Choose parameters:** opens the full list, by category and with a search. You can choose any parameter the car reports, even if it is not on the Dashboard: the program starts reading it too (and it goes into the recordings). To remove a chart, click its name (with ✕).
- **Calculated by the app:** the instantaneous consumption in **L/h** and in **km/L** (or L/100 km / mpg, according to the Units) does not come from the car: it is calculated as in the trip computer and can be drawn like any other parameter.
- The more parameters are read, the slower each one updates.
- Live, each parameter keeps its last 6,000 readings. In **All**, once the oldest ones drop out, a notice says how many minutes are shown; to see the whole trip, record it and open the recording.

With a recording open, the list shows the parameters that exist in it, plus those calculated from them. The header shows its duration and the visible segment, with **timeline pins** shown along the time axis. Drag on a chart or choose a **Time window** to adjust them all together. Use **Previous segment**, **Next segment**, and **Show entire recording** to navigate. Long pauses and missing readings appear as gaps at the chart’s resolution.

In **L/100 km**, the fuel economy table converts each valid reading before calculating the mean, percentiles and standard deviation. The average of the readings can differ from trip consumption based on total fuel used and distance traveled.

To **Export excerpt**, open the recording from **History** in **Charts**, select the time range and open **Mark and export an excerpt**, below the window buttons. External JSON files can be viewed, but excerpt export is disabled.

## 7. Control unit tests (Mode 06)

Under **Trouble codes → On-board test results**, click **Read tests**. Each line is a self-test of the control unit with the measured value and the accepted limits. A **failed** test usually points to the faulty component even before a trouble code appears. A **not completed** test (value and limits all zero) has yet to run. This can happen just after the codes are cleared or the battery is disconnected. The summary counts passes and failures among completed tests and shows pending tests in a separate count. Under the limits, a line with a dot shows where the value sits between the minimum and the maximum (no line when the test only has a minimum). A passed test less than 10% away from a limit gets the **Close to the limit** tag and joins the count above the table: read it again in a few weeks, because a value moving toward the limit often shows wear before it becomes a code. An "open" limit (the lowest or highest number the control unit can send) does not count, so zero misfires never shows as close to the limit. Available on cars with a CAN network (most from 2008–2010 on).

Above the table, **What the tests suggest** sums up the known patterns, always as a hint:

| Hint | When it appears |
| --- | --- |
| Misfire in one cylinder | One cylinder with a misfire count (weighted average of the last 10 driving cycles ≥ 5 or current or most recent cycle count ≥ 10) at least 3 times higher than the others. Points to the spark plug, coil, lead or injector of that cylinder. |
| Misfire in several cylinders | Several cylinders above those numbers. Points to something common: fuel, pressure, air intake, a single coil. |
| Catalytic converter failed / near the limit | Catalyst test failed, or passed within 10% of the upper limit (only when the limit starts at zero). |
| Lambda sensor or heater failed | Some test of that sensor or of its heater outside the limits. |

As on the dashboard, each hint carries its **possible causes**, most likely first. If the control unit also counted misfires, a failed catalytic converter puts **misfire first**: it damages the converter and must be fixed before replacing it.

Values with no known scale (marked with *) do not enter these conclusions.

## 7a. What the codes suggest together

Each trouble code already comes with its description. Some **combinations** say more than each code alone; when they show up, the **Trouble codes** screen shows the **What the codes suggest together** box, with the possible causes in order (as in the dashboard hints). They also go into **Copy image** and the recording report.

| Combination | What it suggests |
| --- | --- |
| P0171 + P0174 (lean on both banks) or P0172 + P0175 (rich on both) | Something both sides share: air leak, air sensor, fuel pressure. With a MAF code too, the MAF moves up the list. |
| Lean mixture + misfire | The lean mixture can cause the misfires: fix the mixture before replacing plugs or coils. |
| P0300 or misfire on several cylinders | Something the cylinders share (fuel, air leak, shared coil, timing). With a timing code too, timing moves up the list. |
| Misfire on one cylinder only | That cylinder's parts: plug, coil, injector, compression. |
| Catalyst (P0420/P0430) + misfire, mixture or O2 sensor | Those faults damage or imitate the converter: fix them before replacing the converter. |
| Two or more sensors with "circuit high/low" (MAP, temperature, throttle, pedal, MAF...) | Sensors rarely fail together: suspect the 5 V supply they share (one shorted sensor pulls down the others), the ground or the harness. The MAF together with the air temperature sensor does not count as two sensors: they are often one part with the same plug. |
| Two or more U (communication) codes | Low voltage, a recently disconnected battery, network wiring or a module's power, before every module being faulty. |
| P0562/P0563 (system voltage) + others | Abnormal voltage makes modules log codes with no real fault: fix the electrical side, clear and see which come back. |
| P0016/P0017/P0018/P0019, two or more | More than one camshaft out of step: chain or belt. Avoid driving until checked. |
| P0128 + a coolant sensor code | The sensor may be the cause, not the thermostat. |
| Heaters of two or more O2 sensors | The fuse or relay they share. |

## 7b. Reading and clearing trouble codes

On the **Trouble codes** screen, click **Read codes**. They show up in three lists:

- **Confirmed**: faults the control unit confirmed; they usually turn on the check engine light.
- **Pending**: detected once; they become confirmed if the problem happens again.
- **Permanent**: they only go away by themselves after the control unit confirms the repair; they cannot be cleared.

Each code comes with its description. A manufacturer's own codes without a reliable source show no invented description, but a hint on where to look it up. When there is a confirmed code, the app also reads the freeze frame, which is what the control unit noted when the fault happened, and tells it in one sentence under the code (for example: "It happened at 80 km/h, with the engine at 3,200 rpm, engine hot (92 °C)"). The table with every value is under **Freeze frame**; **Read freeze frame** queries it again. In **Look up a code** you type any code (e.g. P0301) to see what it means, even without a car. **Copy image** builds a card with the codes to send by WhatsApp.

If the control unit does not answer, the list is unavailable. The app only confirms a list is empty after a valid follow-up read.

**Clear codes** asks for confirmation, shows the list of what will be erased, with **Copy image first** to keep the codes, and only works with the car stationary, the engine off, and the ignition on (see [§14](#14-read-only-safety)). Clear only after the repair: it also clears the freeze frame and resets the readiness monitors.

## 8. Recording, playing back and generating the report

**Record:** click **Record** on the Live dashboard (the same button becomes **Stop recording**) or **Start recording** on the **Recordings & reports** screen. If reading is stopped or paused, it starts together with the recording. If you pause reading in the middle, the recording has no data until you resume (the Recordings & reports screen warns you). The recording keeps the parameters being read (those of the Dashboard and the extra ones chosen in the Charts) and, along with them, a diagnostic reading at the start and another at the end (see *What the recording keeps*, under **Exported files**). At the start the program reads the vehicle data, trouble codes and Mode 06 for about 2 seconds; the live values stand still meanwhile (a notice shows on screen). While recording, **Mark event** (or the **Space** key) marks the moment of a jolt or noise.

Disconnecting, confirming a different car, or running out of reconnection attempts ends the recording and leaves it ready to export. Recording pauses during reconnection. If the VIN is missing or changes, collection waits for your confirmation.

**Play back or inspect an external file:** in **Recordings & reports → Open external file (JSON)**, choose a JSON file received or archived outside the app to **Replay recording**, **View on charts**, or **Open report** without adding it to history. The dashboard, the HUD, the charts and the interpretation show the recording as if live, with pause, speed (up to 8×) and a position bar at the top. The bar shows the selected time as you drag. With the bar focused, the arrow keys move one second. **Close recording** goes back to normal.

**See an example:** in **Connection → First steps** or in **Recordings and reports**, the **See an example** button replays a 4-minute drive of a made-up car, with no car or adapter. In the bar at the top, **See the example report** shows what a report looks like. It is only for viewing: nothing is saved, and the example cannot be exported and does not enter History.

In **View on charts**, zoom with **+**, **−**, or **Ctrl + scroll** over a chart. Each zoom level divides the recording into equal windows. The heading shows the window number and time range. Use **◀** and **▶**, or **←** and **→** with the chart focused, to switch windows. Press **1** or **2** to shift by 10% of the window width. Each parameter's table compares the visible window with the full recording and shows the valid reading count, minimum, maximum, mean, median, population standard deviation, and p5 and p95 percentiles.

When you open a recording from **History**, point to the time and press **M** with the chart focused, or click **Mark and export an excerpt → Add marker** to create timeline pins. The name is optional. Use **Save this window as an excerpt** or drag across the chart to save a specific range as an excerpt. Click a marker or excerpt to return to it. History keeps the names and times alongside the recording in the car's profile. Adding a note keeps the recording in history, and deleting the recording or vehicle also deletes its notes.

When you finish a real-car recording, the program saves raw session files right away (`session.json` + `meta.json`) inside the unified **History** folder and starts background processing to build the report (`report.json`) and the v3.0.1 Markdown file (`COMPLETO_DIRETO.md`: human- and AI-readable layout with escaped TSV tables, in 5-minute blocks). When Developer Mode captured session events, they can accompany the analysis. From **Charts**, you can also export the selected window straight to **`.csv`** or **`.md`**. The Markdown file obeys the global **Privacy** setting (`Private` by default) and regenerate automatically whenever the language, privacy level, or format revision changes. History shows quota usage (30 days or 1 GiB limit) and lets you copy, save, or delete sessions.

**Automatic fault monitoring (`FaultWatch`):** while reading is on, the app periodically checks whether the check-engine light turned on (every 5 s) and reads pending codes (every 30 s). Codes the car already had when you connected are ignored. If a new trouble code or configured threshold alert fires during a recording, that moment is saved as a marker (`★`) and an event inside the active recording, together with permanent codes and the freeze frame when available. In demo mode, **Create new fault** (under *Simulate clone adapter failures*) tests in-memory detection without writing files to disk.

During playback, the program pauses at each detected fault and shows **Sensors at the fault**. Each value shows how old the last sample available at detection was. When the code matches, the control unit freeze frame appears in its own section. Use **Previous fault**, **Next fault**, or the timeline checkpoints/pins on the charts to jump between key moments. **Play** resumes from the current position. Manual marks in older files remain available. The adapter keeps reading and any recordings in progress continue during playback.

**Report:** built automatically in **History** whenever a recording finishes (and also available on demand for external `.json` files under **Open external file (JSON) → Open report**). Details under **Exported files**, just below.

## 9. Themes

In **Settings** there are 8 themes. **Night** (red on black) does not dazzle when driving at night; **High contrast** helps in strong sun or with low vision. The **☀ Day** and **☾ Night** buttons in the top corner of every screen switch to these two themes with one click; clicking the active button again goes back to the theme chosen in Settings.

## 10. Several cars (profiles)

Under **Settings → Vehicles (profiles)**, click **New vehicle** for each car and enter the name and fuel. After the first reading, the profile shows how this car's consumption is calculated (fuel flow rate, MAF sensor or MAP sensor). Engine displacement, volumetric efficiency (VE) and the turbo engine option are shown for every vehicle. Enter only the values you know and click **Save engine details**. The MAP estimate uses displacement and VE. If either is missing, MAP fuel consumption is unavailable. **Reset**, beside the engine details, clears VE and its calibration history after confirmation. Displacement and earlier recordings keep their values. Each profile has its own alerts and performance results. When connecting, the program reads the VIN and **automatically activates** the matching profile. For a new VIN, or a car that does not report its VIN, it asks **Which car is this?**: **create a profile** for it, say it is one of your profiles **without a VIN yet** (like "My car" before its first connection, which then keeps the VIN) or **Do not save anything from this connection** (you see the readings, but nothing is kept). Nothing is saved until you answer. A VIN belongs to one profile only. For a car without a VIN, the engine unit (calibration code, name and the parameters it answers) may suggest a profile. Confirm the car before saving data. While a car is connected the profile stays fixed: to switch it in the box at the bottom left or in Settings, disconnect first. The **Default** profile is for the demo mode only.

## 10a. Privacy and unified history

Each recording shows **Open report** and **View on charts**; the other commands (replay, export, ask an AI, open the folder, pin and delete) are under **Actions**. Use Tab and Enter with the keyboard.

Under **Settings → Privacy**, the setting defaults to **Private** (recommended): it masks the chassis number (VIN), vehicle profile name, license plate, and local paths inside in-app reports, exported Markdown and JSON files, and Developer Mode logs; what was masked shows as `[hidden]` (or `[oculto]` with the program in Portuguese). In Private, the suggested name for a saved file also leaves out the profile name (`OBD2_<type>_<date>_<time>`). A `.json` recording saved in Private does not carry the VIN: when you open it again, the program asks which car it belongs to. Switching to **Full** includes those details in reports and new exports (cached Markdown files in history regenerate automatically when opened or exported under a new privacy setting).

Each real-car recording is stored under `historico/<uuid>/`, with automatic retention of **30 days or 1 GiB** (pinned items are excluded from automatic cleanup). A banner in **Recordings & reports → History** warns when usage reaches 80% or 100% of the quota. **Delete** a vehicle (only while disconnected) removes all associated local data — including its unified-history recordings and baselines — after confirmation. A profile's VIN cannot be forgotten or changed once linked.

## 11. Language and units

The language is under **Settings → Appearance and language** and also in the box at the bottom left of the window. There are three:

| Language | Units that come with it |
|---|---|
| **Português (Brasil)** | km/h, °C, kPa, km, liters, km/L |
| **English (US)** (American English) | mph, °F, psi, miles, US gallons, mpg (US), lb·ft |
| **English (Europe)** (British English, for those who use the European metric system) | km/h, °C, bar, km, liters, L/100 km |

When you change the language, the whole screen changes at once, without restarting, and the units and fuels become those of that language, even if you had changed a unit before. After that, just adjust what you like under **Units**. Trouble codes already read are described again in the new language. Fuel prices follow the volume unit (per liter or per gallon; the stored value is the same, only the way of showing it changes) and the currency of the fuel region.

Under **Settings → Units**, choose a preset (**Brazil**, **Europe**, **USA**, **United Kingdom**) or each unit separately: speed (km/h or mph), temperature (°C or °F), pressure (kPa, bar or psi), distance (km or miles), volume (liters or gallons), consumption (km/L, L/100 km, mpg) and torque. The change applies to the dashboard, dials, HUD, charts, alerts, trip computer, calibration at the pump, data interpretation, typical values in the glossary and the report. Recordings and exported files stay in the metric system, which is the OBD2 standard.

## 12. Automatic reconnection

The quick check disappears while the app verifies the vehicle. Items without fresh readings stay ungraded. Review the items and repeat the check when readings resume.

**Connect by itself when the program opens** (on the Connection screen and in **Settings → Connection**) is off by default. When on, the program tries the last adapter that worked once, on opening. If it fails, it shows the reason and does not insist: connect when you want. It never opens the demo by itself.

With **Reconnect automatically if the connection drops** on, the app retries for up to three minutes, with waits of 1, 2, 3, 5, 8 and then 10 seconds. The yellow bar shows the attempt and the time until the next one. The parameter selection is preserved. If the adapter is back while the ignition is still off, the app looks for the car for up to two minutes, even with live reading paused. The recording goes on when the VIN confirms the same car. If the car does not report its VIN, the app asks whether it is the same car: **Yes** keeps the recording, the trip and the profile; **No** ends the recording and the trip and asks which car this is (or to save nothing); nothing is saved until you answer. Recording and trip collection stay paused while the question is open. When connecting manually with an open trip, collection waits for vehicle confirmation. **Stop and disconnect** stops reconnection. **Cancel** on the Connection screen interrupts an opening in progress.

For USB and classic Bluetooth, the app verifies the adapter's identity before reopening a COM port. If Windows changes the port number, the app looks for the same USB serial number or Bluetooth address. If that identity is missing or ambiguous, select the port again on the Connection screen. This is common with clone USB cables without a serial number: the Connection screen says right after connecting that automatic reconnection is not available with that cable, because the app would have no way to know whether the new port is the same cable.

**Remembered protocol.** With the protocol set to **Automatic** (Advanced options), the app remembers the protocol that worked last time with the same adapter (port, Bluetooth or Wi-Fi address) and the same car profile. On the next connection it asks for that protocol first and skips the automatic search, which took about 6 seconds on the Onix. If the car does not answer on that protocol (another car on the same adapter, for example), the app goes back to the usual automatic search by itself. Nothing is written to the adapter or the car. Demo mode remembers nothing.

The **Connection** screen shows adapter startup, protocol search and vehicle identification. If identification fails, select **Try again**. The app waits for profile confirmation before saving data.

If **Adapter connected · waiting for the vehicle** appears, the adapter answered and the control unit is still out of reach. Turn on the ignition. In the first two minutes after connecting, the app looks for the car on its own every five seconds and connects as soon as the ignition is turned on, with no click needed. While live reading is active, the app checks the known protocol at five-second intervals and resumes the dashboard and recording when it receives a valid response. On the Connection screen, **Try again** runs that check immediately. A communication failure leaves a gap in live charts.

The total number of **valid samples per second** shows in **Connection → Connection details** and when hovering **Reading data**, at the top. One CAN request can return several samples. RPM and speed come early in each cycle. Engine and oil temperature, fuel level, and other slow-changing parameters have a minimum interval of 1 second. Adapter-measured voltage has a 250 ms minimum. Ethanol content has a 5 second minimum. These intervals also apply to short selections. Guided tests use the fastest rate the connection can sustain for their selected parameters, with the same interval for ethanol content. Selected readings returned by the same request are captured together. The actual rate depends on the adapter, control unit, and queued requests.

## 12a. Optimized connection (Optimize now)

The program can learn how to read more quickly with **your adapter in your car**. In one test (Vgate iCar Pro 2S and Chevrolet Onix 2022), the rate rose from 85 to 119 readings per second.

- **Standard** uses the usual readings. **Optimized** lets you choose a saved or ready-made profile. The choice applies to the connected adapter and car and is saved locally per profile. The connection starts in Standard and the app checks the optimization after identifying the car.
- On the first connection of a car, the app asks whether you want to optimize, only if the car is already stopped. With the car moving, with a trip in progress or after **Decide later**, only a notice with **See options** appears: no window opens at a traffic light.
- **Optimize now** offers **Basic test** (about 30 seconds) or **Complete test** (about 1 to 2 minutes). Basic compares standard mode with one optimized configuration. Complete compares standard mode, short groups, a single validated reply, and the combination in fast, mixed, and wide reading workloads. It uses the live dashboard's grouping and intervals to measure reading rate, losses, retries and 95th-percentile latency. Keep the car stationary with the engine idling.
- A completed test saves the profile and activates the optimization when it meets the criteria. Otherwise the tested pair stays on standard mode. The Complete measurements can be reopened under **Settings → Optimized connection**. If a recording or trip is in progress, the app warns that no new data will arrive during the test. Live reading resumes with a fresh frame. Cancelling keeps the previous profile.
- The notice **Optimized mode on** or **Standard mode** appears on the Connection screen and in Settings.
- **2022 Onix:** when the dashboard has a manufacturer parameter of **Chevrolet Onix (Brasil)**, the program reads everything (standard parameters included) through the engine unit's address, without switching addresses every cycle. In the car test this took the dashboard from 3.5 to about 8.5 cycles per second, with boost read every cycle. There is nothing to turn on: if the adapter refuses that address, the program goes back to the usual way by itself.
- **Ready-made optimizations** (**Settings → Optimized connection**): profiles measured on real cars that come with the program (for now, Vgate iCar Pro 2S + Chevrolet Onix 2022) or that you imported. **Use on this car** turns one on for the connected adapter and car; if it was measured with another adapter or car, the program warns you first.
- **Trust labels:** *Tested by you* (measured on this computer), *Tested by us* (measured on a real car by the people who make the program), *Tested by someone else* (came from a file) and *Not tested* (nobody measured it on a real car; hidden unless you tick the box to show it).
- **Export** (next to one of your profiles) saves a small `.obd2-conexao.json` file to use on another computer or to send to someone with the same adapter and car. Before saving you check the adapter name, the make and the model, and see the whole content of the file: it holds no VIN, profile name, port or personal data.
- **Import optimization** opens one of these files. It is checked before entering the list (unknown fields, long texts or numbers out of the normal range make the file be refused) and always enters as *Tested by someone else*. The file has only two reading options, never commands for the car or the adapter, and nothing is sent over the internet.

It is read-only: nothing is written to the car or to the adapter. When connecting, the program checks the profile with a few readings; if the adapter refuses, an answer comes back cut or two control units answer, it goes back to standard mode by itself and explains why. Turning the ignition off or starting the engine (the car stops answering for a moment) does not turn the profile off. The profile does not keep the vehicle identification number (VIN). Repeat the test now and then: the result varies a little from day to day.

## 13. Adapter test and the car's control units

- **Test adapter compatibility** (**Connection** screen, with the adapter connected): finds out up to which ELM327 version the adapter really works. Clones often say "v2.1" and work like v1.3. It only uses commands that read something or that a restart undoes; nothing is written to the adapter.
- **Electronic control units** (**Vehicle & readiness** screen): lists the control units that answer through OBD (engine, transmission, hybrid system) and reads the identification of each (name, part number, supplier, software version), when the car reports it. Read-only. ABS, airbag and body use addresses specific to each manufacturer and do not appear.

## 13a. OBD standard, fuel and VIN

On the **Vehicle & readiness** screen, after **Read information**, these also appear:

- **Declared OBD standard**: what the control unit says it follows. Brazilian cars usually show **OBDBr-1** (2007 to 2010), **OBDBr-2** (from 2010/2011) or **OBDBr-3** (from 2022). Imported cars may show EOBD (Europe) or OBD-II (USA). Everything works the same.
- **Reported fuel**: what the control unit says it uses. The standard has no code for a flex car, so a flex can appear as gasoline, ethanol or bi-fuel.
- **Check digit** of the VIN: only appears on VINs from North America and China, where it exists. In Brazil the 9th position of the VIN is an ordinary character.

Details about the code database and the Brazilian particulars: [CARROS-BRASILEIROS.md](CARROS-BRASILEIROS.md).

## 13b. Screen kept on during reading

While live reading is on, a recording is in progress or the **HUD** screen is open, the program asks Windows not to turn the screen off or put the computer to sleep. When it stops, Windows goes back to normal. That way the connection does not drop in the middle of a trip.

## 13c. Documentation

Under **Settings → About**, check the version, build channel and short revision. **Copy build details** puts them in a single line to paste into a problem report. The **CI (GitHub Actions)** channel identifies the build used in packages, and the revision matches the start of the commit shown in the test release notes. A test release and an official release can use the same CI package. Local builds show **Local** with an unknown revision. Both viewing and copying work offline.

The **Documentation** screen (in the menu, just below the Glossary) gathers, with no need for internet:

- **Start:** shortcuts and the **program's data** (how many parameters, trouble codes, brand tables and manufacturers it knows).
- **How to use** (this manual), **About the project**, **What's new** and the **Project rules** (what the program always does and never does).
- **Brazilian cars**, **Visual map (diagrams)** (the diagrams of every part of the program, in the theme's colors), **Sources and licenses**, **Architecture** and the **Beginner's guide to the code**.

All the documents are available in the three languages of the program: they appear in the language chosen under **Settings → Appearance and language** (English (Europe) uses British spelling). Use **Go to section…** to jump inside a document. Wide diagrams appear shrunk: click to see them at real size and again to shrink them. You can also get here through **Settings → About → Documentation, sources and licenses**.

## 13d. Markdown export for AI

Under **Recordings & reports → History** (and from **Charts** window excerpts), you can export your recordings in Markdown (`v3.0.1`), ready to paste or attach in any AI assistant you choose (Claude, ChatGPT, Gemini...):

1. There is a single file (**Direct**): escaped TSV tables in 5-minute blocks, with lossless compression, that the AI reads directly in the chat.
2. Choose your **Privacy** setting in **Settings**. In **Private** mode (default), VIN, profile name, and local paths are masked. Timestamps, vehicle make, model year, and sensor values remain in the Markdown.
3. Click **Copy MD** or **Save MD** (`.md`) in History or inside a **Charts** excerpt. History refreshes the Markdown when you copy or save if the recording data, privacy, language, or format version has changed.

The **Ask an AI** option in History and in the recording report copies a ready question followed by the recording in Markdown. The question asks the AI to cite measurements, point out gaps, and explain how to test each hypothesis.

Before sharing, open the `.md` file you plan to attach or paste the copied text into a text editor. Look for the **Privacy applied** line at the top of the recording and review the contents you want to share. To change the privacy policy, update it in **Settings** and copy or save again. Check the destination service, account, and conversation before pasting or attaching.

Everything stays local and **read-only**: nothing sends data over the internet automatically. AI conclusions are hints, just like the program's own findings: verify on the vehicle.

## 13e. Developer Mode and Debug mode

For finding out what went wrong: the adapter does not connect, the connection drops or a sensor does not show up. It is **off** by default.

1. In **Settings**, turn on **Developer Mode**. It shows **Debug mode** in Settings and the **Start debugging** button in the top bar.
2. Click **Start debugging** (or tick **Turn debug mode on**) and use the program until the problem shows up.
3. Go back to Settings, choose a session under **Recorded sessions** and click **Export (.md)**. You can hand the file to an AI to find the cause. **Open folder** shows the files, and **Delete sessions** deletes them all.

What is written down: commands sent to the adapter and the answers, with the time they took, the connection, errors, screens opened, settings and versions.

- **Where it is kept:** while it is on, the program writes a diary on your computer (the `depuracao/` folder), so nothing is lost if it closes or crashes. Each session keeps up to 50 MB and the whole folder up to 200 MB; past that, the oldest sessions go first. It stays on when the program reopens and turns itself off after 7 days.
- **Nothing is sent over the internet.** The diary uses the global **Privacy** setting (section 10a). In **Private** (default), the VIN, license plate, profile name, Windows username and the end of the Bluetooth address are hidden.
- In Demo mode, nothing is written down.

Even with Debug mode off, each recording keeps some important connection events (such as drops and reconnections), held in memory until the recording is saved.

## 13f. Vehicle and readiness

To check **Oxygen sensor locations**, use **Read information**. The app lists the banks and sensors reported by the ECU in PID 13 when available. For PID 87 manifold pressure, look for **MAP A** or **MAP B** under **Live dashboard → Choose parameters**. The app shows each channel according to the availability reported by the ECU.

On the **Vehicle & readiness** screen, readiness is read when the screen opens and starts with a summary: **ready for inspection**, **not yet** (with the missing tests and what to do) or **not ready** (warning light or codes). It is an indication; each inspection has its own rules. **Read information** shows the VIN and what it tells (manufacturer, country, model year), the adapter, the protocol, the battery voltage and what is in [§13a](#13a-obd-standard-fuel-and-vin). **Read readiness** shows the **check engine light** (on or off), how many confirmed codes there are and the **readiness monitors**: the self-tests the control unit runs on the emission systems (catalytic converter, oxygen sensors, EGR...). They become **incomplete** after the codes are cleared or the battery is disconnected, and go back to **complete** after a few days of normal driving. Vehicle inspections usually require them to be complete; when buying a used car, many incomplete ones may mean the codes were cleared recently.

## 13g. AT terminal

The terminal waits for one reply at a time. You can type your next command while waiting. Submit it once the buttons are available.

For advanced users: the **AT terminal** screen sends commands straight to the adapter (e.g. `ATRV` for the voltage, `010C` for the engine speed) and shows the raw answer. **Quick commands** has the most useful ones. In Private mode, **Copy conversation** hides recognized identifiers and VIN replies. Review the text before sharing it. Pause live reading to see only your commands. Commands that would write to the car or to the adapter's memory are refused with an explanation. If a command changes the adapter's setup (e.g. `ATZ`, `ATH1`, `ATSH`), live reading waits, and when you leave the screen the program sets the adapter up again; if it cannot (car off), it warns you, and **Try again** on the Connection screen does it again.

## 13h. Glossary

The **Glossary** screen explains each parameter (what it is, unit and typical values), the technical terms and the readiness monitors. Type in the search box to filter. The same short explanation shows up when you hover over a value on the Dashboard and other screens.

## 14. Read-only (safety)

The program never writes anything to the car's control units. The manufacturer parameters also only read (services 21 and 22). In the **AT terminal**, commands that would write to the car or to the adapter's memory are refused with an explanation. **Clear codes** only works with the car stationary, the engine off, and the ignition on. The program requires complete, recent replies with both RPM and speed at zero before clearing. If it cannot confirm the vehicle is stopped, it refuses to clear. After clearing, it reads the codes again and warns if any came back, a sign that the fault is still there. *Permanent* codes only go away by themselves, after some usage cycles without the fault. In demo mode, use **Stop engine** under *Simulate faults* (Connection screen).

## Clone adapters

Most cheap adapters are ELM327 clones (they usually introduce themselves as "v1.5" or "v2.1", versions the original manufacturer never released). The program already handles the most common defects: it does not require `OK`, accepts the echo being on, waits for slow resets, repeats once requests that were lost or interrupted (`STOPPED`, `BUFFER FULL`) and carries on without the commands the clone refuses. The **Connection** screen shows "probable clone" and the list of refused commands.

### When the clone freezes

Clones usually freeze in three ways, and the program notices and fixes each one by itself:

| What happens | How the program notices | What it does |
| --- | --- | --- |
| Stops answering the car, but still answers AT commands. | 3 requests in a row with no answer (each already repeated once), or only `STOPPED` / `BUFFER FULL` / garbage. | Checks that the adapter is alive (`ATI`), restarts it (`ATZ`), configures it again and goes back to the same protocol as before (without the slow search). It takes a few seconds. |
| Restarts by itself on a voltage drop (common when the engine starts) and loses its settings. | The answer brings the start-up text (`ELM327 v1.5`) or `LV RESET`. | Configures again right away. |
| Freezes completely or the connection drops. | Not even `ATI` answers, or the port gives an error. While idle, a silent test every 10 s notices the drop. | Closes and reopens the connection (automatic reconnection). |

If the adapter answers but the car does not (ignition off), the program warns you and tries again every 5 seconds, without restarting the adapter over and over.

**If none of this helps:** unplug the adapter from the OBD socket for 10 seconds and plug it back in (this switches the adapter off and on, which is the only way to unfreeze some clones). If it freezes often: under **Advanced options**, turn off **fast reading** and increase the wait time per command; read fewer parameters at once; and, if possible, switch to an adapter with an original chip (or a good-quality clone, such as OBDLink, Vgate iCar Pro or Veepeak).

In **demo mode**, the Connection screen has **Simulate clone adapter failures**: buttons that make the virtual adapter freeze, restart, hang or lose Bluetooth, so you can see the recovery working. The demo uses the **Default** profile, created clean when it starts and removed when it ends; what you change there never reaches your car's profile. The virtual car **leaves no trace**: trips and monthly totals, trip meters A/B, fuel calibration, the profile's VIN, unified history, Developer Mode, the 0–100 and pre-purchase check history all ignore its data. Readings are shown on screen. Recording, reports, recording the pre-purchase test drive, copying readings and exporting are unavailable in demo mode.

## Portable version (no install)

The file `OBD2-Scanner-...-Windows-portatil.zip` brings the program ready to use, with no installation:

1. Unzip the `.zip` into any folder, even a USB stick.
2. Open `OBD2-Scanner.exe`. Windows may show the same "unknown publisher" warning: **More info → Run anyway**.

As long as the `portable.txt` file is next to the program, the settings, profiles and results stay in the `OBD2-Scanner-dados` folder, right there; under **Settings → About** the path appears. Delete `portable.txt` to use the normal Windows folder. Recordings and reports are still saved wherever you choose.

Differences from the installer: it does not appear in the Start menu (create a shortcut if you like) and there is no uninstall, just delete the folder. The program needs **Microsoft Edge WebView2**, which already comes with Windows 10 and 11; the installer adds it by itself when it is missing, the portable version only warns and shows the link to download it. If the folder does not allow writing (for example, inside "Program Files"), the program uses the normal Windows folder.

## Uninstalling

In **Windows Settings → Apps**, choose **OBD2 Scanner → Uninstall**. The uninstaller removes the program, the shortcuts and the registry entries.

There is a **"Delete the application data"** box, unticked by default. Ticked, it deletes the local history (`historico/`), saved debug sessions and the settings the program keeps. Recordings and reports you exported yourself in other folders are **never** deleted. For the portable version just delete the folder.

## Common problems

| Symptom | What to do |
| --- | --- |
| "The adapter did not answer in time" | Wrong port or an adapter with no power. Check the COM port. Under *Advanced options*, increase the ATZ reset wait time. |
| "Adapter OK, vehicle not responding" | Turn the ignition (or the engine) on: in the first two minutes the app connects on its own. If the ignition was already on, click **Try again**: it tries each protocol one by one. On an older car (generally before 2008, ISO 9141/KWP protocols), many cheap clones lack the "K-line" circuit: switch to a good-quality adapter. |
| "The port does not exist now" | The USB cable was unplugged or the Bluetooth pairing was removed. Click **Refresh** and choose the port again (pair again if needed). |
| "The port is being used by another program" | Close other OBD apps and other windows of this program; disconnect the adapter from the phone. |
| "Windows could not reach the Bluetooth adapter" | The adapter is out of the car, the ignition is off, it is far away or connected to a phone. Classic: if it continues, remove the pairing in Windows and pair again (PIN `1234` or `0000`). |
| Bluetooth LE does not appear in the search | Check that Windows Bluetooth is on and that the adapter is not connected to a phone. No pairing is needed; if you paired before and it does not work, remove the pairing. |
| Slow readings | Select fewer parameters on the Dashboard or reduce the wait time per command. |
| Yellow bar "Restarting the adapter" or "Trying to reconnect" | Normal with clones: the program is recovering by itself. If it lasts more than a minute, unplug the adapter for 10 seconds. See *When the clone freezes*. |
| Values jumping or freezing with a clone adapter | Under *Advanced options*, turn off **fast reading** and increase the wait time per command. |
| Calculated consumption very different from the real one | Check the fuel (and, on MAP-only cars, the engine size) under **Settings → Vehicles (profiles)**. Then use the **calibration at the pump** on the trip computer (on MAF cars, inside **Advanced**). |
| A parameter disappears from the dashboard | The car stopped answering it; the program removes it automatically. |
| Notice "needs Microsoft Edge WebView2" | Install the *WebView2 Runtime* through the link in the notice, or use the installer instead of the portable version. |
| Strange data | See the **Communication log** on the Connection screen or use the **AT terminal** (e.g. `ATI`, `ATRV`, `0100`). |

## Exported files

When you stop a manual recording, the raw data is saved automatically to history (`Step 1`) and a dialog lets you pin the session (so it does not expire) or open its report. All exports (`.csv`, `.json`, and Markdown) are on each session card in **History**. Once the raw data is saved, **Exit now** leaves any remaining report and Markdown generation for the next startup. If generation fails, the card shows which step failed and offers **Retry processing**. You can still play, chart, or export the raw data.

In **Recordings & reports → History**, choose a vehicle to open reports, replay recordings, view on charts, or export CSV, JSON, Markdown analysis files, and saved debug sessions. History retains up to **30 days or 1 GiB** (excluding pinned items and the newly finished recording); a banner warns when usage hits 80% or 100% of the quota. External `.json` recordings opened through **Open external file (JSON)** stay strictly in memory without creating history folders.

History groups vehicles by VIN and by profile (or under *Unidentified* when the car reports no VIN and has no linked profile) and always shows the car's current name, even after renaming. If a VIN has no profile yet, the program asks when connecting. With **Do not save anything from this connection**, manual recording is disabled. Each item shows start, end, duration, and size, with an **Open folder** button that opens `historico/<uuid>/` in File Explorer. After saving a PDF or HTML in the report window, **Show saved file in folder** shows where it went.

History and the suggested export filename use the current name of the linked profile. For real vehicles, the readings are stored in RAM during capture and written to disk when the recording stops. If saving fails when closing the window, the samples stay in memory. Choose **Retry saving** or **Keep app open**, or confirm **Discard recording and exit** to close and lose the samples. The debug capture is optional and may be missing even when the raw data was saved. Recording is disabled in demo mode and never writes to disk. Use the app's picker to choose files on a local drive for import or export.

**Mark event:** while recording, press the red **Mark event** button (on the Dashboard and the HUD) or the **Space** key the moment you notice a jolt, a fault or a noise. In the **Charts** of an open recording, each mark appears as a dashed red line (★1, ★2...) and a button that zooms the charts in on that moment. During playback, **Next mark** jumps to 5 seconds before the event. In the CSV, the `mark` column is 1 on the first reading after each mark.

- **Copy image** (**Trouble codes** and **Charts** screens): builds a light card with the date, the codes (and the freeze frame, if read) or the charts with minimum and maximum, and copies it to the clipboard. The card omits the VIN and profile name. Sharing a recording uses its original date. Paste with **Ctrl+V** into WhatsApp, Telegram or e-mail to send to a mechanic. If Windows does not accept the copy, the image is saved as a PNG.
- **CSV for Excel (Portuguese/European)**: separator `;` and decimal comma. Opens with a double click in Brazilian Excel.
- **Standard CSV**: separator `,` and decimal point.
- **JSON**: the complete recording exported from **History**, which can be reopened in the program (**Recordings & reports → Open external file (JSON)**) or directly from **History**, keeping timeline pins and saved excerpts.
- **Markdown (`.md`)**: export in a single format (escaped TSV + summary for immediate AI reading, also from **Charts** window excerpts), filtered by the active **Privacy** setting.
- **PNG**: an image of the charts.
- **Diagnostic report**: built automatically for every recording in **History** (`report.json`) and also available for external files under **Recordings & reports → Open external file (JSON) → Open report**. The report opens on screen, with the buttons *Save PDF* (writes the file directly, wherever you choose, with the same look as the screen), *Print* (opens the Windows print window) and *Save report (HTML)*. It opens with a **Summary**: what is serious, what needs attention and how many codes there are (confirmed and pending, each counted once). Then it brings the vehicle and adapter data, a comparison of the trouble codes read at the start and end, with a note if either check is unavailable or incomplete, the freeze frame, readiness, Mode 06, the hints found over the whole trip (with the moment they appeared), charts of the main parameters with the marked events and a table with the overall average and a separate range for each engine phase when RPM identifies the phase. Recordings made in old versions also work, but without codes, readiness and Mode 06. The report also lists scanner alerts separately from codes, adjacent segments with the same sensors as a single row, the CAN source when available and any recorded performance runs. Mode 06 and readiness show when they were read. The report notes missing readings or conditions for assessing fuel mixture alongside the findings summary.

**What the recording keeps:** the parameters read (those of the Live dashboard and the extra ones chosen in the Charts) and, along with them, a diagnostic reading at the start (vehicle, trouble codes with freeze frame, readiness and Mode 06) and another at the end (codes, readiness and Mode 06: the misfire counters and catalyst test of this drive are only ready during it). The report shows the newest Mode 06. These readings only query the car, they never clear or change anything. If the car does not answer one of them, the recording continues normally and the report says what was missing.

## When a reading or a save is incomplete

- In **Diagnostics**, a service may return some codes and still be incomplete. Repeat the read with a stable connection before ruling out other codes. In a pre-purchase check, look for pending codes that became confirmed. If two control units report different VINs, check both in **Vehicle**.
- To **clear codes**, confirm on the current connection. The scanner blocks the request if engine or vehicle speed is ambiguous. After reconnecting, check the vehicle and start again.
- In **Trip**, switch back to the profile that started the trip to resume or end it. Resolve interrupted trips before starting another one. A trip outside the most recent 30 may appear as a recovery copy. Open and export that copy before deleting it. If an edit fails, check the saved value and try again.
- Cost uses the effective fuel for the trip. After trimming, check the blend and fuel consumption methods for the remaining section. Undoing a cut recalculates them.
- In **Settings**, if privacy confirmation is pending, confirm private mode again. Wait for confirmation and review the content before sharing.
- After seeking in a recording, wait for findings to be recalculated. An unavailable result leaves the assessment open. Deleting the recording also closes its linked chart.
