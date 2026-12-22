// Builds a standalone HTML diagnostic report (can be printed to PDF) from a
// recording: what was saved with it (vehicle, trouble codes, readiness,
// Mode 06) and what happened along the trip (minimum, average and maximum
// of each parameter, findings, charts of the main parameters).
import { fmtNum, getLang, msgs, pidText, t } from "../i18n";
import { compareMode06, mode06Result } from "../mode06";
import { escapeHtml as e, decimalsFor, displayValue, fmtValue, unitOf } from "../ui";
import { countCodes } from "../dtc-count";
import { dtcPatterns } from "../dtcpatterns";
import { findingCausesHtml, findingText } from "./findings";
import { fmtTest, monitorName, testName } from "./diagnostics";
import type { AutoEvent, DiagnosticSnapshot, DtcInfo, RecordedEvent, RecordingReport } from "../api";
import type { HistoryBaseline } from "../history";
import { makerInfoAdvice, needsMakerInfo } from "../dtcadvice";
import { eventLabel } from "../recording-events";
import { canAddress, units } from "../units";
import { hideInHtml, privateAdapter, privateTextFilter } from "../privacy";
import { FUELS, isDieselFuel, migrateFuel } from "../fuels";
import { PERF_TESTS } from "../perf";
import { fmtDistance, testLabel } from "./performance";

/** "m:ss" (or "h:mm:ss") since the start of the recording. */
export function clock(s: number): string {
  const total = Math.max(0, Math.round(s));
  const hh = Math.floor(total / 3600);
  const mm = Math.floor((total % 3600) / 60);
  const ss = String(total % 60).padStart(2, "0");
  return hh ? `${hh}:${String(mm).padStart(2, "0")}:${ss}` : `${mm}:${ss}`;
}

function newest<K extends keyof DiagnosticSnapshot>(list: DiagnosticSnapshot[], part: K) {
  for (let i = list.length - 1; i >= 0; i--) if (list[i][part] != null) return list[i];
  return null;
}

function readWhen(snap: DiagnosticSnapshot, legacyMoment?: DiagnosticSnapshot["moment"]): string {
  const moment = snap.moment ?? legacyMoment;
  const phase = moment ? t(moment === "start" ? "report.readAtStart" : "report.readAtEnd") : "";
  const time = typeof snap.t_ms === "number" && Number.isFinite(snap.t_ms) && snap.t_ms >= 0
    ? t("report.readAtElapsed", { time: clock(snap.t_ms / 1000) })
    : "";
  const when = [phase, time].filter(Boolean).join(" ");
  return when ? "<p class=\"muted\">" + e(when) + "</p>" : "";
}

type CodeGroup = "stored" | "pending" | "permanent";
type Codes = NonNullable<DiagnosticSnapshot["dtcs"]>;
/** Code lists that had items the report could not use (a damaged or partly saved read). */
const partialCodes = new WeakMap<Codes, Set<CodeGroup>>();

/**
 * A code as the report uses it, or null when the item has no code. A code
 * without its description or system is kept: the code itself is the finding.
 */
function cleanCode(x: unknown): DtcInfo | null {
  if (!x || typeof x !== "object" || Array.isArray(x)) return null;
  const d = x as Partial<Record<keyof DtcInfo, unknown>>;
  const code = typeof d.code === "string" ? d.code.trim() : "";
  if (!code) return null;
  return {
    code,
    description: typeof d.description === "string" && d.description.trim() ? d.description : t("report.codeNoDescription"),
    system: typeof d.system === "string" ? d.system : "",
    generic: d.generic === true,
    known: d.known === true,
    brand: typeof d.brand === "string" ? d.brand : null,
    translated: d.translated === true,
  };
}

/** Whether a group of codes was read in full: answered, and every item usable. */
function complete(codes: Codes | undefined, group: CodeGroup): boolean {
  if (!codes || partialCodes.get(codes)?.has(group)) return false;
  return group === "stored" ? !!codes.storedAvailable : group === "pending" ? !!codes.pendingAvailable : !!codes.permanentSupported;
}

/**
 * The saved reads come from the file as they are: one from an older version
 * (no permanent codes) or an edited file may lack a list. Each part keeps
 * only the shape the report uses, or is dropped ("not read").
 */
function cleanSnapshot(s: DiagnosticSnapshot): DiagnosticSnapshot {
  const isObj = (x: unknown): x is object => !!x && typeof x === "object" && !Array.isArray(x);
  const list = <T>(x: T[] | undefined): T[] => (Array.isArray(x) ? x.filter(isObj) : []);
  const out: DiagnosticSnapshot = { ...s };
  for (const k of ["vehicle", "dtcs", "freeze", "readiness"] as const) if (s[k] != null && !isObj(s[k])) delete out[k];
  if (out.vehicle && !isObj(out.vehicle.identity)) out.vehicle = { ...out.vehicle, identity: {} as NonNullable<DiagnosticSnapshot["vehicle"]>["identity"] };
  if (out.vehicle && out.vehicle.vinInfo != null && !isObj(out.vehicle.vinInfo)) out.vehicle = { ...out.vehicle, vinInfo: null };
  if (out.dtcs) {
    const raw = out.dtcs;
    const partial = new Set<CodeGroup>();
    (["stored","pending","permanent"] as const).forEach((group,i) => {
      if (raw.quality?.[i] === "partial") partial.add(group);
    });
    const codes = (group: CodeGroup) => {
      const items = raw[group] as unknown;
      if (!Array.isArray(items)) return [];
      const valid = items.map(cleanCode).filter((d): d is DtcInfo => d !== null);
      if (valid.length !== items.length) partial.add(group);
      return valid;
    };
    out.dtcs = {
      ...raw,
      storedAvailable: Array.isArray(raw.stored) && raw.storedAvailable !== false,
      pendingAvailable: Array.isArray(raw.pending) && raw.pendingAvailable !== false,
      permanentSupported: Array.isArray(raw.permanent) && raw.permanentSupported !== false,
      stored: codes("stored"),
      pending: codes("pending"),
      permanent: codes("permanent"),
    };
    if (partial.size) partialCodes.set(out.dtcs, partial);
  }
  if (out.freeze) out.freeze = { ...out.freeze, values: list(out.freeze.values) };
  if (out.readiness) out.readiness = { ...out.readiness, monitors: list(out.readiness.monitors) };
  if (s.mode06) out.mode06 = list(s.mode06).filter((x) => x && [x.value, x.min, x.max, x.mid, x.tid].every(Number.isFinite));
  return out;
}

