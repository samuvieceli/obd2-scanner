// Guided tests screen: step-by-step checks that turn live readings into an
// indication anyone can read. Each test is a tab; its logic lives in a pure
// module (battery.ts, …) and this file only draws it and feeds it samples.
import type uPlot from "uplot";
import { responsivePlot } from "../plot-size";
import { api, type MonitorState } from "../api";
import { fmtNum, pidText, t } from "../i18n";
import { checkpointState, isSeeking } from "../playback";
import { emit, freshValue, recentValue, hasLiveSource, isSupported, on, readKeys, setTestActive, state } from "../store";
import { ALTERNATOR_FIRST, BatteryTest, NORMAL_ORDER, overall, type BatteryResult, type Grade, type Reading } from "../battery";
import { LOAD_BINS, MIN_SECONDS, RPM_BINS, TrimMap, gradeTrim, type Pattern } from "../trims";
import { O2Test, RPM_RANGE, WARM_C, WINDOW_S, type O2Result, type Verdict } from "../o2test";
import { RECENT_KM } from "../prepurchase";
import { cssVar } from "../theme";
import { button, clear, errorText, fmtValue, h, infoTip, leaveOnDisconnect, notConnected, toast, unitOf } from "../ui";
import { copyResultButton, keepResult, lastResultCard } from "./guided-last";
import type { Line } from "../share";

type Panel = (box: HTMLElement) => (() => void) | void;

export type GuidedTestId = "battery" | "o2" | "trims";

const TESTS: { id: GuidedTestId; panel: Panel }[] = [
  { id: "battery", panel: batteryPanel },
  { id: "o2", panel: o2Panel },
  { id: "trims", panel: trimsPanel },
];

export const GUIDED_TESTS = TESTS.map((x) => x.id);

let lastTab: GuidedTestId = "battery";
/** The next battery test starts at the alternator: the problem was seen with the engine running. */
let alternatorFirst = false;

/** Opens the screen on one test (from a problem found elsewhere or from the search). */
export function openGuidedTest(id: GuidedTestId, from?: "alternator") {
  const here = location.hash === "#/guided";
  // The test on screen goes on, instead of starting over.
  if (here && lastTab === id && !from) return;
  lastTab = id;
  alternatorFirst = from === "alternator";
  // Already on that screen: no hashchange would fire, so send one.
  if (here) window.dispatchEvent(new HashChangeEvent("hashchange"));
  else location.hash = "#/guided";
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("guided.title")), h("p", { class: "lead" }, t("guided.intro")));
  if (!hasLiveSource()) {
    page.append(notConnected());
    return;
  }

  const tabs = h("div", { class: "tabs", role: "tablist" });
  const box = h("div", { id: "guided-panel", role: "tabpanel" });
  page.append(tabs, box);
  let cleanup: (() => void) | void;
  const tabButtons = new Map<string, HTMLButtonElement>();

  const open = (id: GuidedTestId) => {
    cleanup?.();
    lastTab = id;
    for (const [tid, btn] of tabButtons) {
      const active = tid === id;
      btn.className = active ? "tab active" : "tab";
      btn.setAttribute("aria-selected", String(active));
      btn.tabIndex = active ? 0 : -1;
    }
    box.setAttribute("aria-labelledby", `guided-tab-${id}`);
    clear(box);
    cleanup = (TESTS.find((x) => x.id === id) ?? TESTS[0]).panel(box);
  };
  for (const test of TESTS) {
    const btn = h(
      "button",
      {
        id: `guided-tab-${test.id}`,
        type: "button",
        role: "tab",
        "aria-controls": "guided-panel",
        onclick: () => open(test.id),
      },
      t(`guided.tabs.${test.id}`),
    );
    tabButtons.set(test.id, btn);
    tabs.append(btn);
  }
  tabs.addEventListener("keydown", (e) => {
    const idx = TESTS.findIndex((x) => x.id === lastTab);
    let nextIdx = -1;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") nextIdx = (idx + 1) % TESTS.length;
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") nextIdx = (idx - 1 + TESTS.length) % TESTS.length;
    else if (e.key === "Home") nextIdx = 0;
    else if (e.key === "End") nextIdx = TESTS.length - 1;
    if (nextIdx < 0) return;
    e.preventDefault();
    const next = TESTS[nextIdx].id;
    open(next);
    tabButtons.get(next)?.focus();
  });
  open(lastTab);
  setTestActive("guided", !state.playback);
  const offConn = leaveOnDisconnect(t("guided.interrupted"));
  return () => {
    offConn();
    cleanup?.();
    setTestActive("guided", false);
  };
}

