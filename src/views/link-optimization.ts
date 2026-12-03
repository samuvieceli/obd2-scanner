// Connection profiles on screen: which one is used, the "optimize the
// connection?" question for a newly identified car (offering a ready-made
// profile when one fits), the "Test my connection" window, export and import
// of profile files and the Settings section. The measuring itself is in
// crates/obd-core/src/optimize.rs (only reads, nothing is written to the car
// or the adapter). Without a profile nothing is sent: the program reads as
// it always did.
import { ask } from "@tauri-apps/plugin-dialog";
import { api, events, type LinkTestMode, type LinkTestReport, type LinkTestScenario, type OptimizationReason, type OptimizationStatus } from "../api";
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
  linkFileName,
  parseLinkFile,
  profileFromTest,
  readyFor,
  shouldAskToOptimize,
  STANDARD_RULE,
  toLinkFile,
  withProfile,
  withRecipe,
  type LinkFit,
  type LinkRecipe,
  type LinkTrust,
} from "../linkprofile";
import { makerModels } from "../maker";
import { prefs, profile, replacePrefs, savePrefs, saveProfile, STANDARD_PROFILE } from "../prefs";
import { emit, isDemo, notSaving, on, state } from "../store";
import { button, clear, errorText, h, infoTip, section, toast } from "../ui";

/** Connection profile in use on the current connection (null = not connected). */
let current: { connectionId: number; status: OptimizationStatus } | null = null;
/** Connection where the car was identified (the question waits for it). */
let identified = -1;
/** Connection where the question was already shown. */
let asked = -1;

export function linkStatus(): OptimizationStatus | null {
  return current?.connectionId === state.connectionId && state.connection === "connected" ? current.status : null;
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

function setStatus(connectionId: number, status: OptimizationStatus) {
  current = { connectionId, status };
  emit("link");
}

/** Sends the chosen profile to the adapter (only when it differs from the standard mode). */
export async function applyLinkProfile(): Promise<void> {
  const a = state.adapter;
  const connectionId = state.connectionId;
  if (state.connection !== "connected" || !a) return;
  const p = prefs();
  const chosen = notSaving() ? null : chosenProfile(p.linkProfiles, p.linkChoice, profile().id, adapterKey(a));
  const wanted = chosen?.rule ?? STANDARD_RULE;
  const now = linkStatus();
  if (isStandardRule(wanted) && (!now || (isStandardRule(now.active) && isStandardRule(now.wanted)))) {
    // Nothing to change: the adapter is never told anything new. A profile
    // the adapter still wants (turned off for now, after a fallback or with
    // the car silent) is cleared, or a reconnection would turn it on again.
    setStatus(connectionId, { wanted, active: STANDARD_RULE, reason: null });
    return;
  }
  try {
    const status = await api.setLinkOptimization(connectionId, wanted);
    if (connectionId !== state.connectionId) return;
    setStatus(connectionId, status);
    if (status.reason) toast(t("linkOpt.backToStandard", { reason: reasonText(status.reason) }), "info");
  } catch (error) {
    if (connectionId === state.connectionId) toast(errorText(error), "error");
  }
}

/** The connected car is known now: ask once whether to optimize its connection. */
export function carIdentified() {
  if (notSaving()) return;
  identified = state.connectionId;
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
    replacePrefs({ ...previous, linkProfiles: withProfile(previous.linkProfiles, saved), linkChoice: "auto" });
  } catch (error) {
    toast(t("linkOpt.saveFailed"), "error");
    return;
  }
  if (carId !== STANDARD_PROFILE) saveProfile({ linkDecision: isStandardRule(r.rule) ? "standard" : "optimize" }, carId);
  toast(t("linkOpt.ready.using", { name: r.name }), "ok");
  emit("link");
  await applyLinkProfile();
}

