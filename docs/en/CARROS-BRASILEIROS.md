# Brazilian cars: what the program knows

This document summarizes the program's database (trouble codes, manufacturers, parameters) and what changes in the
cars sold in Brazil. Everything here is read-only: the program never writes anything to the car's control unit.

## 1. Trouble codes (DTC)

| Group | What it is | How many codes | In Portuguese |
| --- | --- | --- | --- |
| P0, P2, P3 (engine and transmission) | SAE generic: same meaning in any brand | about 7,350 | almost all; the hybrid/electric car and charger ones (P0Axx to P0Fxx, P2Axx to P2Fxx) are missing and appear in English |
| U0, U3 (network between modules) | SAE generic | about 1,230 | all |
| B0 (body: airbag, comfort) | SAE generic | about 500 | all |
| C0 (chassis: brakes, ABS, steering) | SAE generic | about 750 | all |
| P1, B1, C1, U1 (manufacturer) | Each brand defines its own | tables for 11 brands (Audi, BMW, Chevrolet, Ford, Honda, Hyundai, Kia, Mazda, Nissan, Toyota, Volkswagen) | no (English) |

Total: about 9,930 generic codes (the table numbers are approximate; the Documentation screen shows the exact count).

**November 2026 review** (`tools/dtc_review.py`, checked against OBDex): about 630 codes fixed. English texts
that said "reserved" for codes that have a meaning today got the current title (U0116, P268A...); codes that
differ only by bank or sensor got the bank and sensor in the text (P0031 to P0064...); wrong translations were
rewritten (camshaft written as crankshaft in P0342 to P0394, pressure control solenoid written as shift solenoid
in P0775 to P0779...). In about 140 body and chassis codes (B0xxx, C0xxx) the sources disagree on the meaning (an
old generic list and the newer SAE list): the program shows both and warns that the meaning varies by carmaker,
instead of picking one without being sure. Six codes that were copies of another were removed: the program says
it has no description instead of showing a wrong one. Automated tests stop the two languages from telling
different stories again. A code that is not in the database still shows the affected system (engine, brakes,
network...), deduced from the structure of the code.

**Chevrolet:** the manufacturer table comes from the US GM list (DTC Database, MIT license). Many Chevrolets sold
in Brazil use GM control units with the same codes, but some models may use a different meaning; that is why the
program shows the "CHEVROLET table" label next to the text, as a reminder of where it came from.

**Known gap:** we found no open, reliable table of manufacturer-specific codes for Fiat, Renault,
Peugeot/Citroën and Jeep. Cars of these brands show the generic meaning (which holds for all of them). For
manufacturer-specific codes without a reliable description, the **Trouble codes** screen and the report show the
affected system and a warning: the program does not know the exact meaning, so it is worth searching the code
together with the make and model, checking the service manual or asking at the dealership or at a workshop
specialized in the brand (`src/dtcadvice.ts`). We did not copy paid databases.

## 2. VIN and manufacturers

- The program recognizes about 180 manufacturer codes (the first 3 characters of the VIN), focusing on the Brazilian
  factories (prefix 9…: 9BW Volkswagen, 9BG Chevrolet, 9BD Fiat, 988 Jeep/Fiat Goiana, 93Y Renault, 936 Peugeot,
  935 Citroën, 9BH Hyundai, 94D Nissan, 93H Honda, 9BR Toyota, 98M BMW, 99A Audi, 95P CAOA etc.), Brazilian trucks and
  motorcycles, Argentina, Mexico and the common origins of imported cars (Thailand, India, China, Korea, Japan, Europe).
- **Check digit:** in Brazil the 9th position of the VIN is not a check digit (it is only mandatory in North America
  and China). So the program only checks that digit on VINs from there; on a Brazilian car the line does not
  appear, instead of saying "does not match".
- The model year comes from the 10th position, which follows the same table in Brazil.

## 3. OBD standards in Brazil

The control unit reports the standard it follows through PID 1C, and the **Vehicle** screen shows it as "Declared OBD standard":

| Standard | Period (approximate) | What changes in practice |
| --- | --- | --- |
| OBDBr-1 | 2007 to 2010 (PROCONVE L4/L5) | Mostly watches for electrical faults in sensors and actuators. Many cars use their own protocol and answer little to standard requests. |
| OBDBr-2 | from 2010/2011 (PROCONVE L5/L6) | Also starts watching catalytic converter and lambda sensor efficiency and misfires, like the American OBD-II. Standard connector and protocols: the typical case for this program. |
| OBDBr-3 | PROCONVE L7 phase (from 2022) | Requirements based on the American standards and on ISO 15031, for gasoline/flex and diesel engines. |

Some cars, mainly imported ones, report the European (EOBD) or American (OBD-II) standard: everything works the same.

