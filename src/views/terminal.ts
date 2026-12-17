// AT terminal: send raw commands to the adapter.
import { api } from "../api";
import { t } from "../i18n";
import { clearTraffic, emit, isDemo, on, state } from "../store";
import { button, errorText, h, notConnected, toast } from "../ui";

const history: string[] = [];
const output: { kind: "tx" | "rx" | "err" | "note"; text: string }[] = [];

/** Plain-language meaning of the adapter's usual non-answers (key in terminal.explain). */
export function explain(reply: string): string | null {
  const r = reply.toUpperCase();
  const table: [string, string][] = [
    ["NO DATA", "noData"],
    ["UNABLE TO CONNECT", "unableToConnect"],
    ["BUS INIT", "busInit"],
    ["CAN ERROR", "canError"],
    ["BUFFER FULL", "bufferFull"],
    ["STOPPED", "stopped"],
    ["SEARCHING", "searching"],
  ];
  for (const [needle, key] of table) if (r.includes(needle)) return key;
  return r.trim() === "?" ? "unknown" : null;
}

function linkKey() {
  return JSON.stringify([state.connectionId, state.linkRevision, state.vehicleEpoch]);
}
let pending: { link: string } | null = null;
let lastLink = linkKey();
let demoOutput = isDemo();
function syncTerminal() {
  const demo = isDemo();
  const demoChanged = demoOutput !== demo;
  const connectionChanged = state.connection === "disconnected" || linkKey() !== lastLink;
  if (!demoChanged && !connectionChanged) return;
  lastLink = linkKey();
  pending = null;
  demoOutput = demo;
  output.length = 0;
  history.length = 0;
  emit("terminal");
}
on("connection", syncTerminal);
on("link", syncTerminal);
on("dtcs", syncTerminal);

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  page.append(h("h1", null, t("terminal.title")), h("p", { class: "lead" }, t("terminal.intro")), h("p", { class: "muted small" }, t("terminal.readOnly")));
  if (state.connection !== "connected") {
    page.append(notConnected());
    return;
  }
  const mountConnectionId = state.connectionId;
  let sentOn: string | null = null;
  const shortcuts: HTMLButtonElement[] = [];
  let showAll = false;
  let histPos = history.length;
  // The screen is rewritten whole; only the newest reply is announced.
  const screen = h("pre", { class: "terminal" });
  const said = h("div", { class: "sr-only", "aria-live": "polite" });
  const lineText = (o: (typeof output)[number]) => (o.kind === "tx" ? "> " : o.kind === "err" ? "! " : o.kind === "note" ? "  ↳ " : "") + o.text;
  const displayedText = () =>
    showAll
      ? state.logs.slice(-400).map((l) => (l.dir === "tx" ? "> " : l.dir === "rx" ? "" : "# ") + l.text).join("\n")
      : output.map(lineText).join("\n");
  const render = () => {
    screen.textContent = displayedText();
    screen.scrollTop = screen.scrollHeight;
  };
  const input = h("input", { type: "text", class: "mono grow", placeholder: t("terminal.placeholder"), autocomplete: "off", spellcheck: false, "aria-label": t("terminal.placeholder") });
  const send = async (cmd: string) => {
    cmd = cmd.trim();
    if (!cmd || isBusy() || state.connection !== "connected") return;
    const request = { link: linkKey() };
    pending = request;
    sentOn = request.link;
    const current = () => pending === request && state.connection === "connected" && request.link === linkKey();
    history.push(cmd);
    histPos = history.length;
    output.push({ kind: "tx", text: cmd });
    emit("terminal");
    try {
      const r = await api.sendRaw(cmd);
      if (!current()) return;
      output.push({ kind: "rx", text: r || "—" });
      const why = explain(r ?? "");
      if (why) output.push({ kind: "note", text: t(`terminal.explain.${why}`) });
    } catch (e) {
      if (!current()) return;
      output.push({ kind: "err", text: errorText(e) });
    } finally {
      if (pending === request) {
        pending = null;
        emit("terminal");
      }
    }
    said.textContent = output[output.length - 1].text;
    if (output.length > 500) output.splice(0, output.length - 500);
  };
  function isBusy() {
    return pending !== null && pending.link === linkKey();
  }
  function updateSend() {
    const blocked = isBusy() || state.connection !== "connected";
    sendBtn.disabled = blocked || !input.value.trim();
    sendBtn.setAttribute("aria-busy", String(isBusy()));
    for (const btn of shortcuts) btn.disabled = blocked;
  }
  const submit = () => {
    const cmd = input.value.trim();
    if (!cmd || sendBtn.disabled) return;
    input.value = "";
    void send(cmd);
  };
  const sendBtn: HTMLButtonElement = button(t("terminal.send"), submit, "primary");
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
      quick.map((q) => {
        const btn: HTMLButtonElement = button(q, () => void send(q), "ghost", { class: "btn btn-ghost btn-sm mono", title: t(`terminal.quickHelp.${q}`) });
        shortcuts.push(btn);
        return btn;
      }),
    ),
    screen,
    said,
    h(
      "div",
      { class: "row" },
      input,
      sendBtn,
      button(t("terminal.copy"), () => {
        if (isDemo()) return;
        navigator.clipboard.writeText(displayedText()).then(
          () => toast(t("terminal.copied"), "ok"),
          () => toast(t("terminal.copyFailed"), "error"),
        );
      }, "ghost", { disabled: isDemo() }),
      button(t("terminal.clear"), () => {
        pending = null;
        output.length = history.length = histPos = 0;
        said.textContent = "";
        clearTraffic();
        emit("terminal");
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
  let shownLink = linkKey();
  const refresh = () => {
    if (shownLink !== linkKey() || state.connection === "disconnected") {
      shownLink = linkKey();
      histPos = 0;
      input.value = said.textContent = "";
    }
    updateSend();
    render();
  };
  const offTerminal = on("terminal", refresh);
  const offLink = on("link", refresh);
  refresh();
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
    offTerminal();
    offLink();
    if (queued) cancelAnimationFrame(queued);
    // Commands like ATZ, ATH1 or ATSH change how the adapter answers; the
    // live dashboard expects the program's own setup, so put it back.
    if (sentOn === linkKey() && state.connection === "connected" && state.connectionId === mountConnectionId) {
      api.restoreAdapter().catch(() => {
        if (state.connectionId === mountConnectionId) toast(t("terminal.restoreFailed"), "error");
      });
    }
  };
}
