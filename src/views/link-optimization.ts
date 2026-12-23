// Connection profiles on screen: which one is used, the "optimize the
// connection?" question for a newly identified car (offering a ready-made
// profile when one fits), the "Test my connection" window, export and import
// of profile files and the Settings section. The measuring itself is in
// crates/obd-core/src/optimize.rs (only reads, nothing is written to the car
// or the adapter). Without a profile nothing is sent: the program reads as
// it always did.
import { exportPolicy, privacyPending, privacySaving, privacyRevision } from "../privacy";
import { api, events, type LinkTestMode, type LinkTestReport, type LinkTestScenario, type OptimizationReason, type OptimizationUpdate } from "../api";
import { pickExport } from "../file-dialog";
import { getLang, t } from "../i18n";
import { BUILT_IN_PROFILES } from "../linkbase";
import {
  adapterKey,
  adoptRecipe,
  chosenProfile,
  fitHere,
  fitMatches,
  isCanProtocol,
  isStandardRule,
  LINK_FILE_MAX_BYTES,
  linkChoiceFor,
  linkFileName,
  parseLinkFile,
  profileFromTest,
  readyFor,
  shouldAskToOptimize,
  STANDARD_RULE,
  toLinkFile,
  withLinkChoice,
  withProfile,
  withRecipe,
  type LinkFit,
  type LinkRecipe,
  type LinkTrust,
} from "../linkprofile";
import { makerModels } from "../maker";
import { prefs, profile, replacePrefs, savePrefs, saveProfile, STANDARD_PROFILE } from "../prefs";
import { emit, isDemo, notSaving, on, state } from "../store";
import { activeOpener, busy, button, clear, confirmSheet, errorText, h, infoTip, reanchorToasts, restoreFocus, section, toast, toastAction } from "../ui";
import { isMoving } from "../stopped";

/** Connection profile in use on the current connection (null = not connected). */
let current: OptimizationUpdate | null = null;
/** Connection where the car was identified (the question waits for it). */
let identified: string | null = null;
/** Connection where the question was already shown. */
let asked: string | null = null;

export function linkStatus(): OptimizationUpdate | null {
  return current?.connectionId === state.connectionId && current.linkRevision === state.linkRevision &&
    state.connection === "connected" ? current : null;
}

const reasonText = (r: OptimizationReason) => t(`linkOpt.reason.${r}`);

function currentLinkContext() {
  const { connectionId, linkRevision, adapter } = state;
  const carId = profile().id;
  const vin = state.vehicle?.identity.vin;
  return () => state.connection === "connected" && state.connectionId === connectionId &&
    state.linkRevision === linkRevision && state.adapter === adapter &&
    profile().id === carId && state.vehicle?.identity.vin === vin;
}

function setStatus(status: OptimizationUpdate): boolean {
  if (status.connectionId !== state.connectionId || status.linkRevision !== state.linkRevision ||
    (linkStatus()?.update ?? -1) >= status.update) return false;
  current = status;
  emit("link");
  return true;
}

let pending = Promise.resolve();
let pendingRevision = "";
let latestRequest = 0;

/** Apply choices in order. A late validation cannot override the last choice. */
export function applyLinkProfile(): Promise<void> {
  const { adapter, connectionId, linkRevision } = state;
  if (state.connection !== "connected" || !adapter) return Promise.resolve();
  const revision = `${connectionId}:${linkRevision}`;
  if (pendingRevision !== revision) {
    pendingRevision = revision;
    pending = Promise.resolve();
  }
  const request = ++latestRequest;
  const same = () => request === latestRequest && state.connection === "connected" &&
    state.connectionId === connectionId && state.linkRevision === linkRevision && state.adapter === adapter;
  pending = pending.then(async () => {
    if (!same()) return;
    const p = prefs();
    const carId = profile().id;
    const key = adapterKey(adapter);
    const choice = linkChoiceFor(p.linkChoices, carId, key);
    const chosen = notSaving() ? null : chosenProfile(p.linkProfiles, choice, carId, key);
    const wanted = chosen?.rule ?? STANDARD_RULE;
    if (isDemo()) {
      setStatus({ connectionId, linkRevision, update: 0, wanted, active: STANDARD_RULE, reason: null });
      return;
    }
    try {
      // Standard only clears the worker's rule; it sends nothing to the adapter.
      const status = await api.setLinkOptimization(connectionId, linkRevision, wanted);
      if (!same() || !setStatus(status)) return;
      if (status.reason) toast(t("linkOpt.backToStandard", { reason: reasonText(status.reason) }), "info");
    } catch (error) {
      if (same()) toast(errorText(error), "error");
    }
  });
  return pending;
}

