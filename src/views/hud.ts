// Head-up display: a few huge values on a black screen, for reading while
// driving. "Mirror" flips the image so it reads correctly when the phone or
// tablet lies on the dashboard and reflects on the windshield.
import { activeAlerts } from "../alerts";
import { pidText, t } from "../i18n";
import { displayKeys, hasLiveSource, isDemo, on, shownValue, state } from "../store";
import { warmBadge, busy, button, clear, fmtValue, h, notConnected, preserveFocus, toast, unitOf } from "../ui";
import { autoStartReading, markButton, readingLabel, startPolling } from "./dashboard";
import { enterMini } from "./mini";
import { readText, writeText } from "../storage";

const MAX = 4;
const PREFERRED = ["speed", "rpm", "coolant_temp", "battery_voltage"];

function load(key: string): string | null {
  return readText(key);
}
function save(key: string, value: string) {
  if (isDemo()) return;
  writeText(key, value); // storage unavailable: the setting just isn't remembered
}

function available(): string[] {
  return displayKeys();
}

export function initialKeys(): string[] {
  const avail = available();
  let saved: string[] = [];
  try {
    const v: unknown = JSON.parse(load("hudKeys") ?? "[]");
    // A damaged setting must not leave the HUD blank.
    saved = Array.isArray(v) ? v.filter((k): k is string => typeof k === "string") : [];
  } catch {
    saved = [];
  }
  const keep = saved.filter((k) => avail.includes(k));
  if (keep.length) return keep.slice(0, MAX);
  const pref = PREFERRED.filter((k) => avail.includes(k));
  return (pref.length ? pref : avail).slice(0, MAX);
}

export function mount(root: HTMLElement) {
  const page = h("div", { class: "page" });
  root.append(page);
  if (!hasLiveSource()) {
    page.append(h("h1", null, t("hud.title")), notConnected());
    return;
  }

  let keys = initialKeys();
  let mirror = load("hudMirror") === "1";
  const screen = h("div", { class: "hud-screen", tabindex: "0", "aria-live": "off" });
  const chips = h("div", { class: "chips" });
  const cells = new Map<string, HTMLElement>();
  const boxes = new Map<string, HTMLElement>();
  const warmEl = h("span", { class: "warm-badge hud-warm", hidden: true });

  const pollBtn: HTMLButtonElement = button("", async () => {
    await busy(pollBtn, () => startPolling(!state.polling));
    renderToolbar();
  }, "primary");
  const mirrorBtn = button("", () => {
    mirror = !mirror;
    save("hudMirror", mirror ? "1" : "0");
    renderToolbar();
    applyMirror();
  }, "secondary");
  const miniBtn = button(t("mini.open"), () => void enterMini(), "secondary", { title: t("mini.help") });
  const fullBtn = button(t("hud.fullscreen"), async () => {
    try {
      await screen.requestFullscreen();
    } catch {
      toast(t("hud.fullscreenFailed"), "info");
    }
    screen.focus();
  }, "secondary");

  const renderToolbar = () => {
    pollBtn.textContent = readingLabel();
    pollBtn.className = `btn ${state.polling ? "btn-secondary" : "btn-primary"}`;
    mirrorBtn.textContent = mirror ? t("hud.mirrorOn") : t("hud.mirrorOff");
    mirrorBtn.setAttribute("aria-pressed", String(mirror));
  };

  const applyMirror = () => screen.classList.toggle("mirror", mirror);

  const renderChips = () => preserveFocus(chips, () => {
    clear(chips);
    const avail = available();
    if (!avail.length) {
      chips.append(h("p", { class: "muted small" }, t("hud.noKeys")));
      return;
    }
    for (const k of avail) {
      const on_ = keys.includes(k);
      chips.append(
        h(
          "button",
          {
            type: "button",
            class: `chip ${on_ ? "on" : ""}`,
            "data-focus-id": `hud-chip:${k}`,
            "aria-pressed": String(on_),
            title: pidText(k).name,
            onclick: () => {
              if (on_) keys = keys.filter((x) => x !== k);
              else if (keys.length >= MAX) {
                toast(t("hud.max", { n: MAX }), "info");
                return;
              } else keys = [...keys, k];
              save("hudKeys", JSON.stringify(keys));
              renderChips();
              renderScreen();
            },
          },
          pidText(k).short,
        ),
      );
    }
  });

  const renderScreen = () => {
    clear(screen);
    cells.clear();
    boxes.clear();
    screen.dataset.count = String(keys.length);
    if (!keys.length) {
      screen.append(h("p", { class: "hud-empty" }, t("hud.pick")));
      return;
    }
    for (const k of keys) {
      const value = h("span", { class: "hud-value" });
      const box = h("div", { class: "hud-cell" }, value, h("span", { class: "hud-label" }, `${pidText(k).short} · ${unitOf(k)}`));
      screen.append(box);
      cells.set(k, value);
      boxes.set(k, box);
    }
    update();
  };

  const update = () => {
    for (const [k, el] of cells) el.textContent = fmtValue(k, shownValue(k));
    // The alert message (toast) is outside the full-screen area: show it on the value itself.
    for (const [k, box] of boxes) box.classList.toggle("alarm", activeAlerts.has(k));
    warmBadge(warmEl, state);
  };

  renderToolbar();
  page.append(
    h(
      "div",
      { class: "page-head" },
      h("h1", null, t("hud.title"), " ", warmEl),
      h("div", { class: "toolbar" }, state.playback ? null : markButton(), miniBtn, mirrorBtn, fullBtn, state.playback ? null : pollBtn),
    ),
    h("p", { class: "muted small" }, t("hud.help")),
    chips,
    screen,
  );
  renderChips();
  renderScreen();
  applyMirror();

  let raf = 0;
  const offs = [
    on("frame", () => {
      if (!raf) raf = requestAnimationFrame(() => ((raf = 0), update()));
    }),
    on("live-keys", () => {
      keys = keys.filter((k) => available().includes(k));
      renderChips();
      renderScreen();
    }),
    on("connection", () => {
      renderToolbar();
      update();
    }),
    on("units", renderScreen),
    on("alerts", update),
  ];
  void autoStartReading();
  return () => {
    offs.forEach((f) => f());
    cancelAnimationFrame(raf);
    if (document.fullscreenElement) document.exitFullscreen().catch(() => undefined);
  };
}
