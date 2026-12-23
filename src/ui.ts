// Small DOM helpers shared by the screens.
import { HOT_FROM_C, warmState } from "./warmup";
import { fmtNum, pidText, t } from "./i18n";
import type { CmdError } from "./api";
import { profile } from "./prefs";
import { meta, on, state } from "./store";
import { stateLabel } from "./maker";
import { score, type Entry } from "./search";
import { CALC_UNITS } from "./calc";
import { debugNotice } from "./debuglog";
import { displayUnit, extraDecimals, toDisplay } from "./units";

type Child = Node | string | number | null | undefined | false;
type Attrs = Record<string, unknown>;

/** `h("button", { class: "btn", onclick: f }, "Text")` */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs?: Attrs | null,
  ...children: (Child | Child[])[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k.startsWith("on") && typeof v === "function") {
        el.addEventListener(k.slice(2), v as EventListener);
      } else if (k === "class") {
        el.className = String(v);
      } else if (k in el && typeof v !== "string") {
        (el as unknown as Record<string, unknown>)[k] = v;
      } else {
        el.setAttribute(k, v === true ? "" : String(v));
      }
    }
  }
  for (const c of children.flat()) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

export function clear(el: HTMLElement) {
  while (el.firstChild) el.removeChild(el.firstChild);
}

/**
 * Keeps keyboard focus (by `[data-focus-id]`) and scroll offsets across an
 * in-place DOM rebuild inside `container`.
 */
export function preserveFocus(container: HTMLElement, rebuild: () => void, fallbackId?: string) {
  if (typeof document === "undefined" || typeof container.closest !== "function") {
    rebuild();
    return;
  }
  const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const hadFocus = Boolean(active && container.contains(active));
  const focusId = hadFocus ? (active?.closest<HTMLElement>("[data-focus-id]")?.dataset.focusId ?? null) : null;
  const scrollTop = container.scrollTop;
  const scrollLeft = container.scrollLeft;
  const scroller = container.closest<HTMLElement>("#content");
  const pageScroll = scroller ? scroller.scrollTop : 0;
  rebuild();
  container.scrollTop = scrollTop;
  container.scrollLeft = scrollLeft;
  if (scroller) scroller.scrollTop = pageScroll;
  if (!hadFocus) return;
  const find = (id: string) => container.querySelector<HTMLElement>(`[data-focus-id="${CSS.escape(id)}"]`);
  const target = (focusId ? find(focusId) : null) ?? (fallbackId ? find(fallbackId) : null);
  target?.focus({ preventScroll: true });
}

export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "code" in e) {
    const err = e as CmdError;
    const txt = t(`errors.${err.code}`, { message: err.message });
    return txt.startsWith("errors.") ? err.message : txt;
  }
  if (typeof e === "string") return e;
  return String(e);
}

/**
 * The same message split in two: the plain text and, apart, the technical
 * detail (often in English) for who wants to look closer.
 */
export function errorParts(e: unknown): { text: string; detail: string } {
  const err = e as Partial<CmdError> | null;
  if (!err || typeof err !== "object" || !err.code) return { text: errorText(e), detail: "" };
  const mark = "\u0001";
  const full = t(`errors.${err.code}`, { message: mark });
  if (full.startsWith("errors.") || !full.includes(mark)) return { text: errorText(e), detail: "" };
  const text = full.replace(new RegExp(`\\s*\\(${mark}\\)`), "").replace(new RegExp(`:\\s*${mark}\\.?`), ".").replace(mark, "").trim();
  return { text, detail: err.message ?? "" };
}

let toastBox: HTMLElement | null = null;

/** Messages shown at the same time; older ones make room. */
const MAX_TOASTS = 4;

/**
 * Where floating things (messages, tooltips) go: inside the newest open modal
 * window when there is one, because a modal <dialog> covers everything else.
 */
export function floatingHost(excluding?: Element | null): HTMLElement {
  const dialogs = [...document.querySelectorAll<HTMLDialogElement>("dialog[open]")].filter((d) => d !== excluding);
  return dialogs.at(-1) ?? document.body;
}