export interface ReportOptions {
  /** Private (the default, also when unknown) hides the VINs, the file name and `privateNames` everywhere. */
  privacy?: "private" | "full";
  /** Private names to hide in every text: the owner profile's name, a plate. */
  privateNames?: (string | null | undefined)[];
  baselines?: HistoryBaseline[];
  currentFuel?: string | null;
  /** Line shown before everything else (the example: this is not a real car). */
  notice?: string;
}

function fuelCategory(fuel: string | null | undefined, ethanolPct: number | undefined): "ethanol" | "gasoline" | "diesel" | "lpg" | null {
  if (ethanolPct != null) return ethanolPct >= 50 ? "ethanol" : "gasoline";
  if (!fuel) return null;
  if (fuel === "flex_ethanol") return "ethanol";
  if (fuel === "flex_gasoline") return "gasoline";
  const normalized = migrateFuel(fuel);
  if (normalized === "auto") return null;
  if (isDieselFuel(normalized)) return "diesel";
  const slot = FUELS[normalized].slot;
  if (slot === "ethanol") return "ethanol";
  if (slot === "lpg") return "lpg";
  return "gasoline";
}

function sameFuelContext(currentFuel: string | null | undefined, ethanolPct: number | undefined, baseline: HistoryBaseline): boolean {
  const cur = fuelCategory(currentFuel, ethanolPct);
  const base = fuelCategory(baseline.fuelType, baseline.ethanolPercent ?? undefined);
  return cur !== null && base !== null && cur === base;
}

/** Opens the report with the conclusion: what is serious, what needs attention and whether the car has codes. */
function executiveSummaryHtml(r: RecordingReport, startDtcs: DiagnosticSnapshot["dtcs"], endDtcs: DiagnosticSnapshot["dtcs"]): string {
  const reads = [startDtcs, endDtcs].filter((x) => x !== undefined);
  const codes = countCodes(...reads);
  // "No codes" only when there was a read and it came in full.
  const fullRead = reads.length > 0 && reads.every((x) => complete(x, "stored") && complete(x, "pending"));
  const codesText = codes.confirmed && codes.pending ? t("report.execCodesBoth", { n: codes.confirmed, p: codes.pending })
    : codes.confirmed ? t("report.execCodesConfirmed", { n: codes.confirmed })
    : codes.pending ? t("report.execCodesPending", { p: codes.pending })
    : t(fullRead ? "report.execCodesNone" : "report.execCodesUnknown");
  const group = (severity: "critical" | "warning") => {
    const list = r.findings.filter((f) => f.severity === severity);
    return list.length
      ? `<h3 class="sev-${severity}">${e(t(`report.severity.${severity}`))}</h3><ul>${list.map((f) => `<li>${e(findingText(f))}</li>`).join("")}</ul>`
      : "";
  };
  const serious = group("critical") + group("warning");
  // Too few readings is not the same as a car without problems.
  const notes = r.findings.some((f) => f.severity === "info");
  const findings = serious || `<p>${e(t(!r.frames ? "report.noReadings" : notes ? "report.execFindingsInfo" : "report.execFindingsNone"))}</p>`;
  return `<section class="exec-summary"><h2>${e(t("report.execSummary"))}</h2>${findings}<p>${e(codesText)}</p></section>`;
}

function correlationsHtml(r: RecordingReport, startDtcs: DiagnosticSnapshot["dtcs"], endDtcs: DiagnosticSnapshot["dtcs"], linkStats: DiagnosticSnapshot["link_stats"]): string {
  const notes: string[] = [];
  const allCodes = [startDtcs, endDtcs].flatMap((s) => s ? [...s.stored, ...s.pending, ...s.permanent].map((c) => c.code) : []);
  const hasTrimFinding = r.findings.some((f) => f.id.startsWith("mixture_") || f.id.includes("trim") || f.id.includes("o2_"));
  const hasCombustionDtc = allCodes.some((c) => /^(P017|P030|P042|P013)/.test(c));
  if (hasTrimFinding && hasCombustionDtc) notes.push(t("report.correlationTrimDtc"));

  const hasVoltageFinding = r.findings.some((f) => f.id.includes("battery") || f.id.includes("voltage"));
  const hasLinkIssues = !!linkStats && (linkStats.timeouts > 2 || linkStats.recoveries > 0);
  if (hasVoltageFinding && hasLinkIssues) notes.push(t("report.correlationElectricalLink"));

  const hasThermalFinding = r.findings.some((f) => f.id.includes("coolant") || f.id.includes("thermostat") || f.id.includes("heat"));
  if (hasThermalFinding && hasTrimFinding) notes.push(t("report.correlationThermalTrim"));

  if (!notes.length) return "";
  return `<h2>${e(t("report.correlationTitle"))}</h2><ul>${notes.map((n) => `<li>${e(n)}</li>`).join("")}</ul>`;
}

/** Marks the person made: the recorder also marks the time of every automatic event. */
function personMarks(r: RecordingReport): number[] {
  const automatic = (r.events ?? []).filter((ev) => ev.kind !== "manual" && !("performance" in ev)).map((ev) => ev.t_ms);
  return r.marks.filter((ms) => {
    const i = automatic.indexOf(ms);
    if (i >= 0) automatic.splice(i, 1);
    return i < 0;
  });
}

