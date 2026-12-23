// Charts: one synchronized time chart per parameter (uPlot, bundled locally).
import { extremeOf } from "../extremes";
import uPlot from "uplot";
import { responsivePlot } from "../plot-size";
import { pickExport } from "../file-dialog";
import { api, type Session } from "../api";
import { pidText, t, getLang } from "../i18n";
import { confirmedParameterKeys, dashboardAllowsUnconfirmed, displayKeys, emit, isLiveAvailable, isMakerKey, isSupported, on, readKeys, setChartKeys, state, vehicleParametersReady, historyTrimmed, type Series } from "../store";
import { CALC_KEYS, calcInputs, isCalc } from "../calc";
import { isDieselFuel } from "../fuels";
import { units } from "../units";
import { profile } from "../prefs";
import { CHART_PRESETS, chartPresetKeys, matchChartPreset, type ChartPresetId } from "../presets";
import { cssVar } from "../theme";
import { busy, button, clear, decimalsFor, displayValue, errorText, h, pidMatches, pidPickerText, pidTip, preserveFocus, timestampForFile, toast, unitOf } from "../ui";
import { fmtNum } from "../i18n";
import { canExportHistoryItem, canImportVehicleData, recordingIsDemo } from "../recording-owner";
import { exportPolicy, onPrivacyChange, privacyRevision } from "../privacy";
import { historyFileName, type RecordingAnnotation } from "../history";
import { copyCard, drawCard } from "../share";
import { jumpToFault, recordingDurationMs, recordingKeys, seek } from "../playback";
import { playbackFaults } from "../playback-faults";
import { eventLabel } from "../recording-events";
import { readingLabel, startPolling } from "./dashboard";
import {
  recordingStatistics,
  reportStatistics,
  type ReadingStatistics,
  type RecordingRange,
} from "../recording-statistics";
import {
  allowsEstimates,
  buildOverlayConfig,
  CATEGORY_ORDER,
  cleanupPlots,
  FALLBACK_COLORS,
  MAX_OVERLAY_SERIES,
  overlayKeys,
  PALETTE,
  recordedSeries,
  recordingTime,
  recordingWindow,
  WINDOWS,
  displaySeries,
  seriesMinutes,
  type ChartViewMode,
} from "./charts-data";
import { stackCharts } from "./chart-image";