// ---------------------------------------------------------------------------
// Shared helpers

/** Value of `key` in the newest live frame, or undefined if it was not in it. */
const fresh = freshValue;

/**
 * Polls only `keys` while a test runs; gives the dashboard its keys back after.
 * `withTrip`: a test made while driving, which must not take from a trip or
 * from the trip computer the readings they count with.
 */
export function focusPolling(withTrip = false) {
  const wasPolling = state.polling;
  const { connectionId, linkRevision } = state;
  const sameConnection = () => state.connection === "connected" && state.connectionId === connectionId && state.linkRevision === linkRevision;
  let current = "";
  let restored = false;
  let focus: typeof state.testFocus = null;
  return {
    set: async (keys: string[]) => {
      const id = keys.join(",");
      if (restored || !sameConnection() || id === current) return;
      // Warn once: while the test runs, only its values go into a recording.
      if (!current && state.recording.recording) toast(t("guided.recordingNote"));
      if (!current && !withTrip && state.journeyActive) toast(t("guided.tripNote"));
      current = id;
      state.testFocus = focus = { keys, withTrip };
      try {
        await api.setLive(readKeys(), true, "guided", connectionId, linkRevision);
        if (!restored && sameConnection()) {
          state.polling = true;
          emit("connection");
        }
      } catch (e) {
        toast(errorText(e), "error");
      }
    },
    restore: () => {
      if (restored) return;
      restored = true;
      if (state.testFocus === focus) state.testFocus = null;
      if (!sameConnection()) return;
      api.setLive(readKeys(), wasPolling, "normal", connectionId, linkRevision).catch(() => undefined);
      state.polling = wasPolling;
      emit("connection");
    },
  };
}

function gradeBadge(g: Grade): HTMLElement {
  const cls = g === "ok" ? "badge-ok" : g === "warn" ? "badge-warn" : "badge-danger";
  return h("span", { class: `badge ${cls}` }, t(`guided.grade.${g}`));
}

const isDemo = () => !!state.adapter?.transport.startsWith("Demo");

// ---------------------------------------------------------------------------
// Battery and alternator