async function maybeAsk() {
  const a = state.adapter;
  const connectionId = state.connectionId;
  if (!a || state.connection !== "connected" || identified !== connectionId || asked === connectionId) return;
  const car = profile();
  const hasProfile = prefs().linkProfiles.some((x) => x.carProfile === car.id && x.adapter === adapterKey(a));
  const can = isCanProtocol(a.protocol_number);
  if (!shouldAskToOptimize({ demo: isDemo(), can, standardCar: car.id === STANDARD_PROFILE, decision: car.linkDecision, hasProfile })) return;
  asked = connectionId;
  const here = hereFit();
  openQuestion(car.id, here ? readyFor(allRecipes(), here)[0] ?? null : null);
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
  const sameContext = currentLinkContext();
  const box = h("dialog", { class: "card sheet", "aria-labelledby": "link-ask-title", oncancel: (e: Event) => e.preventDefault() });
  const done = () => {
    box.close();
    box.remove();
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
        savePrefs({ linkChoice: "standard" });
        saveProfile({ linkDecision: "standard" }, carId);
        void applyLinkProfile();
      }), "secondary"),
      button(t("linkOpt.ask.later"), done, "ghost"),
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
  testing = true;
  const sameContext = currentLinkContext();
  const done = () => {
    testing = false;
    box.close();
    box.remove();
  };
  const start = (mode: LinkTestMode) => () => {
    done();
    if (sameContext()) void openLinkTest(mode);
    else toast(t("linkOpt.verdictChanged"), "info");
  };
  const box = h("dialog", { class: "card sheet", "aria-labelledby": "link-test-choice-title", oncancel: (event: Event) => {
    event.preventDefault();
    done();
  } },
  h("h2", { id: "link-test-choice-title" }, t("linkOpt.test")),
  h("p", null, t("linkOpt.basicHelp")),
  button(t("linkOpt.basic"), start("basic"), "primary"),
  h("p", null, t("linkOpt.completeHelp")),
  button(t("linkOpt.complete"), start("complete"), "secondary"),
  button(t("common.close"), done, "ghost"));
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
    if ((state.recording.recording || state.journeyActive) && !(await ask(t("linkOpt.testBusyAsk"), { kind: "warning" }))) {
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
  let cancelled = false;
  const body = h("div", null, h("p", { role: "status" }, t(mode === "basic" ? "linkOpt.testRunning" : "linkOpt.completeRunning")));
  const close = button(t("common.close"), () => {
    box.close();
    box.remove();
  }, "secondary");
  close.disabled = true;
  const cancel = button(t("linkOpt.testCancel"), () => {
    cancelled = true;
    cancel.disabled = true;
    void api.cancelLinkTest().catch((error) => toast(errorText(error), "error"));
  }, "ghost");
  const box = h(
    "dialog",
    { class: "card sheet", "aria-labelledby": "link-test-title", oncancel: (e: Event) => e.preventDefault() },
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
      if (unsaved || !sameContext()) {
        body.append(h("p", { class: "muted" }, t(demo ? "linkOpt.verdictDemo" : unsaved ? "carSave.verdictUnsaved" : "linkOpt.verdictChanged")));
        return;
      }
      const saved = profileFromTest(report, adapterKey(a), car, Date.now(), fit ?? undefined);
      const previous = prefs();
      const linkProfiles = withProfile(previous.linkProfiles, saved);
      const selected = previous.linkProfiles.find((p) => p.id === previous.linkChoice);
      const linkChoice = selected && !linkProfiles.includes(selected) ? saved.id : optimized ? "auto" : previous.linkChoice;
      try {
        replacePrefs({ ...previous, linkProfiles, linkChoice });
      } catch {
        body.append(h("p", { class: "alert alert-warning", role: "alert" }, t("linkOpt.saveFailed")));
        return;
      }
      if (car.id !== STANDARD_PROFILE) saveProfile({ linkDecision: optimized ? "optimize" : "standard" }, car.id);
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
  const saved = adapter && !isDemo() ? p.linkProfiles.filter((x) => x.carProfile === profile().id && x.adapter === adapterKey(adapter) && !isStandardRule(x.rule)) : [];
  const compatible = hereFit();
  const ready = canUseNow() && compatible ? readyFor(allRecipes(), compatible).filter((x) => !isStandardRule(x.rule)) : [];
  const value = saved.some((x) => x.id === p.linkChoice) ? p.linkChoice : p.linkChoice === "auto" && saved.length ? "auto" : "standard";
  const select = h(
    "select",
    {
      id: "link-choice",
      onchange: (e: Event) => {
        const select = e.target as HTMLSelectElement;
        const recipe = ready.find((x) => `ready:${x.id}` === select.value);
        if (recipe) {
          select.value = value;
          void useFromList(recipe, true);
          return;
        }
        savePrefs({ linkChoice: select.value });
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
const canUseNow = () => state.connection === "connected" && !!state.adapter && !notSaving();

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
    const ok = await ask(text, { kind: "warning" }).catch(() => false);
    if (!ok) return;
  }
  if (!sameContext()) {
    toast(t("linkOpt.verdictChanged"), "info");
    return;
  }
  await useRecipe(r, carId);
}

/** Export: the person checks the names that go in the file and sees all of it before saving. */
function openExport(r: LinkRecipe) {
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
  const done = () => {
    box.close();
    box.remove();
  };
  const save = button(t("linkOpt.file.save"), async () => {
    const data = toLinkFile(r, fit);
    const path = await pickExport(linkFileName(data.fit));
    if (!path) return;
    try {
      await api.saveFile(path, Array.from(new TextEncoder().encode(`${JSON.stringify(data, null, 2)}\n`)));
      toast(t("common.saved", { path }), "ok");
      done();
    } catch (error) {
      toast(errorText(error), "error");
    }
  }, "primary");
  const box = h(
    "dialog",
    { class: "card sheet", "aria-labelledby": "link-export-title" },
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
  if (notSaving() || state.restoringBackup || state.deletingProfile) return toast(t("carSave.importBlocked"), "info");
  const input = h("input", { type: "file", accept: ".json,application/json", hidden: true });
  input.addEventListener("change", async () => {
    const file = input.files?.[0];
    input.remove();
    if (!file) return;
    const parsed = file.size > LINK_FILE_MAX_BYTES ? ({ error: "size" } as const) : parseLinkFile(await file.text());
    if ("error" in parsed) {
      toast(t("linkOpt.file.refused", { reason: t(`linkOpt.file.error.${parsed.error}`) }), "error");
      return;
    }
    if (notSaving() || state.restoringBackup || state.deletingProfile) return toast(t("carSave.importBlocked"), "info");
    savePrefs({ linkLibrary: withRecipe(prefs().linkLibrary, parsed.recipe) });
    toast(t("linkOpt.file.imported", { name: parsed.recipe.name }), "ok");
    emit("link");
  });
  document.body.append(input);
  input.click();
}

/** Remembers "show the untested ones too" while the program is open. */
let showUntested = false;

/** Settings → Optimized connection. */
export function linkSettingsSection(offs: (() => void)[]): HTMLElement {
  const box = h("div");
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
            x.trust === "you" ? button(t("linkOpt.file.export"), () => openExport(x), "ghost", { title: t("linkOpt.file.exportHelp") }) : null,
            button(t("linkOpt.remove"), async () => {
              if (!(await ask(t("linkOpt.removeConfirm", { name: x.name }), { kind: "warning" }))) return;
              const p = prefs();
              savePrefs({ linkProfiles: p.linkProfiles.filter((y) => y.id !== x.id), linkChoice: p.linkChoice === x.id ? "auto" : p.linkChoice });
              emit("link");
              void applyLinkProfile();
            }, "ghost"),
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
          ? button(t("linkOpt.remove"), async () => {
              if (!(await ask(t("linkOpt.ready.removeConfirm", { name: x.name }), { kind: "warning" }))) return;
              savePrefs({ linkLibrary: prefs().linkLibrary.filter((y) => y.id !== x.id) });
              emit("link");
            }, "ghost")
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
  offs.push(on("link", render), on("connection", render));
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
    if (e.connectionId !== state.connectionId) return;
    const before = linkStatus();
    setStatus(e.connectionId, { wanted: e.wanted, active: e.active, reason: e.reason });
    if (e.reason === "fallback" && before && !isStandardRule(before.active)) {
      toast(t("linkOpt.fallbackToast", { reason: reasonText(e.reason) }), "info");
    }
  });
}