/** The connected car is known now: ask once whether to optimize its connection. */
export function carIdentified() {
  if (notSaving()) return;
  identified = `${state.connectionId}:${state.linkRevision}`;
  void maybeAsk();
}

/** What is known about the connected adapter and car, in portable words (no port, no VIN). */
function hereFit(): LinkFit | null {
  const a = state.adapter;
  if (!a) return null;
  const id = profile().makerModel;
  const model = id ? makerModels().find((m) => m.id === id)?.model ?? "" : "";
  return fitHere(a, state.vehicle?.vinInfo?.manufacturer, model);
}

/** Ready-made profiles: the ones that come with the program and the imported ones. */
export function allRecipes(): LinkRecipe[] {
  return [...BUILT_IN_PROFILES, ...prefs().linkLibrary];
}

/** Ties a ready-made profile to the connected adapter and the current car, and uses it. */
async function useRecipe(r: LinkRecipe, carId: string) {
  const a = state.adapter;
  if (!a || state.connection !== "connected" || notSaving()) return;
  const saved = adoptRecipe(r, adapterKey(a), carId);
  const previous = prefs();
  try {
    replacePrefs({ ...previous, linkProfiles: withProfile(previous.linkProfiles, saved),
      linkChoices: withLinkChoice(previous.linkChoices, carId, saved.adapter, "auto") });
  } catch (error) {
    toast(t("linkOpt.saveFailed"), "error");
    return;
  }
  toast(t("linkOpt.ready.using", { name: r.name }), "ok");
  emit("link");
  await applyLinkProfile();
}

async function maybeAsk() {
  const a = state.adapter;
  const connectionId = state.connectionId;
  if (!a || state.connection !== "connected" || notSaving() || identified !== `${connectionId}:${state.linkRevision}`) return;
  const car = profile();
  const key = adapterKey(a);
  const pair = JSON.stringify([connectionId, car.id, key]);
  if (asked === pair) return;
  const p = prefs();
  const hasProfile = p.linkProfiles.some((x) => x.carProfile === car.id && x.adapter === key);
  const decision = linkChoiceFor(p.linkChoices, car.id, key) === "standard" ? "standard" : undefined;
  const can = isCanProtocol(a.protocol_number);
  if (!shouldAskToOptimize({ demo: isDemo(), can, standardCar: car.id === STANDARD_PROFILE, decision, hasProfile })) return;
  asked = pair;
  const sameContext = currentLinkContext();
  const undecided = () => sameContext() && !notSaving() && linkChoiceFor(prefs().linkChoices, car.id, key) !== "standard"
    && !prefs().linkProfiles.some((x) => x.carProfile === car.id && x.adapter === key);
  const open = () => {
    const here = hereFit();
    openQuestion(car.id, here ? readyFor(allRecipes(), here)[0] ?? null : null);
  };
  // Already put off once: a notice, instead of a window on every connection.
  // Moving, or with a trip counting: never a window over the screen, not even at the next traffic light.
  const quiet = car.linkAskLater || state.journeyActive || await isMoving();
  if (!undecided()) return;
  if (quiet) toastAction(t("linkOpt.ask.notice"), t("linkOpt.ask.options"), () => { if (undecided()) open(); });
  else open();
}