function attachToastBox(host: HTMLElement) {
  if (!toastBox || toastBox.parentElement === host) return;
  host.append(toastBox);
  if (host !== document.body) {
    watchToastHost();
    if (host.tagName === "DIALOG") {
      host.addEventListener("close", () => reanchorToasts(host), { once: true });
    }
  }
}

/** Moves active toasts out of a closing dialog so notices stay visible. */
export function reanchorToasts(closing?: Element | null) {
  if (!toastBox || (closing && !closing.contains(toastBox) && toastBox.isConnected)) return;
  attachToastBox(floatingHost(closing));
}

let toastObserver: MutationObserver | null = null;
function watchToastHost() {
  if (toastObserver || typeof MutationObserver === "undefined" || typeof document === "undefined") return;
  toastObserver = new MutationObserver(() => {
    if (!toastBox || toastBox.childElementCount === 0) return;
    const parentDialog = toastBox.parentElement?.closest("dialog");
    if (!toastBox.isConnected || (parentDialog && !parentDialog.open)) reanchorToasts(parentDialog);
  });
  toastObserver.observe(document.body, { childList: true });
}

function toastHost(): HTMLElement {
  toastBox ??= h("div", { class: "toasts", role: "status", "aria-live": "polite" });
  attachToastBox(floatingHost());
  return toastBox;
}

const toastTimers = new WeakMap<HTMLElement, number[]>();

function clearToastTimers(el: Element | null) {
  if (!el) return;
  const ids = toastTimers.get(el as HTMLElement);
  if (ids) {
    ids.forEach((id) => clearTimeout(id));
    toastTimers.delete(el as HTMLElement);
  }
}

function scheduleToastRemoval(el: HTMLElement, hideMs: number, removeMs: number) {
  const hideId = window.setTimeout(() => el.classList.add("hide"), hideMs);
  const removeId = window.setTimeout(() => {
    clearToastTimers(el);
    el.remove();
  }, removeMs);
  toastTimers.set(el, [hideId, removeId]);
}

function removeToast(el: Element | null) {
  clearToastTimers(el);
  el?.remove();
}

export function toast(message: string, kind: "info" | "ok" | "error" = "info") {
  const toastBox = toastHost();
  // The same text already on screen is not stacked again (a value going in
  // and out of its alert range), and at most a few are kept.
  if ([...toastBox.children].some((c) => c.textContent === message && !c.classList.contains("hide"))) return;
  while (toastBox.childElementCount >= MAX_TOASTS) removeToast(toastBox.firstElementChild);
  // Errors interrupt the screen reader instead of waiting their turn.
  const el = h("div", { class: `toast toast-${kind}`, role: kind === "error" ? "alert" : null }, message);
  toastBox.append(el);
  debugNotice(kind);
  scheduleToastRemoval(el, kind === "error" ? 7000 : 4000, kind === "error" ? 7600 : 4600);
}

/** A message with one button (for example "Desfazer"); stays long enough to be reached. */
export function toastAction(message: string, label: string, onclick: () => void) {
  const toastBox = toastHost();
  while (toastBox.childElementCount >= MAX_TOASTS) removeToast(toastBox.firstElementChild);
  const el = h("div", { class: "toast toast-ok row wrap" }, h("span", { class: "grow" }, message));
  el.append(button(label, () => {
    removeToast(el);
    onclick();
  }, "secondary"));
  toastBox.append(el);
  scheduleToastRemoval(el, 9000, 9600);
}



export interface Modal {
  dialog: HTMLDialogElement;
  close: () => void;
}

export interface ModalOptions {
  /** Read by screen readers as the window's name. */
  label?: string;
  /** Extra classes: `overlay-top` (near the top) or `report-overlay` (full size). */
  className?: string;
  /** A click (or press) outside the content closes the window. */
  closeOnBackdrop?: "click" | "mousedown";
  onClose?: () => void;
}

/**
 * One way to open a window over the screen (I-4): the browser's own modal
 * <dialog>, so Esc, keeping focus inside and the darkened, unreachable
 * background behave the same everywhere. Closing removes it and gives focus
 * back to what had it before.
 */
export function activeOpener(): HTMLElement | null {
  if (typeof document === "undefined") return null;
  const active = document.activeElement as HTMLElement | null;
  return active && typeof active.focus === "function" ? active : null;
}