function timelineSnapshotsHtml(r: RecordingReport, faults: AutoEvent[], alerts: AutoEvent[]): string {
  if (!r.charts.length) return "";
  const items: { tMs: number; label: string }[] = [
    ...faults.map((ev) => ({ tMs: ev.t_ms, label: eventLabel(ev) })),
    ...alerts.map((ev) => ({ tMs: ev.t_ms, label: eventLabel(ev) })),
    ...personMarks(r).map((tMs) => ({ tMs, label: t("report.marks") })),
  ].filter((item) => Number.isFinite(item.tMs)).sort((a, b) => a.tMs - b.tMs).slice(0, 20);
  if (!items.length) return "";

  const rows = items.map((item) => {
    const targetS = item.tMs / 1000;
    const readings: string[] = [];
    for (const c of r.charts) {
      let bestIdx = -1;
      let bestDist = Infinity;
      for (let i = 0; i < c.t.length; i++) {
        if (!Number.isFinite(c.t[i]) || !Number.isFinite(c.v[i])) continue;
        const d = Math.abs(c.t[i] - targetS);
        if (d <= 5.0 && d < bestDist) {
          bestDist = d;
          bestIdx = i;
        }
      }
      if (bestIdx >= 0) {
        const u = unitOf(c.key);
        readings.push(`${pidText(c.key).short}: ${fmtValue(c.key, c.v[bestIdx])}${u ? ` ${u}` : ""}`);
      }
    }
    return `<tr><td>${e(clock(targetS))}</td><td>${e(item.label)}</td><td>${e(readings.join(" · ") || "—")}</td></tr>`;
  }).join("");
  return `<h2>${e(t("report.timelineTitle"))}</h2><table><tr><th>${e(t("report.timelineWhen"))}</th><th>${e(t("report.timelineEvent"))}</th><th>${e(t("report.timelineReadings"))}</th></tr>${rows}</table>`;
}

function historicalComparisonHtml(r: RecordingReport, opts?: ReportOptions): string {
  const baselines = opts?.baselines;
  if (!baselines || !baselines.length) return "";
  const curEth = r.stats.find((s) => s.key === "ethanol_percent");
  const curEthAvg = curEth ? (curEth.time_avg ?? curEth.avg) : undefined;
  if (fuelCategory(opts.currentFuel, curEthAvg) === null) {
    return `<h2>${e(t("report.historyCompareTitle"))}</h2><p class="muted">${e(t("report.historyCompareUnknownFuel"))}</p>`;
  }
  const compatible = baselines.filter((b) => sameFuelContext(opts.currentFuel, curEthAvg, b));
  if (compatible.length < 3) {
    return `<h2>${e(t("report.historyCompareTitle"))}</h2><p class="muted">${e(t("report.historyCompareNeedMore", { have: compatible.length }))}</p>`;
  }
  const metrics: [string, string, (b: HistoryBaseline) => number | null | undefined][] = [
    ["rpm", "rpm", (b) => b.avgRpm],
    ["coolant_temp", "coolant_temp", (b) => b.avgCoolantC],
    ["stft_b1", "stft_b1", (b) => b.avgStftB1],
    ["ltft_b1", "ltft_b1", (b) => b.avgLtftB1],
    ["battery_voltage", "battery_voltage", (b) => b.avgBatteryV],
    ["speed", "speed", (b) => b.avgSpeedKmh],
  ];
  const rows: string[] = [];
  for (const [statKey, pidKey, getter] of metrics) {
    const curStat = r.stats.find((s) => s.key === statKey);
    if (!curStat) continue;
    const curVal = curStat.time_avg ?? curStat.avg;
    const vals = compatible.map(getter).filter((v): v is number => typeof v === "number" && Number.isFinite(v));
    if (vals.length < 3) continue;
    const prevAvg = vals.reduce((a, b) => a + b, 0) / vals.length;
    const delta = curVal - prevAvg;
    const u = unitOf(pidKey);
    const fmt = (x: number) => `${fmtValue(pidKey, x)}${u ? ` ${u}` : ""}`;
    const fmtDelta = (x: number) => {
      const scaled = displayValue(pidKey, x) - displayValue(pidKey, 0);
      const sign = scaled > 0 ? "+" : "";
      return `${sign}${fmtNum(scaled, Math.max(1, decimalsFor(pidKey)))}${u ? ` ${u}` : ""}`;
    };
    rows.push(`<tr><th>${e(pidText(pidKey).name)}</th><td>${e(fmt(curVal))}</td><td>${e(fmt(prevAvg))}</td><td>${e(fmtDelta(delta))}</td></tr>`);
  }
  if (!rows.length) return "";
  return `<h2>${e(t("report.historyCompareTitle"))}</h2><p class="muted">${e(t("report.historyCompareDesc", { count: compatible.length }))}</p><table><tr><th>${e(t("report.historyCompareParam"))}</th><th>${e(t("report.historyCompareCurrent"))}</th><th>${e(t("report.historyCompareAvg"))}</th><th>${e(t("report.historyCompareDelta"))}</th></tr>${rows.join("")}</table>`;
}