const rateText = (r: LinkRecipe) => {
  const best = r.optimizedRate !== null && !isStandardRule(r.rule) ? r.optimizedRate : r.standardRate;
  const gain = r.optimizedRate !== null && !isStandardRule(r.rule) && r.standardRate > 0
    ? ` (+${Math.round((r.optimizedRate / r.standardRate - 1) * 100)}%)`
    : "";
  return t("linkOpt.ready.rate", { rate: rate(best), gain });
};

const fitAdapter = (f: LinkFit) => f.adapterName || f.adapterVersion || "ELM327";
const fitCar = (f: LinkFit) => [f.make, f.model].filter(Boolean).join(" ") || t("common.unknown");

/** "Tested by the project" and the others, with what it means. */
function trustBadge(trust: LinkTrust): HTMLElement {
  const kind = trust === "project" || trust === "you" ? "badge-ok" : trust === "untested" ? "badge-warn" : "";
  return h("span", { class: `badge ${kind}` }, t(`linkOpt.trust.${trust}`), " ", infoTip(t(`linkOpt.trustHelp.${trust}`)));
}

/** Three or four answers, so a small window of our own (the system one has two buttons). */
function openQuestion(carId: string, ready: LinkRecipe | null) {
  const opener = activeOpener();
  const sameContext = currentLinkContext();
  let cleaned = false;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    reanchorToasts(box);
    box.remove();
    restoreFocus(opener);
  };
  const box = h("dialog", { class: "card sheet", "aria-labelledby": "link-ask-title", oncancel: (e: Event) => e.preventDefault(), onclose: cleanup });
  const done = () => {
    try {
      box.close();
    } catch {
      /* ignore */
    }
    cleanup();
  };
  const confirm = (action: () => void) => () => {
    done();
    if (sameContext()) action();
    else toast(t("linkOpt.verdictChanged"), "info");
  };
  const now = button(t("linkOpt.ask.now"), confirm(openLinkTestChoice), ready ? "secondary" : "primary");
  const useReady = ready
    ? button(t("linkOpt.ready.use"), confirm(() => { void useRecipe(ready, carId); }), "primary")
    : null;
  box.append(
    h("h2", { id: "link-ask-title" }, t(ready ? "linkOpt.ready.title" : "linkOpt.ask.title")),
    ...(ready
      ? [
          h("p", null, t("linkOpt.ready.text", { name: ready.name })),
          h("p", { class: "row wrap" }, trustBadge(ready.trust), h("span", { class: "muted small" }, rateText(ready))),
          h("p", { class: "small" }, t("linkOpt.ready.confirm", { adapter: fitAdapter(ready.fit), car: fitCar(ready.fit) })),
        ]
      : [h("p", null, t("linkOpt.ask.text"))]),
    h("p", { class: "muted small" }, t("linkOpt.safe")),
    h(
      "div",
      { class: "row wrap" },
      useReady,
      now,
      button(t("linkOpt.ask.standard"), confirm(() => {
        if (!state.adapter || notSaving()) return;
        savePrefs({ linkChoices: withLinkChoice(prefs().linkChoices, carId, adapterKey(state.adapter), "standard") });
        void applyLinkProfile();
      }), "secondary"),
      button(t("linkOpt.ask.later"), confirm(() => {
        if (!notSaving()) saveProfile({ linkAskLater: true }, carId);
      }), "ghost"),
    ),
    h("p", { class: "muted small" }, t("linkOpt.ask.laterNote")),
  );
  document.body.append(box);
  box.showModal();
  (useReady ?? now).focus();
}

const rate = (n: number) => n.toLocaleString(getLang(), { maximumFractionDigits: 1 });

function resultLines(r: LinkTestReport): HTMLElement[] {
  const lines = [h("li", null, t("linkOpt.rateStandard", { rate: rate(r.standard.readingsPerS) }))];
  if (r.optimized) {
    const gain = r.gainPercent === null ? "" : `${r.gainPercent > 0 ? "+" : ""}${rate(r.gainPercent)}%`;
    lines.push(h("li", null, t("linkOpt.rateOptimized", { rate: rate(r.optimized.readingsPerS), gain })));
    lines.push(h("li", { class: "muted small" }, t("linkOpt.failures", { n: r.optimized.failures, total: r.optimized.requests })));
  }
  if (r.reason) lines.push(h("li", { class: "muted small" }, t("linkOpt.backToStandard", { reason: reasonText(r.reason) })));
  return [...lines, ...scenarioLines(r.scenarios ?? [])];
}