PROCONVE phases for light vehicles: L6 from 2014 to 2015, L7 from 2022 (postponed until mid-2022 by the parts
shortage), L8 from 2025, with average targets per manufacturer until 2029/2031.

## 4. Flex fuel and ethanol

- The standard has no "flex" code in PID 51 (fuel type). A flex car can appear as gasoline, ethanol or
  bi-fuel; the **Vehicle** screen shows what the control unit says, with this explanation.
- Ethanol content reported by the control unit (PID 52) appears on the **Dashboard** when available. In **automatic flex** mode, the calculation uses that reading. In Brazil, the estimate accounts for anhydrous ethanol in gasoline and hydrous ethanol sold at the pump.
- The consumption calculation uses Brazil's current blends (gasoline E32, premium E25, hydrous ethanol, diesel B15):
  see `src/fuels.ts`. The list of fuels follows the language (the USA and Europe/UK have their own blends) and the
  percentages need to be checked from time to time.
- The standard fuel flow reading (`01 5E`) takes priority for fuel use. Manufacturer fuel flow signals in the pilot catalog still need validation before they can be used in the calculation.

## 5. Live parameters (PIDs)

The catalog has more than 120 Mode 01 readings (SAE J1979 standard), including additional temperature, turbocharger,
particulate filter, diesel exhaust fluid and traction battery channels. The dashboard uses the vehicle's support flags.

In **Live dashboard → Troubleshoot a problem**, each option depends on the signals confirmed on connection. For example, a catalyst efficiency panel requires an upstream and a downstream oxygen sensor on the same bank. The carmaker catalog may offer additional data under **Choose parameters**.

### Manufacturer parameters (pilot)

Some models also have the carmaker's own readings (Mode 21/22), such as oil temperature, gear engaged,
transmission temperature and battery state. The catalog combines data from the open OBDb database (CC BY-SA 4.0)
and project tests on cars sold in Brazil.