export function buildReportHtml(r: RecordingReport, name?: string, opts?: ReportOptions): string {
  const lang = getLang();
  // Full only when chosen: an unknown choice stays on the safe side.
  const privacy = opts?.privacy === "full" ? "full" : "private";
  if (privacy === "private") r = { ...r, adapter: privateAdapter(r.adapter) };
  const diag = (Array.isArray(r.diagnostics) ? r.diagnostics : []).filter((d) => d && typeof d === "object").map(cleanSnapshot);
  const first = diag[0] ?? {};
  const lastSnap = diag.at(-1);
  const startDtcs = (diag.find((snap) => snap.moment === "start") ?? (first.moment === undefined ? first : undefined))?.dtcs;
  const endDtcs = (diag.find((snap) => snap.moment === "end") ??
    (diag.length > 1 && lastSnap?.moment === undefined ? lastSnap : undefined))?.dtcs;
  const linkStats = newest(diag, "link_stats")?.link_stats;
  const parts: string[] = [];
  // Recordings from earlier versions (or reads the car did not answer).
  const notSaved = `<p class="muted">${e(t(diag.length ? "report.notRead" : "report.notSaved"))}</p>`;

  if (opts?.notice) parts.push(`<p><b>${e(opts.notice)}</b></p>`);

  // Executive summary
  parts.push(executiveSummaryHtml(r, startDtcs, endDtcs));

  // Recording
  const started = r.started_at_unix_ms ? new Date(r.started_at_unix_ms).toLocaleString(lang) : "—";
  const recRows: [string, string][] = [];
  if (name && privacy === "full") recRows.push([t("report.file"), name]);
  recRows.push(
    [t("report.startedAt"), started],
    [t("report.duration"), clock(r.duration_s)],
    [t("report.readings"), fmtNum(r.frames, 0)],
  );
  const faults = (r.events ?? []).filter((event): event is AutoEvent => event.kind !== "alert" && !("performance" in event));
  const alerts = (r.events ?? []).filter((event): event is AutoEvent => event.kind === "alert");
  const eventText = (list: typeof faults) => list.map((ev) => `${clock(ev.t_ms / 1000)} ${eventLabel(ev)}`).join(" · ");
  if (faults.length) recRows.push([t("report.faultsNoticed"), eventText(faults)]);
  if (alerts.length) recRows.push([t("report.scannerAlerts"), eventText(alerts)]);
  const marks = personMarks(r);
  if (marks.length) recRows.push([t("report.marks"), marks.map((m) => clock(m / 1000)).join(", ")]);
  parts.push(`<h2>${e(t("report.recording"))}</h2>`, table(recRows));

  // Vehicle and adapter (respecting Private mode VIN hiding)
  const v = first.vehicle;
  const rows: [string, string][] = [];
  const vin = privacy === "full" ? (v?.vinInfo?.vin ?? r.vehicle.vin) : null;
  if (vin) rows.push([t("vehicle.vin"), vin]);
  if (v?.vinInfo?.manufacturer) rows.push([t("vehicle.manufacturer"), v.vinInfo.manufacturer]);
  if (v?.vinInfo?.model_year) rows.push([t("vehicle.modelYear"), String(v.vinInfo.model_year)]);
  if (v?.vinInfo?.country) rows.push([t("vehicle.country"), (msgs().places as Record<string, string>)[v.vinInfo.country] ?? v.vinInfo.country]);
  const cal = v?.identity.calibration_id ?? r.vehicle.calibration_id;
  if (cal) rows.push([t("vehicle.calibration"), cal]);
  const ecu = v?.identity.ecu_name ?? r.vehicle.ecu_name;
  if (ecu) rows.push([t("vehicle.ecuName"), ecu]);
  const ecuAddress = v?.identity.ecu_address ?? r.vehicle.ecu_address;
  if (ecuAddress != null) rows.push([t("report.source"), t("report.sourceCan", { address: canAddress(ecuAddress) })]);
  if (r.adapter.trim()) rows.push([t("vehicle.adapter"), r.adapter]);
  if (r.protocol) rows.push([t("vehicle.protocol"), r.protocol]);
  if (v?.batteryVoltage != null) rows.push([t("report.voltageAtStart"), `${fmtNum(v.batteryVoltage, 1)} V`]);
  parts.push(`<h2>${e(t("nav.vehicle"))}</h2>`, rows.length ? table(rows) : notSaved);

  // Trouble codes: as read at the start, plus any that showed up by the end.
  parts.push(`<h2>${e(t("dtc.title"))}</h2>`);
  const codeLists = (codes: NonNullable<DiagnosticSnapshot["dtcs"]>) => {
    const partial = partialCodes.get(codes);
    const list = (title: string, group: CodeGroup, available?: boolean) => {
      const items = codes[group];
      if (available === false && !partial?.has(group)) return `<div class="dtc-group"><h3>${e(title)}</h3><p>${e(t("dtc.unavailable"))}</p></div>`;
      // A damaged read never says "no codes": it shows what it could use and says it is incomplete.
      const note = partial?.has(group) ? `<p class="sev-warning">${e(t("report.codesPartialRead"))}</p>` : "";
      return `<div class="dtc-group"><h3>${e(title)} (${items.length})</h3>` +
        (items.length ? dtcList(items) : note ? "" : `<p>${e(t("dtc.noCodes"))}</p>`) + note + "</div>";
    };
    return [list(t("dtc.stored"), "stored", codes.storedAvailable),
      list(t("dtc.pending"), "pending", codes.pendingAvailable),
      list(t("dtc.permanent"), "permanent", codes.permanentSupported)];
  };
  if (startDtcs) parts.push(...codeLists(startDtcs));
  else if (!endDtcs) parts.push(notSaved);
  // What the codes say together (start and end codes combined).
  const codeReports = [startDtcs, endDtcs].filter((x) => x !== undefined);
  const patterns = dtcPatterns(
    codeReports.length
      ? { stored: codeReports.flatMap((x) => x.stored), pending: codeReports.flatMap((x) => x.pending), permanent: codeReports.flatMap((x) => x.permanent) }
      : null,
  );
  if (patterns.length) {
    parts.push(
      `<h3>${e(t("findings.dtcPatterns"))}</h3><ul>${patterns.map((f) => `<li class="sev-${f.severity}">${e(findingText(f))}${findingCausesHtml(f)}</li>`).join("")}</ul>`,
    );
  }
  // Carmaker's own codes with no reliable description: tell where to look.
  const makerCodes = [
    ...new Set(
      [startDtcs, endDtcs]
        .flatMap((r) => (r ? [...r.stored, ...r.pending, ...r.permanent] : []))
        .filter(needsMakerInfo)
        .map((d) => d.code),
    ),
  ];
  if (makerCodes.length) parts.push(`<p class="sev-warning">${e(makerInfoAdvice(makerCodes, v?.vinInfo?.manufacturer))}</p>`);
  if (endDtcs || startDtcs) {
    parts.push(`<h3>${e(t("report.newCodes"))}</h3>`);
    // Permanent codes are compared only when both reads have them in full;
    // a car that does not support them at all still compares the other groups.
    const comparePermanent = complete(startDtcs, "permanent") && complete(endDtcs, "permanent");
    const permanentMissing = (x: Codes | undefined) => !!x?.permanentSupported && !complete(x, "permanent");
    const startIncomplete = !complete(startDtcs, "stored") || !complete(startDtcs, "pending") ||
      permanentMissing(startDtcs) || (!!endDtcs?.permanentSupported && !startDtcs?.permanentSupported);
    const endIncomplete = !complete(endDtcs, "stored") || !complete(endDtcs, "pending") ||
      permanentMissing(endDtcs) || (!!startDtcs?.permanentSupported && !endDtcs?.permanentSupported);
    if (!startDtcs || !endDtcs || startIncomplete || endIncomplete) {
      if (startIncomplete) parts.push(`<p>${e(t(startDtcs ? "report.codesStartPartial" : "report.codesStartUnavailable"))}</p>`);
      if (endIncomplete) parts.push(`<p>${e(t(endDtcs ? "report.codesEndPartial" : "report.codesEndUnavailable"))}</p>`);
      if (endDtcs) parts.push(`<h3>${e(t("report.readAtEnd"))}</h3>`, ...codeLists(endDtcs));
    } else {
      const before = new Set([...startDtcs.stored, ...startDtcs.pending, ...(comparePermanent ? startDtcs.permanent : [])].map((d) => d.code));
      const seen = new Set<string>();
      const fresh = [...endDtcs.stored, ...endDtcs.pending, ...(comparePermanent ? endDtcs.permanent : [])]
        .filter((d) => !before.has(d.code) && !seen.has(d.code) && seen.add(d.code));
      parts.push(
        fresh.length ? `<p class="sev-warning">${e(t("report.newCodesFound"))}</p>${dtcList(fresh)}` : `<p>${e(t("report.noNewCodes"))}</p>`,
      );
      const wasConfirmed = new Set([...startDtcs.stored, ...startDtcs.permanent].map((d) => d.code));
      const promoted = endDtcs.stored.filter((d) => before.has(d.code) && !wasConfirmed.has(d.code));
      if (promoted.length) parts.push(`<p class="sev-warning">${e(t("report.codesPromoted"))}</p>${dtcList(promoted)}`);
    }
  }

  // Freeze frames: the one read at the start and any the car took during
  // the recording (read when a fault showed up).
  const shownFreeze = new Set<string>();
  for (const snap of diag) {
    const freeze = snap.freeze;
    if (!freeze?.dtc || shownFreeze.has(freeze.dtc.code)) continue;
    shownFreeze.add(freeze.dtc.code);
    parts.push(`<h3>${e(t("dtc.freezeFrame"))} — ${e(freeze.dtc.code)}</h3>`);
    parts.push(table(freeze.values.map((x) => [pidText(x.key).name, `${fmtValue(x.key, x.value)} ${unitOf(x.key)}`])));
  }

  // Readiness: the newest read (monitors can complete during the trip).
  parts.push(`<h2>${e(t("vehicle.readiness"))}</h2>`);
  const ready = newest(diag, "readiness");
  if (ready?.readiness) {
    const rd = ready.readiness;
    const earlierRead = diag.slice(0, diag.indexOf(ready)).some((snap) => snap.readiness || snap.vehicle || snap.mode06?.length);
    const legacyMoment = ready.vehicle || ready.mode06?.length ? "start"
      : earlierRead ? "end"
      : undefined;
    parts.push(
      readWhen(ready, legacyMoment),
      table([
        [t("vehicle.mil"), rd.mil_on ? t("vehicle.milOn") : t("vehicle.milOff")],
        [t("vehicle.dtcCount"), String(rd.dtc_count)],
        ...rd.monitors.filter((m) => m.state !== "not_supported").map((m) => [t(`monitors.${m.key}.name`), t(`vehicle.state.${m.state}`)] as [string, string]),
      ]),
    );
  } else parts.push(notSaved);

  // Mode 06: the newest read (the end one has this drive's misfire counters
  // and catalyst test), failed tests first.
  const monitors = [...diag].reverse().find((snap) => snap.mode06?.length);
  if (monitors?.mode06) {
    const sorted = [...monitors.mode06].sort(compareMode06);
    parts.push(`<h2>${e(t("mode06.title"))}</h2>`, readWhen(monitors, "start"));
    parts.push(
      table(
        sorted.map((x) => {
          const result = mode06Result(x);
          const label = e(t(`mode06.${result}`));
          return [
            `${monitorName(x)} — ${testName(x)}`,
            `${result === "failed" ? `<b>${label}</b>` : label}: ${e(fmtTest(x, x.value))} <span class="muted">(${e(fmtTest(x, x.min))} … ${e(fmtTest(x, x.max))})</span>`,
            true,
          ];
        }),
      ),
    );
  }

  // Findings along the whole trip.
  const findingsHeading = `<h2>${e(t("report.findings"))}</h2>`;
  let mixtureNotice = "";
  if (r.frames && r.mixture_evaluated === false) {
    const has = (key: string) => r.stats.some((s) => s.key === key);
    const missing = ["coolant_temp", "rpm", "closed_loop_b1"].filter((key) => !has(key));
    const trims = [["stft_b1", "ltft_b1"], ["stft_b2", "ltft_b2"]];
    if (!trims.some((bank) => bank.every(has))) {
      const bank = trims.find((bank) => bank.some(has)) ?? trims[0];
      missing.push(...bank.filter((key) => !has(key)));
    }
    const message = missing.length
      ? t("report.mixtureMissing", { parameters: missing.map((key) => pidText(key).name).join(", ") })
      : t("report.mixtureInsufficient");
    mixtureNotice = `<p class="muted">${e(message)}</p>`;
  }
  if (r.findings.length) {
    parts.push(
      findingsHeading, mixtureNotice,
      `<ul>${r.findings
        .map(
          (f) =>
            `<li class="sev-${f.severity}">${e(findingText(f))} <span class="muted">(${e(
              t((f.episodes ?? 1) > 1 ? "report.findingRepeated" : "report.findingWhen", {
                at: clock(f.first_s), end: clock(f.last_s), seconds: fmtNum(f.seconds, 0),
                episodes: fmtNum(f.episodes ?? 1, 0),
              }),
            )})</span>${findingCausesHtml(f)}</li>`,
        )
        .join("")}</ul><p class="muted">${e(t("dashboard.findingsDisclaimer"))}</p>`,
    );
  } else {
    parts.push(`<section class="findings-summary">${findingsHeading}${mixtureNotice}<p class="muted">${e(t(r.frames ? "report.noFindings" : "report.noReadings"))}</p></section>`);
  }

  const tests = (r.events ?? []).filter((event): event is Exclude<RecordedEvent, AutoEvent> =>
    "performance" in event && event.performance != null);
  if (tests.length) {
    const rows = tests.map((ev) => {
      const test = PERF_TESTS.find((def) => def.id === ev.code);
      const label = test ? testLabel(test.from, test.to) : ev.code;
      const mode = t(ev.kind === "performance_precise" ? "report.preciseMode" : "report.standardMode");
      const p = ev.performance;
      const value = p.state === "finished"
        ? t("report.performanceFinished", {
          time: `${p.rate_deci_hz < 40 ? "≈ " : ""}${fmtNum(p.time_ms / 1000, p.rate_deci_hz >= 80 ? 2 : 1)}`,
          rate: fmtNum(p.rate_deci_hz / 10, 1),
          distance: fmtDistance(p.distance_dm / 10),
        })
        : p.state === "discarded"
          ? t("report.performanceDiscarded", { reason: t(`perf.reasons.${p.reason}`) })
          : t(`report.performance.${p.state}`);
      return `<tr><td>${e(clock(ev.t_ms / 1000))}</td><td>${e(label)}</td><td>${e(mode)}</td><td>${e(value)}</td></tr>`;
    }).join("");
    parts.push(`<h2>${e(t("perf.title"))}</h2><table><tr><th>${e(t("perf.when"))}</th><th>${e(t("perf.test"))}</th><th>${e(t("report.mode"))}</th><th>${e(t("report.result"))}</th></tr>${rows}</table>`);
  }

  if (r.coverage?.length) {
    const rows = r.coverage.map((bin) => {
      const when = `${clock(bin.from_s)}–${clock(bin.to_s)}`;
      const keys = bin.keys.map((key) => pidText(key).short).join(", ");
      const detail = bin.precise_frames
        ? ` <small>${e(t("report.preciseFrames", { count: fmtNum(bin.precise_frames, 0) }))}</small>`
        : "";
      return `<tr><td>${e(when)}</td><td>${e(keys || t("report.noReadings"))}${detail}</td></tr>`;
    }).join("");
    parts.push(`<h2>${e(t("report.coverage"))}</h2><table><tr><th>${e(t("perf.when"))}</th><th>${e(t("report.parametersRead"))}</th></tr>${rows}</table>`);
  }

  // Charts of the main parameters.
  if (r.charts.length) {
    parts.push(`<h2>${e(t("report.charts"))}</h2>`);
    for (const c of r.charts) parts.push(chartSvg(c, r.duration_s, r.marks));
  }

  // Minimum, average and maximum.
  parts.push(`<h2>${e(t("report.stats"))}</h2>`);
  parts.push(
    r.stats.length
      ? `<p class="muted">${e(t("report.averageMethod"))}</p><table class="stats"><tr>${[
        "param", "ranges", "avg", "distribution", "readings", "covered", "source",
      ].map((key) => `<th>${e(t(`report.${key}`))}</th>`).join("")}</tr>${r.stats
        .map((raw) => {
          const u = unitOf(raw.key);
          const status = raw.key === "closed_loop_b1";
          // Economy in L/100 km is not a linear change of km/L: use the
          // statistics the engine worked out per reading, never convert the
          // km/L figures (the range would flip and the deviation be wrong).
          const l100 = raw.key === "calc_economy" && units().consumption === "L/100km";
          if (l100 && !raw.reciprocal) {
            return `<tr><th>${e(pidText(raw.key).name)}</th><td colspan="6">${e(t("report.l100Unavailable"))}</td></tr>`;
          }
          const s = l100 ? raw.reciprocal! : raw;
          const plain = (x: number) => `${e(fmtNum(x, decimalsFor(raw.key)))}${u ? ` ${e(u)}` : ""}`;
          const cell = (x: number) => l100 ? plain(x) : `${e(fmtValue(s.key, x))}${u ? ` ${e(u)}` : ""}`;
          const deltaCell = (x: number) => {
            const scaled = l100 ? Math.abs(x) : Math.abs(displayValue(s.key, x) - displayValue(s.key, 0));
            return `${e(fmtNum(scaled, Math.max(1, decimalsFor(s.key))))}${u ? ` ${e(u)}` : ""}`;
          };
          const range = ({ min, max }: { min: number; max: number }) => min === max ? cell(min) : cell(min) + " – " + cell(max);
          const ranges = s.phases
            ? (["running", "stopped_or_starting", "unknown"] as const).flatMap((phase) => {
              const values = s.phases?.[phase];
              return values ? [e(t("report.phase." + phase)) + " · " + range(values)] : [];
            }).join("<br>")
            : range(s);
          const avg = status
            ? t("report.closedLoopShare", { value: fmtNum(100 * (s.time_avg ?? s.avg), 1) })
            : cell(s.time_avg ?? s.avg);
          const distribution = !status && s.p05 !== undefined && s.p95 !== undefined && s.std_dev !== undefined
            ? `P05 · ${cell(s.p05)}<br>P95 · ${cell(s.p95)}<br>σ · ${deltaCell(s.std_dev)}`
            : "—";
          const senders = (s.sources ?? []).map((id) => canAddress(id)).join(", ");
          const source = s.key === "battery_voltage" ? t("report.sourceAdapter")
            : senders ? `${t("report.sourceCan", { address: senders })}${s.unknown_sources ? ` + ${t("report.sourceUnknown")}` : ""}`
              : t("report.sourceUnknown");
          return `<tr><th>${e(pidText(s.key).name)}</th><td>${status ? "—" : ranges}</td><td>${status ? e(avg) : avg}</td><td>${distribution}</td><td>${e(fmtNum(s.count, 0))}</td><td>${s.covered_s === undefined ? "—" : e(`${fmtNum(s.covered_s, 1)} s`)}</td><td>${e(source)}</td></tr>`;
        })
        .join("")}</table>`
      : `<p class="muted">${e(t("report.noReadings"))}</p>`,
  );

  const timelineBlock = timelineSnapshotsHtml(r, faults, alerts);
  if (timelineBlock) parts.push(timelineBlock);

  const corrBlock = correlationsHtml(r, startDtcs, endDtcs, linkStats);
  if (corrBlock) parts.push(corrBlock);

  if (linkStats) {
    const p50 = Object.entries(linkStats.ecu_p50_ms ?? {})
      .map(([ecu, ms]) => `${ecu}: ${fmtNum(ms, 0)} ms`)
      .join(" · ");
    parts.push(
      `<h2>${e(t("report.linkHealthTitle"))}</h2>`,
      table([
        [t("report.linkHealthCycles"), fmtNum(linkStats.ok_cycles, 0)],
        [t("report.linkHealthRate"), `${fmtNum(linkStats.rate_hz, 1)} Hz`],
        [t("report.linkHealthRetries"), fmtNum(linkStats.retries, 0)],
        [t("report.linkHealthTimeouts"), fmtNum(linkStats.timeouts, 0)],
        [t("report.linkHealthRecoveries"), fmtNum(linkStats.recoveries, 0)],
        ...(p50 ? [[t("report.linkHealthLatency"), p50] as [string, string]] : []),
      ]),
    );
  }

  const compareBlock = historicalComparisonHtml(r, opts);
  if (compareBlock) parts.push(compareBlock);

  const body = parts.join("\n");
  // A VIN repeated in a free text (control unit name, calibration, event)
  // or a profile name is hidden too, not only the VIN field itself.
  const hide = privacy === "private"
    ? privateTextFilter(r, opts?.privateNames ?? [], lang.startsWith("pt") ? "[oculto]" : "[hidden]")
    : undefined;
  return reportPage(t("sessions.reportHeading"), r.app_version, hide ? hideInHtml(body, hide) : body);
}