function scenarioLines(scenarios: LinkTestScenario[]): HTMLElement[] {
  return scenarios.map((scenario) => h("li", null, h("strong", null, t(`linkOpt.scenario.${scenario.name}`)),
      h("ul", null, scenario.candidates.map(({ rule, round, reason }) => {
        const key = rule.shortGroups ? (rule.responseCount ? "both" : "short") : (rule.responseCount ? "digit" : "standard");
        const name = t(`linkOpt.candidate.${key}`);
        return h("li", { class: "small" }, reason ? `${name} · ${reasonText(reason)}` : t("linkOpt.scenarioResult", {
          name, rate: rate(round.readingsPerS), latency: rate(round.p95Ms), failures: round.failures, total: round.requests,
        }));
      })),
    ));
}

/** A test is being asked about or measured: a second click must not queue a second one. */
let testing = false;

export function openLinkTestChoice() {
  if (testing) return;
  if (state.connection !== "connected" || !state.adapter) {
    toast(t("linkOpt.testNeedsConnection"), "info");
    return;
  }
  const opener = activeOpener();
  testing = true;
  const sameContext = currentLinkContext();
  let cleaned = false;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    testing = false;
    reanchorToasts(box);
    box.remove();
    restoreFocus(opener);
  };
  const done = () => {
    try {
      box.close();
    } catch {
      /* ignore */
    }
    cleanup();
  };
  const start = (mode: LinkTestMode) => () => {
    done();
    if (sameContext()) void openLinkTest(mode);
    else toast(t("linkOpt.verdictChanged"), "info");
  };
  const box = h("dialog", { class: "card sheet", "aria-labelledby": "link-test-choice-title", oncancel: (event: Event) => {
    event.preventDefault();
    done();
  }, onclose: cleanup },
  h("h2", { id: "link-test-choice-title" }, t("linkOpt.test")),
  h("p", null, t("linkOpt.basicHelp")),
  button(t("linkOpt.basic"), start("basic"), "primary"),
  h("p", null, t("linkOpt.completeHelp")),
  h("div", { class: "row" }, button(t("linkOpt.complete"), start("complete"), "secondary"), button(t("common.close"), done, "ghost")));
  document.body.append(box);
  box.showModal();
}