function batteryPanel(box: HTMLElement): () => void {
  if (state.playback) {
    box.append(h("div", { class: "alert" }, h("p", null, t("guided.needsLive"))));
    return () => undefined;
  }
  const order = alternatorFirst ? ALTERNATOR_FIRST : NORMAL_ORDER;
  alternatorFirst = false;
  let test = new BatteryTest(order);
  const polling = focusPolling();
  // Adapter reading first; the engine computer's reading if the adapter has none.
  let vKey = "battery_voltage";

  const voltsEl = h("span", { class: "perf-speed" }, "—");
  const rateEl = h("p", { class: "muted small" });
  const stepsEl = h("ol", { class: "guided-steps" });
  const resultEl = h("div");
  const demoEl = h("div", { class: "actions" });

  const keysFor = () => (test.needsRpm() ? [vKey, "rpm"] : [vKey]);

  const fmtV = (v: number) => `${fmtNum(v, 2)} V`;
  const readingLine = (r: Reading | undefined, what: string): HTMLElement | null =>
    r
      ? h(
          "p",
          { class: "guided-reading" },
          h("strong", null, fmtV(r.volts)),
          " ",
          gradeBadge(r.grade),
          " ",
          t(`battery.verdict.${what}.${r.grade}`),
          r.note ? h("span", { class: "muted small" }, ` ${t(`battery.notes.${r.note}`)}`) : null,
        )
      : null;

  let renderedPhase = "";
  let progressEl: HTMLProgressElement | null = null;
  const render = () => {
    const st = test.status();
    const r = test.result;
    const phaseKey = `${test.ignitionOn}:${st.step}:${st.charge}:${st.hold ?? ""}:${st.interruption ?? ""}:${st.progress > 0}:${Boolean(r.rest)}:${Boolean(r.crank)}:${Boolean(r.idle)}:${Boolean(r.loaded)}:${r.crank === null ? r.crankMissed : ""}:${isDemo()}`;
    if (phaseKey === renderedPhase) {
      if (progressEl && st.progress > 0) progressEl.value = st.progress;
      return;
    }
    renderedPhase = phaseKey;
    progressEl = null;
    const idx = st.step === "done" ? order.length : order.indexOf(st.step);
    clear(stepsEl);
    order.forEach((step, i) => {
      const state_ = i < idx ? "done" : i === idx ? "current" : "todo";
      const body: (HTMLElement | string | null)[] = [h("h3", null, t(`battery.steps.${step}.title`))];
      const demoCharge = step === "charge" && isDemo();
      if (state_ === "current") {
        const sub = demoCharge ? `battery.demo.${st.charge}`
          : step === "charge" ? `battery.steps.charge.${st.charge}`
          : step === "rest" && test.ignitionOn ? "battery.steps.rest.doIgnitionOn"
          : `battery.steps.${step}.do`;
        if (step === "rest" && order !== NORMAL_ORDER) body.push(h("p", null, t("battery.steps.rest.afterCharge")));
        body.push(h("p", null, t(sub)));
        // The adapter may go dark without the ignition: measure with it on.
        if (step === "rest" && !test.ignitionOn && !isDemo()) {
          body.push(h("p", { class: "small" }, t("battery.steps.rest.adapterOff"), " ", button(t("battery.steps.rest.useIgnitionOn"), () => {
            test.restWithIgnitionOn();
            renderedPhase = "";
            render();
          }, "ghost", { class: "btn btn-ghost btn-sm" })));
        }
        if (st.hold && !demoCharge) body.push(h("p", { class: "warn-text small" }, t(`battery.hold.${st.hold}`)));
        if (test.needsRestConfirmation() && !isDemo()) {
          body.push(button(t("battery.confirmRest"), () => {
            test.confirmRestEngineOff();
            render();
          }, "ghost"));
        }
        if (st.interruption) body.push(h("p", { class: "warn-text small", role: "status" }, t(`battery.interruption.${st.interruption}`)));
        if (st.progress > 0) {
          progressEl = h("progress", { max: 1, value: st.progress });
          body.push(progressEl);
        }
      }
      if (step === "rest") {
        body.push(readingLine(r.rest, "rest"));
        if (r.rest && r.restIgnitionOn) body.push(h("p", { class: "muted small" }, t("battery.notes.ignition_on")));
      }
      if (step === "crank") {
        if (r.crank) body.push(readingLine(r.crank, "crank"));
        else if (r.crank === null) body.push(h("p", { class: "muted" }, t(`battery.crankMissed.${r.crankMissed}`)));
      }
      if (step === "charge") {
        if (r.idle) body.push(h("p", { class: "muted small" }, t("battery.atIdle")), readingLine(r.idle, "charge"));
        if (r.loaded) body.push(h("p", { class: "muted small" }, t("battery.atLoad")), readingLine(r.loaded, "charge"));
        if (!demoCharge && (r.loaded || (state_ === "current" && st.charge === "loaded"))) {
          body.push(h("p", { class: "muted small" }, t("battery.headlightsNote")));
        }
      }
      stepsEl.append(h("li", { class: `guided-step ${state_}` }, ...body));
    });
    renderResult(r, st.step === "done");
    renderDemo();
  };

  const renderResult = (r: BatteryResult, done: boolean) => {
    clear(resultEl);
    if (!done) return;
    const g = overall(r);
    resultEl.append(
      h(
        "section",
        { class: "card" },
        h("h2", null, t("battery.summary"), " ", g ? gradeBadge(g) : null),
        h("p", null, t(`battery.overall.${g ?? "none"}`)),
        h("p", { class: "muted small" }, t("battery.precision")),
        h("div", { class: "actions" }, copyResultButton("battery", () => resultLines(r))),
      ),
    );
  };

  /** The readings as text, for the kept result and its picture. */
  const resultLines = (r: BatteryResult): Line[] => {
    const line = (label: string, reading: Reading | null | undefined, what: string): Line[] => reading ? [
      { text: `${label} ${fmtV(reading.volts)} (${t(`guided.grade.${reading.grade}`)})`, bold: true, gap: true },
      { text: [t(`battery.verdict.${what}.${reading.grade}`), reading.note ? t(`battery.notes.${reading.note}`) : ""].filter(Boolean).join(" ") },
    ] : [];
    const g = overall(r);
    return [
      ...line(`${t("battery.steps.rest.title")}:`, r.rest, "rest"),
      ...line(`${t("battery.steps.crank.title")}:`, r.crank, "crank"),
      ...line(`${t("battery.steps.charge.title")}. ${t("battery.atIdle")}`, r.idle, "charge"),
      ...line(`${t("battery.steps.charge.title")}. ${t("battery.atLoad")}`, r.loaded, "charge"),
      { text: t(`battery.overall.${g ?? "none"}`), gap: true },
    ];
  };
  const keep = () => {
    const r = test.result;
    if (overall(r)) keepResult("battery", () => resultLines(r), Boolean(r.rest && r.crank !== undefined && r.idle && r.loaded));
  };

  // Demo: the virtual engine can be stopped and started from here too.
  let demoShown = "";
  const renderDemo = () => {
    // Redrawn only when it changes, so a click is never lost to a redraw.
    const id = `${test.step}:${state.demoEngineOff}`;
    if (id === demoShown) return;
    demoShown = id;
    clear(demoEl);
    if (!isDemo()) return;
    const step = test.step;
    if (step === "rest" && !state.demoEngineOff) demoEl.append(demoButton("ATSIMOFF", "battery.demo.stop", true));
    if (step === "crank" && state.demoEngineOff) demoEl.append(demoButton("ATSIMON", "battery.demo.start", false));
  };
  let disposed = false;
  const demoButton = (cmd: string, label: string, off: boolean) =>
    button(t(label), async () => {
      const connectionId = state.connectionId;
      try {
        await api.sendRaw(cmd, 1000);
        if (disposed || state.connectionId !== connectionId) return;
        state.demoEngineOff = off;
        renderDemo();
      } catch (e) {
        if (disposed || state.connectionId !== connectionId) return;
        toast(errorText(e), "error");
      }
    }, "ghost");

  const restart = () => {
    keep();
    test = new BatteryTest(order);
    if (vKey !== "battery_voltage") test.restWithIgnitionOn();
    void polling.set(keysFor());
    render();
  };

  box.append(
    h("div", { class: "alert alert-warning" }, h("p", null, t("battery.safety"))),
    lastResultCard("battery") ?? "",
    h(
      "div",
      { class: "perf-live card" },
      h("div", null, voltsEl, " ", infoTip(t("battery.sourceTip"))),
      h("div", null, rateEl),
    ),
    stepsEl,
    h("div", { class: "actions" }, button(t("battery.skip"), () => {
      test.skip();
      void polling.set(keysFor());
      render();
    }, "ghost"), button(t("battery.restart"), restart, "ghost")),
    demoEl,
    resultEl,
  );

  const onFrame = () => {
    const tS = state.lastFrameT;
    const v = fresh(vKey);
    rateEl.textContent = t("guided.rate", { rate: fmtNum(state.rateHz, 1) });
    if (tS === undefined) return;
    voltsEl.textContent = v === undefined ? "—" : fmtV(v);
    test.push(tS, v, fresh("rpm"));
    void polling.set(keysFor());
    render();
  };
  const onDropped = () => {
    if (state.lastDeferred.includes(vKey) && vKey === "battery_voltage" && isSupported("module_voltage")) {
      vKey = "module_voltage";
      // The engine computer only answers with the ignition on.
      test.restWithIgnitionOn();
      void polling.set(keysFor());
    }
  };
  const onLink = () => {
    if (state.link?.state === "recovering" || state.link?.state === "reconnecting" || state.vehicleError) {
      test.adapterReset();
      render();
    }
  };

  render();
  void polling.set(keysFor());
  const offs = [on("frame", onFrame), on("frame", onDropped), on("link", onLink), on("units", render)];
  return () => {
    disposed = true;
    offs.forEach((f) => f());
    polling.restore();
    keep();
  };
}