/** Styles of the printable reports (light, whatever the app theme). */
export const REPORT_CSS = `
body{font-family:system-ui,"Segoe UI",sans-serif;color:#111;background:#fff;margin:32px;max-width:900px}
h1{margin:0 0 4px;font-size:24px}h2{margin-top:28px;border-bottom:2px solid #0e7490;padding-bottom:4px;font-size:18px;color:#0e7490}
h3{font-size:15px;margin:16px 0 6px}table{border-collapse:collapse;width:100%}td,th{border-bottom:1px solid #ddd;padding:6px 8px;text-align:left;vertical-align:top}
th{width:45%;font-weight:600}.stats th{width:auto}.stats td{white-space:nowrap}.stats td:nth-child(2),.stats td:nth-child(3),.stats td:last-child{white-space:normal;overflow-wrap:anywhere}.muted{color:#666}li{margin:4px 0}
.sev-critical{color:#b91c1c;font-weight:600}.sev-warning{color:#b45309}
figure{margin:12px 0 18px;break-inside:avoid}figcaption{font-weight:600;font-size:14px;margin-bottom:4px}svg{width:100%;height:auto;display:block}
@media print{body{margin:12mm}h2,h3{break-after:avoid}.dtc-group:has(>p),.findings-summary,tr{break-inside:avoid}}`;