| Model | Parameters | Verified in some year |
| --- | --- | --- |
| Peugeot 208 | 265 | 255 (confirmed on a 2021) |
| Jeep Renegade | 16 | 12 (most of the Renegade's data needs a diagnostic session and was left out) |
| Honda HR-V | 93 | 85 |
| Honda Civic | 227 | 204 |
| Toyota Yaris | 701 | 517 |
| Toyota Corolla | 1,031 | 577 (includes the hybrid) |
| Toyota RAV4 Hybrid XA50 (A25A-FXS) | 9 | 9 (2023 and 2025 samples) |
| Chevrolet Onix (Brazil) | 22 | 13 (verified on a 2022 Onix; the other 9 are experimental) |
| Ford Ranger | 215 | 153 (not verified for 2005 to 2018, another generation) |
| Mitsubishi L200 Triton | 200 | 126 |

How it works: in **Live dashboard → Choose parameters → Manufacturer parameters**, choose the model (the VIN
suggests the brand). **Check manufacturer parameters** queries the groups defined for that model. The ones that respond
appear in the main list. **Show experimental parameters** includes groups marked experimental in the catalog in
the check. It only works on cars with the CAN protocol. The decoder was checked against the
roughly 46 thousand responses recorded in OBDb's own tests.

For the RAV4 Hybrid XA50, the catalog requires model year 2023 or 2025 from the VIN. It includes engine oil pressure, individual wheel speeds and readings from the traction and 12 V batteries. See [Sources and licenses](CREDITOS.md) for the vehicles and captures.

Cautions:

- "Verified" means confirmed on a real car, which may be from another country or have another engine (OBDb's Renegade
  is a diesel, for example). Compare with a value you know before trusting it.
- Only read requests (services 21 and 22) sent straight to a control unit are included. Requests that require opening a
  diagnostic session were left out, so the program keeps on only reading.
- Each manufacturer parameter is one more request per cycle, so choosing many makes the reading slower.
- Still no data in OBDb: Fiat (Strada, Argo, Mobi, Toro, Cronos), Chevrolet Onix and Montana, VW Nivus, Renault
  Kwid, Ford Ka, Citroën C3. VW Polo, Virtus and T-Cross, Renault, Nissan and Hyundai HB20 have data, but almost all
  of it unverified; they may be added later.
- OBDb asks anyone launching a product with this data to tell them first (support@clutch.engineering).

### Onix, Onix Plus and Tracker 1.0 Turbo Flex

The workshop guides studied cover the **2020–2021 Onix Plus 1.0 Turbo** with port fuel injection and the
**Bosch/GMPT-E64** controller. The Simplo manual also lists the E64 for the 2020–2024 Onix and Onix Plus
1.0 turbo and for the 2021–2024 Tracker 1.0 turbo. Model year, engine and controller version help identify the application.

- **Turbo:** on the Onix Plus studied, one sensor monitors pressure at the intercooler outlet, before the throttle.
  MAP measures pressure in the intake manifold, after the throttle. Compare them as separate readings in
  **Intake and turbo** on the Dashboard and **Turbo** in Charts. MAP can come from PID `010B` or channels A and B of PID `0187`, which the 2022 Onix ECU advertised.
  To get manifold pressure relative to the atmosphere, subtract barometric pressure (`0133`) from MAP.
  Compare commanded and actual pressure for the same channel of PID `0170` where available.
- **Injection:** the ethanol content sensor sends a signal to the engine controller and the fuel system has a
  supply pressure sensor. **Fuel and injection** on the Dashboard and **Mixture (fuel)** in Charts show ethanol content
  (`0152`) and fuel supply pressure (`010A`) when the car reports each reading over OBD-II.
- **Connection:** these Onix and Tracker generations use CAN FD for advanced diagnostics. Standard readings
  shown by an ELM327 confirm communication for those readings. Access to additional modules and signals depends
  on the interface and protocol. The following readings were tested directly on a Brazilian 2022 Onix.

- **Engine oil:** the **Chevrolet Onix (Brasil)** profile offers the engine control unit's oil temperature (`22 005C`)
  when the VIN indicates model year 2022. It matched `22 1154` before startup, after shutdown and after a drive,
  from 23 to 81 °C. In the test, the control unit replied over 29-bit CAN through the ELM327. Select the profile and
  check manufacturer parameters on the connected car.
- **Readings from the discovery trip (2026-12-09):** the [discovery tool](DESCOBERTA-PIDS.md) recorded the 2022 Onix
  in four states (cold key-on, cold start, normal drive, hot idle). Added as **verified**, because they matched the
  standard PIDs or the dashboard: ignition voltage (`22 1141`), time since start (`22 11A1`), current gear
  (`22 3201`), fuel flow (`22 009D`), remaining oil life (`22 4DC0`, 85 % as on the dashboard) and, after a 27-minute recording, injection time (`22 12C3`, matches intake air per RPM), desired intake pressure (`22 328A`, follows the manifold pressure) and boost above atmosphere (`22 20E3`). After a 31-minute drive with gestures, transmission temperature (`22 1940`, the transmission and engine units give the same value) and A/C refrigerant pressure (`22 1564`, it rose from 43 to 87–97 when the A/C was turned on) became verified. A further analysis of the same data added the engine's actual torque (`22 0062`, in % of the 159 Nm reference torque at `22 0063`; the power it gives is 0.93 kW per g/s of air, as the fuel energy predicts) and exhaust gas flow (`22 009E`, equal to intake air plus fuel). In two parked recordings (2026-12-11), reverse gear (`22 281F` on the transmission unit, `3F` = reverse engaged, `BF` = not in reverse, read every 1 s) matched the marks both times and became verified; P and N cannot be told apart. Demanded torque (`22 0061`) is experimental. The rest stay
  **experimental** (shown only with **Show experimental parameters**): the second transmission temperature (`22 280D`,
  on the transmission unit, every 5 s), ethanol content (`22 0052`), fuel level (`22 002F`),
  radiator fan (`22 13AF`, `FF` = low speed; `00` = off or high speed, the two cannot be told apart), air filter life (`22 36A7`) and misfire counts per cylinder (`22 1201` to `22 1203`).
  None of them raises alerts or feeds the diagnosis. `22 1154` repeats `22 005C`, and `22 000D`, `0010` and `0042`
  repeat standard PIDs, so they were left out.

See [Sources and licenses](CREDITOS.md) for the workshop guides and references on vehicle coverage and connection.

## 6. Sources

| Source | License | Use |
| --- | --- | --- |
| [OBDex](https://github.com/foerbsnavi/OBDex) | CC0-1.0 data (public domain) | English titles of ~6,250 new generic codes; the Portuguese texts were written for this project |
| [Wikibooks: WMI](https://en.wikibooks.org/wiki/Vehicle_Identification_Numbers_(VIN_codes)/World_Manufacturer_Identifier_(WMI)) | CC BY-SA 4.0 | VIN manufacturer codes and country ranges |
| [Wikipedia: OBD-II PIDs](https://en.wikipedia.org/wiki/OBD-II_PIDs) | CC BY-SA 4.0 | tables for PIDs 1C (standards, including OBDBr-1/2/3) and 51 (fuel) |
| [TransportPolicy.net](https://www.transportpolicy.net/standard/brazil-light-duty-emissions/) and [DieselNet](https://dieselnet.com/standards/br/ld.php) | consulted | dates of PROCONVE and of the OBDBr-3 standard (IN IBAMA 23/2020) |
| [OBDb](https://github.com/OBDb) | CC BY-SA 4.0 | manufacturer parameters (Mode 21/22) for 8 models; names translated into Portuguese in this project |
| pyOBD, AndrOBD, Libre Diagnostic | GPL/AGPL | earlier base (see `docs/CREDITOS.md`) |
