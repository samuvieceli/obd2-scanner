// "Antes de usar" window: safety notice shown at start until confirmed
// (see safety.ts), and again on request from Settings → About.
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getLang, LANGS, onLangChange, t, type Lang } from "../i18n";
import { changeLanguage } from "../units";
import { button, h } from "../ui";
import { acceptSafety, SAFETY_ITEMS, safetyPending } from "../safety";
import { hasActiveTest, isDemo, notSaving, on, state } from "../store";

let open: HTMLDialogElement | null = null;
let openReview = false;
let opener: HTMLElement | null = null;
let offs: (() => void)[] = [];

function close(restoreFocus = true) {
  offs.forEach((f) => f());
  offs = [];
  open?.close();
  open?.remove();
  open = null;
  if (restoreFocus) {
    const target = opener;
    opener = null;
    if (target?.isConnected && typeof target.focus === "function") target.focus({ preventScroll: true });
  }
}

// The language can be picked right in the notice (first start), so it
// redraws itself in the new language.
onLangChange(() => {
  if (open) openSafetyNotice(openReview);
});

/**
 * `review` = opened from Settings: just a "Close" button. Otherwise the user
 * must confirm ("Li e concordo") or leave the program; Escape and clicks
 * outside do nothing, so it is not dismissed by accident.
 */
export function openSafetyNotice(review = false) {
  if (!open) {
    const active = typeof document !== "undefined" ? (document.activeElement as HTMLElement | null) : null;
    opener = active && typeof active.focus === "function" ? active : null;
  }
  close(false);
  openReview = review;
  const langDisabled = () => isDemo() || notSaving() || hasActiveTest() || state.recording.recording;
  const lang = h(
    "select",
    {
      class: "lang-select",
      "aria-label": t("settings.language"),
      disabled: langDisabled(),
      onchange: (e: Event) => {
        if (langDisabled()) {
          (e.target as HTMLSelectElement).value = getLang();
          return;
        }
        changeLanguage((e.target as HTMLSelectElement).value as Lang);
      },
    },
    LANGS.map((l) => h("option", { value: l.id, selected: l.id === getLang() }, l.label)),
  );
  const syncLang = () => {
    lang.disabled = langDisabled();
  };
  offs = [on("connection", syncLang), on("car-save", syncLang), on("recording", syncLang), on("test-state", syncLang)];
  const ok = button(review ? t("common.close") : t("safety.accept"), () => {
    if (!review) acceptSafety();
    close();
  }, "primary");
  const box = h(
    "dialog",
    {
      class: "card sheet safety-sheet",
      "aria-labelledby": "safety-title",
      oncancel: (e: Event) => {
        e.preventDefault();
        if (review) close();
      },
      onclick: (e: MouseEvent) => {
        if (!review || e.target !== box) return;
        const { left, right, top, bottom } = box.getBoundingClientRect();
        if (e.clientX < left || e.clientX >= right || e.clientY < top || e.clientY >= bottom) close();
      },
    },
    h("div", { class: "row safety-head" }, h("h2", { id: "safety-title", class: "grow", tabindex: "-1" }, t("safety.title")), lang),
    h("p", { class: "muted" }, t("safety.intro")),
    h(
      "ol",
      { class: "safety-list" },
      SAFETY_ITEMS.map((id) => h("li", null, h("strong", null, t(`safety.items.${id}.title`)), " ", t(`safety.items.${id}.text`))),
    ),
    h(
      "div",
      { class: "row wrap safety-actions" },
      ok,
      review ? null : button(t("safety.decline"), () => void getCurrentWindow().close().catch(() => undefined), "ghost"),
    ),
    review ? null : h("p", { class: "muted small" }, t("safety.reviewHint")),
  );
  document.body.append(box);
  open = box;
  box.showModal();
  // Focus the title, not the button: focusing the button would scroll the
  // text down to the end. The buttons stay visible (sticky, see styles.css).
  const title = box.querySelector<HTMLElement>("#safety-title");
  title?.focus({ preventScroll: true });
  box.scrollTop = 0;
}

/** At start: show the notice if it was never confirmed or its text changed. */
export function initSafety() {
  if (safetyPending()) openSafetyNotice();
}