/** A whole report page: title, generation date and the given body. */
export function reportPage(title: string, appVersion: string, body: string, css = ""): string {
  const lang = getLang();
  const now = new Date().toLocaleString(lang);
  return `<!doctype html>
<html lang="${lang}"><head><meta charset="utf-8"><title>${e(title)}</title>
<style>${REPORT_CSS}${css}</style></head><body>
<h1>${e(title)}</h1>
<p class="muted">${e(t("sessions.reportGenerated", { date: now }))} · ${e(t("app.name"))} v${e(appVersion || "?")}</p>
${body}
</body></html>`;
}

function dtcList(items: DtcInfo[]): string {
  return `<ul>${items.map((d) => `<li><b>${e(d.code)}</b> — ${e(d.description)} <span class="muted">(${e(d.system)})</span></li>`).join("")}</ul>`;
}

function table(rows: ([string, string] | [string, string, boolean])[]): string {
  return `<table>${rows.map((r) => `<tr><th>${e(r[0])}</th><td>${r[2] ? r[1] : e(r[1])}</td></tr>`).join("")}</table>`;
}

const W = 860;
const H = 130;
const PAD = { l: 56, r: 8, t: 8, b: 20 };

/** One parameter over the trip: a thin line, its lowest and highest value
 * on the left, the time below and the driver's marks as dashed lines. */