/** "Test my connection": measures both ways, saves the profile and uses it. */
export async function openLinkTest(mode: LinkTestMode = "basic") {
  const a = state.adapter;
  const connectionId = state.connectionId;
  const linkRevision = state.linkRevision;
  if (!a || state.connection !== "connected") {
    toast(t("linkOpt.testNeedsConnection"), "info");
    return;
  }
  if (testing) return;
  testing = true;
  const demo = isDemo();
  // A car not being saved (profile not settled, "do not save") keeps no result either.
  const unsaved = notSaving();
  const car = profile();
  const fit = hereFit();
  const sameContext = currentLinkContext();
  try {
    if ((state.recording.recording || state.journeyActive) && !(await confirmSheet(t("linkOpt.testBusyAsk"), { kind: "warning" }))) {
      testing = false;
      return;
    }
  } catch (error) {
    testing = false;
    toast(errorText(error), "error");
    return;
  }
  if (!sameContext()) {
    testing = false;
    toast(t("linkOpt.verdictChanged"), "info");
    return;
  }
  const opener = activeOpener();
  let cancelled = false;
  let cleaned = false;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    reanchorToasts(box);
    box.remove();
    restoreFocus(opener);
  };
  const body = h("div", null, h("p", { role: "status" }, t(mode === "basic" ? "linkOpt.testRunning" : "linkOpt.completeRunning")));
  const close = button(t("common.close"), () => {
    try {
      box.close();
    } catch {
      /* ignore */
    }
    cleanup();
  }, "secondary");
  close.disabled = true;
  const cancel = button(t("linkOpt.testCancel"), () => {
    cancelled = true;
    cancel.disabled = true;
    void api.cancelLinkTest().catch((error) => toast(errorText(error), "error"));
  }, "ghost");
  const box = h(
    "dialog",
    { class: "card sheet", "aria-labelledby": "link-test-title", oncancel: (e: Event) => { if (testing) e.preventDefault(); }, onclose: cleanup },
    h("h2", { id: "link-test-title" }, t("linkOpt.test")),
    body,
    h("div", { class: "row" }, cancel, close),
  );
  document.body.append(box);
  box.showModal();
  api
    .testLinkSpeed(connectionId, linkRevision, mode)
    .then(async (report) => {
      clear(body);
      if (cancelled) {
        body.append(h("p", { role: "status" }, t("linkOpt.testCancelled")));
        return;
      }
      body.append(h("h3", null, t("linkOpt.testResultTitle")), h("ul", null, resultLines(report)));
      const optimized = !isStandardRule(report.recommended);
      if (unsaved || notSaving() || !sameContext()) {
        body.append(h("p", { class: "muted" }, t(demo ? "linkOpt.verdictDemo" : unsaved ? "carSave.verdictUnsaved" : "linkOpt.verdictChanged")));
        return;
      }
      const saved = profileFromTest(report, adapterKey(a), car, Date.now(), fit ?? undefined);
      const previous = prefs();
      const linkProfiles = withProfile(previous.linkProfiles, saved);
      const choice = linkChoiceFor(previous.linkChoices, car.id, saved.adapter);
      const linkChoice = optimized ? (choice !== "standard" && choice !== "auto" ? saved.id : "auto") : "standard";
      const linkChoices = withLinkChoice(previous.linkChoices, car.id, saved.adapter, linkChoice);
      try {
        replacePrefs({ ...previous, linkProfiles, linkChoices });
      } catch {
        body.append(h("p", { class: "alert alert-warning", role: "alert" }, t("linkOpt.saveFailed")));
        return;
      }
      body.append(
        h("div", { class: `alert ${optimized ? "alert-ok" : "alert-warning"}` }, h("p", null, t(optimized ? "linkOpt.verdictOptimized" : "linkOpt.verdictStandard"))),
        h("p", { class: "muted small" }, t("linkOpt.saved", { name: saved.name })),
      );
      emit("link");
      await applyLinkProfile();
    })
    .catch((error) => {
      clear(body);
      body.append(h("div", { class: "alert alert-warning" }, h("p", null, cancelled ? t("linkOpt.testCancelled") : errorText(error))));
    })
    .finally(() => {
      testing = false;
      cancel.hidden = true;
      close.disabled = false;
      close.focus();
    });
}

/** "Optimized mode on" / "Standard mode", with what it means. */
export function linkModeBadge(): HTMLElement | null {
  const s = linkStatus();
  if (!s) return null;
  const optimized = !isStandardRule(s.active);
  return h(
    "span",
    { class: `badge ${optimized ? "badge-ok" : ""}` },
    t(optimized ? "linkOpt.modeOptimized" : "linkOpt.modeStandard"),
    " ",
    infoTip(t(optimized ? "linkOpt.modeOptimizedHelp" : "linkOpt.modeStandardHelp")),
  );
}