// ---------------------------------------------------------------------------
// Oxygen sensors and catalytic converter

const PRE_KEYS: [string, boolean][] = [
  ["o2_b1s1", false],
  ["lambda_b1s1", true],
  ["wb_lambda_s1", true],
];
const CLEAR_KEYS = ["distance_since_clear", "warmups_since_clear"];

function o2Panel(box: HTMLElement): () => void {
  const pre = PRE_KEYS.find(([k]) => isSupported(k));
  if (!pre) {
    box.append(h("div", { class: "alert" }, h("p", null, t("o2test.noSensor"))));
    return () => undefined;
  }
  const [preKey, wide] = pre;
  const postKey = isSupported("o2_b1s2") ? "o2_b1s2" : undefined;
  const live = !state.playback;
  const polling = focusPolling();
  // The "since codes were cleared" counters are read once, then dropped from polling.
  let clearKeys = live ? CLEAR_KEYS.filter(isSupported) : [];
  const clearInfo: Record<string, number> = {};
  const keys = () => ["rpm", "coolant_temp", preKey, ...(postKey ? [postKey] : []), ...clearKeys].filter((k) => k === "rpm" || isSupported(k));
  let test = new O2Test(wide, !!postKey);

  const statusEl = h("div", { class: "card" });
  const plotSlot = h("div");
  const plotBox = h("div", { class: "chart-card" }, plotSlot);
  const resultEl = h("div");
  const historyEl = h("section", { class: "card" });

  // Live chart of both sensors over the measuring window.
  const color1 = cssVar("--c1") || "#22d3ee";
  const color2 = cssVar("--c2") || "#f59e0b";
  const axis = cssVar("--muted");
  const grid = cssVar("--grid");
  const unitPre = wide ? "λ" : "V";
  const plot = responsivePlot(
    plotSlot,
    {
      height: 220,
      legend: { show: true },
      cursor: { drag: { x: false, y: false } },
      scales: { x: { time: false }, v: { range: [0, 1.1] }, l: { range: [0.8, 1.2] } },
      axes: [
        { stroke: axis, grid: { stroke: grid }, ticks: { stroke: grid }, label: t("charts.time"), labelSize: 18, size: 36 },
        { scale: wide ? "l" : "v", stroke: axis, grid: { stroke: grid }, ticks: { stroke: grid }, size: 48, values: (_u, vals) => vals.map((v) => fmtNum(v, 2)) },
        ...(wide ? [{ scale: "v", side: 1 as const, stroke: axis, grid: { show: false }, size: 48, values: (_u: uPlot, vals: number[]) => vals.map((v) => fmtNum(v, 1)) }] : []),
      ],
      series: [
        { label: t("charts.time"), value: (_u, v) => (v == null ? "—" : fmtNum(v, 1)) },
        { label: `${pidText(preKey).short} (${unitPre})`, scale: wide ? "l" : "v", stroke: color1, width: 2, points: { show: false } },
        { label: postKey ? `${pidText(postKey).short} (V)` : "—", scale: "v", stroke: color2, width: 2, points: { show: false }, show: !!postKey },
      ],
    },
    [[], [], []],
  );

  const refreshPlot = () => {
    const s = state.history.get(preKey);
    if (!s || !s.t.length) return;
    const from = s.t[s.t.length - 1] - WINDOW_S - 5;
    let i = s.t.length;
    while (i > 0 && s.t[i - 1] >= from) i--;
    const x = s.t.slice(i);
    const post = postKey ? state.history.get(postKey) : undefined;
    // Align the downstream values on the upstream timestamps (same frames) in O(N + M).
    let postVals: (number | null)[];
    if (!post || !post.t.length) {
      postVals = x.map(() => null);
    } else {
      postVals = new Array(x.length);
      const pt = post.t;
      const pv = post.v;
      const pn = pt.length;
      let lo = 0;
      let hi = pn;
      const firstX = x[0];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (pt[mid] < firstX) lo = mid + 1;
        else hi = mid;
      }
      let j = lo;
      for (let k = 0; k < x.length; k++) {
        const tt = x[k];
        while (j < pn && pt[j] < tt) j++;
        if (j < pn && pt[j] === tt) {
          let last = j;
          while (last + 1 < pn && pt[last + 1] === tt) last++;
          postVals[k] = pv[last];
          j = last;
        } else {
          postVals[k] = null;
        }
      }
    }
    plot.setData([x, s.v.slice(i), postVals]);
  };

  const verdictLine = (v: Verdict | undefined, what: string) =>
    v ? h("p", { class: "guided-reading" }, h("strong", null, t(`o2test.${what}`)), " ", gradeBadge(v.grade), " ", t(`o2test.verdicts.${v.id}`)) : null;

  const renderResult = (r: O2Result | undefined) => {
    clear(resultEl);
    if (!r) return;
    const fmtTrace = (label: string, signal: O2Result["pre"], narrow: boolean) => {
      const tr = signal.trace;
      return h(
        "li",
        null,
        `${label}: `,
        t("o2test.samples", { n: signal.samples, rate: fmtNum(signal.rateHz, 1) }),
        tr && narrow ? " · " + t("o2test.crossings", { n: fmtNum(tr.crossPer10s, 1) }) : "",
        tr ? " · " + t("o2test.swing", { v: fmtNum(tr.amp, 2), unit: narrow ? "V" : unitPre }) : "",
      );
    };
    resultEl.append(
      h(
        "section",
        { class: "card" },
        h("h2", null, t("o2test.result")),
        !r.temperatureConfirmed ? h("p", { class: "guided-reading" }, gradeBadge("warn"), " ",
          t("o2test.temperatureUnconfirmed", { warm: WARM_C })) : null,
        verdictLine(r.sensor, "sensorLabel"),
        wide ? h("p", { class: "muted small" }, t("o2test.wideNote")) : null,
        verdictLine(r.catalyst, "catalystLabel"),
        !postKey ? h("p", { class: "muted small" }, t("o2test.noPost")) : null,
        h(
          "ul",
          { class: "muted small" },
          fmtTrace(pidText(preKey).short, r.pre, !wide),
          r.post && postKey ? fmtTrace(pidText(postKey).short, r.post, true) : null,
        ),
        h("p", { class: "muted small" }, t("o2test.precision")),
        h("div", { class: "actions" }, button(t("battery.restart"), () => {
          test = new O2Test(wide, !!postKey);
          render();
        }, "ghost"), copyResultButton("o2", () => resultLines(r))),
      ),
    );
    if (live) keepResult("o2", () => resultLines(r), true);
  };
  const resultLines = (r: O2Result): Line[] => [
    ...(r.temperatureConfirmed ? [] : [{ text: t("o2test.temperatureUnconfirmed", { warm: WARM_C }) }]),
    ...([[r.sensor, "sensorLabel"], [r.catalyst, "catalystLabel"]] as const).flatMap(([v, label]) => v ? [
      { text: `${t(`o2test.${label}`)} ${t(`guided.grade.${v.grade}`)}`, bold: true, gap: true },
      { text: t(`o2test.verdicts.${v.id}`) },
    ] : []),
    { text: t("o2test.precision"), muted: true, gap: true },
  ];

  // Readiness and "since codes were cleared": what reveals codes erased before a sale.
  let disposed = false;
  const connectionId = state.connectionId;
  let readinessDone = !live;
  let catalystMonitor: MonitorState | undefined;
  const renderHistory = () => {
    clear(historyEl);
    historyEl.append(h("h2", null, t("o2test.history"), " ", infoTip(t("o2test.historyTip"))));
    const items: HTMLElement[] = [];
    if (catalystMonitor) items.push(h("li", null, t("o2test.monitor", { state: t(`vehicle.state.${catalystMonitor}`) })));
    if (clearInfo.distance_since_clear !== undefined) items.push(h("li", null, t("o2test.sinceClearKm", { km: fmtNum(clearInfo.distance_since_clear, 0) })));
    if (clearInfo.warmups_since_clear !== undefined) items.push(h("li", null, t("o2test.sinceClearWarmups", { n: fmtNum(clearInfo.warmups_since_clear, 0) })));
    historyEl.append(
      items.length
        ? h("ul", null, ...items)
        : h("p", { class: "muted" }, t(!live ? "o2test.historyLive" : readinessDone ? "o2test.historyUnavailable" : "common.loading")),
    );
    // The distance tells best whether the codes were cleared lately; an
    // incomplete monitor alone also happens long after a clear.
    const km = clearInfo.distance_since_clear;
    // Same limit as the pre-purchase check, so both screens agree.
    const recent = km !== undefined ? km < RECENT_KM : catalystMonitor === "incomplete";
    if (recent) historyEl.append(h("div", { class: "alert alert-warning" }, h("p", null, t("o2test.recentClear"))));
    else if (catalystMonitor === "incomplete") historyEl.append(h("p", { class: "muted small" }, t("o2test.monitorIncompleteOld", { km: fmtNum(km ?? 0, 0) })));
    historyEl.append(h("p", { class: "muted small" }, t("o2test.mode06")));
  };

  const phaseTitle = h("h2");
  const phaseDesc = h("p");
  const phaseProg = h("progress", { max: 1, value: 0, hidden: true });
  const phaseStats = h("p", { class: "muted small" });
  statusEl.append(phaseTitle, phaseDesc, phaseProg, phaseStats);
  let renderedPhase = "";
  let renderedResult: O2Result | undefined;

  const render = () => {
    const ph = test.phase;
    const rpm = state.latest.rpm;
    const cool = state.latest.coolant_temp;
    if (ph !== renderedPhase) {
      renderedPhase = ph;
      phaseTitle.textContent = t(`o2test.phase.${ph}`);
      phaseDesc.textContent = t(`o2test.do.${ph}`, { warm: WARM_C, lo: RPM_RANGE[0], hi: RPM_RANGE[1], s: WINDOW_S });
      phaseProg.hidden = ph !== "measuring";
    }
    if (ph === "measuring") phaseProg.value = test.progress();
    phaseStats.textContent =
      `${pidText("rpm").short}: ${rpm === undefined ? "—" : fmtNum(rpm, 0)} · ${pidText("coolant_temp").short}: ${cool === undefined ? "—" : `${fmtValue("coolant_temp", cool)} ${unitOf("coolant_temp")}`} · ${t("guided.rate", { rate: fmtNum(state.rateHz, 1) })}`;
    if (test.result !== renderedResult) {
      renderedResult = test.result;
      renderResult(test.result);
    }
    renderDemo();
  };

  const demoEl = h("div", { class: "actions" });
  let demoShown = false;
  const renderDemo = () => {
    if (demoShown || !isDemo() || !live) return;
    demoShown = true;
    let rev = false;
    const b: HTMLButtonElement = button(t("o2test.demo.rev"), async () => {
      if (disposed || state.connectionId !== connectionId || b.disabled) return;
      b.disabled = true;
      try {
        await api.sendRaw(rev ? "ATSIMDRIVE" : "ATSIMREV", 1000);
        if (disposed || state.connectionId !== connectionId) return;
        rev = !rev;
        b.textContent = t(rev ? "o2test.demo.drive" : "o2test.demo.rev");
      } catch (e) {
        if (!disposed && state.connectionId === connectionId) toast(errorText(e), "error");
      } finally {
        if (!disposed) b.disabled = false;
      }
    }, "ghost");
    demoEl.append(b);
  };

  box.append(
    h("p", { class: "muted" }, t("o2test.intro")),
    h("div", { class: "alert alert-warning" }, h("p", null, t("o2test.safety"))),
    (live && lastResultCard("o2")) || "",
    statusEl,
    demoEl,
    plotBox,
    resultEl,
    historyEl,
  );

  let raf = 0;
  let pendingRender = false;
  const scheduleUi = (renderToo: boolean) => {
    if (renderToo) pendingRender = true;
    if (!raf) {
      raf = requestAnimationFrame(() => {
        raf = 0;
        if (disposed) return;
        refreshPlot();
        if (pendingRender) {
          pendingRender = false;
          render();
        }
      });
    }
  };

  const onFrame = () => {
    const tS = state.lastFrameT;
    if (tS === undefined) return;
    for (const k of clearKeys) {
      const v = fresh(k);
      if (v !== undefined) clearInfo[k] = v;
    }
    if (clearKeys.length && clearKeys.every((k) => clearInfo[k] !== undefined || state.lastDeferred.includes(k))) {
      clearKeys = [];
      renderHistory();
      if (live) void polling.set(keys());
    }
    const before = test.phase;
    test.push(tS, { rpm: fresh("rpm"), coolant: fresh("coolant_temp"), pre: fresh(preKey), post: postKey ? fresh(postKey) : undefined });
    scheduleUi(before !== test.phase || test.phase !== "done");
  };

  render();
  renderHistory();
  if (live) {
    void polling.set(keys());
    api
      .readReadiness()
      .then((r) => {
        if (disposed || state.connectionId !== connectionId) return;
        readinessDone = true;
        catalystMonitor = r.monitors.find((m) => m.key === "catalyst")?.state;
        renderHistory();
      })
      .catch(() => {
        if (disposed || state.connectionId !== connectionId) return;
        readinessDone = true;
        renderHistory();
      });
  }
  const offs = [on("frame", onFrame), on("units", render)];
  return () => {
    disposed = true;
    cancelAnimationFrame(raf);
    offs.forEach((f) => f());
    plot.destroy();
    if (live) polling.restore();
  };
}