export function chartSvg(c: RecordingReport["charts"][number], durationS: number, marks: number[]): string {
  const unit = unitOf(c.key);
  const title = `${pidText(c.key).name}${unit ? ` (${unit})` : ""}`;
  return seriesSvg(title, c.t, c.v.map((x) => displayValue(c.key, x)), durationS, marks);
}

function seriesBounds(times: number[], values: number[], duration: number) {
  let span = Number.isFinite(duration) ? Math.max(duration, 1e-9) : 1e-9;
  let lo = Infinity;
  let hi = -Infinity;
  for (let i = 0; i < times.length; i++) {
    if (!Number.isFinite(times[i]) || !Number.isFinite(values[i])) continue;
    span = Math.max(span, times[i]);
    lo = Math.min(lo, values[i]);
    hi = Math.max(hi, values[i]);
  }
  if (lo > hi) lo = hi = 0;
  if (hi - lo < 1e-9) {
    lo -= 1;
    hi += 1;
  }
  return { lo, hi, span };
}

/** A series already in display units over time (seconds), as an SVG figure. */
export function seriesSvg(
  title: string,
  t_: number[],
  vals: number[],
  durationS: number,
  marks: number[] = [],
  dots = false,
  /** Shaded spans in seconds: "cut" (left out, grey) or "sel" (selected). */
  shades: { from: number; to: number; kind: "cut" | "sel" }[] = [],
): string {
  const { lo, hi, span } = seriesBounds(t_, vals, durationS);
  const x = (s: number) => PAD.l + (s / span) * (W - PAD.l - PAD.r);
  const y = (v: number) => PAD.t + (1 - (v - lo) / (hi - lo)) * (H - PAD.t - PAD.b);
  const segments: string[][] = [];
  let currentSeg: string[] = [];
  for (let i = 0; i < t_.length; i++) {
    const v = vals[i];
    if (Number.isFinite(t_[i]) && Number.isFinite(v)) {
      currentSeg.push(`${x(t_[i]).toFixed(1)},${y(v).toFixed(1)}`);
    } else if (currentSeg.length) {
      segments.push(currentSeg);
      currentSeg = [];
    }
  }
  if (currentSeg.length) segments.push(currentSeg);
  const fmt = (v: number) => fmtNum(v, Math.abs(hi - lo) < 10 ? 1 : 0);
  const grid = [lo, (lo + hi) / 2, hi]
    .map((v) => `<line x1="${PAD.l}" x2="${W - PAD.r}" y1="${y(v).toFixed(1)}" y2="${y(v).toFixed(1)}" stroke="#e5e7eb"/><text x="${PAD.l - 6}" y="${(y(v) + 4).toFixed(1)}" text-anchor="end">${e(fmt(v))}</text>`)
    .join("");
  const markLines = marks.filter(Number.isFinite)
    .map((m) => `<line x1="${x(m / 1000).toFixed(1)}" x2="${x(m / 1000).toFixed(1)}" y1="${PAD.t}" y2="${H - PAD.b}" stroke="#b45309" stroke-dasharray="3 3"/>`)
    .join("");
  const shade = shades.filter((z) => Number.isFinite(z.from) && Number.isFinite(z.to))
    .map((z) => {
      const x1 = x(Math.max(0, z.from));
      const x2 = x(Math.min(span, z.to));
      const fill = z.kind === "cut" ? 'fill="#9ca3af" fill-opacity="0.45"' : 'fill="#0e7490" fill-opacity="0.18" stroke="#0e7490"';
      return `<rect class="shade-${z.kind}" x="${x1.toFixed(1)}" y="${PAD.t}" width="${Math.max(1, x2 - x1).toFixed(1)}" height="${H - PAD.t - PAD.b}" ${fill}/>`;
    })
    .join("");
  const line = segments
    .map((seg) => `<polyline points="${seg.join(" ")}" fill="none" stroke="#0e7490" stroke-width="1.5" stroke-linejoin="round"/>`)
    .join("");
  const points = dots
    ? t_.map((s, i) => (Number.isFinite(s) && Number.isFinite(vals[i]) ? `<circle cx="${x(s).toFixed(1)}" cy="${y(vals[i]).toFixed(1)}" r="2.5" fill="#0e7490"/>` : "")).join("")
    : "";
  return `<figure><figcaption>${e(title)}</figcaption><svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${e(title)}" font-size="11" fill="#555">${grid}${shade}${markLines}${line}${points}<text x="${PAD.l}" y="${H - 4}">0:00</text><text x="${W - PAD.r}" y="${H - 4}" text-anchor="end">${e(clock(span))}</text></svg></figure>`;
}

