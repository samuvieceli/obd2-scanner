// Settings → "IA (Claude Desktop)": lets Claude Desktop read the recordings.
//
// Off by default. Turning it on shows the warning about what the encryption
// does not protect, then the program keeps an encrypted copy of the
// recordings that the AI may read (only the marked ones, or all) through
// the read-only query server (src-tauri/src/ai.rs, crates/obd-ai). The
// privacy switch decides what leaves the computer: "private" removes the
// VIN, the profile name and any location; "full" sends everything.
import { ask } from "@tauri-apps/plugin-dialog";
import { pickRecording } from "../file-dialog";
import { api, type AiAccess, type AiConfig, type AiConfigChange, type AiRecording, type AiStatus } from "../api";
import { fmtNum, getLang, t } from "../i18n";
import { canImportVehicleData, importOwner } from "../recording-owner";
import { normalizeVin } from "../vin";
import { busy, button, clear, errorText, h, infoTip, section, toast } from "../ui";

const warn = (message: string, okLabel: string) =>
  ask(message, { title: t("ai.title"), kind: "warning", okLabel, cancelLabel: t("common.cancel") });

const when = (ms: number) => new Date(ms).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });

export function aiSection(): HTMLElement {
  const body = h("div", { class: "ai-access" });
  let st: AiStatus | null = null;
  let log: AiAccess[] | null = null;
  let statusRequest = 0;
  let configBusy = false;

  const apply = async (p: Promise<AiStatus>) => {
    const request = ++statusRequest;
    try {
      const status = await p;
      if (request === statusRequest) st = status;
    } catch (e) {
      toast(errorText(e), "error");
      if (request !== statusRequest) return;
      const status = await api.aiStatus().catch(() => null);
      if (status && request === statusRequest) st = status;
    }
    if (request === statusRequest) render();
  };

  async function configAction(action: () => Promise<void>) {
    if (configBusy) return;
    configBusy = true;
    render();
    try {
      await action();
    } finally {
      configBusy = false;
      render();
    }
  }

  const setConfig = (change: AiConfigChange) => apply(api.aiSetConfig(change));

  async function toggle(on: boolean) {
    if (!st) return;
    if (!on) return setConfig({ type: "enabled", enabled: false });
    // The warning is shown every time access is turned on.
    if (await warn(t("ai.warning"), t("ai.warningAccept"))) {
      await setConfig({ type: "enabled", enabled: true, warning_accepted: true });
    } else {
      render();
    }
  }

  async function chooseScope(scope: AiConfig["scope"]) {
    if (scope === "all" && !(await warn(t("ai.allConfirm"), t("ai.allAccept")))) return render();
    if (scope === "saved" && !(await warn(t("ai.savedConfirm"), t("ai.allAccept")))) return render();
    await setConfig({ type: "scope", scope });
  }

  async function choosePrivacy(privacy: AiConfig["privacy"]) {
    if (privacy === "full" && !(await warn(t("ai.fullConfirm"), t("ai.fullAccept")))) return render();
    await setConfig({ type: "privacy", privacy });
  }

  const radio = <T extends string>(name: string, value: T, current: T, label: string, help: string, pick: (v: T) => Promise<void>) =>
    h(
      "label",
      { class: "check" },
      h("input", { type: "radio", name, checked: value === current, disabled: configBusy, onchange: () => void configAction(() => pick(value)) }),
      h("span", null, label),
      infoTip(help),
    );

  function recordingRow(r: AiRecording, all: boolean): HTMLElement {
    const mins = r.duration_s / 60;
    // One change at a time per row: a fast second click would race the first.
    const once = (e: Event, action: () => Promise<AiStatus>) => {
      const row = (e.target as HTMLElement).closest("li");
      row?.querySelectorAll<HTMLInputElement | HTMLButtonElement>("input, button").forEach((x) => (x.disabled = true));
      void apply(action());
    };
    return h(
      "li",
      { class: "row ai-rec" },
      h(
        "label",
        { class: "check grow" },
        h("input", {
          type: "checkbox",
          checked: all || r.marked,
          disabled: all,
          title: all ? t("ai.allShared") : t("ai.markHelp"),
          onchange: (e: Event) => once(e, () => api.aiSetMarked(r.id, (e.target as HTMLInputElement).checked)),
        }),
        h(
          "span",
          null,
          when(r.started_at_unix_ms),
          " · ",
          t("ai.minutes", { n: fmtNum(mins, mins < 10 ? 1 : 0) }),
          " · ",
          h("span", { class: "muted" }, r.label || t(`ai.source.${r.source}`)),
        ),
      ),
      button(t("ai.remove"), (e) => once(e, () => api.aiRemove(r.id)), "ghost", { title: t("ai.removeHelp") }),
    );
  }

  function claudeBlock(s: AiStatus): HTMLElement {
    const setup = button(t("ai.claudeSetup"), () =>
      void busy(setup, () =>
        apply(api.aiSetupClaude().then((status) => {
          toast(t("ai.claudeDone"), "ok");
          return status;
        })),
      ),
    "primary");
    const copy = button(t("ai.claudeCopy"), () =>
      void navigator.clipboard.writeText(s.claudeSnippet).then(
        () => toast(t("ai.claudeCopied"), "ok"),
        () => toast(t("ai.claudeCopyFailed"), "error"),
      ),
    );
    return h(
      "div",
      { class: "ai-claude" },
      h("h3", null, t("ai.claudeTitle")),
      h("p", { class: s.claudeConfigured ? "ok-text" : "muted small" }, s.claudeConfigured ? t("ai.claudeReady") : t("ai.claudeHelp")),
      h("div", { class: "row" }, setup, copy),
    );
  }

  function recordingsBlock(s: AiStatus): HTMLElement {
    const all = s.config.scope === "all";
    const saved = s.config.scope === "saved";
    const recordings = saved ? s.recordings.filter((r) => r.source === "imported") : s.recordings;
    const add = button(t("ai.addFile"), async () => {
      if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
      const path = await pickRecording();
      if (typeof path !== "string") return;
      await busy(add, async () => {
        try {
          const identity = await api.recordingFileIdentity(path);
          const owner = await importOwner(identity);
          if (!owner || !canImportVehicleData()) return;
          await apply(api.aiAddFile(path, { profileId: owner.id, profileName: owner.name, vin: normalizeVin(identity.vin), timeZone: null, demo: false }));
        } catch (error) {
          toast(errorText(error), "error");
        }
      });
    });
    const auto = button(t("ai.importAuto"), () =>
      void busy(auto, async () => {
        if (!canImportVehicleData()) return toast(t("carSave.importBlocked"), "info");
        try {
          const n = await api.aiImportAutomatic();
          toast(t("ai.imported", { n }), "ok");
        } catch (e) {
          toast(errorText(e), "error");
        }
        await apply(api.aiStatus());
      }),
    );
    return h(
      "div",
      null,
      h("h3", null, t("ai.recordingsTitle")),
      h("p", { class: "muted small" }, t(saved ? "ai.scopeSavedHelp" : all ? "ai.recordingsAll" : "ai.recordingsMarked")),
      h("div", { class: "row" }, add, saved ? null : auto),
      recordings.length
        ? h("ul", { class: "plain-list" }, recordings.map((r) => recordingRow(r, all)))
        : saved && s.savedCopies > 0
          ? null
          : h("p", { class: "muted small" }, t("ai.noRecordings")),
      saved && s.savedCopies > 0 ? h("p", { class: "muted small" }, t("ai.savedShared", { n: s.savedCopies })) : null,
    );
  }

  function logBlock(): HTMLElement {
    const box = h("div");
    const show = button(log ? t("ai.logHide") : t("ai.logShow"), async () => {
      log = log ? null : await api.aiLog().catch(() => []);
      render();
    });
    box.append(h("h3", null, t("ai.logTitle")), h("p", { class: "muted small" }, t("ai.logHelp")), h("div", { class: "row" }, show));
    if (log) {
      box.append(
        log.length
          ? h(
              "ul",
              { class: "plain-list small" },
              log.map((a) =>
                h(
                  "li",
                  { class: a.ok ? "" : "muted" },
                  when(a.t_unix_ms),
                  " · ",
                  t(`ai.tools.${a.tool}`).startsWith("ai.tools.") ? a.tool : t(`ai.tools.${a.tool}`),
                  a.ok ? "" : ` · ${t("ai.refused")}`,
                ),
              ),
            )
          : h("p", { class: "muted small" }, t("ai.logEmpty")),
        button(t("ai.logClear"), async () => {
          await api.aiClearLog().catch((e) => toast(errorText(e), "error"));
          log = [];
          render();
        }, "ghost"),
      );
    }
    return box;
  }

  function render() {
    clear(body);
    if (!st) {
      body.append(h("p", { class: "muted small" }, t("ai.loading")));
      return;
    }
    const s = st;
    const c = s.config;
    const reset = button(t("ai.reset"), () => void configAction(async () => {
      if (await warn(t("ai.resetConfirm"), t("ai.reset"))) await apply(api.aiReset());
    }), "danger", { disabled: configBusy });
    if (s.keyLost) body.append(h("p", { class: "warn-text" }, t("ai.keyLost")));
    if (s.indexDamaged) body.append(h("p", { class: "warn-text" }, t("ai.indexDamaged")));
    body.append(
      h(
        "label",
        { class: "check" },
        h("input", {
          type: "checkbox", checked: c.enabled, disabled: configBusy || (!c.enabled && (s.keyLost || s.cleanupPending)),
          onchange: (e: Event) => void configAction(() => toggle((e.target as HTMLInputElement).checked)),
        }),
        h("strong", null, t("ai.enable")),
        infoTip(t("ai.enableHelp")),
      ),
    );
    if (c.enabled && !s.keyLost) {
      body.append(
        h(
          "fieldset",
          { class: "plain" },
          h("legend", null, t("ai.scopeTitle")),
          radio("ai-scope", "marked", c.scope, t("ai.scopeMarked"), t("ai.scopeMarkedHelp"), chooseScope),
          radio("ai-scope", "all", c.scope, t("ai.scopeAll"), t("ai.scopeAllHelp"), chooseScope),
          radio("ai-scope", "saved", c.scope, t("ai.scopeSaved"), t("ai.scopeSavedHelp"), chooseScope),
        ),
        h(
          "fieldset",
          { class: "plain" },
          h("legend", null, t("ai.privacyTitle")),
          radio("ai-privacy", "private", c.privacy, t("ai.privacyPrivate"), t("ai.privacyPrivateHelp"), choosePrivacy),
          radio("ai-privacy", "full", c.privacy, t("ai.privacyFull"), t("ai.privacyFullHelp"), choosePrivacy),
        ),
        claudeBlock(s),
        recordingsBlock(s),
        logBlock(),
      );
    }
    body.append(h("p", { class: "muted small" }, t("ai.limits")));
    if (c.enabled || s.recordings.length || s.savedCopies > 0 || s.indexDamaged || s.keyLost || s.cleanupPending) body.append(reset);
  }

  render();
  void apply(api.aiStatus());
  return section(t("ai.title"), h("p", { class: "muted small" }, t("ai.intro")), body);
}