// ---------------------------------------------------------------------------
// Fuel trim map. It fills in the background from any live frame that carries
// the trims (the dashboard reads them by default), so a normal drive builds it.

const TRIM_KEYS = ["rpm", "engine_load", "stft_b1", "ltft_b1", "closed_loop_b1", "coolant_temp"];
let trimMap = new TrimMap();
let trimSource: unknown = null;
let trimEpoch = state.vehicleEpoch;

export function initTrimCollector() {
  // A new connection or another recording starts a new map.
  const sourceNow = () => state.playback ?? (state.connection === "connected" ? state.adapter : null);
  const check = () => {
    const src = sourceNow();
    if ((src && src !== trimSource) || trimEpoch !== state.vehicleEpoch) trimMap = new TrimMap();
    trimEpoch = state.vehicleEpoch;
    trimSource = src;
  };
  on("connection", check);
  on("playback", check);
  on("dtcs", check);
  on("seek", () => (trimMap = new TrimMap()));
  checkpointState(() => {
    const saved = structuredClone(trimMap);
    return () => { trimMap = Object.assign(new TrimMap(), structuredClone(saved)); };
  });
  on("frame", () => {
    check();
    trimMap.push({
      rpm: fresh("rpm"),
      load: fresh("engine_load"),
      stft: fresh("stft_b1"),
      ltft: fresh("ltft_b1"),
      closedLoop: recentValue("closed_loop_b1"),
      coolant: recentValue("coolant_temp"),
      t: state.lastFrameT,
    });
  });
}