export function restoreFocus(opener: HTMLElement | null) {
  if (!opener || !opener.isConnected || typeof opener.focus !== "function") return;
  if (typeof document !== "undefined" && typeof document.querySelector === "function" && document.querySelector("dialog[open]")) return;
  opener.focus({ preventScroll: true });
}

export function openModal(content: (Node | string | null)[], opts: ModalOptions = {}): Modal {
  const opener = activeOpener();
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    reanchorToasts(dialog);
    if (dialog.open && typeof dialog.close === "function") dialog.close();
    dialog.remove();
    restoreFocus(opener);
    opts.onClose?.();
  };
  const dialog = h(
    "dialog",
    {
      class: ["modal", opts.className].filter(Boolean).join(" "),
      "aria-modal": "true",
      "aria-label": opts.label,
      oncancel: (event: Event) => {
        event.preventDefault();
        close();
      },
      // Where the browser has no modal dialog, Esc still closes.
      onkeydown: (event: KeyboardEvent) => {
        if (event.key === "Escape" && !event.defaultPrevented) close();
      },
    },
    ...content,
  ) as HTMLDialogElement;
  if (opts.closeOnBackdrop) dialog.addEventListener(opts.closeOnBackdrop, (event) => event.target === dialog && close());
  document.body.append(dialog);
  if (typeof dialog.showModal === "function") dialog.showModal();
  else dialog.setAttribute("open", "");
  return { dialog, close };
}

/** Gap kept between a tooltip and the window edges or its icon, in px. */
const TIP_MARGIN = 8;

/**
 * Shows the text of any `.tip` icon in one shared bubble attached to the page
 * body. The bubble opens below the icon (above when there is no room), is
 * centred on it and pushed back inside the window, so it is never cut by a
 * card, the sidebar or a scrolling area. Called once at start-up.
 */
export function installTooltips() {
  const bubble = h("div", { class: "tip-bubble", role: "tooltip", "aria-hidden": "true", hidden: true });
  document.body.append(bubble);
  let current: HTMLElement | null = null;

  const observer = new MutationObserver(() => {
    if (current && !current.isConnected) hide();
  });
  const hide = () => {
    current = null;
    bubble.hidden = true;
    observer.disconnect();
  };
  const show = (tip: HTMLElement) => {
    const wasHidden = current === null;
    current = tip;
    if (wasHidden) observer.observe(document.body, { childList: true, subtree: true });
    const host = tip.closest<HTMLElement>("dialog[open]") ?? document.body;
    if (bubble.parentElement !== host) host.append(bubble);
    bubble.textContent = tip.dataset.tip ?? "";
    bubble.hidden = false;
    const icon = tip.getBoundingClientRect();
    const { width, height } = bubble.getBoundingClientRect();
    const maxLeft = window.innerWidth - width - TIP_MARGIN;
    const left = Math.max(TIP_MARGIN, Math.min(icon.left + icon.width / 2 - width / 2, maxLeft));
    const below = icon.bottom + TIP_MARGIN;
    const fitsBelow = below + height <= window.innerHeight - TIP_MARGIN;
    const top = fitsBelow ? below : Math.max(TIP_MARGIN, icon.top - TIP_MARGIN - height);
    bubble.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
  };
  const tipOf = (e: Event) => (e.target as Element | null)?.closest?.<HTMLElement>(".tip") ?? null;

  document.addEventListener("mouseover", (e) => {
    const tip = tipOf(e);
    if (tip && tip !== current) show(tip);
  });
  document.addEventListener("mouseout", (e) => {
    const into = (e as MouseEvent).relatedTarget as Element | null;
    if (current && tipOf(e) === current && !current.contains(into)) {
      if (document.activeElement === current) return;
      hide();
    }
  });
  document.addEventListener("focusin", (e) => {
    const tip = tipOf(e);
    if (tip) show(tip);
  });
  document.addEventListener("focusout", (e) => {
    if (tipOf(e) === current) hide();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && current) hide();
  });
  // The icon moved (scrolling, resizing; also when focus scrolls it into
  // view): follow it. It disappeared (screen change): close.
  const follow = () => current && show(current);
  document.addEventListener("scroll", follow, true);
  window.addEventListener("resize", follow);
}

