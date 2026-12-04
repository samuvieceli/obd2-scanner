// Charts: one synchronized time chart per parameter (uPlot, bundled locally).
import uPlot from "uplot";
import { responsivePlot } from "../plot-size";
import { pickExport } from "../file-dialog";
import { api, type Session } from "../api";
import { pidText, t } from "../i18n";
import { confirmedParameterKeys, displayKeys, emit, isDemo, isLiveAvailable, isMakerKey, isSupported, on, readKeys, setChartKeys, state, vehicleParametersReady, type Series } from "../store";
import { CALC_KEYS, calcInputs, isCalc } from "../calc";
import { recordingValues, validFuelSnapshot } from "../fuel-calculation";
import { isDieselFuel } from "../fuels";
import { profile } from "../prefs";
import { calcValues } from "../trip";
import { CHART_PRESETS, chartPresetKeys, matchChartPreset, type ChartPresetId } from "../presets";
import { cssVar } from "../theme";
import { busy, button, clear, decimalsFor, displayValue, errorText, h, pidMatches, pidPickerText, pidTip, timestampForFile, toast, unitOf } from "../ui";
import { fmtNum } from "../i18n";
import { canImportVehicleData, recordingIsDemo } from "../recording-owner";
import type { RecordingAnnotation } from "../history";
import { copyCard, drawCard } from "../share";
import { jumpToFault, recordingDurationMs, recordingKeys } from "../playback";
import { playbackFaults } from "../playback-faults";
import { eventLabel } from "../blackbox";
import { readingLabel, startPolling } from "./dashboard";
import { recordingFrameIndex, recordingStatistics, type ReadingStatistics, type RecordingRange } from "../recording-statistics";

const PALETTE = ["--c1", "--c2", "--c3", "--c4", "--c5", "--c6"];
const WINDOWS = [30, 60, 300, 900, 0]; // seconds, 0 = all

const CATEGORY_ORDER = ["engine", "fuel", "air", "temperature", "emissions", "electrical", "vehicle"];

let windowS = 60;
/** Choice for a recording (opened or replayed); live data uses state.chartKeys. */
let recChosen: string[] | null = null;

function allowsEstimates(session: Session): boolean {
  return validFuelSnapshot(session.fuel_snapshot) && !isDieselFuel(session.fuel_snapshot.fuel);
}

const MAX_LINE_GAP_S = 10;
type RecordedPoint = [index: number, value: number];
type RecordedBin = { first?: RecordedPoint; last?: RecordedPoint; min?: RecordedPoint; max?: RecordedPoint };

