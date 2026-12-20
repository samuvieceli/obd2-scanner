// Performance tests screen: 0–100, 100–0, 40–80 and 80–120 km/h, detected
// automatically while driving (see perf.ts for the detection rules).
import { api, type PerformanceEvent } from "../api";
import { debugEvent } from "../debuglog";
import { fmtNum, getLang, t } from "../i18n";
import { emit, freshValue, hasLiveSource, invalidateLiveReadings, notSaving, on, readKeys, setTestActive, state } from "../store";
import { PERF_TESTS, PerfDetector, addPerfResults, chosenTest, isShownResult, loadPerfResults, removePerfResultsOf, type PerfAbort, type PerfResult, type PerfTestId } from "../perf";
import { button, clear, confirmSheet, errorText, h, leaveOnDisconnect, notConnected, toast } from "../ui";
import { FIRST_PROFILE, profile, saveProfile } from "../prefs";
import { displayUnit, toDisplay } from "../units";

/** Test name, with the mph equivalent when speeds are shown in mph. */
export function testLabel(from: number, to: number): string {
  const base = `${from}–${to} km/h`;
  if (displayUnit("km/h") !== "mph") return base;
  const mph = (v: number) => fmtNum(toDisplay("km/h", v), 0);
  return `${base} (${mph(from)}–${mph(to)} mph)`;
}