/** Small "i" bubble showing an explanation on hover/focus. */
export function infoTip(text: string): HTMLElement {
  return h("span", { class: "tip", tabindex: 0, "data-tip": text, "aria-label": text }, "i");
}

export function pidTip(key: string): HTMLElement {
  const p = pidText(key);
  const typical = p.typical && p.typical !== "—" ? `\n${t("glossary.typical")}: ${p.typical}` : "";
  const meta = pidDetails(key);
  return infoTip([p.name, meta, p.desc + typical, p.note].filter(Boolean).join("\n"));
}

export function pidCode(key: string): string {
  const maker = state.maker.get(key);
  if (maker) return `${maker.service.toString(16).toUpperCase()} ${maker.identifier}`;
  if (key === "battery_voltage") return "ATRV";
  const pid = meta(key)?.pid;
  return pid ? `PID 0x${pid.toString(16).toUpperCase().padStart(2, "0")}` : "";
}

export function pidDetails(key: string): string {
  const maker = state.maker.get(key);
  return [pidCode(key), maker && `CAN ${maker.header} · ${t("maker.bit", { position: maker.bit })}`, unitOf(key)].filter(Boolean).join(" · ");
}

export function pidEntry(key: string): Entry {
  const p = pidText(key);
  const code = pidCode(key);
  const maker = state.maker.get(key);
  const standard = code.startsWith("PID 0x");
  const hex = standard ? code.slice(-2) : "";
  const command = standard ? `01${hex}` : code.replace(" ", "");
  return {
    kind: "pid", id: key, title: p.name, alias: [p.short === p.name ? "" : p.short, code].filter(Boolean).join(" · "),
    detail: p.desc, keywords: [command, maker && `CAN ${maker.header}`, p.aliases, standard ? `01 ${hex}` : ""].filter(Boolean).join(" "),
  };
}

export function pidMatches(key: string, query: string): boolean {
  return !query.trim() || score(query, pidEntry(key)) > 0;
}

export function pidPickerText(key: string): HTMLElement {
  const details = pidDetails(key);
  return h("span", { class: "pid-picker-text" }, pidText(key).name, details ? h("small", { class: "muted" }, details) : null);
}

/** Metric unit of a parameter, as decoded from the car. */
export function baseUnitOf(key: string): string {
  return meta(key)?.unit ?? CALC_UNITS[key] ?? (key === "battery_voltage" ? "V" : "");
}

/** Unit shown on screen, after the user's unit choice. */
export function unitOf(key: string): string {
  return displayUnit(baseUnitOf(key));
}

/** Value converted to the unit shown on screen. */
export function displayValue(key: string, v: number): number {
  return toDisplay(baseUnitOf(key), v);
}

export function decimalsFor(key: string): number {
  const unit = baseUnitOf(key);
  // Manufacturer values without a unit: small ones (a ratio) need decimals.
  const mk = state.maker.get(key);
  if (mk && unit === "") return mk.max - mk.min <= 10 ? 2 : 0;
  let d = 1;
  if (key === "rpm" || key === "speed" || key === "run_time") d = 0;
  else if (unit === "V") d = key.startsWith("o2_") ? 3 : 2;
  else if (unit === "λ") d = 3;
  else if (key.startsWith("dpf_pressure_") || key.startsWith("exhaust_pressure_")) d = 2;
  else if (unit === "°C" || unit === "kPa" || unit === "km" || unit === "min" || unit === "") d = 0;
  return d + extraDecimals(unit);
}

/** Formats a value in the unit shown on screen (without the unit). */
export function fmtValue(key: string, v: number | undefined): string {
  if (v === undefined || !Number.isFinite(v)) return "—";
  const named = stateLabel(key, v);
  if (named !== null) return named;
  return fmtNum(displayValue(key, v), decimalsFor(key));
}

export function button(
  label: string,
  onclick: (ev: MouseEvent) => unknown,
  variant: "primary" | "secondary" | "danger" | "ghost" = "secondary",
  extra: Attrs = {},
): HTMLButtonElement {
  return h("button", { class: `btn btn-${variant}`, type: "button", onclick, ...extra }, label);
}

