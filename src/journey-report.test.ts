// @vitest-environment happy-dom
import { beforeEach, expect, it } from "vitest";
import { setLang, t } from "./i18n";
import { analyze, type JourneyLog } from "./journey";
import type { JourneyMeta } from "./journey-store";
import { saveUnits } from "./units";
import { driveHistorySection, volumeText } from "./views/drive-history";
import { buildJourneyCsv, buildJourneyReportHtml, mainRows, splitRows } from "./views/journey-report";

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
  setLang("pt-BR");
  saveUnits({ volume: "L" });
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
