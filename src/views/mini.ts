// Mini window: the program shrinks to a small box that stays above other
// windows (maps, music, a video call), showing the HUD's 3–4 values. "Back"
// returns the window to its previous size and place.
//
// The window size and position are saved before shrinking. In a browser
// (development) the window calls fail and only the compact layout is shown.
import { getCurrentWindow, LogicalSize, PhysicalPosition, PhysicalSize } from "@tauri-apps/api/window";
import config from "../../src-tauri/tauri.conf.json";
import { activeAlerts } from "../alerts";
import { pidText, t } from "../i18n";
import { hasLiveSource, on, shownValue, state } from "../store";
import { clear, fmtValue, h, restoreFocus, unitOf, warmBadge } from "../ui";
import { startPolling } from "./dashboard";
import { initialKeys } from "./hud";

const MINI_W = 360;
const ROW_H = 64;
const { minWidth, minHeight } = config.app.windows[0];
const NORMAL_MIN = new LogicalSize(minWidth, minHeight);

let root: HTMLElement | null = null;
let opener: HTMLElement | null = null;
let offs: (() => void)[] = [];
let saved: { size: PhysicalSize; pos: PhysicalPosition; maximized: boolean } | null = null;
let windowTransition = Promise.resolve();

const win = () => {
  try {
    return getCurrentWindow();
  } catch {
    return null;
  }
};

async function shrink(rows: number) {
  const w = win();
  if (!w) return;
  try {
    const maximized = await w.isMaximized();
    if (maximized) await w.unmaximize();
    saved = { size: await w.innerSize(), pos: await w.outerPosition(), maximized };
    await w.setMinSize(null);
    await w.setSize(new LogicalSize(MINI_W, 56 + rows * ROW_H));
    await w.setAlwaysOnTop(true);
  } catch {
    /* not running inside the app window */
  }
}

async function restore() {
  const w = win();
  if (!w) return;
  try {
    await w.setAlwaysOnTop(false);
    await w.setMinSize(NORMAL_MIN);
    if (saved) {
      await w.setPosition(saved.pos);
      await w.setSize(saved.size);
      if (saved.maximized) await w.maximize();
    }
  } catch {
    /* not running inside the app window */
  }
  saved = null;
}

export async function exitMini() {
  if (!root) return;
  offs.forEach((f) => f());
  offs = [];
  root.remove();
  root = null;
  document.body.classList.remove("mini-mode");
  const target = opener;
  opener = null;
  restoreFocus(target);
  // Escape can arrive while the native window is still shrinking.
  windowTransition = windowTransition.then(restore);
  await windowTransition;
}

export async function enterMini() {
  if (root) return;
  opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  let keys = initialKeys();
  const cells = new Map<string, HTMLElement>();
  const rows = new Map<string, HTMLElement>();
  const warm = h("span", { class: "warm-badge", hidden: true });
  const list = h("div", { class: "mini-values" });
  const render = () => {
    clear(list);
    cells.clear();
    rows.clear();
    if (!keys.length) list.append(h("p", { class: "muted small" }, t("hud.pick")));
    for (const k of keys) {
      const v = h("span", { class: "mini-value" });
      cells.set(k, v);
      const row = h("div", { class: "mini-row" }, h("span", { class: "mini-label" }, pidText(k).short), v, h("span", { class: "mini-unit" }, unitOf(k)));
      rows.set(k, row);
      list.append(row);
    }
    update();
  };
  const update = () => {
    for (const [k, el] of cells) el.textContent = fmtValue(k, shownValue(k));
    // The alert message (toast) is hidden in this small window: show it on the value.
    for (const [k, row] of rows) row.classList.toggle("alarm", activeAlerts.has(k));
    warmBadge(warm, state);
  };
  root = h(
    "div",
    { class: "mini", role: "region", "aria-label": t("mini.title"), tabindex: "-1" },
    // The top strip moves the window (it has no title bar of its own here).
    h(
      "div",
      { class: "mini-bar", "data-tauri-drag-region": "" },
      h("span", { class: "mini-dot", "data-tauri-drag-region": "", title: t("mini.drag") }, "⠿"),
      warm,
      h("button", { type: "button", class: "btn btn-ghost mini-back", title: t("mini.backHelp"), onclick: () => void exitMini() }, t("mini.back")),
    ),
    list,
  );
  document.body.classList.add("mini-mode");
  document.body.append(root);
  root.focus({ preventScroll: true });
  render();
  let raf = 0;
  const checkLive = () => {
    if (!hasLiveSource()) void exitMini();
    else update();
  };
  offs = [
    on("frame", () => {
      if (!raf) raf = requestAnimationFrame(() => ((raf = 0), update()));
    }),
    on("connection", checkLive),
    on("playback", checkLive),
    on("alerts", () => update()),
    on("units", render),
    on("live-keys", () => {
      keys = initialKeys();
      render();
    }),
    () => cancelAnimationFrame(raf),
  ];
  windowTransition = windowTransition.then(() => shrink(Math.max(1, keys.length)));
  // The box is only useful with values coming in.
  if (!state.polling && !state.playback && state.connection === "connected") void startPolling(true).catch(() => undefined);
  await windowTransition;
}

export function initMini() {
  document.addEventListener("keydown", (e) => {
    if (root && e.key === "Escape" && !document.querySelector("dialog[open]")) void exitMini();
  });
}
