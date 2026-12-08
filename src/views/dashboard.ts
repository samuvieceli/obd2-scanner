import { extremeOf } from "../extremes";
import { canAddress } from "../units";
// Live dashboard: value cards for the selected parameters + interpretation.
import { api } from "../api";
import { pidText, t } from "../i18n";
import { confirmedParameterKeys, DEFAULT_KEYS, displayKeys, emit, hasLiveReadings, hasLiveSource, invalidateLiveReadings, isDemo, isLiveAvailable, notSaving, isSupported, meta, on, readKeys, setDashboardPanel, setLiveKeys, setProblemPanel, shownValue, state, supportStatus, vehicleParametersReady } from "../store";
import { warmBadge, busy, button, clear, confirmSheet, displayValue, errorText, fmtValue, h, infoTip, notConnected, pidMatches, pidPickerText, pidTip, toast, toastAction, unitOf } from "../ui";
import type { Category } from "../api";
import { findingList } from "./findings";
import { makerPicker } from "./maker-picker";
import { checkMakerSupport } from "../maker";
import { diagnosticParameterMode, PARAMETER_MODES, type ParameterMode } from "./parameter-modes";
import { makeGauge } from "../gauge";
import { activeAlerts } from "../alerts";
import { fmtNum, getLang } from "../i18n";
import { consumption, displayUnit, toDisplay } from "../units";

function fmtEconomy(kmPerL: number): string {
  const [v, unit] = consumption(kmPerL);
  return `${fmtNum(v, 1)} ${unit}`;
}
import { calibratedFills, calibrationMethod, cancelFill, captureFuelSnapshot, dieselVehicle, fillTracker, meters, replayFuelSnapshot, resetTrip, resetTripMeter, setTripComputer, setTripRunning, startFillTracker, trip } from "../trip";
import { distanceText, openRefuelDialog, volumeText } from "./refuel-dialog";
import { TRIP_IDS, average, averageSpeed, type TripId } from "../trips";
import { lastDrive, showSummary } from "./drive-summary";
import { CURRENCY, tripCost } from "../cost";
import { flexPair, type FuelId } from "../fuels";
import { PANEL_TITLE_MAX, duplicateNamedPanel, prefs, profile, removeNamedPanel, restoreNamedPanel, saveNamedPanel, saveProfile, updateNamedPanel, type SavedPanel } from "../prefs";
import { saveDiagnostics } from "../recording-diagnostics";
import { currentHistoryVehicle, promptAfterRecording } from "../history";
import { goToDisplacement } from "./engine-settings";
import { recordingStoppedNotice } from "../recording-events";
import { PRESETS, PROBLEM_IDS, matchPreset, presetAfterClick, presetKeys, problemPanelKeys, type PresetId, type ProblemId } from "../presets";

const CATEGORY_ORDER: Category[] = ["engine", "fuel", "air", "temperature", "emissions", "electrical", "vehicle"];

export async function startPolling(on_: boolean) {
  const attempt = state.connectionId;
  await api.setLive(readKeys(), on_);
  // The link may have been closed or replaced while the adapter answered: the
  // answer then belongs to a connection that no longer exists.
  if (attempt !== state.connectionId || state.connection !== "connected") return;
  state.polling = on_;
  state.readingPaused = !on_;
  if (!on_) invalidateLiveReadings();
  emit("connection");
}

/** Opening the Live dashboard or the HUD starts reading, unless the user
 *  paused it. Reading then goes on in other screens (charts, trip computer). */
export async function autoStartReading() {
  if (state.connection !== "connected" || state.playback || state.polling || state.readingPaused) return;
  try {
    await startPolling(true);
  } catch (e) {
    toast(errorText(e), "error");
  }
}

/** Text of the reading button: "Pause", "Resume" (after a pause) or "Start". */
export function readingLabel(): string {
  if (state.polling) return t("dashboard.stopReading");
  return t(state.readingPaused ? "dashboard.resumeReading" : "dashboard.startReading");
}

export async function toggleRecording({ prompt = true, allowUnsaved = false } = {}) {
  const starting = !state.recording.recording;
  if (starting && (isDemo() || (!allowUnsaved && notSaving()))) return;
  const connectionId = state.connectionId;
  const activeId = state.recording.activeId;
  const recording = starting
    // A car without a confirmed owner does not enter the history.
    ? await api.startRecording(connectionId, { ...currentHistoryVehicle(), demo: notSaving() }, captureFuelSnapshot(), getLang())
    : await api.stopRecording(activeId);
  if (starting && state.connectionId !== connectionId) return;
  state.recording = recording;
  emit("recording");
  // Codes, readiness and Mode 06 are saved with the recording.
  const finishedId = !starting && !recording.recording && recording.lastId && (activeId === null || recording.lastId === activeId)
    ? recording.lastId
    : null;
  if (starting) {
    // The reads below pause the live values for about 2 seconds.
    if (state.connection === "connected" && !isDemo() && !state.playback) toast(t("sessions.recordingPause"), "info");
    saveDiagnostics("start", recording.activeId);
  }
  else if (finishedId) saveDiagnostics("end", finishedId);
  if (!starting) recordingStoppedNotice(state.recording.events ?? []);
  if (finishedId) {
    emit("history");
    if (prompt) {
      if (recording.lastFrames > 0) await promptAfterRecording(recording);
      else toast(t("sessions.replayEmpty"), "info");
    }
  }
  // A recording only gets frames while reading: start reading with it.
  if (starting && !state.polling && !state.playback) {
    await startPolling(true).catch((error) => toast(errorText(error), "error"));
  }
  return recording;
}

/** Marks this moment of the recording (button or Space key). */
export async function markEvent() {
  if (!state.recording.recording) return;
  try {
    state.recording = await api.addMark();
    emit("recording");
    toast(t("marks.added", { n: state.recording.marks }), "ok");
  } catch (e) {
    toast(errorText(e), "error");
  }
}

/** Big "mark event" button, shown only while recording. */
export function markButton(): HTMLButtonElement {
  const b = button(t("marks.button"), () => void markEvent(), "danger", { title: t("marks.help") });
  b.classList.add("mark-btn");
  syncMark(b);
  return b;
}

function syncMark(b: HTMLButtonElement) {
  b.hidden = !state.recording.recording;
  b.textContent = state.recording.marks ? `${t("marks.button")} (${state.recording.marks})` : t("marks.button");
}

// One listener for every mark button on screen: a listener per button kept
// each visited screen alive after leaving it (nothing removed it).
on("recording", () => document.querySelectorAll<HTMLButtonElement>(".mark-btn").forEach(syncMark));

