import { afterEach, describe, expect, it } from "vitest";
import { pidText, setLang, t } from "./i18n";
import type { RecordingReport } from "./api";
import { state } from "./store";
import { saveUnits, UNIT_PRESETS } from "./units";
import { buildReportHtml, clock } from "./views/report";

function report(over: Partial<RecordingReport> = {}): RecordingReport {
  return {
    app_version: "1.0.0",
    started_at_unix_ms: 1_700_000_000_000,
    adapter: "ELM327 v1.5 (Bluetooth)",
    protocol: "ISO 15765-4 (CAN 11/500)",
    vehicle: { vin: null, calibration_id: null, ecu_name: null },
    duration_s: 600,
    frames: 1200,
    marks: [120_000],
    events: [],
    diagnostics: [],
    stats: [{ key: "rpm", unit: "rpm", min: 780, avg: 1650, max: 4200, count: 1200 }],
    findings: [],
    charts: [{ key: "rpm", unit: "rpm", t: [0, 300, 600], v: [800, 3000, 900] }],
    ...over,
  };
}

const code = (c: string) => ({ code: c, description: "desc", system: "x", generic: true, known: true, brand: null, translated: true });

describe("diagnostic report from a recording", () => {
  it("formats times since the start", () => {
    expect(clock(0)).toBe("0:00");
    expect(clock(75)).toBe("1:15");
    expect(clock(3725)).toBe("1:02:05");
  });

  it("an old recording says what was not saved, but still has stats and charts", () => {
    const html = buildReportHtml(report(), "viagem.json", { privacy: "full" });
    expect(html).toContain("viagem.json");
    expect(html).toContain("ISO 15765-4");
    expect(html).toContain("<svg");
    expect(html).toContain("<polyline");
    // Average column and the marked event line on the chart.
    expect(html).toContain("stroke-dasharray");
    expect(html).toMatch(/1[.,]?650/);
  });

  it("a damaged recording file still gives a report", () => {
    const bad = [null, 5, { vehicle: 5 }, { vehicle: {} }, { dtcs: { stored: [null] } }, { readiness: { monitors: [null] } }, { freeze: { values: [null, 1] } }];
    expect(() => buildReportHtml(report({ diagnostics: bad as unknown as RecordingReport["diagnostics"] }))).not.toThrow();
  });

  it("shows the missing mixture input and separates startup and running ranges", () => {
    setLang("pt-BR");
    const html = buildReportHtml(report({
      mixture_evaluated: false,
      stats: [
        { key: "rpm", unit: "rpm", min: 0, max: 900, avg: 500, count: 3,
          phases: { stopped_or_starting: { min: 0, max: 200 }, running: { min: 900, max: 900 } } },
        { key: "closed_loop_b1", unit: "", min: 0, max: 1, avg: 0.6, count: 3 },
        { key: "stft_b1", unit: "%", min: 0, max: 5, avg: 2, count: 3 },
        { key: "ltft_b1", unit: "%", min: 0, max: 5, avg: 2, count: 3 },
      ],
    }));
    const summary = html.match(/<section class="findings-summary">(.+?)<\/section>/)?.[1] ?? "";
    const missing = t("report.mixtureMissing", { parameters: pidText("coolant_temp").name });
    expect(summary).toContain(missing);
    expect(summary).toContain(t("report.noFindings"));
    expect(summary.indexOf(missing)).toBeLessThan(summary.indexOf(t("report.noFindings")));
    expect(html).toContain(".findings-summary,tr{break-inside:avoid}");
    expect(html).toContain(t("report.phase.stopped_or_starting"));
    expect(html).toContain(t("report.phase.running"));
    expect(html).not.toContain(t("report.phase.unknown"));
  });

  it("labels Mode 06 at startup and readiness at the end with times from an older recording", () => {
    const mode06 = {
      mid: 1, tid: 1, uas_id: 1, value: 1, min: 0, max: 2, passed: true,
      unit: "", scaled: true,
    } as NonNullable<RecordingReport["diagnostics"][number]["mode06"]>[number];
    const readiness = { compression_ignition: false, dtc_count: 0, mil_on: false, monitors: [] };
    const html = buildReportHtml(report({
      diagnostics: [{ t_ms: 1804, mode06: [mode06], readiness }, { t_ms: 599_000, readiness }],
    }));
    expect(html).toContain(t("report.readAtEnd") + " " + t("report.readAtElapsed", { time: "9:59" }));
    expect(html).toContain(t("report.readAtStart") + " " + t("report.readAtElapsed", { time: "0:02" }));
    const onlyEnd = buildReportHtml(report({ diagnostics: [{ moment: "end", readiness }] }));
    expect(onlyEnd).toContain(t("report.readAtEnd"));
    expect(onlyEnd).not.toContain(t("report.readAtStart"));
  });

  it("shows the Mode 06 read at the end, with this drive's results, over the start one", () => {
    const test = (value: number, passed: boolean) => ({
      mid: 0xa2, tid: 0x0b, uas_id: 0x24, value, min: 0, max: 10, passed,
      unit: "", scaled: true,
    }) as NonNullable<RecordingReport["diagnostics"][number]["mode06"]>[number];
    const html = buildReportHtml(report({
      diagnostics: [
        { moment: "start", t_ms: 0, mode06: [test(1, true)] },
        { moment: "end", t_ms: 600_000, mode06: [{ ...test(0, true), completed: false }, test(25, false)] },
      ],
    }));
    const mode06 = html.slice(html.indexOf(t("mode06.title")));
    expect(mode06).toContain(t("report.readAtEnd"));
    const failed = `<b>${t("mode06.failed")}</b>`;
    const pending = t("mode06.notRun");
    expect(mode06).toContain(failed);
    expect(mode06).toContain(pending);
    expect(mode06).not.toContain(`<b>${pending}</b>`);
    expect(mode06.indexOf(failed)).toBeLessThan(mode06.indexOf(pending));
  });

  it("shows codes read at the start and those that appeared by the end", () => {
    const html = buildReportHtml(
      report({
        diagnostics: [
          { t_ms: 0, dtcs: { stored: [code("P0300")], pending: [], permanent: [] } },
          { t_ms: 600_000, dtcs: { stored: [code("P0300")], pending: [code("P0171")], permanent: [] } },
        ],
      }),
    );
    expect(html).toContain("P0300");
    expect(html).toContain("P0171");
    expect(html).toContain(t("report.newCodes"));
    expect(html).toContain(t("report.newCodesFound"));
    // P0300 was there at the start: listed once in the code lists only...
    const [lists, combined] = html.split(t("findings.dtcPatterns"));
    expect(lists.split("P0300").length - 1).toBe(1);
    // ...and the start and end codes are judged together: lean + misfire.
    expect(combined).toContain("P0171, P0300");
  });

  it("identifies a missing or partial code check without calling end codes new", () => {
    const dtcs = { stored: [code("P0300")], pending: [], permanent: [] };
    const start = { moment: "start" as const, dtcs };
    const end = { moment: "end" as const, dtcs };
    for (const [diagnostics, message] of [
      [[end], "report.codesStartUnavailable"],
      [[start], "report.codesEndUnavailable"],
      [[{ ...start, dtcs: { ...dtcs, pendingAvailable: false } }, end], "report.codesStartPartial"],
      [[start, { ...end, dtcs: { ...dtcs, storedAvailable: false } }], "report.codesEndPartial"],
    ] as const) {
      const html = buildReportHtml(report({ diagnostics: [...diagnostics] }));
      expect(html).toContain(t(message));
      expect(html).toContain("P0300");
      expect(html).not.toContain(t("report.newCodesFound"));
      expect(html).not.toContain(t("report.noNewCodes"));
    }
    const html = buildReportHtml(report({ diagnostics: [start, end] }));
    expect(html).toContain(t("report.noNewCodes"));
  });

  it("separates scanner alerts from vehicle events and includes precise runs", () => {
    const html = buildReportHtml(report({
      events: [
        { kind: "alert", code: "ltft_b1", t_ms: 1000 },
        { kind: "dtc_pending", code: "P0303", t_ms: 1500 },
        {
          kind: "performance_precise", code: "80-120", t_ms: 2000,
          performance: { state: "finished", time_ms: 7500, rate_deci_hz: 98, distance_dm: 2050 },
        },
      ],
      coverage: [{ from_s: 0, to_s: 60, keys: ["speed"], precise_frames: 1, frames: 4 }],
    }));
    expect(html).toContain(t("report.scannerAlerts"));
    expect(html).toContain(t("report.faultsNoticed"));
    expect(html).toContain("P0303");
    expect(html).toContain("80–120 km/h");
    expect(html).toContain(t("report.preciseMode"));
    expect(html).toContain(t("report.coverage"));
  });

  it("escapes text from the file", () => {
    const html = buildReportHtml(report({ adapter: "<script>x</script>" }));
    expect(html).not.toContain("<script>x");
  });

  it("a recording lists its faults and the freeze frame read at the fault", () => {
    setLang("en-US");
    const html = buildReportHtml(
      report({
        events: [{ t_ms: 120_000, kind: "dtc_stored", code: "P0302" }],
        diagnostics: [
          {
            t_ms: 121_000,
            dtcs: { stored: [code("P0302")], pending: [], permanent: [] },
            freeze: { dtc: code("P0302"), values: [{ key: "rpm", value: 2100 }] },
          },
        ],
      }),
    );
    expect(html).toContain("2:00 Code P0302 (confirmed)");
    expect(html).toContain("P0302</h3>");
  });

  it("adds executive summary, hides VIN in private mode, renders timeline snapshots, link health, correlation, and >= 3 fuel-matched baselines", () => {
    setLang("en-US");
    const htmlPrivate = buildReportHtml(
      report({
        vehicle: { vin: "9BWAB45UXRT000123", calibration_id: null, ecu_name: null },
        marks: [300_000],
        findings: [{ id: "mixture_lean", severity: "warning", values: { ltft_b1: 18 }, first_s: 100, last_s: 200, seconds: 50 }],
        stats: [
          { key: "rpm", unit: "rpm", min: 700, avg: 1800, max: 3500, count: 100 },
          { key: "ltft_b1", unit: "%", min: 5, avg: 14, max: 20, count: 100 },
        ],
        diagnostics: [{
          t_ms: 1000,
          dtcs: { stored: [code("P0171")], pending: [], permanent: [] },
          link_stats: { ok_cycles: 500, retries: 3, timeouts: 1, recoveries: 0, rate_hz: 5.2, ecu_p50_ms: { "7E8": 24 } },
        }],
      }),
      "Onix-2026.json",
      {
        privacy: "private",
        currentFuel: "ethanol",
        baselines: [
          { avgRpm: 1600, fuelType: "gasoline", dtcCount: 0, findingCount: 0 },
          { avgRpm: 1650, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
          { avgRpm: 1700, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
        ],
      },
    );
    expect(htmlPrivate).toContain(t("report.execSummary"));
    expect(htmlPrivate).not.toContain("9BWAB45UXRT000123");
    expect(htmlPrivate).not.toContain("Onix-2026.json");
    expect(htmlPrivate).toContain(t("report.timelineTitle"));
    expect(htmlPrivate).toContain(t("report.correlationTitle"));
    expect(htmlPrivate).toContain(t("report.linkHealthTitle"));
    // Only 2 ethanol baselines (gasoline baseline was skipped per P14) -> need >= 3 notice!
    expect(htmlPrivate).toContain(t("report.historyCompareNeedMore", { have: 2 }));

    const htmlFullWith3 = buildReportHtml(
      report({
        vehicle: { vin: "9BWAB45UXRT000123", calibration_id: null, ecu_name: null },
        stats: [{ key: "rpm", unit: "rpm", min: 700, avg: 1800, max: 3500, count: 100 }],
      }),
      "Onix-2026.json",
      {
        privacy: "full",
        currentFuel: "ethanol",
        baselines: [
          { avgRpm: 1500, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
          { avgRpm: 1600, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
          { avgRpm: 1700, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
        ],
      },
    );
    expect(htmlFullWith3).toContain("9BWAB45UXRT000123");
    expect(htmlFullWith3).toContain(t("report.historyCompareDesc", { count: 3 }));
  });

  it("scales temperature std_dev and delta without adding 32 F, and matches regional fuel ids", () => {
    const prevCatalog = state.catalog;
    setLang("en-US");
    saveUnits(UNIT_PRESETS.us);
    state.catalog = [{ key: "coolant_temp", pid: 0x05, unit: "°C", min: -40, max: 215, category: "engine" }];
    try {
      const html = buildReportHtml(
        report({
          stats: [
            { key: "coolant_temp", unit: "°C", min: 80, avg: 90, max: 100, std_dev: 5, p05: 81, p95: 99, count: 100 },
          ],
        }),
        "Trip.json",
        {
          privacy: "full",
          currentFuel: "us_e85",
          baselines: [
            { avgCoolantC: 85, fuelType: "ethanol", dtcCount: 0, findingCount: 0 },
            { avgCoolantC: 85, fuelType: "eu_e85", dtcCount: 0, findingCount: 0 },
            { avgCoolantC: 85, fuelType: "us_e85", dtcCount: 0, findingCount: 0 },
            { avgCoolantC: 40, fuelType: "us_regular", dtcCount: 0, findingCount: 0 },
            { avgCoolantC: 40, fuelType: "us_diesel", dtcCount: 0, findingCount: 0 },
          ],
        },
      );
      // 5 °C std_dev = 9.0 °F (never 41 °F); +5 °C delta = +9.0 °F (never +41 °F)
      expect(html).toContain("σ · 9.0 °F");
      expect(html).toContain("+9.0 °F");
      expect(html).not.toContain("41.0 °F");
      // Only the 3 ethanol baselines match us_e85 (us_regular and us_diesel excluded)
      expect(html).toContain(t("report.historyCompareDesc", { count: 3 }));
    } finally {
      state.catalog = prevCatalog;
      saveUnits(UNIT_PRESETS.br);
    }
  });

  it("splits SVG polylines across non-finite gaps instead of drawing NaN points", async () => {
    const { seriesSvg } = await import("./views/report");
    const svg = seriesSvg("RPM", [0, 1, 2, 3, 4], [1000, 1200, Number.NaN, 1400, 1500], 4, [], true);
    expect(svg).not.toContain("NaN");
    expect(svg.match(/<polyline\b/g)?.length).toBe(2);
    expect(svg.match(/<circle\b/g)?.length).toBe(4);
  });

  it("opens the summary with the serious findings, then the ones that need attention, without adapter figures", () => {
    const summary = (findings: RecordingReport["findings"], extra: Partial<RecordingReport> = {}) =>
      buildReportHtml(report({ findings, ...extra })).match(/<section class="exec-summary">(.+?)<\/section>/)?.[1] ?? "";
    const finding = (id: string, severity: "ok" | "info" | "warning" | "critical", values = {}) => ({ id, severity, values, first_s: 1, last_s: 5, seconds: 4 });
    setLang("pt-BR");
    const pt = summary([
      finding("battery_low", "info", { battery_voltage: 12.1 }),
      finding("mixture_lean_b1", "warning", { value: 15 }),
      finding("coolant_overheat", "critical", { value: 118 }),
    ]);
    expect(pt).toContain("118");
    expect(pt.indexOf(t("report.severity.critical"))).toBeLessThan(pt.indexOf(t("report.severity.warning")));
    expect(pt.match(/<li>/g)).toHaveLength(2);
    expect(pt).not.toMatch(/timeout|ciclos\/s/);

    setLang("en-US");
    const calm = summary([finding("battery_low", "ok")]);
    expect(calm).toContain(t("report.execFindingsNone"));
    expect(calm).not.toContain(t("report.severity.warning"));
    expect(summary([], { frames: 0 })).toContain(t("report.noReadings"));
    setLang("pt-BR");
  });
});

describe("economy statistics in L/100 km", () => {
  const kmL = { key: "calc_economy", unit: "km/L", min: 10, avg: 10.5, max: 11, std_dev: 0.5, p05: 10.05, p95: 10.95, median: 10.5, count: 2, time_avg: 10.5, covered_s: 1 };
  const l100 = { ...kmL, unit: "L/100 km", min: 100 / 11, max: 10, avg: 105 / 11, std_dev: 5 / 11, p05: 9.136364, p95: 9.954545, median: 105 / 11, time_avg: 105 / 11 };
  const render = (stat: object) => buildReportHtml(report({ stats: [stat] as never }), undefined, { privacy: "full" });
  afterEach(() => saveUnits(UNIT_PRESETS.br));

  it("uses the figures worked out per reading, in order, with the real deviation", () => {
    setLang("pt-BR");
    saveUnits({ ...UNIT_PRESETS.br, consumption: "L/100km" });
    const html = render({ ...kmL, reciprocal: l100 });
    expect(html).toContain("9,1 L/100 km – 10,0 L/100 km");
    expect(html).toContain("σ · 0,5 L/100 km");
    expect(html).not.toContain("10,0 L/100 km – 9,1 L/100 km");
    expect(html).not.toContain("200,0");
  });

  it("says the figures are unavailable rather than converting old km/L statistics", () => {
    setLang("pt-BR");
    saveUnits({ ...UNIT_PRESETS.br, consumption: "L/100km" });
    const html = render(kmL);
    expect(html).toContain(t("report.l100Unavailable"));
    expect(html).not.toContain("200,0");
  });

  it("keeps km/L unchanged", () => {
    setLang("pt-BR");
    saveUnits(UNIT_PRESETS.br);
    const html = render({ ...kmL, reciprocal: l100 });
    expect(html).toContain("10,0 km/L – 11,0 km/L");
  });
});

describe("trouble codes read only in part", () => {
  const P0301 = code("P0301");
  const snap = (moment: "start" | "end", stored: unknown[] | undefined, pending: unknown[] | undefined = []) =>
    ({ moment, dtcs: { stored, pending, permanent: [] } });
  const html = (...diagnostics: unknown[]) => {
    setLang("pt-BR");
    return buildReportHtml(report({ diagnostics: diagnostics as never }), undefined, { privacy: "full" });
  };

  it("keeps the control case: two full empty reads say no codes and no new codes", () => {
    const out = html(snap("start", []), snap("end", []));
    expect(out).toContain(t("dtc.noCodes"));
    expect(out).toContain(t("report.noNewCodes"));
    expect(out).toContain(t("report.execCodesNone"));
  });

  it("never says no codes when a list holds only damaged items", () => {
    const damaged = (moment: string) => ({ moment, dtcs: { stored: [null], pending: [{}], permanent: [7] } });
    const out = html(damaged("start"), damaged("end"));
    expect(out).not.toContain(t("dtc.noCodes"));
    expect(out).not.toContain(t("report.execCodesNone"));
    expect(out).not.toContain(t("report.noNewCodes"));
    expect(out).toContain(t("report.codesPartialRead"));
    expect(out).toContain(t("report.execCodesUnknown"));
  });

  it("shows a code without description and does not call it new when the start read lost an item", () => {
    const out = html(snap("start", [null]), snap("end", [{ code: "P0301" }]));
    expect(out).toContain("P0301");
    expect(out).toContain(t("report.codeNoDescription"));
    expect(out).not.toContain(t("report.newCodesFound"));
    expect(out).not.toContain(t("report.noNewCodes"));
    expect(out).toContain(t("report.codesStartPartial"));
  });

  it("shows the valid code of a mixed list and marks the read as partial", () => {
    const out = html(snap("start", [P0301, { description: "sem código" }, 5]), snap("end", [P0301]));
    expect(out).toContain("P0301");
    expect(out).toContain(t("report.codesPartialRead"));
    expect(out).toContain(t("report.codesStartPartial"));
    expect(out).toContain(t("report.execCodesFound", { list: t("dtc.count.confirmed", { n: 1 }) }));
  });

  it("does not infer zero from a missing list or from no read at all", () => {
    expect(html(snap("start", undefined), snap("end", []))).not.toContain(t("report.execCodesNone"));
    expect(html()).toContain(t("report.execCodesUnknown"));
  });

  it("still compares when the car supports no permanent codes, and finds a pending code that became stored", () => {
    const out = html(snap("start", [], [P0301]), snap("end", [P0301, code("P0171")], []));
    expect(out).toContain(t("report.newCodesFound"));
    expect(out).toContain("P0171");
    expect(out).toContain(t("report.codesPromoted"));
    // Pending at both reads, or already confirmed at the start: nothing was promoted.
    expect(html(snap("start", [], [P0301]), snap("end", [], [P0301]))).not.toContain(t("report.codesPromoted"));
    expect(html(snap("start", [P0301], [P0301]), snap("end", [P0301], []))).not.toContain(t("report.codesPromoted"));
  });
});

it("the summary does not hide that there are notes below", () => {
  setLang("pt-BR");
  const note = { id: "coolant_cold", severity: "info", values: {}, first_s: 0, last_s: 9, seconds: 9 } as const;
  const summary = (over: Partial<RecordingReport>) => buildReportHtml(report(over)).match(/<section class="exec-summary">(.+?)<\/section>/)![1];
  const escaped = (key: string) => t(key).replaceAll('"', "&quot;");
  expect(summary({ findings: [note] as never })).toContain(escaped("report.execFindingsInfo"));
  expect(summary({ findings: [] })).toContain(escaped("report.execFindingsNone"));
});

it("does not list automatic alerts again as marks of the person", () => {
  setLang("pt-BR");
  const events = [{ t_ms: 120_000, kind: "alert", code: "coolant_temp" }] as never;
  const row = `<th>${t("report.marks")}</th>`;
  const all = (html: string) => html.replace(/<th[^>]*>/g, "<th>");
  expect(all(buildReportHtml(report({ events })))).not.toContain(row);
  const both = all(buildReportHtml(report({ events, marks: [120_000, 300_000] })));
  expect(both).toContain(`${row}<td>5:00</td>`);
});

describe("private report", () => {
  const VIN = "9BWAB45UXRT000123";
  const SECOND = "9BGKS48U0MG123456";
  const withIds = () => report({
    vehicle: { vin: VIN, calibration_id: `CAL ${VIN}`, ecu_name: VIN },
    diagnostics: [{ moment: "start", vehicle: { identity: { vin: VIN, ecu_name: `ECM ${SECOND.slice(-8)}`, calibration_id: "12345678" } } }, { moment: "end", ecus: [{ vin: SECOND }] }] as never,
    events: [{ t_ms: 1000, kind: "note", text: "Carro do José Antônio" }] as never,
  });

  it("is the default and hides a VIN repeated in other fields, of every control unit", () => {
    setLang("pt-BR");
    const html = buildReportHtml(withIds(), "gravacao-jose.json");
    expect(html).not.toContain(VIN);
    expect(html).not.toContain(SECOND.slice(-8));
    expect(html).not.toContain("gravacao-jose.json");
    expect(html).toContain("[oculto]");
    // Technical texts stay.
    expect(html).toContain("ISO 15765-4");
    expect(html).toContain("ELM327 v1.5");
    expect(html).toContain("12345678");
  });

  it.each(["pt-BR", "en-US"] as const)("keeps make, country and year of the VIN in %s; serial and plant stay hidden", (lang) => {
    setLang(lang);
    const vin = "9BR53ZEC4T8123456";
    const vinInfo = { vin, manufacturer: "Toyota", country: "Brazil", region: "South America", model_year: 2026, serial: "123456", plant_code: "8" };
    const html = buildReportHtml(report({
      vehicle: { vin, calibration_id: "serie 123456", ecu_name: "ECM" },
      diagnostics: [{ moment: "start", vehicle: { identity: { vin }, vinInfo } }] as never,
    }));
    expect(html).toContain("Toyota");
    expect(html).toContain(lang === "pt-BR" ? "Brasil" : "Brazil");
    expect(html).toContain("2026");
    expect(html).not.toContain("123456");
  });

  it("hides the profile name with or without accents and any VIN-shaped text", () => {
    setLang("en-US");
    const r = report({ vehicle: { vin: null, calibration_id: "WVWZZZ1JZXW000001", ecu_name: "ECU of JOSE ANTONIO" } });
    const html = buildReportHtml(r, undefined, { privacy: "private", privateNames: ["José Antônio", "Ka"] });
    expect(html).not.toContain("WVWZZZ1JZXW000001");
    expect(html).not.toMatch(/jos[eé] ant[oô]nio/i);
    expect(html).toContain("[hidden]");
    // Short names are not hidden in prose (as in the AI filter).
    expect(html).toContain("ECU of [hidden]");
  });

  it.each(["pt-BR", "en-US", "en-GB"] as const)("limits adapter metadata in %s, including the summary", lang => {
    setLang(lang);
    const r = report({ adapter: "ELM327 (BLE ABC1D23 DeviceZZ)", protocol: "ISO-9141",
      vehicle: { vin: VIN, ecu_name: "P0171 XYZ-1234 C:\\Users\\SyntheticUser\\test", calibration_id: null } });
    const html = buildReportHtml(r);
    expect(html).not.toMatch(/DeviceZZ|ABC1D23|XYZ-1234|SyntheticUser/);
    expect(html).toContain("BLE");
    expect(html).toContain("ISO-9141");
    expect(html).toContain("P0171");
    expect(buildReportHtml(r, undefined, { privacy: "full" })).toContain(r.adapter);
  });

  it("keeps everything in Full, only when chosen", () => {
    setLang("pt-BR");
    const html = buildReportHtml(withIds(), "gravacao-jose.json", { privacy: "full", privateNames: ["José Antônio"] });
    expect(html).toContain(VIN);
    expect(html).toContain("gravacao-jose.json");
    expect(html).not.toContain("[oculto]");
  });

  it("never touches tags or attributes", () => {
    const html = buildReportHtml(report(), undefined, { privacy: "private", privateNames: ["polyline"] });
    expect(html).toContain("<polyline");
  });
});