/** Keep the extremes in each interval so narrow peaks survive downsampling. */
export async function recordedSeries(
  session: Session, keys: string[], current: () => boolean, range?: RecordingRange,
): Promise<Map<string, Series>> {
  const result = new Map(keys.map((key) => [key, { t: [], v: [] } as Series]));
  const frames = session.frames;
  const lastRead: (number | undefined)[] = keys.map(() => undefined);
  const series = keys.map((key) => result.get(key)!);
  const appendBin = (s: Series, b: RecordedBin) => {
    const points = [...new Set([b.first, b.min, b.max, b.last])].filter((p) => p !== undefined).sort((a, b) => a[0] - b[0]);
    for (const [index, value] of points) {
      s.t.push(frames[index].t_ms / 1000);
      s.v.push(value);
    }
  };
  const first = range ? Math.max(0, recordingFrameIndex(frames, range.min) - 1) : 0;
  const end = range ? Math.min(frames.length, recordingFrameIndex(frames, range.max, true) + 1) : frames.length;
  const stride = Math.max(1, Math.ceil((end - first) / 1500));
  const useDerived = keys.some(isCalc);
  const valuesAt = recordingValues();
  const context = validFuelSnapshot(session.fuel_snapshot) ? session.fuel_snapshot : undefined;
  const blocksPerYield = Math.max(1, Math.floor(8192 / stride));
  if (useDerived) for (let i = 0; i < first && current(); i++) {
    valuesAt(frames[i]);
    if (i > 0 && i % 8192 === 0) await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  let blocks = 0;
  for (let start = first; start < end && current(); start += stride) {
    const bins = keys.map((): RecordedBin => ({}));
    for (let i = start; i < Math.min(start + stride, end); i++) {
      const f = frames[i];
      const calc = useDerived ? calcValues(valuesAt(f), context) : undefined;
      const time = f.t_ms / 1000;
      for (let k = 0; k < keys.length; k++) {
        const key = keys[k];
        const v = f.values[key] ?? calc?.[key];
        const previous = lastRead[k];
        if (v === undefined || !Number.isFinite(v)) {
          if (previous !== undefined && time > previous && f.missing?.includes(key)) {
            appendBin(series[k], bins[k]);
            bins[k] = {};
            series[k].t.push(time);
            series[k].v.push(null);
            lastRead[k] = undefined;
          }
          continue;
        }
        if (previous !== undefined && time - previous > MAX_LINE_GAP_S) {
          appendBin(series[k], bins[k]);
          bins[k] = {};
          series[k].t.push((previous + time) / 2);
          series[k].v.push(null);
        }
        lastRead[k] = time;
        const bin = bins[k];
        const point: RecordedPoint = [i, v];
        bin.first ??= point;
        bin.last = point;
        if (!bin.min || v < bin.min[1]) bin.min = point;
        if (!bin.max || v > bin.max[1]) bin.max = point;
      }
    }
    bins.forEach((bin, index) => appendBin(series[index], bin));
    if (++blocks === blocksPerYield) {
      blocks = 0;
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
    }
  }
  return result;
}

export function fitRecordingWindow(min: number, max: number, duration: number) {
  const width = Math.min(duration, max - min);
  if (!(width > 0) || !Number.isFinite(width)) return { min: 0, max: duration };
  const from = Math.max(0, Math.min(min, duration - width));
  return { min: from, max: from + width };
}

export function recordingWindow(duration: number, count: number, index: number, offset = 0) {
  const width = duration / count;
  const start = index + offset / 10;
  return { min: start * width, max: start + 1 === count ? duration : (start + 1) * width };
}

function recordingTime(seconds: number, digits = 0): string {
  const factor = 10 ** digits;
  const rounded = Math.round(Math.max(0, seconds) * factor);
  const total = Math.floor(rounded / factor);
  const fraction = digits ? fmtNum((rounded % factor) / factor, digits).slice(1) : "";
  const clockSeconds = String(total % 60).padStart(2, "0");
  const minutes = Math.floor(total / 60);
  return minutes < 60
    ? `${String(minutes).padStart(2, "0")}:${clockSeconds}${fraction}`
    : `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, "0")}:${clockSeconds}${fraction}`;
}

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
  const statisticsRows = new Map<string, HTMLElement>();
  const faultTimes = new Set(faults.map((e) => e.t_ms));
  const marks = [
    ...(recording?.marks ?? []).filter((ms) => Number.isFinite(ms) && ms >= 0 && !faultTimes.has(ms)).map((ms) => ({ s: ms / 1000, fault: undefined, faultIndex: -1 })),
    ...faults.map((fault, faultIndex) => ({ s: fault.t_ms / 1000, fault, faultIndex })),
  ].sort((a, b) => a.s - b.s);
  const drawMarks = (u: uPlot) => {
    const savedMarks = annotations.filter((annotation) => annotation.kind === "marker");
    if (!marks.length && !savedMarks.length) return;
    const ctx = u.ctx;
    const { top, height, left, width } = u.bbox;
    const dpr = uPlot.pxRatio;
    const markColor = cssVar("--danger") || "#ef4444";
    ctx.save();
    ctx.strokeStyle = markColor;
    ctx.fillStyle = markColor;
    ctx.lineWidth = dpr * 1.5;
    ctx.setLineDash([6 * dpr, 4 * dpr]);
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    ctx.font = `${11 * dpr}px system-ui, sans-serif`;
    let previousTime = -1;
    marks.forEach((mark, i) => {
      if (mark.s === previousTime || (!viewing && mark.s > (state.playback?.posMs ?? 0) / 1000)) return;
      previousTime = mark.s;
      const x = Math.round(u.valToPos(mark.s, "x", true));
      if (!Number.isFinite(x) || x < left || x > left + width) return;
      ctx.beginPath();
      ctx.moveTo(x, top);
      ctx.lineTo(x, top + height);
      ctx.stroke();
      if (mark.fault) {
        ctx.beginPath();
        ctx.moveTo(x - 5 * dpr, top + 2 * dpr);
        ctx.lineTo(x + 5 * dpr, top + 2 * dpr);
        ctx.lineTo(x, top + 10 * dpr);
        ctx.fill();
      } else {
        ctx.fillText(`★${i + 1}`, x + 4 * dpr, top + 12 * dpr);
      }
    });
    ctx.strokeStyle = cssVar("--c1") || "#22d3ee";
    for (const { timeMs } of savedMarks) {
      const x = u.valToPos(timeMs / 1000, "x", true);
      if (!Number.isFinite(x) || x < left || x > left + width) continue;
      ctx.beginPath();
      ctx.moveTo(x, top);
      ctx.lineTo(x, top + height);
      ctx.stroke();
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
    if (live()) return state.liveKeys.filter((k) => (state.selectedPanelActive ? has(k) : isSupported(k)) || state.history.has(k));
    return avail.slice(0, 4);
  };

  /** Changes the charted parameters; live, the adapter starts reading new ones. */
  const choose = (keys: string[] | null) => {
    if (live()) {
      setChartKeys(keys);
      if (state.connection === "connected") api.setLive(readKeys(), state.polling).catch((e) => toast(errorText(e), "error"));
    } else recChosen = keys;
    renderAll();
  };

  const renderPresets = () => {
    presetRow.hidden = focused();
    if (presetRow.hidden) return;
    clear(presetRow);
    presetRow.append(h("span", { class: "muted small" }, t("charts.presets")));
    const active = matchChartPreset(stored(), has);
    for (const id of Object.keys(CHART_PRESETS) as ChartPresetId[]) {
      const keys = chartPresetKeys(id, has);
      // A recording has no dashboard to follow; skip groups with nothing to show.
      if (id === "dashboard" ? !live() : !keys?.length) continue;
      presetRow.append(
        h(
          "button",
          {
            type: "button",
            class: `chip ${id === active ? "on" : ""}`,
            "aria-pressed": String(id === active),
            title: t(`charts.preset.${id}.help`),
            onclick: () => choose(keys),
          },
          t(`charts.preset.${id}.name`),
        ),
      );
    }
  };

  const renderChips = () => {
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
          "aria-expanded": String(!picker.hidden),
          onclick: () => {
            picker.hidden = !picker.hidden;
            renderAll();
            if (!picker.hidden) picker.querySelector<HTMLInputElement>("input[type=search]")?.focus();
          },
        },
        picker.hidden ? `+ ${t("charts.choose")}` : t("charts.closePicker"),
      ),
    );
  };

  // Full list by category with a search box, like the dashboard's picker.
  let query = "";
  const pickerList = h("div", { class: "pid-picker-list" });
  const renderPickerList = () => {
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
  };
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

  const sync = uPlot.sync("obd");

  const applyTimeScale = (min: number, max: number) => {
    plots.forEach((plot) => plot.setScale("x", { min, max: max > min ? max : min + 1 }));
  };

  const replayWindow = () => {
    const p = state.playback;
    if (!p) return;
    const end = p.posMs / 1000;
    let min = Math.max(0, end - windowS);
    if (!windowS) for (const key of plots.keys()) min = Math.min(min, state.history.get(key)?.t[0] ?? end);
    applyTimeScale(min, end);
  };

  const updateRecordingPlots = () => {
    if (!viewing) return;
    const generation = ++seriesGeneration;
    const keys = [...plots.keys()];
    const overview = count === 1 && !excerpt;
    const missing = overview ? keys.filter((key) => !overviewSeries.has(key)) : keys;
    const range = overview ? undefined : viewport;
    const update = () => {
      plots.forEach((plot, key) => plot.setData(dataFor(key), false));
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
      });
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
    const missing = keys.filter((key) => !fullStatistics.has(key));
    if (missing.length) {
      const all = recordingStatistics(viewing.session, missing, undefined, true, () => !disposed);
      for (const key of missing) fullStatistics.set(key, all.then((data) => data.get(key) ?? null));
    }
    const all = Promise.all(keys.map((key) => fullStatistics.get(key)!));
    const visible = count === 1 && !excerpt ? all : recordingStatistics(
      viewing.session, keys, viewport, !!excerpt || viewport.max === duration, current,
    ).then((data) => keys.map((key) => data.get(key) ?? null));
    const fields = ["count", "min", "max", "mean", "median", "deviation", "p5", "p95"] as const;
    keys.forEach((key, i) => {
      const target = statisticsRows.get(key)!;
      const renderRow = (label: string, data: ReadingStatistics | null) => h("tr", null,
        h("th", { scope: "row" }, label),
        fields.map((field) => h("td", null, field === "count" ? fmtNum(data?.count ?? 0, 0)
          : data ? fmtNum(field === "deviation" ? Math.abs(displayValue(key, data[field]) - displayValue(key, 0))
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

  const buildPlots = () => {
    ++seriesGeneration;
    ++statisticsGeneration;
    statisticsRows.clear();
    plots.forEach((p) => p.destroy());
    plots.clear();
    clear(chartBox);
    const sel = selected();
    for (const key of sessionSeries.keys()) if (!sel.includes(key)) sessionSeries.delete(key);
    for (const key of overviewSeries.keys()) if (!sel.includes(key)) overviewSeries.delete(key);
    if (!sel.length) {
      chartBox.append(h("p", { class: "muted" }, t("charts.empty")));
      syncControls();
      return;
    }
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
      const axisColor = cssVar("--muted");
      const gridColor = cssVar("--grid");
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
            values: viewing ? (_u, values, _axis, _space, increment) =>
              values.map((v) => recordingTime(v, increment < 0.1 ? 2 : increment < 1 ? 1 : 0)) : undefined,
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
          { label: t(viewing ? "charts.elapsedTime" : "charts.time"), value: (_u, v) =>
            v == null ? "—" : viewing ? recordingTime(v, 2) : fmtNum(v, 1) },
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
      if (viewing) {
        slot.addEventListener("mousedown", () => slot.focus({ preventScroll: true }), true);
        slot.addEventListener("keydown", (event) => {
          if (event.target !== slot || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
          if (event.key === "ArrowLeft") stepWindow(-1);
          else if (event.key === "ArrowRight") stepWindow(1);
          else if (event.key === "1") moveWindow(-1);
          else if (event.key === "2") moveWindow(1);
          else if (archive && event.key.toLowerCase() === "m") {
            if (!event.repeat) addMarker();
          }
          else return;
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
      }
    });
    if (viewing) setRecordingWindow();
    else replayWindow();
    syncControls();
  };

  const dataFor = (key: string): uPlot.AlignedData => {
    const s = (viewing ? sessionSeries : state.history).get(key);
    if (!s || !s.t.length) return [[], []];
    const shown = (v: Series["v"]) => v.map((x) => x === null ? null : displayValue(key, x));
    // Include the cursor or final marker when it falls beyond the last sample
    // of this sensor. Null extends the axis without presenting a new reading.
    const end = Math.max(s.t.at(-1)!, viewing ? duration : (state.playback?.posMs ?? 0) / 1000, viewing ? 0 : (state.lastFrameT ?? 0));
    let i = 0;
    if (windowS && !viewing) {
      i = s.t.length - 1;
      while (i > 0 && s.t[i - 1] >= end - windowS) i--;
    }
    const xs = s.t.slice(i);
    const ys = shown(s.v.slice(i));
    if (recording && xs.at(-1)! < end) {
      xs.push(end);
      ys.push(null);
    }
    return [xs, ys];
  };

  const refresh = (changeReplayWindow = false) => {
    // An opened recording does not change; redrawing would undo the zoom.
    const replaying = !!state.playback;
    if ((!paused || (replaying && changeReplayWindow)) && !viewing) {
      plots.forEach((p, key) => p.setData(dataFor(key), !replaying));
      if (replaying) replayWindow();
    }
    syncControls();
  };

  const hasSamples = () => [...plots.values()].some((p) => p.data[1].some((value) => value != null));

  /** All visible charts stacked in one picture, each with its title. */
  const composeCharts = (): HTMLCanvasElement | null => {
    if (!hasSamples()) return null;
    const canvases = [...plots.entries()].map(([k, p]) => ({ key: k, canvas: p.root.querySelector("canvas") as HTMLCanvasElement }));
    const scale = uPlot.pxRatio;
    const titleH = Math.round(28 * scale);
    const padding = Math.round(8 * scale);
    const w = Math.max(...canvases.map((c) => c.canvas.width));
    const hgt = canvases.reduce((a, c) => a + c.canvas.height + titleH, 0) + 2 * padding;
    const out = document.createElement("canvas");
    out.width = w;
    out.height = hgt;
    const ctx = out.getContext("2d")!;
    ctx.fillStyle = cssVar("--surface") || "#111827";
    ctx.fillRect(0, 0, w, hgt);
    ctx.font = `${14 * scale}px system-ui, sans-serif`;
    let y = padding;
    for (const c of canvases) {
      ctx.fillStyle = cssVar("--text") || "#fff";
      const unit = unitOf(c.key);
      ctx.fillText(`${pidText(c.key).name}${unit ? ` (${unit})` : ""}`, 12 * scale, y + 18 * scale);
      y += titleH;
      ctx.drawImage(c.canvas, 0, y);
      y += c.canvas.height;
    }
    return out;
  };

  const canExport = () => !isDemo() && (!recording || !recordingIsDemo(recording));

  const exportPng = async () => {
    if (!canExport()) return;
    const connectionId = state.connectionId;
    const out = composeCharts();
    if (!out) return;
    const blob = await new Promise<Blob | null>((r) => out.toBlob(r, "image/png"));
    if (!blob || state.connectionId !== connectionId) return;
    const path = await pickExport(`obd2-grafico-${timestampForFile()}.png`);
    if (!path || isDemo() || state.connectionId !== connectionId) return;
    try {
      const bytes = Array.from(new Uint8Array(await blob.arrayBuffer()));
      if (!canExport() || state.connectionId !== connectionId) return;
      await api.saveFile(path, bytes);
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
      const mm = (viewing ? null : state.minmax[k]) ?? null;
      const unit = unitOf(k);
      return { text: mm ? `${pidText(k).name}: ${t("dashboard.min")} ${fmtNum(displayValue(k, mm[0]), decimalsFor(k))} · ${t("dashboard.max")} ${fmtNum(displayValue(k, mm[1]), decimalsFor(k))} ${unit}` : pidText(k).name };
    });
    await copyCard(drawCard(t("charts.title"), lines, out, viewing?.session), "obd2-grafico");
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
      annotations = await api.historyAddAnnotation(archive.id, annotation);
      archive.annotations = annotations;
      archive.saved = true;
      if (annotation.kind === "marker") markerName.value = "";
      if (!disposed) plots.forEach((plot) => plot.redraw());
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
  const updateRangeControls = () => {
    const width = viewport.max - viewport.min;
    previousWindow.disabled = index === 0 && offset === 0;
    nextWindow.disabled = index >= count - 1;
    zoomIn.disabled = count >= maxCount;
    zoomOut.disabled = count === 1;
    resetWindow.disabled = count === 1 && !excerpt;
    const digits = width < 1 && width > 0 ? 2 : width < 10 && width > 0 ? 1 : 0;
    visibleRange.textContent = t(excerpt ? "charts.excerptRange" : "charts.visibleRange", {
      index: index + 1, count,
      from: recordingTime(viewport.min, digits), to: recordingTime(viewport.max, digits),
    });
  };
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

    const connected = state.connection === "connected";
    let hint = "";
    if (live()) {
      if (!connected) hint = t("charts.connectToRead");
      else if (!state.polling) hint = t(data ? "charts.historyOnly" : "charts.readingOff");
      else if (!data && plots.size) hint = t("charts.waitingData");
    }
    if (readingText.textContent !== hint) readingText.textContent = hint;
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
            frames: fmtNum(viewing.session.frames.length, 0),
          })),
        ),
        button(t("charts.backToLive"), () => {
          state.viewSession = null;
          location.hash = "#/charts";
          window.dispatchEvent(new HashChangeEvent("hashchange"));
        }, "ghost"),
      ),
      h("div", { class: "row chart-range", role: "group", "aria-label": t("charts.window") },
        visibleRange, zoomOut, zoomIn, previousWindow, nextWindow, resetWindow,
        h("span", { class: "muted small" }, t("charts.windowKeys"))),
    );
    updateRangeControls();
    if (archive) {
      refreshAnnotations();
      page.append(h("div", { class: "field" },
        h("div", { class: "row wrap" }, markerName, markerButton, excerptButton),
        h("p", { class: "muted small" }, t("charts.annotationHelp")), annotationList));
    }
  } else if (live()) page.append(readingBanner);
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
  const initialBuild = requestAnimationFrame(buildPlots);

  let raf = 0;
  const onTheme = () => buildPlots();
  window.addEventListener("themechange", onTheme);
  const offs = [
    on("frame", () => {
      if (!raf) raf = requestAnimationFrame(() => ((raf = 0), refresh()));
    }),
    // Seeking a replayed recording rebuilds the history from scratch.
    on("playback", () => {
      if (!raf) raf = requestAnimationFrame(() => ((raf = 0), refresh()));
    }),
    on("live-keys", renderAll),
    on("maker", renderAll),
    // Connecting tells which parameters the car answers.
    on("connection", () => {
      if (archive) refreshAnnotations();
      if (selected().join() !== [...plots.keys()].join()) {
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
    plots.forEach((p) => p.destroy());
  };
}
