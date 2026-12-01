import { beforeEach, describe, expect, it } from "vitest";
import { setLang } from "./i18n";
import { analyze, type JourneyLog } from "./journey";
import type { JourneyMeta } from "./journey-store";
import type { DriveSummary } from "./summary";
import { journeyCost, mainRows, trustNotes } from "./views/journey-report";
import { coverageNote } from "./views/drive-history";
import { fuelNote, summaryRows } from "./views/drive-summary";

const KEYS = ["speed", "rpm"];
const meta: JourneyMeta = { id: "j1", profileId: "p", name: "", note: "", startedAt: 0, fuel: "auto", fuelRegion: "br", source: "live", method: "pid", calibrated: true, distanceKm: 0, runningS: 0 };

/** One sample per second: cruising at 60 km/h, with or without a fuel flow. */
function trip(withFlow: number, withoutFlow: number): JourneyLog {
  const row = (i: number, lph: number | null) => [i, lph, 60, 1800];
  return { keys: KEYS, rows: [...Array.from({ length: withoutFlow }, (_, i) => row(i, null)), ...Array.from({ length: withFlow }, (_, i) => row(withoutFlow + i, 4))] };
}

const labelOf = (rows: [string, string, string?][], key: RegExp) => rows.find(([k]) => key.test(k))?.[1];

describe("partial fuel totals in the texts", () => {
  beforeEach(() => setLang("en-US"));

  it("shows a trip read all the time without any warning", () => {
    const a = analyze(trip(600, 0));
    expect(labelOf(mainRows(meta, a), /fuel/i)).not.toMatch(/partial|—/);
    expect(trustNotes(meta, a).join(" ")).not.toMatch(/Fuel flow was/);
  });

  it("marks litres as partial and explains it when the flow was read only in part", () => {
    const a = analyze(trip(300, 300));
    expect(labelOf(mainRows(meta, a), /fuel/i)).toMatch(/\(partial\)$/);
    expect(trustNotes(meta, a).join(" ")).toMatch(/Fuel flow was read for only 50%/);
  });

  it("shows no litres and no cost when the flow was almost never read", () => {
    const a = analyze(trip(30, 570));
    expect(labelOf(mainRows(meta, a), /fuel/i)).toBe("—");
    expect(journeyCost(meta, a)).toBeUndefined();
    expect(trustNotes(meta, a).join(" ")).toMatch(/not shown/);
  });

  it("gives the same wording in Brazilian Portuguese", () => {
    setLang("pt-BR");
    const a = analyze(trip(300, 300));
    expect(trustNotes(meta, a).join(" ")).toMatch(/só foi lido em 50% do tempo/);
  });
});

describe("partial fuel totals in the post-drive summary", () => {
  beforeEach(() => setLang("en-US"));
  const summary = (fuelTimeS: number | undefined): DriveSummary => ({
    endedAt: 0, runningS: 600, movingS: 500, idleS: 100, distanceKm: 10, fuelL: 0.7, fuelKm: 5, economyFuelL: 0.35, fuelTimeS,
    alerts: [], reason: "engine_off",
  });

  it("says nothing extra for a drive read from start to end, nor for an old record", () => {
    for (const s of [summary(600), summary(undefined)]) {
      expect(fuelNote(s)).toBe("");
      expect(summaryRows(s).find(([k]) => /fuel/i.test(k))?.[1]).not.toMatch(/partial/);
    }
  });

  it("marks litres as partial when the trip computer started halfway", () => {
    const s = summary(300);
    expect(summaryRows(s).find(([k]) => /fuel/i.test(k))?.[1]).toMatch(/\(partial\)$/);
    expect(fuelNote(s)).toMatch(/read for only 50%/);
  });

  it("never rounds the percentage up across the limits", () => {
    expect(coverageNote(946, 1000)).toMatch(/only 94%/); // 94.6% is still partial, not "95%"
    expect(coverageNote(246, 1000)).toMatch(/only 24%/);
  });
});
