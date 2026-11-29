// Settings → "Modo depuração": a diary of what the program does, to send
// to an AI (or a developer) when something fails.
//
// Off by default. Turning it on shows a warning, then every start of the
// program writes a session (adapter traffic, connection, errors, screens,
// settings, versions) until it is turned off or 7 days pass. The sessions
// leave the computer only when the user exports a .zip (or, when allowed,
// through the AI access). The privacy switch is the one of Settings → AI.
import { ask, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, type DebugSession, type DebugStatus } from "../api";
import { setDebugOn } from "../debuglog";
import { fmtNum, getLang, t } from "../i18n";
import { busy, button, clear, errorText, h, infoTip, section, timestampForFile, toast } from "../ui";

const when = (ms: number) => new Date(ms).toLocaleString(getLang(), { dateStyle: "short", timeStyle: "short" });
const megabytes = (bytes: number) => fmtNum(bytes / (1024 * 1024), bytes < 10 * 1024 * 1024 ? 1 : 0);

export function debugSection(): HTMLElement {
  const body = h("div", { class: "debug-mode" });
  let st: DebugStatus | null = null;
  /** Sessions chosen for the export (the newest by default). */
  let chosen = new Set<string>();

  const apply = async (p: Promise<DebugStatus>) => {
    try {
      st = await p;
      setDebugOn(!!st.writer.session);
      if (st.autoTurnedOff) toast(t("debug.autoTurnedOff"), "info");
      chosen = new Set([...chosen].filter((id) => st!.sessions.some((s) => s.id === id)));
      if (!chosen.size && st.sessions.length) chosen.add(st.sessions[0].id);
    } catch (e) {
      toast(errorText(e), "error");
    }
    render();
  };

  async function toggle(on: boolean) {
    if (!on) return apply(api.debugSet(false));
    const ok = await ask(t("debug.warning"), {
      title: t("debug.title"),
      kind: "warning",
      okLabel: t("debug.warningAccept"),
      cancelLabel: t("common.cancel"),
    });
    if (ok) await apply(api.debugSet(true));
    else render();
  }

  async function exportZip(btn: HTMLButtonElement) {
    if (!st || !chosen.size) return;
    const path = await save({
      defaultPath: `depuracao-obd2-${timestampForFile()}.zip`,
      filters: [{ name: "ZIP", extensions: ["zip"] }],
    });
    if (!path) return;
    await busy(btn, async () => {
      try {
        const bytes = await api.debugExport([...chosen], path);
        toast(t("debug.exported", { size: megabytes(bytes) }), "ok");
      } catch (e) {
        toast(errorText(e), "error");
      }
    });
  }

  function sessionRow(s: DebugSession, current: boolean): HTMLElement {
    return h(
      "li",
      { class: "row" },
      h(
        "label",
        { class: "check grow" },
        h("input", {
          type: "checkbox",
          checked: chosen.has(s.id),
          onchange: (e: Event) => {
            if ((e.target as HTMLInputElement).checked) chosen.add(s.id);
            else chosen.delete(s.id);
            render();
          },
        }),
        h(
          "span",
          null,
          s.started_at_unix_ms ? when(s.started_at_unix_ms) : s.id,
          " · ",
          t("debug.size", { size: megabytes(s.bytes) }),
          s.app_version ? ` · v${s.app_version}` : "",
          current ? h("strong", null, ` · ${t("debug.current")}`) : "",
        ),
      ),
      current
        ? ""
        : button(t("debug.delete"), (e) => {
            (e.currentTarget as HTMLButtonElement).disabled = true;
            void apply(api.debugDelete(s.id));
          }, "ghost"),
    );
  }

  function render() {
    clear(body);
    if (!st) {
      body.append(h("p", { class: "muted small" }, t("debug.loading")));
      return;
    }
    const s = st;
    body.append(
      h(
        "label",
        { class: "check" },
        h("input", { type: "checkbox", checked: s.enabled, onchange: (e: Event) => void toggle((e.target as HTMLInputElement).checked) }),
        h("strong", null, t("debug.enable")),
        infoTip(t("debug.enableHelp")),
      ),
    );
    if (s.enabled) {
      body.append(
        h("p", { class: "small" }, t("debug.onSince", { since: when(s.sinceUnixMs), until: when(s.autoOffUnixMs) })),
      );
    }
    if (s.writer.failed) body.append(h("p", { class: "warn-text" }, t("debug.failed")));
    body.append(
      h("p", { class: "muted small" }, s.privacy === "full" ? t("debug.privacyFull") : t("debug.privacyPrivate")),
    );

    // The AI access reads the sessions too, when the owner allows it.
    if (s.aiEnabled) {
      body.append(
        h(
          "label",
          { class: "check" },
          h("input", {
            type: "checkbox",
            checked: s.aiDebugSessions,
            onchange: (e: Event) => {
              const on = (e.target as HTMLInputElement).checked;
              void api
                .aiSetDebugSessions(on)
                .catch((err) => toast(errorText(err), "error"))
                .then(() => apply(api.debugStatus()));
            },
          }),
          h("span", null, t("debug.shareAi")),
          infoTip(t("debug.shareAiHelp")),
        ),
      );
    } else {
      body.append(h("p", { class: "muted small" }, t("debug.shareAiOff")));
    }

    const exportBtn = button(t("debug.export"), () => void exportZip(exportBtn), "primary");
    exportBtn.disabled = !chosen.size;
    const folderBtn = button(t("debug.openFolder"), () =>
      void revealItemInDir(s.sessions.length ? `${s.folder}\\${s.sessions[0].id}` : s.folder).catch((e) => toast(errorText(e), "error")),
    );
    const deleteAll = button(t("debug.deleteAll"), async () => {
      const ok = await ask(t("debug.deleteAllConfirm"), {
        title: t("debug.title"),
        kind: "warning",
        okLabel: t("debug.deleteAll"),
        cancelLabel: t("common.cancel"),
      });
      if (ok) await apply(api.debugDelete());
    }, "danger");

    body.append(
      h("h3", null, t("debug.sessionsTitle")),
      h("p", { class: "muted small" }, t("debug.sessionsHelp", { total: megabytes(s.totalBytes) })),
    );
    if (s.sessions.length) {
      body.append(
        h("ul", { class: "plain-list" }, s.sessions.map((x) => sessionRow(x, x.id === s.writer.session))),
        h("div", { class: "row" }, exportBtn, folderBtn, deleteAll),
      );
    } else {
      body.append(h("p", { class: "muted small" }, t("debug.noSessions")));
    }
    body.append(h("p", { class: "muted small" }, t("debug.limits")));
  }

  render();
  void apply(api.debugStatus());
  return section(t("debug.title"), h("p", { class: "muted small" }, t("debug.intro")), body);
}