/** Same series chart built directly with DOM/SVG nodes (never parses HTML). */
export function seriesSvgNode(
  title: string,
  t_: number[],
  vals: number[],
  durationS: number,
  marks: number[] = [],
  dots = false,
  shades: { from: number; to: number; kind: "cut" | "sel" }[] = [],
): HTMLElement {
  const SVG_NS = "http://www.w3.org/2000/svg";
  const el = (tag: string, attrs: Record<string, string>, text?: string) => {
    const node = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const { lo, hi, span } = seriesBounds(t_, vals, durationS);
  const x = (s: number) => PAD.l + (s / span) * (W - PAD.l - PAD.r);
  const y = (v: number) => PAD.t + (1 - (v - lo) / (hi - lo)) * (H - PAD.t - PAD.b);
  const svg = el("svg", { viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": title, "font-size": "11", fill: "#555" });
  const fmt = (v: number) => fmtNum(v, Math.abs(hi - lo) < 10 ? 1 : 0);
  for (const v of [lo, (lo + hi) / 2, hi]) {
    svg.append(
      el("line", { x1: String(PAD.l), x2: String(W - PAD.r), y1: y(v).toFixed(1), y2: y(v).toFixed(1), stroke: "#e5e7eb" }),
      el("text", { x: String(PAD.l - 6), y: (y(v) + 4).toFixed(1), "text-anchor": "end" }, fmt(v)),
    );
  }
  for (const z of shades) {
    if (!Number.isFinite(z.from) || !Number.isFinite(z.to)) continue;
    const x1 = x(Math.max(0, z.from));
    const x2 = x(Math.min(span, z.to));
    const attrs: Record<string, string> = {
      class: `shade-${z.kind}`, x: x1.toFixed(1), y: String(PAD.t),
      width: Math.max(1, x2 - x1).toFixed(1), height: String(H - PAD.t - PAD.b),
      fill: z.kind === "cut" ? "#9ca3af" : "#0e7490",
      "fill-opacity": z.kind === "cut" ? "0.45" : "0.18",
    };
    if (z.kind !== "cut") attrs.stroke = "#0e7490";
    svg.append(el("rect", attrs));
  }
  for (const m of marks) {
    if (!Number.isFinite(m)) continue;
    const xm = x(m / 1000).toFixed(1);
    svg.append(el("line", { x1: xm, x2: xm, y1: String(PAD.t), y2: String(H - PAD.b), stroke: "#b45309", "stroke-dasharray": "3 3" }));
  }
  let currentSeg: string[] = [];
  const flushSeg = () => {
    if (!currentSeg.length) return;
    svg.append(el("polyline", { points: currentSeg.join(" "), fill: "none", stroke: "#0e7490", "stroke-width": "1.5", "stroke-linejoin": "round" }));
    currentSeg = [];
  };
  for (let i = 0; i < t_.length; i++) {
    const v = vals[i];
    if (Number.isFinite(t_[i]) && Number.isFinite(v)) currentSeg.push(`${x(t_[i]).toFixed(1)},${y(v).toFixed(1)}`);
    else flushSeg();
  }
  flushSeg();
  if (dots) {
    for (let i = 0; i < t_.length; i++) {
      if (Number.isFinite(t_[i]) && Number.isFinite(vals[i])) {
        svg.append(el("circle", { cx: x(t_[i]).toFixed(1), cy: y(vals[i]).toFixed(1), r: "2.5", fill: "#0e7490" }));
      }
    }
  }
  svg.append(
    el("text", { x: String(PAD.l), y: String(H - 4) }, "0:00"),
    el("text", { x: String(W - PAD.r), y: String(H - 4), "text-anchor": "end" }, clock(span)),
  );
  const fig = document.createElement("figure");
  const cap = document.createElement("figcaption");
  cap.textContent = title;
  fig.append(cap, svg);
  return fig;
}
