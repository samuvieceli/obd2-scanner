// @vitest-environment happy-dom
import { beforeEach, expect, it } from "vitest";
import { setLang, t } from "./i18n";
import { analyze, type JourneyLog } from "./journey";
import type { JourneyMeta } from "./journey-store";
import { addDrive, clearDrives } from "./drives";
import { newProfile, prefs, profile, savePrefs } from "./prefs";
import { setExportPrivacy } from "./privacy";
import { emit, state } from "./store";
import { saveUnits } from "./units";
import { driveHistorySection, volumeText } from "./views/drive-history";
import { buildJourneyCsv, buildJourneyReportHtml, cardLines, mainRows, splitRows } from "./views/journey-report";

const meta: JourneyMeta = {
  id: "trip", profileId: "test", name: "", note: "", startedAt: 0,
  fuel: "auto", source: "live", method: "pid", calibrated: true, distanceKm: 0, runningS: 0,
};

function trip(fuel: number | null, seconds: number): JourneyLog {
  return {
    keys: ["speed", "rpm"],
    rows: Array.from({ length: seconds + 1 }, (_, i) => [i, fuel, 36, 1800]),
  };
}

beforeEach(() => {
  document.body.innerHTML = "";
  setLang("pt-BR");
  setExportPrivacy("private");
  saveUnits({ volume: "L" });
  state.connection = "disconnected";
  state.adapter = null;
  state.carSave = "pending";
  clearDrives(profile().id);
});

it("distinguishes missing readings, a short trip and a calculated economy in the screen and report", () => {
  for (const [log, expected] of [
    [trip(null, 65), t("journey.facts.economyMissing")],
    [trip(2, 65), t("journey.facts.economyMinimum")],
    [trip(0, 65), t("journey.facts.economyMinimum")],
    [trip(2, 180), "18,0 km/L"],
  ] as const) {
    const data = analyze(log);
    expect(mainRows(meta, data)).toContainEqual([t("journey.facts.economy"), expected]);
    expect(buildJourneyReportHtml(meta, data, log, "test")).toContain(expected);
  }
});

it("displays tiny positive volumes in either unit while keeping zero, no reading and CSV data distinct", () => {
  const log = trip(2, 65);
  const data = analyze(log);
  const csv = buildJourneyCsv(meta, log);
  const notRead = analyze(trip(null, 65));
  expect(volumeText(0)).toBe("0,0 L");
  expect(splitRows(notRead)[1][3]).toBe("—");
  expect(splitRows(data)[1][3]).toBe("< 0,1 L (100%)");
  expect(buildJourneyReportHtml(meta, data, log, "test")).toContain("&lt; 0,1 L (100%)");

  saveUnits({ volume: "gal" });
  expect(volumeText(0)).toBe("0,0 gal");
  expect(splitRows(data)[1][3]).toBe("< 0,1 gal (100%)");
  expect(buildJourneyReportHtml(meta, data, log, "test")).toContain("&lt; 0,1 gal (100%)");
  expect(buildJourneyCsv(meta, log)).toBe(csv);
});

it("explains why the automatic summary area can be empty with the trip computer off", () => {
  const history = driveHistorySection();
  expect(history.textContent).toContain("Resumos automáticos de viagem");
  expect(history.textContent).toContain(t("history.computerOff"));
  expect(history.textContent).toContain(t("history.empty"));
});

it("hides trip name and note in private mode and includes them in full mode", () => {
  const named: JourneyMeta = {
    ...meta,
    startedAt: 1_700_000_000_000,
    name: "Casa do João - Placa ABC1D23",
    note: "Observação pessoal sigilosa",
  };
  const log = trip(2, 180);
  const data = analyze(log);

  setExportPrivacy("private");
  const privateHtml = buildJourneyReportHtml(named, data, log, "test");
  expect(privateHtml).not.toContain("Casa do João");
  expect(privateHtml).not.toContain("Observação pessoal sigilosa");
  expect(cardLines(named, data).title).not.toContain("Casa do João");

  setExportPrivacy("full");
  const fullHtml = buildJourneyReportHtml(named, data, log, "test");
  expect(fullHtml).toContain("Casa do João - Placa ABC1D23");
  expect(fullHtml).toContain("Observação pessoal sigilosa");
  expect(cardLines(named, data).title).toContain("Casa do João - Placa ABC1D23");
});