let windowS = 60;
let viewMode: ChartViewMode = "stacked";
/** Choice for a recording (opened or replayed); live data uses state.chartKeys. */
let recChosen: string[] | null = null;
let recPreset: ChartPresetId | null = null;
let recSession: WeakRef<Session> | undefined;

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);

  const viewing = state.viewSession;
  const archive = viewing?.archive;
  let annotations = archive?.annotations ?? [];
  let savingAnnotation = false;
  let excerpt: RecordingRange | undefined;
  let markerTime: number | undefined;
  const recording = viewing?.session ?? state.playback?.session;
  if (recording !== recSession?.deref()) {
    recSession = recording ? new WeakRef(recording) : undefined;
    recChosen = null;
    recPreset = null;
  }
  const sessionSeries = new Map<string, Series>();
  const overviewSeries = new Map<string, Series>();
  const sampleKeys = new Set(recording ? recordingKeys(recording) : []);
  if (recording) for (const key of CALC_KEYS) if (calcInputs(key, (k) => sampleKeys.has(k), allowsEstimates(recording))) sampleKeys.add(key);
  let seriesGeneration = 0;
  const faults = recording ? playbackFaults(recording) : [];
  const duration = viewing ? recordingDurationMs(viewing.session, faults) / 1000 : 0;
  let count = 1;
  const maxCount = 2 ** Math.ceil(Math.log2(Math.max(1, duration)));
  let index = 0;
  let offset = 0;
  let viewport = recordingWindow(duration, count, index);
  let statisticsGeneration = 0;
  let disposed = false;
  const fullStatistics = new Map<string, Promise<ReadingStatistics | null>>();
  const reportStatsPromise: Promise<Map<string, ReadingStatistics> | null> = viewing?.report
    ? Promise.resolve(reportStatistics(viewing.report))
    : archive
      ? api.historyReadReport(archive.id).then((report) => reportStatistics(report)).catch(() => null)
      : Promise.resolve(null);
  const statisticsRows = new Map<string, HTMLElement>();
  const faultTimes = new Set(faults.map((e) => e.t_ms));
  const recordingMarkSet = new Set((recording?.marks ?? []).filter((ms) => Number.isFinite(ms) && ms >= 0));
  const marks = [
    ...[...recordingMarkSet].filter((ms) => !faultTimes.has(ms)).map((ms) => ({ s: ms / 1000, fault: undefined, faultIndex: -1 })),
    ...faults.map((fault, faultIndex) => ({ s: fault.t_ms / 1000, fault, faultIndex })),
  ].sort((a, b) => a.s - b.s);
  const sessionMarks = [...recordingMarkSet].sort((a, b) => a - b);
  const sessionEvents = (recording?.events ?? [])
    .filter((ev) => Number.isFinite(ev.t_ms) && ev.t_ms >= 0 && !(ev.kind === "manual" && recordingMarkSet.has(ev.t_ms)))
    .sort((a, b) => a.t_ms - b.t_ms);
  let savedMarks = annotations.filter((annotation) => annotation.kind === "marker");
  const readMarkColors = () => ({
    info: cssVar("--info") || "#60a5fa",
    danger: cssVar("--danger") || "#f87171",
    warn: cssVar("--warn") || "#fbbf24",
    marker: cssVar("--c1") || "#22d3ee",
  });
  let markColors = readMarkColors();
  const drawMarks = (u: uPlot) => {
    if (!sessionMarks.length && !sessionEvents.length && !savedMarks.length) return;
    const ctx = u.ctx;
    const { top, height, left, width } = u.bbox;
    const dpr = uPlot.pxRatio;
    const maxS = viewing ? Infinity : (state.playback?.posMs ?? 0) / 1000;
    const { info: infoColor, danger: dangerColor, warn: warnColor, marker: markerColor } = markColors;
    ctx.save();
    ctx.lineWidth = dpr * 1.5;
    ctx.setLineDash([6 * dpr, 4 * dpr]);
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    ctx.font = `${11 * dpr}px system-ui, sans-serif`;
    const drawLine = (x: number, color: string) => {
      ctx.strokeStyle = color;
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.moveTo(x, top);
      ctx.lineTo(x, top + height);
      ctx.stroke();
    };
    sessionMarks.forEach((ms, i) => {
      const s = ms / 1000;
      if (s > maxS) return;
      const x = Math.round(u.valToPos(s, "x", true));
      if (!Number.isFinite(x) || x < left || x > left + width) return;
      drawLine(x, infoColor);
      ctx.fillText(`★${i + 1}`, x + 4 * dpr, top + 12 * dpr);
    });
    let prevEventKey = "";
    for (const ev of sessionEvents) {
      const s = ev.t_ms / 1000;
      if (s > maxS) continue;
      const isFault = ev.kind === "dtc_stored" || ev.kind === "dtc_pending" || ev.kind === "mil";
      const dedupeKey = `${s}:${isFault ? "d" : "w"}`;
      if (dedupeKey === prevEventKey) continue;
      prevEventKey = dedupeKey;
      const x = Math.round(u.valToPos(s, "x", true));
      if (!Number.isFinite(x) || x < left || x > left + width) continue;
      drawLine(x, isFault ? dangerColor : warnColor);
      if (isFault) {
        ctx.beginPath();
        ctx.moveTo(x - 5 * dpr, top + 2 * dpr);
        ctx.lineTo(x + 5 * dpr, top + 2 * dpr);
        ctx.lineTo(x, top + 10 * dpr);
        ctx.fill();
      }
    }
    for (const { timeMs } of savedMarks) {
      const x = u.valToPos(timeMs / 1000, "x", true);
      if (!Number.isFinite(x) || x < left || x > left + width) continue;
      drawLine(x, markerColor);
    }
    ctx.restore();
  };
  const live = () => !viewing && !state.playback;
  const focused = () => live() && state.problemPanel !== null;
  /** Whether `key` can be charted here: recorded, or answered by the car. */
  const has = (key: string): boolean => {
    if (recording) return sampleKeys.has(key);
    if (isCalc(key)) return calcInputs(key, has, !isDieselFuel(profile().fuel)) !== null;
    return live() ? vehicleParametersReady() && isLiveAvailable(key) : isSupported(key);
  };
  const available = () => {
    if (recording) return [...sampleKeys];
    return vehicleParametersReady() ? [...confirmedParameterKeys(), ...CALC_KEYS.filter(has)] : [];
  };

  let paused = false;
  const plots = new Map<string, uPlot>();
  let overlayPlot: uPlot | null = null;
  let overlayActiveKeys: string[] = [];
  let builtKeys: string[] = [];
  const activePlots = (): uPlot[] => (overlayPlot ? [overlayPlot] : [...plots.values()]);
  const activeKeys = (): string[] => (overlayPlot ? overlayActiveKeys : [...plots.keys()]);
  const chartBox = h("div", { class: "charts" });
  const chips = h("div", { class: "chips" });
  const presetRow = h("div", { class: "chips preset-row", role: "group", "aria-label": t("charts.presets") });
  const picker = h("div", { class: "picker", hidden: true });

  /** The stored choice: null follows the dashboard (live) or shows the first four (recording). */
  const stored = () => (live() ? state.chartKeys : recChosen);
  const selected = (): string[] => {
    if (focused()) return displayKeys();
    const avail = available();
    const sel = stored();
    if (sel && (live() || !sel.length || sel.some(has))) return sel.filter(has);
    if (live()) {
      const chartable = dashboardAllowsUnconfirmed() ? has : isSupported;
      return state.liveKeys.filter((key) => chartable(key) || state.history.has(key));
    }
    return avail.slice(0, 4);
  };

  /** Changes the charted parameters; live, the adapter starts reading new ones. */
  const choose = (keys: string[] | null, preset: ChartPresetId | null = null) => {
    if (live()) {
      setChartKeys(keys, preset);
      if (state.connection === "connected") api.setLive(readKeys(), state.polling, undefined, state.connectionId).catch((e) => toast(errorText(e), "error"));
    } else {
      recChosen = keys;
      recPreset = preset;
    }
    renderAll();
  };

  const renderPresets = () => {
    presetRow.hidden = focused();
    if (presetRow.hidden) return;
    const activeElement = document.activeElement;
    const focusedPreset = activeElement instanceof HTMLButtonElement && presetRow.contains(activeElement) ? activeElement.dataset.preset : undefined;
    clear(presetRow);
    presetRow.append(h("span", { class: "muted small" }, t("charts.presets")));
    const active = matchChartPreset(stored(), has, live() ? state.chartPreset : recPreset);
    for (const id of Object.keys(CHART_PRESETS) as ChartPresetId[]) {
      const keys = chartPresetKeys(id, has);
      // A recording has no dashboard to follow; skip groups with nothing to show.
      if (id === "dashboard" ? !live() : !keys?.length) continue;
      const chip = h(
        "button",
        {
          type: "button",
          class: `chip ${id === active ? "on" : ""}`,
          "aria-pressed": String(id === active),
          "data-preset": id,
          title: t(`charts.preset.${id}.help`),
          onclick: () => id === active ? choose(null) : choose(keys, id),
        },
        t(`charts.preset.${id}.name`),
      );
      presetRow.append(chip);
      if (id === focusedPreset) chip.focus({ preventScroll: true });
    }
  };

  const renderChips = () => preserveFocus(chips, () => {
    clear(chips);
    if (focused()) {
      picker.hidden = true;
      chips.append(h("a", { href: "#/dashboard" }, t("charts.problemPanel")));
      return;
    }
    const sel = selected();
    for (const k of sel) {
      chips.append(
        h(
          "button",
          {
            type: "button",
            class: "chip on",
            "data-focus-id": `chart-chip:${k}`,
            title: `${pidText(k).name} · ${t("charts.remove")}`,
            onclick: () => choose(sel.filter((x) => x !== k)),
          },
          `${pidText(k).short} ✕`,
        ),
      );
    }
    chips.append(
      h(
        "button",
        {
          type: "button",
          class: "chip",
          "data-focus-id": "chart-toggle",
          "aria-expanded": String(!picker.hidden),
          onclick: () => {
            picker.hidden = !picker.hidden;
            renderAll();
            if (!picker.hidden) picker.querySelector<HTMLInputElement>("input[type=search]")?.focus();
            else chips.querySelector<HTMLButtonElement>('[data-focus-id="chart-toggle"]')?.focus({ preventScroll: true });
          },
        },
        picker.hidden ? `+ ${t("charts.choose")}` : t("charts.closePicker"),
      ),
    );
  }, "chart-toggle");

  // Full list by category with a search box, like the dashboard's picker.
  let query = "";
  const pickerList = h("div", { class: "pid-picker-list" });
  const renderPickerList = () => preserveFocus(pickerList, () => {
    clear(pickerList);
    const waiting = live() && !vehicleParametersReady();
    pickerActions.hidden = waiting;
    pickerSearchRow.hidden = waiting;
    const sel = selected();
    const avail = available().filter((key) => pidMatches(key, query));
    const category = (k: string) =>
      isCalc(k) ? "calculated" : k === "battery_voltage" ? "electrical" : isMakerKey(k) ? "maker" : (state.catalog.find((m) => m.key === k)?.category ?? "vehicle");
    let shown = 0;
    for (const cat of ["calculated", ...CATEGORY_ORDER, "maker"]) {
      const items = avail.filter((k) => category(k) === cat);
      if (!items.length) continue;
      shown += items.length;
      pickerList.append(
        h(
          "fieldset",
          null,
          h("legend", null, t(`categories.${cat}`)),
          items.map((k) =>
            h(
              "label",
              { class: "check", title: pidText(k).desc },
              h("input", {
                type: "checkbox",
                "data-focus-id": `chart-param:${k}`,
                checked: sel.includes(k),
                onchange: (e: Event) => choose((e.target as HTMLInputElement).checked ? [...sel, k] : sel.filter((x) => x !== k)),
              }),
              pidPickerText(k),
            ),
          ),
        ),
      );
    }
    if (!shown) pickerList.append(h("p", { class: "muted small" }, t(waiting ? "dashboard.pickerWaiting" : "dashboard.pickerNone")));
  });
  picker.addEventListener("keydown", (event: KeyboardEvent) => {
    if (event.key !== "Escape" || event.defaultPrevented || picker.hidden) return;
    event.preventDefault();
    picker.hidden = true;
    renderAll();
    chips.querySelector<HTMLButtonElement>('[data-focus-id="chart-toggle"]')?.focus({ preventScroll: true });
  });
  const pickerSearch = h("input", {
    type: "search",
    class: "grow",
    placeholder: t("dashboard.pickerSearch"),
    "aria-label": t("dashboard.pickerSearch"),
    oninput: (e: Event) => {
      query = (e.target as HTMLInputElement).value;
      renderPickerList();
    },
  });
  const pickerActions = h("div", { class: "row" }, h("p", { class: "muted small grow" }, live() ? t("charts.chooseHelp") : t("charts.chooseHelpRecording")), button(t("dashboard.selectNone"), () => choose([]), "ghost"));
  const pickerSearchRow = h("div", { class: "row" }, pickerSearch);
  picker.append(pickerActions, pickerSearchRow, pickerList);

  const renderAll = () => {
    renderPresets();
    renderChips();
    if (!picker.hidden) renderPickerList();
    buildPlots();
  };

  const sync = uPlot.sync("obd-charts");

  const applyTimeScale = (min: number, max: number) => {
    for (const plot of activePlots()) plot.setScale("x", { min, max: max > min ? max : min + 1 });
  };

  const replayWindow = () => {
    const p = state.playback;
    if (!p) return;
    const end = p.posMs / 1000;
    let min = Math.max(0, end - windowS);
    if (!windowS) for (const key of activeKeys()) min = Math.min(min, state.history.get(key)?.t[0] ?? end);
    applyTimeScale(min, end);
  };

  const overlayDataFor = (keys: string[]): uPlot.AlignedData => {
    const tables = keys.map((k) => dataFor(k));
    if (!tables.length) return [[]];
    if (tables.length === 1) return tables[0];
    if (tables.every((tbl) => tbl[0].length === 0)) return [[], ...tables.map(() => [])];
    return uPlot.join(tables);
  };

  const updateRecordingPlots = () => {
    if (!viewing) return;
    const generation = ++seriesGeneration;
    const keys = activeKeys();
    const overview = count === 1 && !excerpt;
    const missing = overview ? keys.filter((key) => !overviewSeries.has(key)) : keys;
    const range = overview ? undefined : viewport;
    const update = () => {
      if (overlayPlot) overlayPlot.setData(overlayDataFor(overlayActiveKeys), false);
      else plots.forEach((plot, key) => plot.setData(dataFor(key), false));
      applyTimeScale(viewport.min, viewport.max);
      syncControls();
    };
    if (missing.length) {
      void recordedSeries(viewing.session, missing, () => generation === seriesGeneration, range).then((data) => {
        if (generation !== seriesGeneration) return;
        for (const [key, series] of data) {
          sessionSeries.set(key, series);
          if (!range) overviewSeries.set(key, series);
        }
        update();
      }).catch(() => undefined);
    }
    if (!range) for (const key of keys) {
      const series = overviewSeries.get(key);
      if (series) sessionSeries.set(key, series);
    }
    update();
  };

  const setRecordingWindow = () => {
    viewport = excerpt ?? recordingWindow(duration, count, index, offset);
    markerTime = undefined;
    updateRecordingPlots();
    updateRangeControls();
    updateStatistics();
  };

  const showAt = (time: number, windows: number) => {
    excerpt = undefined;
    count = windows;
    index = duration ? Math.max(0, Math.min(count - 1, Math.floor(time / duration * count))) : 0;
    offset = 0;
    setRecordingWindow();
  };
  const zoom = (step: number, time = (viewport.min + viewport.max) / 2) =>
    count * 2 ** step >= 1 && count * 2 ** step <= maxCount && showAt(time, count * 2 ** step);

  const updateStatistics = () => {
    if (!viewing || !statisticsRows.size) return;
    const generation = ++statisticsGeneration;
    const current = () => !disposed && generation === statisticsGeneration;
    const keys = [...statisticsRows.keys()];
    const litersPer100km = units().consumption === "L/100km";
    const reciprocal = (key: string) => litersPer100km && key === "calc_economy";
    const missing = keys.filter((key) => !fullStatistics.has(key));
    if (missing.length) {
      const all = reportStatsPromise.then(async (fromReport) => {
        const remaining = missing.filter((key) => reciprocal(key) || !fromReport?.has(key));
        const computed = remaining.length
          ? await recordingStatistics(viewing.session, remaining, undefined, true, () => !disposed, litersPer100km)
          : new Map<string, ReadingStatistics | null>();
        return new Map(missing.map((key) => [key, computed.has(key) ? computed.get(key) ?? null : fromReport?.get(key) ?? null]));
      });
      for (const key of missing) fullStatistics.set(key, all.then((data) => data.get(key) ?? null));
    }
    const all = Promise.all(keys.map((key) => fullStatistics.get(key)!));
    const visible = count === 1 && !excerpt ? all : recordingStatistics(
      viewing.session, keys, viewport, !!excerpt || viewport.max === duration, current, litersPer100km,
    ).then((data) => keys.map((key) => data.get(key) ?? null));
    const fields = ["count", "min", "max", "mean", "median", "deviation", "p5", "p95"] as const;
    keys.forEach((key, i) => {
      const target = statisticsRows.get(key)!;
      const renderRow = (label: string, data: ReadingStatistics | null) => h("tr", null,
        h("th", { scope: "row" }, label),
        fields.map((field) => h("td", null, field === "count" ? fmtNum(data?.count ?? 0, 0)
          : data ? fmtNum(reciprocal(key) ? data[field] : field === "deviation" ? Math.abs(displayValue(key, data[field]) - displayValue(key, 0))
            : displayValue(key, data[field]), Math.max(2, decimalsFor(key))) : "—")),
      );
      target.textContent = t("charts.statisticsLoading");
      void Promise.all([all, visible]).then(([complete, window]) => {
        if (!current()) return;
        target.replaceChildren(h("table", null,
          h("thead", null, h("tr", null, h("th", { scope: "col" }, t("charts.statisticsScope")),
            fields.map((field) => h("th", { scope: "col" }, t(`charts.statistics.${field}`))))),
          h("tbody", null,
            renderRow(t("charts.window"), window[i]),
            renderRow(t("charts.fullRecording"), complete[i]))));
      }).catch(() => {
        if (current()) target.textContent = "—";
      });
    });
  };

  const onRecordingSelection = (plot: uPlot) => {
    const { left, width } = plot.select;
    if (width <= 0 || duration <= 0) return;
    const from = plot.posToVal(left, "x");
    const to = plot.posToVal(left + width, "x");
    if (archive) saveExcerpt({ min: from, max: to });
    else if (to > from) showAt((from + to) / 2, Math.max(1, Math.min(maxCount, 2 ** Math.round(Math.log2(duration / (to - from))))));
    plot.setSelect({ left: 0, top: 0, width: 0, height: 0 }, false);
  };

  const attachPlotInteractions = (slot: HTMLElement, plot: uPlot) => {
    let downX: number | null = null;
    plot.over.addEventListener("pointerdown", (event) => {
      downX = event.clientX;
    });
    plot.over.addEventListener("click", (event) => {
      if (viewing || !state.playback) return;
      if (downX !== null && Math.abs(event.clientX - downX) >= 5) return;
      if (plot.select.width > 0) return;
      const x = event.clientX - plot.over.getBoundingClientRect().left;
      const tPos = plot.posToVal(x, "x");
      if (Number.isFinite(tPos) && tPos >= 0) seek(tPos * 1000);
    });
    if (!viewing) return;
    slot.addEventListener("mousedown", () => slot.focus({ preventScroll: true }), true);
    slot.addEventListener("keydown", (event) => {
      if (event.target !== slot || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (event.key === "ArrowLeft") stepWindow(-1);
      else if (event.key === "ArrowRight") stepWindow(1);
      else if (event.key === "1") moveWindow(-1);
      else if (event.key === "2") moveWindow(1);
      else if (archive && event.key.toLowerCase() === "m") {
        if (!event.repeat) addMarker();
      } else return;
      event.preventDefault();
    });
    plot.over.addEventListener("pointermove", (event) => {
      const value = plot.posToVal(event.clientX - plot.over.getBoundingClientRect().left, "x");
      if (Number.isFinite(value)) markerTime = value;
    });
    slot.addEventListener("wheel", (event) => {
      if (!event.ctrlKey || !event.deltaY) return;
      event.preventDefault();
      const x = event.clientX - plot.over.getBoundingClientRect().left;
      zoom(event.deltaY < 0 ? 1 : -1, plot.posToVal(x, "x"));
    }, { passive: false });
    slot.addEventListener("dblclick", () => showAt(0, 1));
  };

  const destroyCurrentPlots = () => {
    cleanupPlots(activePlots(), sync);
    plots.clear();
    overlayPlot = null;
    overlayActiveKeys = [];
    builtKeys = [];
  };

  let initialBuild = 0;
  const buildPlots = () => {
    cancelAnimationFrame(initialBuild);
    initialBuild = 0;
    ++seriesGeneration;
    ++statisticsGeneration;
    statisticsRows.clear();
    destroyCurrentPlots();
    clear(chartBox);
    const sel = selected();
    for (const key of sessionSeries.keys()) if (!sel.includes(key)) sessionSeries.delete(key);
    for (const key of overviewSeries.keys()) if (!sel.includes(key)) overviewSeries.delete(key);
    if (!sel.length) {
      chartBox.append(h("p", { class: "muted" }, t("charts.empty")));
      syncControls();
      return;
    }
    const axisColor = cssVar("--muted");
    const gridColor = cssVar("--grid");
    const xValues = viewing
      ? (_u: uPlot, values: number[], _axis: number, _space: number, increment: number) =>
          values.map((v) => recordingTime(v, increment < 0.1 ? 2 : increment < 1 ? 1 : 0))
      : undefined;
    const xSeriesValue = (v: number | null) => (v == null ? "—" : viewing ? recordingTime(v, 2) : fmtNum(v, 1));

    if (viewMode === "overlay") {
      overlayActiveKeys = overlayKeys(sel);
      builtKeys = [...overlayActiveKeys];
      const colors = overlayActiveKeys.map((_, i) => cssVar(PALETTE[i % PALETTE.length]) || FALLBACK_COLORS[i % FALLBACK_COLORS.length]);
      const cfg = buildOverlayConfig(overlayActiveKeys, {
        viewing: !!viewing,
        axisColor,
        gridColor,
        colors,
        timeLabel: t(viewing ? "charts.elapsedTime" : "charts.time"),
        timeValue: xSeriesValue,
        xAxisValues: xValues,
        labelOf: (k) => pidText(k).short,
        unitOfKey: unitOf,
        decimalsOf: decimalsFor,
      });
      const legendItems = cfg.keys.map((k, i) => {
        const unit = unitOf(k);
        return h(
          "span",
          { class: "chart-legend-item" },
          h("span", { class: "chart-legend-swatch", style: `background:${colors[i]}` }),
          h("strong", null, pidText(k).name),
          unit ? h("span", { class: "muted" }, ` (${unit})`) : null,
          pidTip(k),
        );
      });
      const wrap = h("div", { class: "chart-card" });
      const title = h("div", { class: "chart-title chart-overlay-legend" }, ...legendItems);
      const limitNote = sel.length > MAX_OVERLAY_SERIES ? h("p", { class: "muted small chart-overlay-note" }, t("charts.overlayLimit")) : null;
      const slot = h("div", viewing ? { tabIndex: 0, role: "region", "aria-label": cfg.keys.map((k) => pidText(k).name).join(", ") } : {});
      wrap.append(title, limitNote ?? "", slot);
      if (viewing) {
        for (const key of cfg.keys) {
          const result = h("div", { class: "recording-statistics" });
          statisticsRows.set(key, result);
          wrap.append(h("div", { class: "muted small chart-overlay-stat-head" }, pidText(key).name), result);
        }
      }
      chartBox.append(wrap);
      overlayPlot = responsivePlot(slot, {
        height: 260,
        cursor: {
          sync: {
            key: sync.key,
            filters: viewing ? { pub: (type) => type === "mousemove" || type === "mouseleave" } : undefined,
          },
          drag: { x: true, y: false, setScale: !viewing },
        },
        legend: { show: true },
        scales: cfg.scales,
        hooks: { draw: [drawMarks], setSelect: viewing ? [onRecordingSelection] : undefined },
        axes: cfg.axes,
        series: cfg.series,
      }, overlayDataFor(cfg.keys));
      attachPlotInteractions(slot, overlayPlot);
    } else {
      builtKeys = [...sel];
      sel.forEach((key, i) => {
        const color = cssVar(PALETTE[i % PALETTE.length]) || "#22d3ee";
        const unit = unitOf(key);
        const wrap = h("div", { class: "chart-card" });
        const title = h("div", { class: "chart-title" }, h("strong", null, pidText(key).name), h("span", { class: "muted" }, unit ? ` (${unit})` : ""), pidTip(key));
        const slot = h("div", viewing ? { tabIndex: 0, role: "region", "aria-label": pidText(key).name } : {});
        wrap.append(title, slot);
        if (viewing) {
          const result = h("div", { class: "recording-statistics" });
          statisticsRows.set(key, result);
          wrap.append(result);
        }
        chartBox.append(wrap);
        const plot = responsivePlot(slot, {
          height: 170,
          cursor: {
            sync: {
              key: sync.key,
              filters: viewing ? { pub: (type) => type === "mousemove" || type === "mouseleave" } : undefined,
            },
            drag: { x: true, y: false, setScale: !viewing },
          },
          legend: { show: true },
          scales: { x: { time: false } },
          hooks: { draw: [drawMarks], setSelect: viewing ? [onRecordingSelection] : undefined },
          axes: [
            {
              stroke: axisColor, grid: { stroke: gridColor }, ticks: { stroke: gridColor },
              label: t(viewing ? "charts.elapsedTime" : "charts.time"), labelSize: 18, size: 36,
              values: xValues,
            },
            {
              stroke: axisColor,
              grid: { stroke: gridColor },
              ticks: { stroke: gridColor },
              size: 56,
              values: (_u, vals) => vals.map((v) => fmtNum(v, Math.min(decimalsFor(key), 2))),
            },
          ],
          series: [
            { label: t(viewing ? "charts.elapsedTime" : "charts.time"), value: (_u, v) => xSeriesValue(v) },
            {
              label: pidText(key).short,
              stroke: color,
              width: 2,
              fill: color + "22",
              spanGaps: false,
              points: { show: viewing ? (_u, _i, first, last) => last - first < 35 : false },
              value: (_u, v) => (v == null ? "—" : `${fmtNum(v, decimalsFor(key))} ${unit}`),
            },
          ],
        }, dataFor(key));
        plots.set(key, plot);
        attachPlotInteractions(slot, plot);
      });
    }
    if (viewing) setRecordingWindow();
    else replayWindow();
    syncControls();
  };

  const dataFor = (key: string): uPlot.AlignedData => {
    const s = (viewing ? sessionSeries : state.history).get(key);
    if (!s || !s.t.length) return [[], []];
    // Include the cursor or final marker when it falls beyond the last sample
    // of this sensor. Null extends the axis without presenting a new reading.
    const end = Math.max(s.t.at(-1)!, viewing ? duration : (state.playback?.posMs ?? 0) / 1000, viewing ? 0 : (state.lastFrameT ?? 0));
    let i = 0;
    if (windowS && !viewing) {
      i = s.t.length - 1;
      while (i > 0 && s.t[i - 1] >= end - windowS) i--;
    }
    const xs = s.t.slice(i);
    const ys = displaySeries(s, unitOf(key), (x) => displayValue(key, x)).slice(i);
    if (recording && xs.at(-1)! < end) {
      xs.push(end);
      ys.push(null);
    }
    return [xs, ys];
  };

  let pendingSeek = false;
  let lastPlaybackPos = state.playback?.posMs;
  const refresh = (changeReplayWindow = false) => {
    // An opened recording does not change; redrawing would undo the zoom.
    const force = changeReplayWindow || pendingSeek;
    pendingSeek = false;
    const replaying = !!state.playback;
    if ((!paused || (replaying && force)) && !viewing) {
      if (overlayPlot) overlayPlot.setData(overlayDataFor(overlayActiveKeys), !replaying);
      else plots.forEach((p, key) => p.setData(dataFor(key), !replaying));
      if (replaying) replayWindow();
    }
    syncControls();
  };

  const hasSamples = () => activePlots().some((p) => p.data.slice(1).some((seriesData) => seriesData.some((value) => value != null)));

  /** All visible charts stacked in one picture, each with its title. */
  const composeCharts = (): HTMLCanvasElement | null => {
    if (!hasSamples()) return null;
    const canvases = overlayPlot
      ? [{
          title: overlayActiveKeys.map((k) => `${pidText(k).name}${unitOf(k) ? ` (${unitOf(k)})` : ""}`).join(" · "),
          canvas: overlayPlot.root.querySelector("canvas") as HTMLCanvasElement,
        }]
      : [...plots.entries()].map(([k, p]) => ({
          title: `${pidText(k).name}${unitOf(k) ? ` (${unitOf(k)})` : ""}`,
          canvas: p.root.querySelector("canvas") as HTMLCanvasElement,
        }));
    return stackCharts(canvases);
  };

  const current = () => !disposed && (viewing ? state.viewSession === viewing : state.playback?.session === recording);
  const canExport = () => current() && canExportHistoryItem(archive?.vehicle.demo)
    && (!recording || !recordingIsDemo(recording));
  const imageGuard = () => {
    const revision = privacyRevision();
    const connectionId = state.connectionId;
    return () => canExport() && state.connectionId === connectionId && privacyRevision() === revision;
  };

  const exportPng = async () => {
    const policy = exportPolicy();
    if (!canExport()) return;
    const allowed = imageGuard();
    const out = composeCharts();
    if (!out) return;
    const blob = await new Promise<Blob | null>((r) => out.toBlob(r, "image/png"));
    if (!blob || !allowed()) return;
    const path = await pickExport(`obd2-grafico-${timestampForFile()}.png`);
    if (!path || !allowed()) return;
    try {
      const bytes = Array.from(new Uint8Array(await blob.arrayBuffer()));
      if (!allowed()) return;
      await api.saveFile(path, bytes, policy);
      toast(t("common.saved", { path }), "ok");
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  const copyPng = async () => {
    if (!canExport()) return;
    const out = composeCharts();
    if (!out) return;
    const lines = selected().map((k) => {
      const mm = (viewing ? null : extremeOf(state.minmax, k)) ?? null;
      const unit = unitOf(k);
      // Converted first, then ordered: in L/100 km the lowest km/L is the highest figure.
      const shown = mm ? [displayValue(k, mm[0]), displayValue(k, mm[1])].sort((a, b) => a - b) : null;
      return { text: shown ? `${pidText(k).name}: ${t("dashboard.min")} ${fmtNum(shown[0], decimalsFor(k))} · ${t("dashboard.max")} ${fmtNum(shown[1], decimalsFor(k))} ${unit}` : pidText(k).name };
    });
    await copyCard(drawCard(t("charts.title"), lines, out, viewing?.session), "obd2-grafico", imageGuard());
  };

  const windowSel = h(
    "select",
    {
      "aria-label": t("charts.window"),
      onchange: (e: Event) => {
        const value = Number((e.target as HTMLSelectElement).value);
        windowS = value;
        refresh(true);
      },
    },
    WINDOWS.map((w) =>
      h(
        "option",
        { value: String(w), selected: w === windowS },
        w === 0 ? t("charts.all") : w < 60 ? t("charts.seconds", { n: w }) : t("charts.minutes", { n: w / 60 }),
      ),
    ),
  );
  const visibleRange = h("output", { class: "muted small mono" });
  const trimNote = h("p", { class: "muted small", hidden: true });
  const annotationList = h("div", { class: "chips" });
  const markerName = h("input", { type: "text", maxLength: 120, placeholder: t("charts.markerName"), "aria-label": t("charts.markerName") });
  const addMarker = () => {
    if (!archive) return;
    const point = markerTime ?? (viewport.min + viewport.max) / 2;
    void saveAnnotation({
      kind: "marker", name: markerName.value.trim(),
      timeMs: Math.round(Math.max(0, Math.min(point * 1000, archive.durationMs))),
    });
  };
  const saveExcerpt = (range: RecordingRange) => {
    if (!archive) return;
    const startMs = Math.max(0, Math.round(range.min * 1000));
    const endMs = Math.min(archive.durationMs, Math.round(range.max * 1000));
    if (endMs > startMs) void saveAnnotation({ kind: "excerpt", startMs, endMs });
  };
  const markerButton = button(t("charts.addMarker"), addMarker, "secondary");
  const excerptButton = button(t("charts.saveExcerpt"), () => saveExcerpt(viewport), "secondary");
  const refreshAnnotations = () => {
    const disabled = savingAnnotation || !canImportVehicleData();
    markerButton.disabled = markerName.disabled = disabled;
    excerptButton.disabled = disabled || !duration;
    annotationList.replaceChildren(...annotations.map((annotation) => {
      if (annotation.kind === "marker") {
        const time = annotation.timeMs / 1000;
        return button(`${recordingTime(time, 2)} · ${annotation.name || t("charts.unnamedMarker")}`, () => {
          showAt(time, Math.min(maxCount, Math.max(2, count)));
          markerTime = time;
        }, "ghost");
      }
      const min = annotation.startMs / 1000;
      const max = annotation.endMs / 1000;
      return button(t("charts.excerptRange", { from: recordingTime(min, 2), to: recordingTime(max, 2) }), () => {
        excerpt = { min, max };
        setRecordingWindow();
      }, "ghost");
    }));
  };
  async function saveAnnotation(annotation: RecordingAnnotation) {
    if (!archive || !viewing || savingAnnotation || !canImportVehicleData() || recordingIsDemo(viewing.session)) return;
    savingAnnotation = true;
    refreshAnnotations();
    try {
      const result = await api.historyAddAnnotation(archive.id, annotation);
      if (!current()) return;
      annotations = result;
      savedMarks = annotations.filter((item) => item.kind === "marker");
      archive.annotations = annotations;
      archive.saved = true;
      if (annotation.kind === "marker") markerName.value = "";
      if (!disposed) activePlots().forEach((plot) => plot.redraw());
      emit("history");
    } catch (error) {
      toast(errorText(error), "error");
    } finally {
      savingAnnotation = false;
      if (!disposed) refreshAnnotations();
    }
  }
  const stepWindow = (direction: number) => {
    excerpt = undefined;
    index = Math.max(0, Math.min(count - 1, index + direction));
    offset = 0;
    setRecordingWindow();
  };
  const moveWindow = (direction: number) => {
    excerpt = undefined;
    const start = Math.max(0, Math.min((count - 1) * 10, index * 10 + offset + direction));
    index = Math.floor(start / 10);
    offset = start % 10;
    setRecordingWindow();
  };
  const previousWindow = button("◀", () => stepWindow(-1), "ghost", { "aria-label": t("charts.previousWindow") });
  const nextWindow = button("▶", () => stepWindow(1), "ghost", { "aria-label": t("charts.nextWindow") });
  const zoomIn = button("+", () => zoom(1), "ghost", { "aria-label": t("charts.zoomIn") });
  const zoomOut = button("−", () => zoom(-1), "ghost", { "aria-label": t("charts.zoomOut") });
  const resetWindow = button(t("charts.fullRecording"), () => showAt(0, 1), "secondary");
  const defaultExcerptFormat = getLang() === "pt-BR" ? "csv_br" : "csv";
  const excerptFormatSel = h(
    "select",
    { "aria-label": t("charts.exportExcerptFormat") },
    h("option", { value: "csv_br", selected: defaultExcerptFormat === "csv_br" }, t("sessions.csvBr")),
    h("option", { value: "csv", selected: defaultExcerptFormat === "csv" }, t("sessions.csv")),
    h("option", { value: "json" }, t("sessions.json")),
    h("option", { value: "md" }, t("sessions.mdDirect")),
  );
  // Only the archive has a stable native source. An external JSON is unrelated to recorder.last.
  const archiveId = archive?.id;
  const canExportExcerpt = () => !disposed && !!archiveId && archive?.kind === "session"
    && state.viewSession === viewing && viewing?.archive?.id === archiveId && viewing.session === recording
    && canExport() && duration > 0;
  const exportExcerpt = async () => {
    if (!archive || !archiveId || !canExportExcerpt()) return;
    const format = excerptFormatSel.value as "csv" | "csv_br" | "json" | "md";
    const startMs = Math.max(0, Math.round(viewport.min * 1000));
    const endMs = Math.min(Math.round(duration * 1000), Math.round(viewport.max * 1000));
    if (endMs <= startMs) return;
    const ext = format === "json" ? "json" : format === "md" ? "md" : "csv";
    const revision = privacyRevision();
    const path = await pickExport(`${historyFileName(archive)}-${Math.round(viewport.min)}s-${Math.round(viewport.max)}s.${ext}`);
    if (!path || !canExportExcerpt() || revision !== privacyRevision()) return;
    await api.historyExportExcerpt(archiveId, format, path, startMs, endMs, true);
    toast(t("common.saved", { path }), "ok");
  };
  const exportExcerptBtn = button(t("charts.exportExcerpt"), async () => {
    if (exportExcerptBtn.classList.contains("busy")) return;
    await busy(exportExcerptBtn, exportExcerpt);
    if (!disposed) syncExcerptControls();
  }, "secondary", { title: t("charts.exportExcerptHelp") });
  const syncExcerptControls = () => {
    const disabled = !canExportExcerpt() || exportExcerptBtn.classList.contains("busy");
    exportExcerptBtn.disabled = disabled || viewport.max <= viewport.min;
    excerptFormatSel.disabled = disabled;
  };
  const updateRangeControls = () => {
    const width = viewport.max - viewport.min;
    previousWindow.disabled = index === 0 && offset === 0;
    nextWindow.disabled = index >= count - 1;
    zoomIn.disabled = count >= maxCount;
    zoomOut.disabled = count === 1;
    resetWindow.disabled = count === 1 && !excerpt;
    syncExcerptControls();
    const digits = width < 1 && width > 0 ? 2 : width < 10 && width > 0 ? 1 : 0;
    visibleRange.textContent = t(excerpt ? "charts.excerptRange" : "charts.visibleRange", {
      index: index + 1, count,
      from: recordingTime(viewport.min, digits), to: recordingTime(viewport.max, digits),
    });
  };
  const stackedBtn = h("button", {
    type: "button",
    "aria-pressed": String(viewMode === "stacked"),
    onclick: () => {
      if (viewMode === "stacked") return;
      viewMode = "stacked";
      syncModeButtons();
      buildPlots();
    },
  }, t("charts.stacked"));
  const overlayBtn = h("button", {
    type: "button",
    "aria-pressed": String(viewMode === "overlay"),
    onclick: () => {
      if (viewMode === "overlay") return;
      viewMode = "overlay";
      syncModeButtons();
      buildPlots();
    },
  }, t("charts.overlay"));
  const syncModeButtons = () => {
    stackedBtn.setAttribute("aria-pressed", String(viewMode === "stacked"));
    overlayBtn.setAttribute("aria-pressed", String(viewMode === "overlay"));
  };
  const modeToggle = h("div", { class: "seg", role: "group", "aria-label": t("charts.viewMode") }, stackedBtn, overlayBtn);
  const pauseBtn = button(t("charts.pause"), () => {
    paused = !paused;
    pauseBtn.textContent = paused ? t("charts.resume") : t("charts.pause");
    refresh();
  }, "ghost", { disabled: true });
  const copyBtn = button(t("share.copy"), copyPng, "secondary", { title: t("share.help"), disabled: true });
  const exportBtn = button(t("charts.exportPng"), exportPng, "ghost", { disabled: true });
  const heading = h("h1", { tabIndex: -1 }, t("charts.title"));
  const readingBtn = button("", async () => {
    await busy(readingBtn, () => startPolling(true));
    syncControls();
    if (readingBtn.hidden) heading.focus({ preventScroll: true });
  }, "primary");
  const connectLink = h("a", { class: "btn btn-primary", href: "#/connection" }, t("common.goToConnection"));
  const readingText = h("p", { role: "status" });
  const readingBanner = h("div", { class: "alert", hidden: true }, readingText, readingBtn, connectLink);

  const syncControls = () => {
    const data = hasSamples();
    pauseBtn.disabled = !paused && !data;
    copyBtn.disabled = !data || !canExport();
    exportBtn.disabled = !data || !canExport();
    if (viewing) {
      syncExcerptControls();
    }

    const connected = state.connection === "connected";
    let hint = "";
    if (live()) {
      if (!connected) hint = t("charts.connectToRead");
      else if (!state.polling) hint = t(data ? "charts.historyOnly" : "charts.readingOff");
      else if (!data && builtKeys.length) hint = t("charts.waitingData");
    }
    if (readingText.textContent !== hint) readingText.textContent = hint;
    const trimmed = live() && !windowS ? activeKeys().map((k) => state.history.get(k)).filter((s) => historyTrimmed(s)) : [];
    const note = trimmed.length ? t("charts.allTrimmed", { n: Math.min(...trimmed.map((s) => seriesMinutes(s!))) }) : "";
    if (trimNote.textContent !== note) trimNote.textContent = note;
    trimNote.hidden = !note;
    readingBanner.hidden = !hint;
    connectLink.hidden = connected;
    readingBtn.hidden = !connected || state.polling;
    if (!readingBtn.disabled) readingBtn.textContent = readingLabel();
  };

  const head = h(
    "div",
    { class: "page-head" },
    heading,
    h(
      "div",
      { class: "toolbar" },
      modeToggle,
      viewing ? null : h("label", { class: "inline" }, h("span", null, t("charts.window")), windowSel),
      viewing ? null : pauseBtn,
      copyBtn,
      exportBtn,
    ),
  );
  page.append(head);
  if (viewing) {
    page.append(
      h(
        "div",
        { class: "card recording-chart-header" },
        h("div", { class: "grow" },
          h("strong", null, t("charts.viewing", { name: viewing.name })),
          h("p", { class: "muted small" }, t("charts.recordingSummary", {
            duration: recordingTime(duration, duration > 0 && duration < 10 ? 1 : 0),
          })),
        ),
        button(t("charts.backToLive"), () => {
          state.viewSession = null;
          location.hash = "#/charts";
          window.dispatchEvent(new HashChangeEvent("hashchange"));
        }, "ghost"),
      ),
      h("div", { class: "row wrap chart-range", role: "group", "aria-label": t("charts.window") },
        visibleRange, zoomOut, zoomIn, previousWindow, nextWindow, resetWindow),
      // Closed by default, so that the first chart starts high on a small window.
      h("details", { class: "help chart-tools" }, h("summary", null, t("charts.tools")),
        archive ? h("div", { class: "row wrap" }, markerName, markerButton, excerptButton) : null,
        archive ? h("p", { class: "muted small" }, t("charts.annotationHelp")) : null,
        h("div", { class: "row wrap" }, excerptFormatSel, exportExcerptBtn),
        h("p", { class: "muted small" }, t("charts.windowKeys"))),
    );
    updateRangeControls();
    if (archive) {
      refreshAnnotations();
      page.append(annotationList);
    }
  } else if (live()) page.append(readingBanner, trimNote);
  page.append(presetRow, h("div", { class: "field" }, h("span", { class: "label" }, t("charts.params")), chips), picker);
  if (marks.length && (viewing || faults.length)) {
    // Jump chips: zoom all charts to 30 s around each marked event.
    page.append(
      h(
        "div",
        { class: "field" },
        h("span", { class: "label" }, t("marks.inChart")),
        h(
          "div",
          { class: "chips" },
          viewing ? null : h(
            "button",
            {
              type: "button",
              class: "chip",
              onclick: () => {
                windowS = 0;
                windowSel.value = "0";
                refresh(true);
              },
            },
            t("charts.all"),
          ),
          marks.map((mark, i) =>
            h(
              "button",
              {
                type: "button",
                class: "chip mark-chip",
                title: mark.fault ? eventLabel(mark.fault) : t("marks.jump", { n: i + 1 }),
                onclick: () => {
                  if (!viewing && mark.fault) jumpToFault(mark.faultIndex);
                  else showAt(mark.s, Math.max(1, Math.min(maxCount, 2 ** Math.round(Math.log2(duration / 30)))));
                },
              },
              `${mark.fault ? `▼ ${eventLabel(mark.fault)}` : `★${i + 1}`} · ${viewing ? recordingTime(mark.s, 1) : `${fmtNum(mark.s, 1)} s`}`,
            ),
          ),
        ),
      ),
    );
  }
  page.append(chartBox);
  renderPresets();
  renderChips();
  initialBuild = requestAnimationFrame(buildPlots);

  let raf = 0;
  const scheduleRefresh = () => {
    if (!raf) raf = requestAnimationFrame(() => ((raf = 0), refresh()));
  };
  const onTheme = () => {
    markColors = readMarkColors();
    buildPlots();
  };
  window.addEventListener("themechange", onTheme);
  const offs = [
    on("history", () => {
      if (recording && !current()) {
        clear(page);
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      }
    }),
    onPrivacyChange(syncControls),
    on("car-save", () => {
      syncControls();
      if (archive) {
        refreshAnnotations();
        syncExcerptControls();
      }
    }),
    on("frame", scheduleRefresh),
    on("seek", () => {
      pendingSeek = true;
      scheduleRefresh();
    }),
    // Seeking a replayed recording rebuilds the history from scratch.
    on("playback", () => {
      if (state.playback && state.playback.posMs !== lastPlaybackPos) {
        lastPlaybackPos = state.playback.posMs;
        pendingSeek = true;
      }
      scheduleRefresh();
    }),
    on("live-keys", renderAll),
    on("maker", renderAll),
    on("units", () => {
      fullStatistics.clear();
      renderAll();
    }),
    // Connecting tells which parameters the car answers.
    on("connection", () => {
      if (archive) {
        refreshAnnotations();
        syncExcerptControls();
      }
      if (selected().join() !== builtKeys.join()) {
        renderAll();
        return;
      }
      renderPresets();
      renderChips();
      if (!picker.hidden) renderPickerList();
      refresh();
    }),
  ];
  return () => {
    disposed = true;
    ++seriesGeneration;
    offs.forEach((f) => f());
    window.removeEventListener("themechange", onTheme);
    cancelAnimationFrame(initialBuild);
    cancelAnimationFrame(raf);
    destroyCurrentPlots();
  };
}
