// Connection profiles on screen: which one is used, the "optimize the
// connection?" question for a newly identified car, the "Test my connection"
// window and the Settings section. The measuring itself is in
// crates/obd-core/src/optimize.rs (only reads, nothing is written to the car
// or the adapter). Without a profile nothing is sent: the program reads as
// it always did.
import { ask } from "@tauri-apps/plugin-dialog";
import { api, events, type LinkTestReport, type OptimizationReason, type OptimizationStatus } from "../api";
import { getLang, t } from "../i18n";
import { adapterKey, chosenProfile, isCanProtocol, isStandardRule, profileFromTest, shouldAskToOptimize, STANDARD_RULE, withProfile } from "../linkprofile";
import { prefs, profile, savePrefs, saveProfile, STANDARD_PROFILE } from "../prefs";
import { emit, isDemo, on, state } from "../store";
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
  const chosen = isDemo() ? null : chosenProfile(p.linkProfiles, p.linkChoice, profile().id, adapterKey(a));
  const wanted = chosen?.rule ?? STANDARD_RULE;
  const now = linkStatus();
  if (isStandardRule(wanted) && (!now || isStandardRule(now.active))) {
    // Nothing to change: the adapter is never told anything new.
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
  identified = state.connectionId;
  void maybeAsk();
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
  openQuestion(car.id);
}

/** Three answers, so a small window of our own (the system one has two buttons). */
function openQuestion(carId: string) {
  const box = h("dialog", { class: "card sheet", "aria-labelledby": "link-ask-title", oncancel: (e: Event) => e.preventDefault() });
  const done = () => {
    box.close();
    box.remove();
  };
  const now = button(t("linkOpt.ask.now"), () => {
    done();
    saveProfile({ linkDecision: "optimize" }, carId);
    openLinkTest();
  }, "primary");
  box.append(
    h("h2", { id: "link-ask-title" }, t("linkOpt.ask.title")),
    h("p", null, t("linkOpt.ask.text")),
    h("p", { class: "muted small" }, t("linkOpt.safe")),
    h(
      "div",
      { class: "row wrap" },
      now,
      button(t("linkOpt.ask.standard"), () => {
        done();
        saveProfile({ linkDecision: "standard" }, carId);
      }, "secondary"),
      button(t("linkOpt.ask.later"), done, "ghost"),
    ),
    h("p", { class: "muted small" }, t("linkOpt.ask.laterNote")),
  );
  document.body.append(box);
  box.showModal();
  now.focus();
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
  return lines;
}

/** "Test my connection": measures both ways, saves the profile and uses it. */
export function openLinkTest() {
  const a = state.adapter;
  const connectionId = state.connectionId;
  if (!a || state.connection !== "connected") {
    toast(t("linkOpt.testNeedsConnection"), "info");
    return;
  }
  const demo = isDemo();
  const body = h("div", null, h("p", { role: "status" }, t("linkOpt.testRunning")));
  const close = button(t("common.close"), () => {
    box.close();
    box.remove();
  }, "secondary");
  close.disabled = true;
  const box = h(
    "dialog",
    { class: "card sheet", "aria-labelledby": "link-test-title", oncancel: (e: Event) => e.preventDefault() },
    h("h2", { id: "link-test-title" }, t("linkOpt.test")),
    body,
    h("div", { class: "row" }, close),
  );
  document.body.append(box);
  box.showModal();
  api
    .testLinkSpeed(connectionId)
    .then(async (report) => {
      clear(body);
      body.append(h("h3", null, t("linkOpt.testResultTitle")), h("ul", null, resultLines(report)));
      const optimized = !isStandardRule(report.recommended);
      if (demo || connectionId !== state.connectionId) {
        body.append(h("p", { class: "muted" }, t("linkOpt.verdictDemo")));
        return;
      }
      const car = profile();
      const saved = profileFromTest(report, adapterKey(a), car);
      savePrefs({ linkProfiles: withProfile(prefs().linkProfiles, saved) });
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
      body.append(h("div", { class: "alert alert-warning" }, h("p", null, errorText(error))));
    })
    .finally(() => {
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
  const select = h(
    "select",
    {
      id: "link-choice",
      onchange: (e: Event) => {
        savePrefs({ linkChoice: (e.target as HTMLSelectElement).value });
        void applyLinkProfile();
      },
    },
    h("option", { value: "auto", selected: p.linkChoice === "auto" }, t("linkOpt.choiceAuto")),
    h("option", { value: "standard", selected: p.linkChoice === "standard" }, t("linkOpt.choiceStandard")),
    p.linkProfiles.map((x) => h("option", { value: x.id, selected: p.linkChoice === x.id }, x.name)),
  );
  return h("label", { class: "field", for: "link-choice" }, h("span", null, t("linkOpt.choice"), " ", infoTip(t("linkOpt.choiceHelp"))), select);
}

/** Settings → Optimized connection. */
export function linkSettingsSection(offs: (() => void)[]): HTMLElement {
  const box = h("div");
  const render = () => {
    clear(box);
    const list = prefs().linkProfiles;
    const date = (ms: number) => new Date(ms).toLocaleDateString(getLang());
    box.append(
      h("p", { class: "muted small" }, t("linkOpt.intro")),
      h("div", { class: "row wrap" }, linkModeBadge()),
      linkChoiceField(),
      h("div", { class: "row wrap" }, button(t("linkOpt.test"), openLinkTest, "primary"), infoTip(t("linkOpt.testHelp"))),
      h("p", { class: "muted small" }, t("linkOpt.safe")),
      h("h3", null, t("linkOpt.profiles")),
      list.length
        ? h("ul", { class: "plain-list" }, list.map((x) => h(
            "li",
            { class: "row wrap" },
            h("strong", null, x.name),
            h("span", { class: "muted small" }, t("linkOpt.profileLine", {
              mode: t(isStandardRule(x.rule) ? "linkOpt.modeStandard" : "linkOpt.modeOptimized"),
              date: date(x.testedAt),
              rate: rate(x.optimizedRate !== null && !isStandardRule(x.rule) ? x.optimizedRate : x.standardRate),
            })),
            button(t("linkOpt.remove"), async () => {
              if (!(await ask(t("linkOpt.removeConfirm", { name: x.name }), { kind: "warning" }))) return;
              const p = prefs();
              savePrefs({ linkProfiles: p.linkProfiles.filter((y) => y.id !== x.id), linkChoice: p.linkChoice === x.id ? "auto" : p.linkChoice });
              emit("link");
              void applyLinkProfile();
            }, "ghost"),
          )))
        : h("p", { class: "muted small" }, t("linkOpt.noProfiles")),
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