function openSavePanel(container: HTMLElement, keys: string[], saved: () => void) {
  const name = h("input", { type: "text", required: true, maxLength: PANEL_TITLE_MAX });
  const error = h("p", { role: "alert", class: "small", hidden: true });
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "dashboard-panel-dialog-title" });
  const submit = (event: Event) => {
    event.preventDefault();
    try {
      const result = saveNamedPanel(name.value, keys);
      if (result === "saved") {
        dialog.close();
        saved();
        return;
      }
      error.textContent = t(result === "duplicate" ? "dashboard.savedPanels.duplicate" : "dashboard.savedPanels.invalid");
    } catch {
      error.textContent = t("dashboard.savedPanels.writeFailed");
    }
    error.hidden = false;
    name.focus();
  };
  dialog.append(h("form", { onsubmit: submit },
    h("h2", { id: "dashboard-panel-dialog-title" }, t("dashboard.savedPanels.save")),
    h("label", { class: "field mt" }, h("span", { class: "label" }, t("dashboard.savedPanels.name")), name),
    h("p", { class: "muted small" }, t("dashboard.savedPanels.count", { n: keys.length })),
    error,
    h("div", { class: "row wrap mt" },
      h("button", { type: "submit", class: "btn btn-primary" }, t("dashboard.savedPanels.save")),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  ));
  dialog.addEventListener("close", () => dialog.remove(), { once: true });
  container.append(dialog);
  dialog.showModal();
  name.focus();
}

/** `rename` shows only the title; otherwise title and parameters can be changed. */
function openPanelEditor(container: HTMLElement, original: SavedPanel, changed: (panel: SavedPanel | null) => void, rename = false) {
  const selected = new Set(original.keys);
  const available = vehicleParametersReady() ? confirmedParameterKeys() : state.catalog.map((parameter) => parameter.key);
  const keys = [...new Set([...original.keys, ...available])];
  const name = h("input", { type: "text", value: original.title, required: true, maxLength: PANEL_TITLE_MAX });
  const error = h("p", { role: "alert", class: "small" });
  const count = h("p", { class: "muted small", role: "status" });
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "edit-saved-panel-title" });
  const list = h("fieldset", { class: "pid-picker-list" });
  const search = h("input", {
    type: "search", class: "grow", placeholder: t("dashboard.pickerSearch"),
    "aria-label": t("dashboard.pickerSearch"), oninput: () => renderParameters(),
  });
  const renderCount = () => { count.textContent = t("dashboard.savedPanels.count", { n: selected.size }); };
  const renderParameters = () => {
    const visible = keys.filter((key) => pidMatches(key, search.value));
    list.replaceChildren(h("legend", null, t("dashboard.choose")),
      ...(visible.length ? visible.map((key) => h("label", { class: "check" },
        h("input", {
          type: "checkbox",
          checked: selected.has(key),
          onchange: (event: Event) => {
            if ((event.target as HTMLInputElement).checked) selected.add(key);
            else selected.delete(key);
            renderCount();
          },
        }), pidPickerText(key),
      )) : [h("p", { class: "muted small" }, t("dashboard.pickerNone"))]),
    );
  };
  renderParameters();
  renderCount();
  const submit = (event: Event) => {
    event.preventDefault();
    try {
      const result = updateNamedPanel(original, name.value, [...selected]);
      if (typeof result !== "string") {
        dialog.close();
        changed(result);
        toast(t("dashboard.savedPanels.updated"), "ok");
      } else error.textContent = t(`dashboard.savedPanels.${result}`);
    } catch {
      error.textContent = t("dashboard.savedPanels.writeFailed");
    }
  };
  dialog.append(h("form", { onsubmit: submit },
    h("h2", { id: "edit-saved-panel-title" }, t(rename ? "dashboard.savedPanels.rename" : "dashboard.savedPanels.editParameters")),
    h("label", { class: "field mt" }, h("span", { class: "label" }, t("dashboard.savedPanels.name")), name),
    rename ? "" : [count, h("div", { class: "row" }, search), list],
    error,
    h("div", { class: "row wrap mt" },
      h("button", { type: "submit", class: "btn btn-primary" }, t("dashboard.savedPanels.saveChanges")),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  ));
  dialog.addEventListener("close", () => dialog.remove(), { once: true });
  container.append(dialog);
  dialog.showModal();
  name.focus();
}

/** Deletes without a question; the "Desfazer" button puts the panel back where it was. */
function deletePanel(panel: SavedPanel, changed: (panel: SavedPanel | null) => void, refresh: () => void) {
  const index = prefs().savedPanels.indexOf(panel);
  try {
    if (!removeNamedPanel(panel)) {
      toast(t("dashboard.savedPanels.missing"), "error");
      return;
    }
  } catch {
    toast(t("dashboard.savedPanels.writeFailed"), "error");
    return;
  }
  changed(null);
  toastAction(t("dashboard.savedPanels.deletedNamed", { name: panel.title }), t("dashboard.savedPanels.undo"), () => {
    try {
      if (typeof restoreNamedPanel(panel, index) === "string") toast(t("dashboard.savedPanels.duplicate"), "error");
      else {
        refresh();
        toast(t("dashboard.savedPanels.restored"), "ok");
      }
    } catch {
      toast(t("dashboard.savedPanels.writeFailed"), "error");
    }
  });
}

function openPanelMenu(container: HTMLElement, panel: SavedPanel, actions: Record<"rename" | "edit" | "duplicate" | "remove", () => void>) {
  const dialog = h("dialog", { class: "card sheet", "aria-labelledby": "panel-menu-title" });
  const run = (action: () => void) => () => {
    dialog.close();
    action();
  };
  dialog.append(
    h("h2", { id: "panel-menu-title", "data-debug-private": "true" }, panel.title),
    h("p", { class: "muted small" }, t("dashboard.savedPanels.count", { n: panel.keys.length })),
    h("div", { class: "row wrap mt" },
      button(t("dashboard.savedPanels.rename"), run(actions.rename), "secondary"),
      button(t("dashboard.savedPanels.editParameters"), run(actions.edit), "secondary"),
      button(t("dashboard.savedPanels.duplicateAction"), run(actions.duplicate), "secondary"),
      button(t("dashboard.savedPanels.delete"), run(actions.remove), "danger"),
      button(t("common.cancel"), () => dialog.close(), "ghost"),
    ),
  );
  dialog.addEventListener("close", () => dialog.remove(), { once: true });
  container.append(dialog);
  dialog.showModal();
}