/** Runs an async action with the button disabled and a busy label. */
export async function busy<T>(btn: HTMLButtonElement, action: () => Promise<T>): Promise<T | undefined> {
  const label = btn.textContent;
  btn.disabled = true;
  btn.classList.add("busy");
  btn.textContent = t("common.loading");
  try {
    return await action();
  } catch (e) {
    toast(errorText(e), "error");
    return undefined;
  } finally {
    btn.disabled = false;
    btn.classList.remove("busy");
    // Something may have renamed the button meanwhile: keep that text.
    if (btn.textContent === t("common.loading")) btn.textContent = label;
  }
}

/**
 * Screens that run a live test: if the connection ends (not a short
 * reconnect), say the test stopped and draw the screen again, which then
 * shows "not connected" instead of a frozen progress bar.
 */
export function leaveOnDisconnect(message: string): () => void {
  return on("connection", () => {
    if (state.playback || state.connection === "connected") return;
    toast(message, "error");
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
}

export function notConnected(): HTMLElement {
  return h(
    "div",
    { class: "empty" },
    h("p", null, t("common.notConnected")),
    h("a", { class: "btn btn-primary", href: "#/connection" }, t("common.goToConnection")),
  );
}

export function section(title: string, ...children: (Child | Child[])[]): HTMLElement {
  return h("section", { class: "card" }, h("h2", null, title), ...children);
}

export function timestampForFile(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`;
}

export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

export interface ConfirmOptions {
  title?: string;
  kind?: "info" | "warning";
  okLabel?: string;
  cancelLabel?: string;
  /** What the answer is about (e.g. the list of what will be erased), after the message. */
  details?: HTMLElement;
}

/**
 * In-window confirmation dialog styled with the app theme (replacing native
 * OS MessageBox dialogs so Night mode, High contrast and tests work uniformly).
 */
export function confirmSheet(message: string, opts: ConfirmOptions = {}): Promise<boolean> {
  return new Promise((resolve) => {
    const opener = activeOpener();
    let settled = false;
    const finish = (ok: boolean) => {
      if (settled) return;
      settled = true;
      reanchorToasts(dialog);
      try {
        dialog.close();
      } catch {
        /* ignore if not open */
      }
      dialog.remove();
      restoreFocus(opener);
      resolve(ok);
    };
    const titleId = `confirm-title-${Math.random().toString(36).slice(2, 8)}`;
    const paragraphs = message
      .split(/\n{2,}/)
      .map((part) => part.trim())
      .filter(Boolean)
      .map((part) => {
        const lines = part.split("\n");
        if (lines.length === 1) return h("p", null, part);
        return h("p", null, lines.flatMap((line, i) => (i ? [document.createElement("br"), line] : [line])));
      });
    const cancelBtn = button(opts.cancelLabel ?? t("common.cancel"), () => finish(false), "secondary");
    const okBtn = button(opts.okLabel ?? t("common.yes"), () => finish(true), opts.kind === "warning" ? "danger" : "primary");
    const dialog = h(
      "dialog",
      {
        class: "card sheet",
        "aria-labelledby": opts.title ? titleId : undefined,
        "aria-label": opts.title ? undefined : t("common.confirm"),
        oncancel: (event: Event) => {
          event.preventDefault();
          finish(false);
        },
      },
      opts.title ? h("h2", { id: titleId }, opts.title) : null,
      ...paragraphs,
      opts.details ?? null,
      h("div", { class: "actions" }, okBtn, cancelBtn),
    ) as HTMLDialogElement;
    document.body.append(dialog);
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    (opts.kind === "warning" ? cancelBtn : okBtn).focus();
  });
}

/** Badge "engine cold / warming up / ready / hot" from the newest temperatures. */
export function warmBadge(el: HTMLElement, state_: { latest: Record<string, number> }) {
  const coolantAlert = profile().alerts.find((a) => a.key === "coolant_temp" && a.enabled && a.above !== null);
  const hotFrom = coolantAlert?.above ?? HOT_FROM_C;
  const st = warmState(state_.latest.coolant_temp, state_.latest.oil_temp, hotFrom);
  el.hidden = !st;
  if (!st) return;
  el.classList.remove("warm-cold", "warm-warming", "warm-ready", "warm-hot");
  el.classList.add(`warm-${st}`);
  el.textContent = t(`warmup.${st}`);
  el.title = t(`warmup.${st}Help`);
}
