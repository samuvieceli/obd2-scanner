// AT terminal: send raw commands to the adapter.
import { api } from "../api";
import { t } from "../i18n";
import { on, state } from "../store";
import { button, errorText, h, notConnected, toast } from "../ui";

const history: string[] = [];
const output: { kind: "tx" | "rx" | "err"; text: string }[] = [];

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("terminal.title")), h("p", { class: "lead" }, t("terminal.intro")), h("p", { class: "muted small" }, t("terminal.readOnly")));
  if (state.connection !== "connected") {
    page.append(notConnected());
    return;
  }
  let showAll = false;
  let histPos = history.length;
  // The screen is rewritten whole; only the newest reply is announced.
  const screen = h("pre", { class: "terminal" });
  const said = h("div", { class: "sr-only", "aria-live": "polite" });
  const render = () => {
    screen.textContent = showAll
      ? state.logs.slice(-400).map((l) => (l.dir === "tx" ? "> " : l.dir === "rx" ? "" : "# ") + l.text).join("\n")
      : output.map((o) => (o.kind === "tx" ? "> " : o.kind === "err" ? "! " : "") + o.text).join("\n");
    screen.scrollTop = screen.scrollHeight;
  };
  const input = h("input", { type: "text", class: "mono grow", placeholder: t("terminal.placeholder"), autocomplete: "off", spellcheck: false, "aria-label": t("terminal.placeholder") });
  const send = async (cmd: string) => {
    cmd = cmd.trim();
    if (!cmd) return;
    history.push(cmd);
    histPos = history.length;
    output.push({ kind: "tx", text: cmd });
    render();
    try {
      const r = await api.sendRaw(cmd);
      output.push({ kind: "rx", text: r || "—" });
    } catch (e) {
      output.push({ kind: "err", text: errorText(e) });
    }
    said.textContent = output[output.length - 1].text;
    if (output.length > 500) output.splice(0, output.length - 500);
    render();
  };
  const updateSend = () => { sendBtn.disabled = !input.value.trim(); };
  const submit = () => {
    void send(input.value);
    input.value = "";
    updateSend();
  };
  const sendBtn = button(t("terminal.send"), submit, "primary");
  updateSend();
  input.addEventListener("input", updateSend);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing) {
      submit();
    } else if (e.key === "ArrowUp" && histPos > 0) {
      input.value = history[--histPos];
      e.preventDefault();
    } else if (e.key === "ArrowDown") {
      histPos = Math.min(history.length, histPos + 1);
      input.value = history[histPos] ?? "";
    }
    updateSend();
  });
  const quick = ["ATI", "ATRV", "ATDP", "ATDPN", "0100", "010C", "03", "0902"];
  page.append(
    h(
      "div",
      { class: "row" },
      h("span", { class: "muted small" }, t("terminal.quick")),
      quick.map((q) => button(q, () => send(q), "ghost", { class: "btn btn-ghost btn-sm mono", title: t(`terminal.quickHelp.${q}`) })),
    ),
    screen,
    said,
    h(
      "div",
      { class: "row" },
      input,
      sendBtn,
      button(t("terminal.clear"), () => {
        output.length = 0;
        render();
      }, "ghost"),
    ),
    h(
      "label",
      { class: "check" },
      h("input", {
        type: "checkbox",
        onchange: (e: Event) => {
          showAll = (e.target as HTMLInputElement).checked;
          render();
        },
      }),
      h("span", null, t("terminal.showLive")),
    ),
  );
  if (state.polling) page.append(h("p", { class: "muted small" }, t("terminal.pauseNote")));
  render();
  input.focus();
  // At most one redraw per screen refresh: live traffic can bring hundreds
  // of lines a second, and each redraw rebuilds the whole text.
  let queued = 0;
  const off = on("log", () => {
    if (!showAll || queued) return;
    queued = requestAnimationFrame(() => {
      queued = 0;
      render();
    });
  });
  return () => {
    off();
    if (queued) cancelAnimationFrame(queued);
    // Commands like ATZ, ATH1 or ATSH change how the adapter answers; the
    // live dashboard expects the program's own setup, so put it back.
    if (state.connection === "connected") {
      api.restoreAdapter().catch(() => toast(t("terminal.restoreFailed"), "error"));
    }
  };
}