it("uses confirmSheet to clear automatic drives, blocks mutation when notSaving, and refreshes on trip event", async () => {
  const offs: (() => void)[] = [];
  const p = profile();
  addDrive({
    profileId: p.id,
    endedAt: Date.now() - 10_000,
    runningS: 300,
    movingS: 270,
    idleS: 30,
    distanceKm: 12,
    fuelL: 1.0,
    fuel: "gasoline",
    alerts: [],
    reason: "engine_off",
  });
  const el = driveHistorySection(offs);
  document.body.append(el);
  try {
    const before = prefs();
    const other = newProfile("Other car", "other");
    savePrefs({ profiles: [...before.profiles, other], activeProfile: other.id });
    emit("profile");
    expect(el.querySelector("h2")?.textContent).toContain(other.name);
    expect(el.textContent).toContain(t("history.empty"));
    savePrefs(before);
    emit("profile");
    expect(el.querySelector("h2")?.textContent).toContain(p.name);
    const clearBtn = [...el.querySelectorAll("button")].find((b) => b.textContent === t("history.clear"))!;
    expect(clearBtn.disabled).toBe(false);
    // Cancel in confirmSheet keeps the drive
    clearBtn.click();
    const dlg = document.querySelector("dialog");
    expect(dlg).not.toBeNull();
    const cancelBtn = [...dlg!.querySelectorAll("button")].find((b) => b.textContent === t("common.cancel"))!;
    cancelBtn.click();
    await Promise.resolve();
    expect(el.textContent).not.toContain(t("history.empty"));

    // Negative case: when notSaving() is active, clear and delete buttons are disabled
    state.connection = "connected";
    state.carSave = "off";
    emit("car-save");
    const lockedClear = [...el.querySelectorAll("button")].find((b) => b.textContent === t("history.clear"))!;
    expect(lockedClear.disabled).toBe(true);

    // Positive case: disconnect -> saving allowed -> confirm clears all drives
    state.connection = "disconnected";
    emit("connection");
    const activeClear = [...el.querySelectorAll("button")].find((b) => b.textContent === t("history.clear"))!;
    expect(activeClear.disabled).toBe(false);
    activeClear.click();
    const dlg2 = document.querySelector("dialog")!;
    const okBtn = [...dlg2.querySelectorAll("button")].find((b) => b.textContent === t("history.clear"))!;
    okBtn.click();
    await new Promise((r) => setTimeout(r, 0));
    expect(el.textContent).toContain(t("history.empty"));

    // Adding a drive and emitting "trip" refreshes the list automatically
    addDrive({
      profileId: p.id,
      endedAt: Date.now(),
      runningS: 400,
      movingS: 380,
      idleS: 20,
      distanceKm: 18,
      fuelL: 1.5,
      fuel: "gasoline",
      alerts: [],
      reason: "engine_off",
    });
    emit("trip");
    expect(el.textContent).not.toContain(t("history.empty"));
  } finally {
    offs.forEach((f) => f());
    clearDrives(p.id);
  }
});

it("preserves the sampling clock in the CSV after a wall-clock adjustment", () => {
  const csv = buildJourneyCsv({ ...meta, clockChanges: [{atS: 2, offsetMs: 3600000}] }, trip(1, 2));
  expect(csv).toContain(new Date(1000).toLocaleTimeString("pt-BR"));
  expect(csv).toContain(new Date(3602000).toLocaleTimeString("pt-BR"));
});

it("the spreadsheet says the unit of the fuel column", () => {
  setLang("pt-BR");
  const header = buildJourneyCsv(meta, trip(2, 10)).split("\n")[0];
  expect(header.split(";")[2]).toMatch(/ \(L\/h\)$/);
});