function trimsPanel(box: HTMLElement): () => void {
  if (!isSupported("stft_b1") || !isSupported("ltft_b1")) {
    box.append(h("div", { class: "alert" }, h("p", null, t("trims.noTrims"))));
    return () => undefined;
  }
  const live = !state.playback;
  const polling = focusPolling(true);
  const gridEl = h("div", { class: "table-wrap" });
  const verdictEl = h("section", { class: "card" });
  const countEl = h("p", { class: "muted small" });

  const fmtPct = (v: number) => `${v > 0 ? "+" : ""}${fmtNum(v, 1)}%`;
  const rpmLabel = (i: number) =>
    i === 0 ? `< ${fmtNum(RPM_BINS[0], 0)}` : i === RPM_BINS.length ? `≥ ${fmtNum(RPM_BINS[i - 1], 0)}` : `${fmtNum(RPM_BINS[i - 1], 0)}–${fmtNum(RPM_BINS[i], 0)}`;
  const loadLabel = (i: number) =>
    i === 0 ? `< ${LOAD_BINS[0]}%` : i === LOAD_BINS.length ? `≥ ${LOAD_BINS[i - 1]}%` : `${LOAD_BINS[i - 1]}–${LOAD_BINS[i]}%`;

  let shownPattern: Pattern | "" = "";
  const render = () => {
    const m = trimMap;
    clear(gridEl);
    const rows = [...m.cells.keys()].reverse();
    gridEl.append(
      h(
        "table",
        { class: "table trim-map" },
        h(
          "thead",
          null,
          h("tr", null, h("th", null, t("trims.loadRpm")), ...RPM_BINS.concat([Infinity]).map((_x, c) => h("th", { class: "num" }, `${rpmLabel(c)} rpm`))),
        ),
        h(
          "tbody",
          null,
          rows.map((r) =>
            h(
              "tr",
              null,
              h("th", { scope: "row" }, h("div", null, t(`trims.rows.${r}`)), h("div", { class: "muted small" }, `${t("trims.load")} ${loadLabel(r)}`)),
              ...m.cells[r].map((cell, c) => {
                const v = m.mean(r, c);
                const g = v === undefined ? "none" : gradeTrim(v);
                return h(
                  "td",
                  { class: `num trim-cell trim-${g}`, title: t("trims.cellTip", { n: cell.n, s: Math.round(cell.secs), min: MIN_SECONDS }) },
                  h("strong", null, v === undefined ? "·" : fmtPct(v)),
                  h("div", { class: "muted small" }, t("trims.samples", { n: cell.n })),
                );
              }),
            ),
          ),
        ),
      ),
    );
    countEl.textContent = t("trims.counts", { used: m.used, skipped: m.skipped }) + (m.knowsLoop ? "" : ` ${t("trims.noLoopInfo")}`);
    const p = m.pattern();
    if (p !== shownPattern) {
      shownPattern = p;
      clear(verdictEl);
      const grade = p === "ok" ? "ok" : p === "not_enough" || p === "mixed" ? null : "warn";
      verdictEl.append(
        h("h2", null, t("trims.result"), " ", grade ? gradeBadge(grade) : null),
        h("p", null, t(`trims.patterns.${p}`)),
        h("p", { class: "muted small" }, t("trims.precision")),
      );
    }
  };

  box.append(
    h("p", { class: "muted" }, t("trims.intro")),
    h(
      "ul",
      { class: "legend-list small" },
      h("li", null, gradeBadge("ok"), " ", t("trims.legend.ok")),
      h("li", null, gradeBadge("warn"), " ", t("trims.legend.warn")),
      h("li", null, gradeBadge("bad"), " ", t("trims.legend.bad")),
    ),
    gridEl,
    countEl,
    h("div", { class: "actions" }, button(t("battery.restart"), () => {
      trimMap = new TrimMap();
      shownPattern = "";
      render();
    }, "ghost")),
    verdictEl,
  );

  render();
  if (live) void polling.set(TRIM_KEYS.filter((k) => k === "rpm" || isSupported(k)));
  let last = 0;
  let pending = false;
  const offs = [
    on("seek", () => { pending = true; }),
    on("playback", () => {
      if (!isSeeking() && (pending || !state.playback?.playing)) {
        pending = false;
        render();
      }
    }),
    on("frame", () => {
      if (isSeeking()) {
        pending = true;
        return;
      }
      // Redraw at most twice a second: the map changes slowly.
      const now = Date.now();
      if (now - last < 500) return;
      last = now;
      render();
    }),
  ];
  return () => {
    offs.forEach((f) => f());
    if (live) polling.restore();
  };
}