/** The "Opções" button of one saved panel: rename, edit, copy or delete. */
function panelMenuButton(page: HTMLElement, panel: SavedPanel, changed: (panel: SavedPanel | null) => void, refresh: () => void) {
  const copy = () => {
    try {
      const result = duplicateNamedPanel(panel, t("dashboard.savedPanels.copyWord"));
      if (typeof result === "string") toast(t("dashboard.savedPanels.missing"), "error");
      else {
        refresh();
        toast(t("dashboard.savedPanels.duplicated", { name: result.title }), "ok");
      }
    } catch {
      toast(t("dashboard.savedPanels.writeFailed"), "error");
    }
  };
  return button(t("dashboard.savedPanels.options"), () => openPanelMenu(page, panel, {
    rename: () => openPanelEditor(page, panel, changed, true),
    edit: () => openPanelEditor(page, panel, changed),
    duplicate: copy,
    remove: () => deletePanel(panel, changed, refresh),
  }), "ghost", {
    "aria-label": t("dashboard.savedPanels.optionsNamed", { name: panel.title }),
    "data-debug-private": "true",
  });
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  if (!hasLiveSource()) {
    const saved = h("div", { class: "card" });
    const renderSaved = () => {
      const panels = prefs().savedPanels;
      saved.hidden = !panels.length;
      saved.replaceChildren(h("h2", null, t("dashboard.savedPanels.group")),
        h("p", { class: "muted small" }, t("dashboard.savedPanels.offlineHelp")),
        ...panels.map((panel) =>
          h("div", { class: "row wrap" }, h("span", null, panel.title),
            panelMenuButton(page, panel, renderSaved, renderSaved)),
        ));
    };
    renderSaved();
    page.append(h("h1", null, t("dashboard.title")), notConnected(), saved);
    return;
  }

  const cards = new Map<
    string,
    { el: HTMLElement; value: HTMLElement; range: HTMLElement; bar: HTMLElement | null; gauge?: (v: number | undefined) => void }
  >();
  const grid = h("div", { class: "value-grid" });
  let style: "cards" | "gauges" = "cards";
  try {
    if (localStorage.getItem("dashStyle") === "gauges") style = "gauges";
  } catch {
    /* default */
  }
  const styleBtns = (["cards", "gauges"] as const).map((s) =>
    h(
      "button",
      {
        type: "button",
        "aria-pressed": String(s === style),
        onclick: () => {
          style = s;
          try {
            if (!isDemo()) localStorage.setItem("dashStyle", s);
          } catch {
            /* not remembered */
          }
          styleBtns.forEach((b, i) => b.setAttribute("aria-pressed", String((["cards", "gauges"] as const)[i] === style)));
          renderCards();
        },
      },
      t(s === "cards" ? "dashboard.styleCards" : "dashboard.styleGauges"),
    ),
  );
  const styleSeg = h("div", { class: "seg", role: "group", "aria-label": t("dashboard.style") }, styleBtns);
  const warmEl = h("span", { class: "warm-badge", hidden: true, role: "status" });
  const findingsBox = h("div");
  const tripBox = h("div");
  const picker = h("div", { class: "picker", hidden: true });

  const pollBtn = button("", async () => {
    await busy(pollBtn, () => startPolling(!state.polling));
    renderToolbar();
  }, "primary", { "data-debug-action": "toggle-live-readings" });
  const recBtn = button("", async () => {
    await busy(recBtn, toggleRecording);
    renderToolbar();
  }, "secondary", { "data-rec": "", "data-debug-action": "toggle-recording" });
  const chooseBtn = button(t("dashboard.choose"), () => {
    picker.hidden = !picker.hidden;
    if (!picker.hidden) renderPicker(true);
    else makerProbe?.abort();
  }, "ghost", { "data-debug-action": "choose-dashboard-parameters" });

  const renderToolbar = () => {
    pollBtn.textContent = readingLabel();
    pollBtn.className = `btn ${state.polling ? "btn-secondary" : "btn-primary"}`;
    recBtn.textContent = state.recording.recording ? t("dashboard.stopRecord") : t("dashboard.record");
    recBtn.disabled = !state.recording.recording && (state.connection !== "connected" || notSaving());
    recBtn.className = `btn ${state.recording.recording ? "btn-danger" : "btn-secondary"}`;
  };

  // Picker filter: kept while the picker is open and re-rendered.
  let query = "";
  let showUnconfirmed = false;
  let parameterMode: ParameterMode = "live";
  let makerProbe: AbortController | null = null;
  let checkProgress: { done: number; total: number } | null = null;
  let problemOpen = state.problemPanel !== null;
  let changingProblem = false;
  const confirmed = (key: string) => !state.adapter || isSupported(key);
  /** Name of the saved panel whose parameters were just changed by hand (drives the "Atualizar" notice). */
  let modifiedFrom: string | null = null;
  const applyPanel = async (keys: string[], selected: boolean, savedTitle: string | null = null, from: string | null = null) => {
    if (changingProblem) return;
    modifiedFrom = from;
    problemOpen = false;
    setDashboardPanel(keys, selected, savedTitle);
    if (state.connection !== "connected") return;
    try {
      await api.setLive(readKeys(), state.polling);
    } catch (e) {
      toast(errorText(e), "error");
    }
  };
  let refreshPicker: () => void = () => undefined;
  const renderPicker = (focus = false) => {
    clear(picker);
    if (!vehicleParametersReady()) {
      refreshPicker = () => undefined;
      picker.append(h("p", { class: "muted", role: "status" }, t("dashboard.pickerWaiting")));
      return;
    }
    picker.append(h("div", { class: "chips row", role: "group", "aria-label": t("dashboard.choose") },
      PARAMETER_MODES.map((mode) => h("button", {
        type: "button",
        class: `chip ${parameterMode === mode ? "on" : ""}`,
        "data-parameter-mode": mode,
        "aria-pressed": String(parameterMode === mode),
        onclick: () => {
          if (parameterMode === mode) return;
          makerProbe?.abort();
          parameterMode = mode;
          renderPicker();
          picker.querySelector<HTMLButtonElement>(`[data-parameter-mode="${mode}"]`)?.focus();
        },
      }, t(`dashboard.pickerModes.${mode}`))),
    ));
    if (parameterMode !== "live") {
      refreshPicker = () => undefined;
      picker.append(diagnosticParameterMode(parameterMode));
      return;
    }
    const list = h("div", { class: "pid-picker-list" });
    const makerBox = h("div", { class: "maker-box" });
    const apply = (keys: string[]) => void applyPanel(keys, true, null, state.savedPanelTitle ?? modifiedFrom);
    const check = async () => {
      if (makerProbe) {
        makerProbe.abort();
        return;
      }
      const probe = new AbortController();
      makerProbe = probe;
      checkProgress = { done: 0, total: 0 };
      refreshPicker();
      try {
        await checkMakerSupport(probe.signal, (done, total) => {
          checkProgress = { done, total };
          const status = picker.querySelector("[data-maker-check]");
          if (status) status.textContent = t("dashboard.pickerCheckProgress", checkProgress);
        });
      } catch (error) {
        if (!probe.signal.aborted && vehicleParametersReady()) toast(errorText(error), "error");
      } finally {
        makerProbe = null;
        checkProgress = null;
        refreshPicker();
      }
    };
    const renderList = () => {
      clear(list);
      let shown = 0;
      for (const cat of CATEGORY_ORDER) {
        const keys = state.catalog.filter((m) => m.category === cat).map((m) => m.key);
        if (cat === "electrical" && !keys.includes("battery_voltage")) keys.push("battery_voltage");
        const items = keys.filter(
          (key) => pidMatches(key, query) && (isSupported(key) || showUnconfirmed && (isLiveAvailable(key) || state.liveKeys.includes(key))),
        );
        if (!items.length) continue;
        shown += items.length;
        list.append(
          h(
            "fieldset",
            null,
            h("legend", null, t(`categories.${cat}`)),
            items.map((key) => {
              const supported = isLiveAvailable(key);
              const checked = state.liveKeys.includes(key);
              return h(
                "label",
                { class: `check ${supported || checked ? "" : "disabled"}`, title: pidText(key).desc },
                h("input", {
                  type: "checkbox",
                  "data-debug-action": `dashboard-parameter-${key}`,
                  disabled: !supported && !checked,
                  checked,
                  onchange: (e: Event) => {
                    const checked = (e.target as HTMLInputElement).checked;
                    const keys = checked ? [...state.liveKeys, key] : state.liveKeys.filter((k) => k !== key);
                    void apply(keys);
                  },
                }),
                pidPickerText(key),
                !isSupported(key)
                  ? h("span", { class: "badge" }, t(supported ? "dashboard.unconfirmed" : "dashboard.unavailable"))
                  : "",
              );
            }),
          ),
        );
      }
      const maker = makerPicker(query, apply, showUnconfirmed, check, checkProgress);
      if (!shown && !maker.querySelector("fieldset")) list.append(h("p", { class: "muted small" }, t("dashboard.pickerNone")));
      makerBox.replaceChildren(maker);
    };
    const search = h("input", {
      type: "search",
      class: "grow",
      placeholder: t("dashboard.pickerSearch"),
      "aria-label": t("dashboard.pickerSearch"),
      value: query,
      oninput: (e: Event) => {
        query = (e.target as HTMLInputElement).value;
        renderList();
      },
    });
    const panelKeys = () => state.liveKeys.filter(isLiveAvailable);
    const save = button(t("dashboard.savedPanels.save"), () => {
      const keys = panelKeys();
      if (keys.length) openSavePanel(page, keys, () => {
        renderPresets();
        toast(t("dashboard.savedPanels.saved"), "ok");
      });
    }, "secondary");
    picker.append(
      h(
        "div",
        { class: "row" },
        h("p", { class: "muted small grow" }, t("dashboard.chooseHelp")),
        button(t("dashboard.selectDefault"), () => apply(DEFAULT_KEYS.filter(confirmed)), "ghost"),
        button(t("dashboard.selectAll"), () => apply(confirmedParameterKeys()), "ghost"),
        button(t("dashboard.selectNone"), () => apply([]), "ghost"),
        save,
      ),
      h(
        "div",
        { class: "row" },
        search,
        h("label",
          { class: "check" },
          h("input", {
            type: "checkbox",
            checked: showUnconfirmed,
            onchange: (e: Event) => {
              showUnconfirmed = (e.target as HTMLInputElement).checked;
              renderList();
            },
          }),
          h("span", null, t("dashboard.pickerShowAll")),
        ),
      ),
      list,
      makerBox,
    );
    refreshPicker = () => {
      if (picker.hidden) return;
      save.disabled = !panelKeys().length;
      renderList();
    };
    refreshPicker();
    if (focus) search.focus();
  };

  // Ready-made layouts: one click replaces the chosen parameters.
  const presetRow = h("div", { class: "chips preset-row", role: "group", "aria-label": t("dashboard.presets") });
  const savedRow = h("div", { class: "chips preset-row", role: "group", "aria-label": t("dashboard.savedPanels.group"), hidden: true });
  const noticeRow = h("div", { class: "card row wrap", role: "status", hidden: true });
  const renderPresets = () => {
    const focused = savedRow.contains(document.activeElement) ? document.activeElement?.textContent : null;
    clear(presetRow);
    clear(savedRow);
    clear(noticeRow);
    const all = state.catalog.map((m) => m.key);
    const panels = prefs().savedPanels;
    const activeTitle = state.problemPanel ? null : panels.find((panel) => panel.title === state.savedPanelTitle)?.title;
    const active = state.problemPanel || activeTitle ? undefined : state.selectedPanelActive ? "selected" : matchPreset(state.liveKeys, confirmed, all);
    presetRow.append(h("span", { class: "muted small" }, t("dashboard.presets")));
    const ids = ["selected", ...Object.keys(PRESETS) as PresetId[]] as const;
    for (const id of ids) {
      presetRow.append(
        h(
          "button",
          {
            type: "button",
            class: `chip ${id === active ? "on" : ""}`,
            "aria-pressed": String(id === active),
            title: t(`dashboard.preset.${id}.help`),
            disabled: id !== "selected" && !presetKeys(id, confirmed, all).length,
            onclick: async () => {
              if (id === "selected") {
                await applyPanel(state.selectedKeys, true);
                return;
              }
              const keys = presetKeys(presetAfterClick(id, active === "selected" ? undefined : active), confirmed, all);
              await applyPanel(keys, false);
            },
          },
          t(`dashboard.preset.${id}.name`),
        ),
      );
    }
    savedRow.hidden = false;
    savedRow.append(h("span", { class: "muted small" }, t("dashboard.savedPanels.group")));
    const currentKeys = state.liveKeys.filter(isLiveAvailable);
    savedRow.append(button(t("dashboard.savedPanels.save"), () => {
      if (currentKeys.length) openSavePanel(page, currentKeys, () => {
        modifiedFrom = null;
        renderPresets();
        toast(t("dashboard.savedPanels.saved"), "ok");
      });
    }, "secondary", { disabled: !currentKeys.length, title: t("dashboard.savedPanels.saveHelp") }));
    if (!panels.length) savedRow.append(h("span", { class: "muted small" }, t("dashboard.savedPanels.empty")));
    for (const panel of panels) {
      const available = vehicleParametersReady() && panel.keys.some(isSupported);
      const chosen = panel.title === activeTitle;
      const chip = h("button", {
        type: "button",
        class: "chip saved-panel" + (chosen ? " on" : ""),
        "aria-pressed": String(chosen),
        "data-debug-private": "true",
        "data-debug-action": "open-saved-dashboard",
        disabled: !available,
        title: available ? panel.title : t("dashboard.savedPanels.unavailable"),
        onclick: () => void applyPanel(panel.keys, false, panel.title),
      }, panel.title);
      const changed = (updated: SavedPanel | null) => {
        if (state.savedPanelTitle === panel.title) {
          state.savedPanelTitle = updated?.title ?? null;
          const keysChanged = updated && (updated.keys.length !== panel.keys.length ||
            updated.keys.some((key, index) => key !== panel.keys[index]));
          if (keysChanged && updated) {
            setLiveKeys(updated.keys);
            if (state.connection === "connected" && !state.problemPanel && !state.playback) {
              void api.setLive(readKeys(), state.polling).catch((error) => toast(errorText(error), "error"));
            }
          }
        }
        if (modifiedFrom === panel.title) modifiedFrom = updated?.title ?? null;
        renderPresets();
      };
      savedRow.append(h("div", { class: "row wrap" }, chip,
        available ? "" : h("span", { class: "muted small" }, t("dashboard.savedPanels.unavailableShort")),
        panelMenuButton(page, panel, changed, renderPresets)));
      if (focused === panel.title && available) chip.focus({ preventScroll: true });
    }
    // The parameters of a saved panel were changed by hand: offer to keep the change.
    const modified = modifiedFrom && state.selectedPanelActive && !state.problemPanel
      ? panels.find((panel) => panel.title === modifiedFrom) : undefined;
    noticeRow.hidden = !modified;
    if (!modified) return;
    noticeRow.append(
      h("span", { class: "grow" }, t("dashboard.savedPanels.modified", { name: modified.title })),
      button(t("dashboard.savedPanels.updateNamed", { name: modified.title }), () => {
        try {
          const result = updateNamedPanel(modified, modified.title, currentKeys);
          if (typeof result === "string") toast(t(`dashboard.savedPanels.${result}`), "error");
          else {
            modifiedFrom = null;
            setDashboardPanel(currentKeys, false, modified.title);
            toast(t("dashboard.savedPanels.updated"), "ok");
          }
        } catch {
          toast(t("dashboard.savedPanels.writeFailed"), "error");
        }
        renderPresets();
      }, "primary"),
      button(t("dashboard.savedPanels.saveAsNew"), () => openSavePanel(page, currentKeys, () => {
        modifiedFrom = null;
        renderPresets();
        toast(t("dashboard.savedPanels.saved"), "ok");
      }), "secondary"),
      button(t("dashboard.savedPanels.dismiss"), () => {
        modifiedFrom = null;
        renderPresets();
      }, "ghost"),
    );
  };

  const problemOptions = PROBLEM_IDS.map((id) => h("option", { value: id }, t(`dashboard.problem.panels.${id}.name`)));
  const applyProblem = async (id: ProblemId | null) => {
    if (changingProblem || state.connection !== "connected") return;
    if (id && (state.journeyActive || state.extraKeys.length || !problemPanelKeys(id, isSupported).length)) {
      renderProblem();
      return;
    }
    const previous = state.problemPanel;
    const connectionId = state.connectionId;
    changingProblem = true;
    if (id) picker.hidden = true;
    setProblemPanel(id);
    renderProblem();
    try {
      await api.setLive(readKeys(), state.polling);
      if (!id && state.connectionId === connectionId) problemOpen = false;
    } catch (e) {
      if (state.connectionId === connectionId) {
        if (!state.journeyActive && state.problemPanel === id) setProblemPanel(previous);
        toast(errorText(e), "error");
      }
    } finally {
      changingProblem = false;
      renderProblem();
    }
  };
  const problemSelect = h("select", {
    onchange: () => {
      const id = PROBLEM_IDS.find((key) => key === problemSelect.value);
      if (id) void applyProblem(id);
    },
  }, h("option", { value: "", disabled: true }, t("dashboard.problem.select")), problemOptions);
  const problemHint = h("p", { class: "muted small", role: "status" });
  const problemEffect = h("p", { class: "muted small" }, t("dashboard.problem.effect"));
  const problemButton = button(t("dashboard.problem.title"), () => {
    if (state.problemPanel) {
      void applyProblem(null).then(() => problemButton.focus());
      return;
    }
    problemOpen = !problemOpen;
    if (problemOpen) picker.hidden = true;
    renderProblem();
    if (problemOpen && !problemSelect.disabled) problemSelect.focus();
  }, "secondary", { "aria-controls": "dashboard-problem-panel" });
  const problemBox = h(
    "div",
    { class: "card problem-panel", id: "dashboard-problem-panel", hidden: true },
    h("label", { class: "field" }, h("span", { class: "label" }, t("dashboard.problem.symptom")), problemSelect),
    problemHint,
    problemEffect,
  );
  const renderProblem = () => {
    const id = state.problemPanel;
    const open = problemOpen || id !== null;
    problemButton.textContent = t(id ? "dashboard.problem.exit" : "dashboard.problem.title");
    problemButton.setAttribute("aria-expanded", String(open));
    problemButton.disabled = changingProblem;
    problemBox.hidden = !open;
    problemOptions.forEach((option, index) => {
      option.disabled = !problemPanelKeys(PROBLEM_IDS[index]!, isSupported).length;
    });
    problemSelect.value = id ?? "";
    const unavailable = problemOptions.every((option) => option.disabled);
    problemSelect.disabled = changingProblem || state.journeyActive || !!state.extraKeys.length || unavailable;
    problemHint.textContent = state.journeyActive ? t("dashboard.problem.journey") :
      id ? t(displayKeys().length ? `dashboard.problem.panels.${id}.help` : "dashboard.problem.unavailable") :
      t(unavailable ? "dashboard.problem.unavailable" : "dashboard.problem.help");
    problemEffect.hidden = id === null;
    chooseBtn.hidden = id !== null;
  };

  const renderCards = () => {
    clear(grid);
    cards.clear();
    const keys = displayKeys();
    if (!keys.length) {
      grid.append(h("p", { class: "muted" }, t("dashboard.empty")));
      return;
    }
    grid.className = style === "gauges" ? "value-grid gauge-grid" : "value-grid";
    for (const key of keys) {
      const txt = pidText(key);
      const value = h("span", { class: "value" });
      if (style === "gauges") {
        const m = meta(key); // catalog or manufacturer range
        const g = makeGauge(key, displayValue(key, m?.min ?? 0), displayValue(key, m?.max ?? (key === "battery_voltage" ? 16 : 100)));
        g.svg.setAttribute("aria-label", txt.name);
        const range = h("span", { class: "range" });
        const el = h(
            "article",
            { class: "value-card gauge-card" },
            h("header", null, h("span", { class: "name", title: txt.name }, txt.short), pidTip(key)),
            g.svg,
            h("div", { class: "value-line gauge-readout" }, value, h("span", { class: "unit" }, unitOf(key))),
            range,
          );
        grid.append(el);
        cards.set(key, { el, value, range, bar: null, gauge: g.set });
        continue;
      }
      const range = h("span", { class: "range" });
      const bar = h("span", { class: "bar-fill" });
      const el = h(
        "article",
        { class: "value-card", "aria-label": txt.name },
        h("header", null, h("span", { class: "name", title: txt.name }, txt.short), pidTip(key)),
        h("div", { class: "value-line" }, value, h("span", { class: "unit" }, unitOf(key))),
        h("div", { class: "bar" }, bar),
        range,
      );
      grid.append(el);
      cards.set(key, { el, value, range, bar });
    }
    updateValues();
  };

  const updateValues = () => {
    for (const [key, c] of cards) {
      const v = shownValue(key);
      const hint = v === undefined && state.polling && !state.playback
        ? t(supportStatus(key) === "unconfirmed" ? "dashboard.unconfirmed" : "dashboard.noReading")
        : "";
      c.value.textContent = fmtValue(key, v);
      const sender = state.latestSources[key];
      c.value.title = hint || (v === undefined ? "" : sender !== undefined
        ? t("report.sourceCan", { address: canAddress(sender) })
        : key === "battery_voltage" ? t("report.sourceAdapter") : t("report.sourceUnknown"));
      if (hint) c.value.setAttribute("aria-label", hint);
      else c.value.removeAttribute("aria-label");
      const mm = extremeOf(state.minmax, key);
      c.range.textContent = hint || (mm ? `${t("dashboard.min")} ${fmtValue(key, mm[0])} · ${t("dashboard.max")} ${fmtValue(key, mm[1])}` : "");
      const m = meta(key);
      const lo = m?.min ?? 0;
      const hi = m?.max ?? (key === "battery_voltage" ? 16 : 100);
      const pct = v === undefined || hi <= lo ? 0 : Math.max(0, Math.min(100, ((v - lo) / (hi - lo)) * 100));
      if (c.bar) c.bar.style.width = `${pct}%`;
      c.gauge?.(v === undefined ? undefined : displayValue(key, v));
      c.el.classList.toggle("alarm", activeAlerts.has(key));
    }
  };

  // Numbers are redrawn on every reading; the buttons only when they change,
  // so a click is never lost to a redraw between press and release.
  const tripData = h("div");
  const tripActions = h("div");
  tripBox.append(tripData, tripActions);
  let actionsFor = "";
  const renderTripActions = () => {
    const enabled = prefs().tripComputer;
    const playback = !!state.playback;
    const toggleButton = () => {
      const toggle: HTMLButtonElement = button(t(enabled ? "trip.disable" : "trip.enable"), () => busy(toggle, async () => {
        await setTripComputer(!enabled);
        renderTrip();
      }), enabled ? "ghost" : "secondary");
      return toggle;
    };
    const links = () => h("div", { class: "row" },
      playback ? button(t("trip.reset"), resetTrip, "ghost") : "",
      lastDrive ? button(t("summary.open"), () => lastDrive && showSummary(lastDrive), "ghost") : "",
      h("a", { class: "btn btn-ghost", href: "#/performance" }, t("nav.performance")),
    );
    if (!enabled && !playback) {
      const key = `off|${lastDrive?.endedAt ?? ""}|${getLang()}`;
      if (key === actionsFor) return;
      actionsFor = key;
      clear(tripActions);
      tripActions.append(h("p", { class: "muted small" }, t("trip.disabled")), toggleButton(), links());
      return;
    }
    const noPrice = tripCost(1, profile().fuel, state.latest.ethanol_percent, prefs().fuelPrices, prefs().fuelRegion).cost === undefined;
    // Most Brazilian flex cars do not report the ethanol share (PID 52): in
    // "auto" the program would silently assume gasoline and show too low a
    // consumption with ethanol in the tank. Ask instead, with one click.
    const flexBlind = profile().fuel === "auto" && !playback && (trip.source === "maf" || trip.source === "map") && state.latest.ethanol_percent === undefined;
    const m = playback ? undefined : meters();
    const cal = playback ? null : calibrationMethod();
    const f = playback ? null : fillTracker();
    const filling = f && f.method === cal ? f : null;
    const key = `${cal}|${filling?.since ?? ""}|${cal ? calibratedFills(cal) : 0}|${playback}|${lastDrive?.endedAt ?? ""}|${noPrice}|${flexBlind}|${getLang()}|${m?.a.running}|${m?.b.running}|${profile().id}|${profile().fuel}`;
    if (key === actionsFor) return;
    actionsFor = key;
    clear(tripActions);
    if (!playback && dieselVehicle() && !!state.adapter && !isSupported("fuel_rate")) {
      tripActions.append(h("p", { class: "muted small" }, t("trip.dieselNoRate")));
    }
    if (flexBlind) {
      const pair = flexPair(prefs().fuelRegion);
      const pick = (fuel: FuelId) => () => {
        saveProfile({ fuel });
        emit("profile");
        actionsFor = "";
        renderTrip();
      };
      tripActions.append(
        h(
          "div",
          { class: "alert small" },
          h("p", null, t("trip.flexUnknown")),
          h("div", { class: "row" }, button(t(`settings.fuelShort.${pair.gasoline}`), pick(pair.gasoline), "ghost"), button(t(`settings.fuelShort.${pair.ethanol}`), pick(pair.ethanol), "ghost")),
        ),
      );
    }
    if (noPrice && !playback) {
      tripActions.append(h("p", { class: "muted small" }, h("a", { href: "#/settings" }, t("cost.setPrices"))));
    }
    if (m) {
      const confirmReset = (id: TripId) => async () => {
        const name = t(`trip.meter.${id}`);
        const ok = await confirmSheet(t("trip.resetConfirm", { name }), { kind: "warning", okLabel: t("trip.resetMeter"), cancelLabel: t("common.cancel") }).catch(() => false);
        if (ok) resetTripMeter(id);
      };
      for (const id of TRIP_IDS) {
        const running = m[id].running;
        tripActions.append(
          h(
            "div",
            { class: "row trip-buttons" },
            h("strong", null, t(`trip.meter.${id}`)),
            button(t(running ? "trip.pause" : "trip.start"), () => setTripRunning(id, !running), running ? "ghost" : "secondary"),
            button(t("trip.resetMeter"), confirmReset(id), "ghost"),
          ),
        );
      }
      if (cal) tripActions.append(calibrationBox(cal, !!filling));
    }
    if (!playback) tripActions.append(toggleButton());
    tripActions.append(links());
  };
  // Pump calibration: "Tanque cheio" then "Abasteci" (see refuel.ts). Shown
  // openly for MAP-only cars, under "Avançado" for cars with a MAF sensor.
  const calibrationBox = (cal: "maf" | "map", filling: boolean): HTMLElement => {
    const n = calibratedFills(cal);
    const badge = h("span", { class: `badge ${n ? "badge-ok" : ""}` }, n ? t("refuel.calibrated", { n }) : t("refuel.notCalibrated"));
    const body = h("div", { class: "refuel" });
    if (!filling) {
      body.append(
        h("p", { class: "muted small" }, t(`refuel.startHint.${cal}`)),
        h(
          "div",
          { class: "row" },
          button(t("refuel.full"), async () => {
            const ok = await confirmSheet(t("refuel.fullConfirm"), { title: t("refuel.full"), kind: "info", okLabel: t("refuel.full"), cancelLabel: t("common.cancel") }).catch(() => false);
            if (ok) startFillTracker();
          }, "secondary"),
        ),
      );
    } else {
      body.append(
        h("p", { class: "muted small" }, t("refuel.wholeTrip")),
        h(
          "div",
          { class: "row" },
          button(t("refuel.done"), openRefuelDialog, "secondary"),
          button(t("refuel.stop"), cancelFill, "ghost"),
        ),
      );
    }
    const head = h("div", { class: "row" }, h("strong", null, t("refuel.title")), infoTip(t(`refuel.help.${cal}`)), badge);
    if (cal === "map") return h("div", { class: "refuel-box" }, head, body);
    return h("details", { class: "help refuel-box", open: filling }, h("summary", null, t("refuel.advanced")), head, body);
  };

  const renderTrip = () => {
    const tripBox = tripData;
    if (tripBox.hasChildNodes()) clear(tripBox);
    renderTripActions();
    if (!state.playback && !prefs().tripComputer) return;
    const row = (label: string, value: string) => h("div", { class: "kv-row" }, h("span", { class: "muted" }, label), h("strong", null, value));
    const receiving = hasLiveReadings();
    let instant = "—";
    if (receiving || state.playback) {
      if (trip.kmpl !== undefined) instant = fmtEconomy(trip.kmpl);
      else if (trip.lph !== undefined) instant = `${fmtNum(toDisplay("L/h", trip.lph), 2)} ${displayUnit("L/h")}`;
    }
    const money = (v: number) => `${CURRENCY[prefs().fuelRegion]} ${fmtNum(v, 2)}`;
    const duration = (s: number) => {
      const hrs = Math.floor(s / 3600);
      const min = Math.floor((s % 3600) / 60);
      return hrs ? `${hrs} h ${String(min).padStart(2, "0")} min` : `${min} min ${String(Math.floor(s % 60)).padStart(2, "0")} s`;
    };
    const speedText = (v: number | undefined) => (v !== undefined ? `${fmtNum(toDisplay("km/h", v), 0)} ${displayUnit("km/h")}` : "—");
    if (!state.playback) {
      const p = profile();
      const map = trip.source === "map" || (trip.source === null && p.fuelMethod === "map" && !dieselVehicle());
      if (receiving && map && (p.displacementL === null || p.volumetricEff === null)) instant = t("engine.unavailable");
      // Trip A and Trip B side by side, the instant consumption shared above.
      const m = meters();
      const cost = (fuelL: number) => tripCost(fuelL, profile().fuel, state.latest.ethanol_percent, prefs().fuelPrices, prefs().fuelRegion).cost;
      const line = (label: string, f: (id: TripId) => string) =>
        h("tr", null, h("th", null, label), ...TRIP_IDS.map((id) => h("td", { class: "num" }, f(id))));
      const meterHead = (id: TripId) => {
        const counting = m[id].running && receiving;
        const label = counting ? "trip.counting" : m[id].running ? "trip.waiting" : "trip.paused";
        return h("th", { class: "num" }, t(`trip.meter.${id}`), h("br"), h("span", { class: counting ? "small ok-text" : "small muted" }, t(label)));
      };
      const method = trip.source ?? (!dieselVehicle() && p.fuelMethod ? p.fuelMethod : p.fuelMethod === "pid" ? "pid" : null);
      const sourceText = isDemo() ? t("engine.demo") : method === "map"
        ? t(calibratedFills("map") ? p.turbo ? "engine.calibratedTurbo" : "engine.calibratedMap" : p.turbo ? "engine.estimatedTurbo" : "engine.estimated")
        : method ? t(`trip.source.${method}`) : null;
      if (sourceText) {
        const okSource = method === "pid" || ((method === "maf" || method === "map") && calibratedFills(method));
        tripBox.append(h("p", { class: "row wrap" }, h("span", { class: `badge ${okSource ? "badge-ok" : ""}` }, sourceText)));
      }
      tripBox.append(
        row(t("trip.instant"), instant),
        h(
          "table",
          { class: "table trip-table" },
          h(
            "thead",
            null,
            h("tr", null, h("th", null, ""), TRIP_IDS.map(meterHead)),
          ),
          h(
            "tbody",
            null,
            line(t("trip.average"), (id) => {
              const a = average(m[id]);
              return a !== undefined ? fmtEconomy(a) : "—";
            }),
            line(t("trip.distance"), (id) => `${fmtNum(toDisplay("km", m[id].distanceKm), 1)} ${displayUnit("km")}`),
            line(t("trip.avgSpeed"), (id) => speedText(averageSpeed(m[id]))),
            line(t("trip.fuel"), (id) => m[id].fuelTimeS || m[id].fuelL > 0 ? volumeText(m[id].fuelL) : "—"),
            line(t("trip.time"), (id) => duration(m[id].timeS)),
            ...(cost(1) !== undefined ? [line(t("cost.trip"), (id) => m[id].fuelTimeS || m[id].fuelL > 0 ? money(cost(m[id].fuelL) ?? 0) : "—")] : []),
          ),
        ),
      );
      const f = fillTracker();
      const correction = f?.method === "map" ? p.volumetricEff : p.mafFactor;
      if (f && f.method === calibrationMethod())
        tripBox.append(
          h("p", { class: "muted small" }, correction === null ? t("refuel.progressDistance", { dist: distanceText(f.distanceKm) })
            : t("refuel.progress", { dist: distanceText(f.distanceKm), vol: volumeText(f.baseL * correction) })),
        );
      if (receiving && map && p.displacementL === null && !notSaving()) {
        tripBox.append(button(t("engine.enterDisplacement"), goToDisplacement, "ghost"));
      }
      return;
    }
    {
      const avg = average(trip);
      const context = replayFuelSnapshot();
      tripBox.append(
        h("p", { class: "muted small" }, t("trip.replayNote")),
        row(t("trip.instant"), instant),
        row(t("trip.average"), avg !== undefined ? fmtEconomy(avg) : "—"),
        row(t("trip.distance"), `${fmtNum(toDisplay("km", trip.distanceKm), 2)} ${displayUnit("km")}`),
        row(t("trip.fuel"), trip.fuelTimeS ? volumeText(trip.fuelL) : "—"),
        row(t("trip.avgSpeed"), speedText(averageSpeed(trip))),
        row(t("trip.time"), duration(trip.timeS)),
      );
      if (!context) tripBox.append(h("p", { class: "muted small" }, t("trip.noSnapshot")));
      const c = context && trip.fuelTimeS ? tripCost(trip.fuelL, context.fuel, state.latest.ethanol_percent, prefs().fuelPrices, context.fuelRegion) : undefined;
      const replayMoney = (v: number) => `${CURRENCY[context!.fuelRegion]} ${fmtNum(v, 2)}`;
      if (c?.cost !== undefined) tripBox.append(row(t("cost.trip"), replayMoney(c.cost)));
      if (c?.asGasoline !== undefined && c.asEthanol !== undefined && trip.fuelL > 0.01) {
        const pair = flexPair(context!.fuelRegion);
        tripBox.append(
          row(t("cost.asFuel", { fuel: t(`settings.fuelShort.${pair.gasoline}`) }), replayMoney(c.asGasoline)),
          row(t("cost.asFuel", { fuel: t(`settings.fuelShort.${pair.ethanol}`) }), replayMoney(c.asEthanol)),
          h("p", { class: "muted small" }, t("cost.breakEven", { pct: fmtNum(c.breakEven * 100, 0), ethanol: t(`settings.fuelShort.${pair.ethanol}`), regular: t(`settings.fuelShort.${pair.gasoline}`) })),
        );
      }
      if (trip.source) tripBox.append(h("p", { class: "muted small" }, t(`trip.source.${trip.source}`)));
    }
  };

  const renderFindings = () => {
    clear(findingsBox);
    findingsBox.append(findingList(state.findings));
  };

  const side = h(
    "aside",
    { class: "card findings-card" },
    h("h2", null, t("dashboard.findings")),
    findingsBox,
    h("p", { class: "muted small" }, t("dashboard.findingsDisclaimer")),
    h("h2", { class: "mt" }, t("trip.title"), " ", infoTip(t("trip.help"))),
    tripBox,
  );
  const layout = h("div", { class: "dash-layout" }, grid, side);
  const renderPanelLayout = () => {
    const focused = !state.playback && state.problemPanel !== null;
    side.hidden = focused;
    layout.classList.toggle("dash-layout-focused", focused);
    if (focused) warmEl.hidden = true;
    else warmBadge(warmEl, state);
  };

  // First visit after connecting: keep only what this car supports.
  if (!state.problemPanel && !state.selectedPanelActive && !state.savedPanelTitle && !state.playback && vehicleParametersReady() && state.liveKeys.every((k) => !isSupported(k) || k === "battery_voltage")) {
    setLiveKeys(DEFAULT_KEYS.filter(isSupported));
  }

  renderToolbar();
  page.append(
    h("div", { class: "page-head" }, h("h1", null, t("dashboard.title"), " ", warmEl), h("div", { class: "toolbar" }, styleSeg, state.playback ? [] : [markButton(), problemButton, chooseBtn, recBtn, pollBtn])),
    state.playback ? "" : presetRow,
    state.playback ? "" : savedRow,
    state.playback ? "" : noticeRow,
    state.playback ? "" : problemBox,
    picker,
    layout,
  );
  renderCards();
  renderPanelLayout();
  renderPresets();
  renderProblem();
  renderFindings();
  renderTrip();

  let raf = 0;
  // One redraw per animation frame, whatever asked for it.
  const redraw = () => {
    if (!raf) raf = requestAnimationFrame(() => {
      raf = 0;
      updateValues();
      if (!state.problemPanel || state.playback) {
        renderTrip();
        warmBadge(warmEl, state);
      }
    });
  };
  const offs = [
    on("frame", redraw),
    on("trip", redraw),
    on("findings", renderFindings),
    on("alerts", updateValues),
    on("live-keys", renderTrip),
    on("live-keys", renderCards),
    on("live-keys", renderPresets),
    on("live-keys", renderProblem),
    on("live-keys", renderPanelLayout),
    on("journey", renderProblem),
    on("live-keys", () => refreshPicker()),
    on("maker", () => {
      renderCards();
      renderPresets();
      refreshPicker();
    }),
    on("recording", renderToolbar),
    on("car-save", renderToolbar),
    on("connection", () => {
      renderToolbar();
      renderCards();
      renderPresets();
      renderProblem();
      renderTrip();
      if (!picker.hidden) renderPicker();
    }),
  ];
  void autoStartReading();
  return () => {
    makerProbe?.abort();
    offs.forEach((f) => f());
    cancelAnimationFrame(raf);
  };
}