/** Which profile to use: automatic, always standard, or a saved one. */
export function linkChoiceField(): HTMLElement {
  const p = prefs();
  const adapter = state.adapter;
  const carId = profile().id;
  const key = adapter ? adapterKey(adapter) : "";
  const choice = linkChoiceFor(p.linkChoices, carId, key);
  const available = canUseNow();
  const saved = available ? p.linkProfiles.filter((x) => x.carProfile === carId && x.adapter === key && !isStandardRule(x.rule)) : [];
  const compatible = hereFit();
  const ready = available && compatible ? readyFor(allRecipes(), compatible).filter((x) => !isStandardRule(x.rule)) : [];
  const value = saved.some((x) => x.id === choice) ? choice : choice === "auto" && saved.length ? "auto" : "standard";
  const sameContext = currentLinkContext();
  const select = h(
    "select",
    {
      id: "link-choice",
      disabled: !available,
      onchange: (e: Event) => {
        if (!sameContext() || !canUseNow()) return;
        const select = e.target as HTMLSelectElement;
        const recipe = ready.find((x) => `ready:${x.id}` === select.value);
        if (recipe) {
          select.value = value;
          void useFromList(recipe, true);
          return;
        }
        savePrefs({ linkChoices: withLinkChoice(prefs().linkChoices, carId, key, select.value) });
        void applyLinkProfile();
      },
    },
    h("option", { value: "standard", selected: value === "standard" }, t("linkOpt.choiceStandard")),
    saved.length || ready.length ? h("optgroup", { label: t("linkOpt.choiceOptimized") },
      saved.length ? h("option", { value: "auto", selected: value === "auto" }, t("linkOpt.choiceAuto")) : null,
      saved.map((x) => h("option", { value: x.id, selected: value === x.id }, x.name)),
      ready.map((x) => h("option", { value: `ready:${x.id}` }, t("linkOpt.readyOption", { name: x.name }))),
    ) : h("option", { disabled: true }, t("linkOpt.noOptimized")),
  );
  return h("label", { class: "field", for: "link-choice" }, h("span", null, t("linkOpt.choice"), " ", infoTip(t("linkOpt.choiceHelp"))), select);
}

/** Whether a ready-made profile can be put to use now (a real car is connected). */
const canUseNow = () => state.connection === "connected" && !!state.adapter && !notSaving() && !state.deletingProfile;

/** "Use on this car": asks first when it was measured with another adapter or car. */
async function useFromList(r: LinkRecipe, confirmFit = false) {
  if (!canUseNow()) {
    toast(t("linkOpt.testNeedsConnection"), "info");
    return;
  }
  const carId = profile().id;
  const sameContext = currentLinkContext();
  const here = hereFit();
  if (here && (confirmFit || !fitMatches(r.fit, here))) {
    const text = confirmFit ? t("linkOpt.ready.confirm", { adapter: fitAdapter(r.fit), car: fitCar(r.fit) })
      : t("linkOpt.ready.mismatch", { name: r.name, adapter: fitAdapter(here), car: fitCar(here) });
    const ok = await confirmSheet(text, { kind: "warning" }).catch(() => false);
    if (!ok) return;
  }
  if (!sameContext()) {
    toast(t("linkOpt.verdictChanged"), "info");
    return;
  }
  await useRecipe(r, carId);
}

/** Export: the person checks the names that go in the file and sees all of it before saving. */
function openExport(r: LinkRecipe, blocked: () => boolean) {
  if (blocked()) return;
  const opener = activeOpener();
  const fit: LinkFit = { ...r.fit };
  const preview = h("pre", { class: "mono small link-file-preview" });
  const show = () => {
    preview.textContent = JSON.stringify(toLinkFile(r, fit), null, 2);
  };
  const field = (key: "adapterName" | "make" | "model", label: string) => {
    const input = h("input", {
      id: `link-export-${key}`,
      type: "text",
      maxlength: 60,
      value: fit[key],
      oninput: (e: Event) => {
        fit[key] = (e.target as HTMLInputElement).value;
        show();
      },
    });
    return h("label", { class: "field", for: `link-export-${key}` }, h("span", null, label), input);
  };
  let cleaned = false;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    reanchorToasts(box);
    box.remove();
    restoreFocus(opener);
  };
  const done = () => {
    try {
      box.close();
    } catch {
      /* ignore */
    }
    cleanup();
  };
  const save: HTMLButtonElement = button(t("linkOpt.file.save"), () => busy(save, async () => {
    const revision = privacyRevision();
    const allowed = () => !blocked() && !privacyPending() && !privacySaving() && revision === privacyRevision();
    if (!allowed()) return;
    const policy = exportPolicy();
    const data = toLinkFile(r, fit);
    const path = await pickExport(linkFileName(data.fit));
    if (!path || !allowed()) return;
    await api.saveText(path, `${JSON.stringify(data, null, 2)}\n`, policy);
    toast(t("common.saved", { path }), "ok");
    done();
  }), "primary");
  const box = h(
    "dialog",
    { class: "card sheet", "aria-labelledby": "link-export-title", onclose: cleanup },
    h("h2", { id: "link-export-title" }, t("linkOpt.file.exportTitle")),
    h("p", { class: "small" }, t("linkOpt.file.exportText")),
    field("adapterName", t("linkOpt.file.adapterName")),
    field("make", t("linkOpt.file.make")),
    field("model", t("linkOpt.file.model")),
    h("p", { class: "muted small" }, t("linkOpt.file.preview")),
    preview,
    h("div", { class: "row wrap" }, save, button(t("common.close"), done, "ghost")),
  );
  show();
  document.body.append(box);
  box.showModal();
}

