// First-start window: "turn the black box on?", with the good and the bad
// sides in plain words. Shown once, after the safety notice. Escape and
// clicks outside do nothing, so the person answers on purpose.
import { setBlackboxEnabled } from "../blackbox";
import { blackboxQuestionPending, markBlackboxAnswered } from "../blackbox-intro";
import { onLangChange, t } from "../i18n";
import { button, h } from "../ui";

let open: HTMLDialogElement | null = null;

function close() {
  open?.close();
  open?.remove();
  open = null;
}

// The language can still change while the window is open (safety notice).
onLangChange(() => {
  if (open) openBlackboxQuestion();
});

const PROS = ["pro1", "pro2", "pro3"] as const;
const CONS = ["con1", "con2", "con3"] as const;

export function openBlackboxQuestion() {
  close();
  const answer = (on: boolean) => () => {
    markBlackboxAnswered();
    void setBlackboxEnabled(on);
    close();
  };
  const list = (ids: readonly string[]) => h("ul", { class: "safety-list" }, ids.map((id) => h("li", null, t(`blackbox.firstRun.${id}`))));
  const enable = button(t("blackbox.firstRun.enable"), answer(true), "primary");
  const box = h(
    "dialog",
    {
      class: "card sheet safety-sheet",
      "aria-labelledby": "blackbox-intro-title",
      oncancel: (e: Event) => e.preventDefault(),
    },
    h("h2", { id: "blackbox-intro-title" }, t("blackbox.firstRun.title")),
    h("p", { class: "muted" }, t("blackbox.firstRun.text")),
    h("h3", null, t("blackbox.firstRun.prosTitle")),
    list(PROS),
    h("h3", null, t("blackbox.firstRun.consTitle")),
    list(CONS),
    h("div", { class: "row wrap" }, enable, button(t("blackbox.firstRun.keepOff"), answer(false), "secondary")),
    h("p", { class: "muted small" }, t("blackbox.firstRun.later")),
  );
  document.body.append(box);
  open = box;
  box.showModal();
  enable.focus();
}

/** Asks once, if the person never answered. */
export function askBlackboxIfNeeded() {
  if (blackboxQuestionPending()) openBlackboxQuestion();
}