export function fmtDistance(m: number): string {
  return displayUnit("km") === "mi" ? `${fmtNum(m * 3.28084, 0)} ft` : `${fmtNum(m, 1)} m`;
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  if (!hasLiveSource()) {
    page.append(h("h1", null, t("perf.title")), notConnected());
    return;
  }

  let me = profile();
  let attemptRevision = 0;
  // One test at a time: the one the driver picked (kept per car).
  let chosen = chosenTest(me.perfTest);
  let discarded: PerfAbort | undefined;
  const makeDetector = () => new PerfDetector(PERF_TESTS.filter((d) => d.id === chosen), (_, reason) => {
    discarded = reason;
  });
  let detector = makeDetector();
  // The list holds every car; this screen only shows this car's results.
  // Saving adds to (or clears from) the stored list, never rewrites it from
  // what was shown, so the other cars' results stay untouched.
  const mineOnly = () => loadPerfResults().filter((r) => (r.profileId ?? FIRST_PROFILE) === me.id && isShownResult(r));
  let history = mineOnly();
  const live = !state.playback;
  const wasPolling = state.polling;
  const connectionId = state.connectionId;
  let precise = false;
  let running = false;
  let switching = false;
  let disposed = false;
  let deadline = 0;
  let lastSpeedAt = 0;
  let speedTimes: number[] = [];

  const note = (event: PerformanceEvent, isPrecise = precise) => {
    if (!live || notSaving()) return;
    const recordingId = state.recording.recording ? state.recording.activeId : null;
    if (!recordingId) return;
    void api.performanceEvent(connectionId, recordingId, chosen, isPrecise, event, state.linkRevision).catch((e) => {
      const code = e && typeof e === "object" && "code" in e && typeof (e as { code?: unknown }).code === "string"
        ? (e as { code: string }).code : "unknown";
      debugEvent("error", "performance event failed", { code });
    });
  };

  const connected = () => state.connection === "connected" && state.connectionId === connectionId;
  const setPolling = (mode: "normal" | "performance" | "precise", on = true) =>
    api.setLive(mode === "normal" ? readKeys() : [...new Set(["speed", ...readKeys()])], on, mode, connectionId);

  const applyPolling = async (mode: "performance" | "precise") => {
    await setPolling(mode);
    if (!disposed && connected()) {
      const changed = !state.polling;
      state.polling = true;
      if (changed) emit("connection");
    }
  };

  const endAttempt = (reason?: PerfAbort) => {
    if (reason && (precise || running)) {
      note({ state: "discarded", reason });
      showDiscard(reason);
    }
    running = false;
    setTestActive("performance", false);
    if (precise) {
      precise = false;
      speedTimes = [];
      if (!disposed && connected()) {
        void applyPolling("performance").catch((error) => {
          if (!disposed && connected()) {
            void applyPolling("performance").catch(() => toast(errorText(error), "error"));
          }
        });
      }
    }
    detector.reset();
    updatePrecision();
  };

  const speedEl = h("span", { class: "perf-speed" }, "—");
  const speedUnit = h("span", { class: "unit" });
  const subtitle = h("p", { class: "muted small" }, t("profiles.resultsOf", { name: me.name }));
  let displayedSpeed: number | undefined;
  const liveStatusEl = h("p", { class: "perf-status", "aria-live": "polite" });
  const rateEl = h("p", { class: "muted small" });
  const outcome = h("p", { class: "muted small", "aria-live": "polite" });
  const showDiscard = (reason: PerfAbort) => {
    outcome.textContent = t("perf.discarded", { reason: t(`perf.reasons.${reason}`) });
  };
  const cards = new Map<PerfTestId, { status: HTMLElement; last: HTMLElement; best: HTMLElement; el: HTMLElement }>();
  const grid = h("div", { class: "perf-grid" });
  const historyBox = h("div");
  const choices: HTMLInputElement[] = [];

  for (const def of PERF_TESTS) {
    const status = h("p", { class: "perf-status" });
    const last = h("p", { class: "perf-time" }, "—");
    const best = h("p", { class: "muted small" });
    const choice = h("input", {
        type: "radio",
        name: "perf-test",
        checked: def.id === chosen,
        onchange: () => {
          endAttempt("changed");
          chosen = def.id;
          if (!notSaving()) saveProfile({ perfTest: chosen }, me.id);
          // A run in progress is dropped: start clean with the new test.
          detector = makeDetector();
          note({ state: "selected" });
          renderCards();
        },
      });
    choices.push(choice);
    const toggle = h("label", { class: "check" }, choice, h("span", null, t("perf.choose")));
    const el = h("article", { class: "card perf-card" }, h("h2", null, testLabel(def.from, def.to)), h("p", { class: "muted small" }, t(`perf.tests.${def.id}`)), last, best, status, toggle);
    grid.append(el);
    cards.set(def.id, { status, last, best, el });
  }

  const fmtTime = (run: PerfResult) =>
    `${run.sampleHz < 4 ? "≈ " : ""}${fmtNum(run.timeS, run.sampleHz >= 8 ? 2 : 1)} s`;
  const fmtDate = (ms: number) => new Date(ms).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });

  const renderCards = () => {
    const statuses = detector.status();
    for (const def of PERF_TESTS) {
      const c = cards.get(def.id)!;
      const st = statuses.find((x) => x.test === def.id) ?? { test: def.id, phase: "off" as const };
      const labelText =
        st.phase === "off"
          ? t("perf.off")
          : st.phase === "running"
          ? t("perf.running", { s: fmtNum(st.elapsedS ?? 0, 1) })
          : st.phase === "ready"
            ? t(`perf.ready.${st.test}`)
            : t(`perf.waiting.${st.test}`);
      c.el.classList.toggle("off", st.phase === "off");
      c.el.classList.toggle("running", st.phase === "running");
      c.el.classList.toggle("ready", st.phase === "ready");
      c.status.textContent = labelText;
      if (def.id === chosen) {
        liveStatusEl.textContent = `${testLabel(def.from, def.to)}: ${labelText}`;
      }
      const mine = history.filter((r) => r.test === st.test);
      const lastR = mine[mine.length - 1];
      c.last.textContent = lastR ? fmtTime(lastR) : "—";
      const best = mine.reduce<PerfResult | null>((b, r) => (!b || r.timeS < b.timeS ? r : b), null);
      c.best.textContent = best ? t("perf.best", { time: fmtTime(best), date: fmtDate(best.at) }) : t("perf.noResult");
    }
  };

  const renderHistory = () => {
    clear(historyBox);
    if (!history.length) {
      historyBox.append(h("p", { class: "muted" }, t("perf.historyEmpty")));
      return;
    }
    historyBox.append(
      h(
        "div",
        { class: "table-wrap" },
        h(
          "table",
          { class: "table" },
          h(
            "thead",
            null,
            h("tr", null, [t("perf.when"), t("perf.test"), t("perf.time"), t("perf.distance"), t("perf.avgG"), t("perf.samples")].map((c) => h("th", null, c))),
          ),
          h(
            "tbody",
            null,
            [...history].reverse().map((r) => {
              const def = PERF_TESTS.find((d) => d.id === r.test)!;
              return h(
                "tr",
                null,
                h("td", null, fmtDate(r.at)),
                h("td", null, testLabel(def.from, def.to)),
                h("td", { class: "num" }, h("strong", null, fmtTime(r))),
                h("td", { class: "num" }, fmtDistance(r.distanceM)),
                h("td", { class: "num" }, `${fmtNum(Math.abs(r.avgG), 2)} g`),
                h("td", { class: "num", title: r.sampleHz < 4 ? t("perf.lowRate") : "" }, `${fmtNum(r.sampleHz, 1)}/s${r.sampleHz < 4 ? " ⚠" : ""}`),
              );
            }),
          ),
        ),
      ),
      button(t("perf.clear"), async () => {
        if (notSaving() || state.deletingProfile) {
          toast(t("carSave.importBlocked"), "info");
          return;
        }
        const owner = me.id;
        const ok = await confirmSheet(t("perf.clearConfirm", { name: me.name }), { kind: "warning", okLabel: t("perf.clear"), cancelLabel: t("common.cancel") }).catch(() => false);
        if (!ok || disposed || notSaving() || state.deletingProfile || profile().id !== owner) return;
        if (removePerfResultsOf(owner)) history = [];
        else toast(t("perf.saveFailed"), "error");
        renderHistory();
        renderCards();
      }, "ghost", { disabled: notSaving() || state.deletingProfile, title: notSaving() || state.deletingProfile ? t("carSave.importBlocked") : undefined }),
    );
  };

  const precisionNote = h("p", { class: "muted small", "aria-live": "polite" });
  const precision = button(t("perf.preciseOnce"), async () => {
    if (precise) {
      endAttempt("cancelled");
      renderCards();
      return;
    }
    if (running) endAttempt("changed");
    const revision = attemptRevision;
    switching = true;
    updatePrecision();
    try {
      await applyPolling("precise");
      if (disposed) return;
      if (state.vehicleError || revision !== attemptRevision) {
        if (connected()) await applyPolling("performance");
        return;
      }
      invalidateLiveReadings();
      detector.reset();
      speedTimes = [];
      precise = true;
      lastSpeedAt = performance.now();
      deadline = lastSpeedAt + 45_000;
      outcome.textContent = "";
      note({ state: "armed" });
      renderCards();
    } catch (error) {
      if (!disposed) toast(errorText(error), "error");
    } finally {
      switching = false;
      updatePrecision();
    }
  }, "secondary");

  const updatePrecision = () => {
    precision.disabled = !live || switching;
    choices.forEach((choice) => { choice.disabled = switching; });
    precision.textContent = t(precise ? "perf.preciseCancel" : "perf.preciseOnce");
    precisionNote.textContent = precise
      ? t("perf.preciseActive")
      : live ? t("perf.preciseHelp") : "";
  };

  page.append(
    h("h1", null, t("perf.title")),
    h("p", { class: "lead" }, t("perf.intro")),
    subtitle,
    h("div", { class: "alert alert-warning" }, h("p", null, t("perf.safety"))),
    h("div", { class: "perf-live card" }, h("div", null, speedEl, speedUnit),
      h("div", null, ...(live ? [precision, precisionNote] : []), liveStatusEl, rateEl, outcome)),
    grid,
    h("section", { class: "card" }, h("h2", null, t("perf.history")), historyBox),
  );

  const onFrame = () => {
    // Only a speed read in this very frame: an old one with a new time
    // would distort the times and the acceleration.
    const v = freshValue("speed");
    const tS = state.lastSpeedT;
    if (v === undefined || tS === undefined || switching || (live && precise !== state.preciseFrame)) return;
    lastSpeedAt = performance.now();
    displayedSpeed = v;
    speedEl.textContent = fmtNum(toDisplay("km/h", v), 0);
    if (speedTimes.length && tS <= speedTimes[speedTimes.length - 1]) speedTimes = [];
    speedTimes.push(tS);
    while (speedTimes[0] < tS - 2) speedTimes.shift();
    const rate = speedTimes.length > 1 ? (speedTimes.length - 1) / (tS - speedTimes[0]) : 0;
    rateEl.textContent = t(rate >= 8 ? "perf.rateGood" : rate >= 4 ? "perf.rateOk" : "perf.rateLow", { rate: fmtNum(rate, 1) });
    discarded = undefined;
    const done = detector.push(tS, v).map((r) => ({ ...r, profileId: me.id }));
    if (discarded) {
      note({ state: "discarded", reason: discarded });
      showDiscard(discarded);
      if (precise) endAttempt();
    }
    const nowRunning = detector.status().some((status) => status.phase === "running");
    if (nowRunning && !running) {
      outcome.textContent = "";
      note({ state: "started" });
      if (precise) deadline = lastSpeedAt + 65_000;
    }
    running = nowRunning;
    setTestActive("performance", running);
    for (const r of done) {
      note({
        state: "finished",
        time_ms: Math.round(r.timeS * 1000),
        distance_dm: Math.round(r.distanceM * 10),
        rate_deci_hz: Math.round(r.sampleHz * 10),
      });
    }
    if (done.length && precise) endAttempt();
    // A replayed recording or the virtual car shows its times but does not enter this car's history.
    if (done.length && (state.playback || notSaving())) {
      for (const r of done) {
        const def = PERF_TESTS.find((d) => d.id === r.test)!;
        toast(t("perf.done", { test: testLabel(def.from, def.to), time: fmtTime(r) }), "info");
      }
    } else if (done.length) {
      const saved = addPerfResults(done);
      // Shown either way; kept in the history only when it was saved.
      history = saved ? mineOnly() : [...history, ...done];
      for (const r of done) {
        const def = PERF_TESTS.find((d) => d.id === r.test)!;
        toast(t("perf.done", { test: testLabel(def.from, def.to), time: fmtTime(r) }), "ok");
      }
      if (!saved) toast(t("perf.saveFailed"), "error");
      renderHistory();
    }
    renderCards();
  };

  const refresh = () => {
    speedUnit.textContent = " " + displayUnit("km/h");
    speedEl.textContent = displayedSpeed === undefined ? "—" : fmtNum(toDisplay("km/h", displayedSpeed), 0);
    PERF_TESTS.forEach((def, i) => {
      choices[i].checked = def.id === chosen;
      cards.get(def.id)!.el.querySelector("h2")!.textContent = testLabel(def.from, def.to);
    });
    renderCards();
    renderHistory();
  };
  refresh();
  updatePrecision();
  if (live) {
    void applyPolling("performance").catch((error) => toast(errorText(error), "error"));
    note({ state: "selected" });
  }
  const watchdog = window.setInterval(() => {
    if (!(precise || running) || !live) return;
    const now = performance.now();
    const reason = now - lastSpeedAt > 3_000 ? "gap" : precise && now >= deadline ? "timeout" : undefined;
    if (!reason) return;
    endAttempt(reason);
    rateEl.textContent = "";
    renderCards();
  }, 250);
  let lastRecordingId: string | null = state.recording.recording ? state.recording.activeId : null;
  const offs = [
    on("frame", onFrame),
    on("units", refresh),
    on("profile", () => {
      const next = profile();
      subtitle.textContent = t("profiles.resultsOf", { name: next.name });
      if (next.id === me.id) {
        me = next;
        return;
      }
      ++attemptRevision;
      endAttempt("changed");
      me = next;
      chosen = chosenTest(me.perfTest);
      detector = makeDetector();
      history = mineOnly();
      speedTimes = [];
      displayedSpeed = undefined;
      rateEl.textContent = outcome.textContent = "";
      refresh();
    }),
    on("car-save", () => {
      ++attemptRevision;
      endAttempt();
      renderHistory();
      renderCards();
    }),
    on("link", () => {
      if (!live) return;
      if (state.vehicleError || (state.link && ["recovering", "reconnecting"].includes(state.link.state))) {
        ++attemptRevision;
        endAttempt("connection");
        renderCards();
      } else if (connected() && !switching && !precise) {
        void applyPolling("performance").catch((error) => toast(errorText(error), "error"));
      }
    }),
    on("recording", () => {
      const nextId = state.recording.recording ? state.recording.activeId : null;
      if (nextId && nextId !== lastRecordingId) {
        note({ state: precise ? "armed" : "selected" });
      }
      lastRecordingId = nextId;
    }),
    leaveOnDisconnect(t("perf.interrupted")),
  ];
  return () => {
    disposed = true;
    window.clearInterval(watchdog);
    offs.forEach((f) => f());
    endAttempt(connected() ? "left" : "connection");
    if (live && connected()) {
      const targetPolling = wasPolling;
      void setPolling("normal", targetPolling)
        .then(() => {
          if (connected()) {
            state.polling = targetPolling;
            emit("connection");
          }
        })
        .catch(() => {
          if (connected()) emit("connection");
        });
    }
  };
}