/** Import: reads a profile file chosen by the person; it is checked before being kept. */
function importFile() {
  if (notSaving() || state.deletingProfile) return toast(t("carSave.importBlocked"), "info");
  const input = h("input", { type: "file", accept: ".json,application/json", hidden: true });
  const cleanup = () => input.remove();
  input.addEventListener("cancel", cleanup, { once: true });
  input.addEventListener("change", async () => {
    try {
      const file = input.files?.[0];
      if (!file) return;
      const parsed = file.size > LINK_FILE_MAX_BYTES ? ({ error: "size" } as const) : parseLinkFile(await file.text());
      if ("error" in parsed) {
        toast(t("linkOpt.file.refused", { reason: t(`linkOpt.file.error.${parsed.error}`) }), "error");
        return;
      }
      if (notSaving() || state.deletingProfile) return toast(t("carSave.importBlocked"), "info");
      replacePrefs({ ...prefs(), linkLibrary: withRecipe(prefs().linkLibrary, parsed.recipe) });
      toast(t("linkOpt.file.imported", { name: parsed.recipe.name }), "ok");
      emit("link");
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      cleanup();
    }
  }, { once: true });
  document.body.append(input);
  input.click();
}

/** Remembers "show the untested ones too" while the program is open. */
let showUntested = false;

/** Settings → Optimized connection. */
export function linkSettingsSection(offs: (() => void)[]): HTMLElement {
  const box = h("div");
  const blocked = () => isDemo() || notSaving() || state.deletingProfile;
  const remove = async (id: string, question: string, imported: boolean) => {
    const owner = profile().id;
    if (blocked() || !(await confirmSheet(question, { kind: "warning" }).catch(() => false))) return;
    if (!box.isConnected || blocked() || profile().id !== owner) return;
    const p = prefs();
    try {
      replacePrefs(imported
        ? { ...p, linkLibrary: p.linkLibrary.filter((y) => y.id !== id) }
        : { ...p, linkProfiles: p.linkProfiles.filter((y) => y.id !== id),
          linkChoices: p.linkChoices.filter((entry) => entry.choice !== id) });
    } catch {
      toast(t("linkOpt.saveFailed"), "error");
      return;
    }
    emit("link");
    if (!imported) void applyLinkProfile();
  };
  const render = () => {
    clear(box);
    const list = prefs().linkProfiles;
    const date = (ms: number) => new Date(ms).toLocaleDateString(getLang());
    const imported = new Set(prefs().linkLibrary.map((x) => x.id));
    const recipes = allRecipes();
    const untested = recipes.filter((x) => x.trust === "untested").length;
    const shown = recipes.filter((x) => showUntested || x.trust !== "untested");
    const here = canUseNow() ? hereFit() : null;
    box.append(
      h("p", { class: "muted small" }, t("linkOpt.intro")),
      h("div", { class: "row wrap" }, linkModeBadge()),
      linkChoiceField(),
      h("div", { class: "row wrap" }, button(t("linkOpt.test"), openLinkTestChoice, "primary"), infoTip(t("linkOpt.testHelp"))),
      h("p", { class: "muted small" }, t("linkOpt.safe")),
      h("h3", null, t("linkOpt.profiles")),
      list.length
        ? h("ul", { class: "plain-list" }, list.map((x) => h(
            "li",
            { class: "row wrap" },
            h("strong", null, x.name),
            trustBadge(x.trust),
            h("span", { class: "muted small" }, t("linkOpt.profileLine", {
              mode: t(isStandardRule(x.rule) ? "linkOpt.modeStandard" : "linkOpt.modeOptimized"),
              date: date(x.testedAt),
              rate: rate(x.optimizedRate !== null && !isStandardRule(x.rule) ? x.optimizedRate : x.standardRate),
            })),
            x.scenarios?.length ? h("details", null, h("summary", null, t("linkOpt.testResultTitle")), h("ul", null, scenarioLines(x.scenarios))) : null,
            x.trust === "you" ? button(t("linkOpt.file.export"), () => openExport(x, blocked), "ghost", { disabled: blocked(), title: t("linkOpt.file.exportHelp") }) : null,
            button(t("linkOpt.remove"), () => remove(x.id, t("linkOpt.removeConfirm", { name: x.name }), false),
              "ghost", { disabled: blocked() }),
          )))
        : h("p", { class: "muted small" }, t("linkOpt.noProfiles")),
      h("h3", null, t("linkOpt.ready.listTitle"), " ", infoTip(t("linkOpt.ready.listHelp"))),
      h("ul", { class: "plain-list" }, shown.map((x) => h(
        "li",
        { class: "row wrap" },
        h("strong", null, x.name),
        trustBadge(x.trust),
        here && fitMatches(x.fit, here) ? h("span", { class: "badge badge-ok" }, t("linkOpt.ready.fits")) : null,
        h("span", { class: "muted small" }, t("linkOpt.ready.line", {
          rate: rateText(x),
          version: x.fit.adapterVersion,
          protocol: x.fit.protocol,
          date: date(x.testedAt),
        })),
        button(t("linkOpt.ready.useHere"), () => void useFromList(x), "ghost", { disabled: !canUseNow(), title: canUseNow() ? "" : t("linkOpt.testNeedsConnection") }),
        imported.has(x.id)
          ? button(t("linkOpt.remove"), () => remove(x.id, t("linkOpt.ready.removeConfirm", { name: x.name }), true),
              "ghost", { disabled: blocked() })
          : null,
      ))),
      ...(untested
        ? [h("label", { class: "check" }, h("input", {
            type: "checkbox",
            checked: showUntested,
            onchange: (e: Event) => {
              showUntested = (e.target as HTMLInputElement).checked;
              render();
            },
          }), " ", t("linkOpt.ready.showUntested", { n: untested }))]
        : []),
      h("div", { class: "row wrap" }, button(t("linkOpt.file.import"), importFile, "secondary"), infoTip(t("linkOpt.file.importHelp"))),
    );
  };
  render();
  offs.push(on("link", render), on("connection", render), on("profile", render), on("car-save", render));
  return section(t("linkOpt.title"), box);
}

// The car or the profile changed: use the right connection profile.
on("profile", () => {
  if (state.connection !== "connected") return;
  void applyLinkProfile().then(maybeAsk);
});

/** Starts listening for the profile being turned off while reading. */
export async function listenLinkOptimization() {
  await events.linkOptimization((e) => {
    if (e.connectionId !== state.connectionId || e.linkRevision !== state.linkRevision) return;
    const before = linkStatus();
    if (!setStatus(e)) return;
    if (e.reason === "fallback" && before && !isStandardRule(before.active)) {
      toast(t("linkOpt.fallbackToast", { reason: reasonText(e.reason) }), "info");
    }
  });
}
