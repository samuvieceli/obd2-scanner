// "Qual carro é este?": asked when the connected car has no profile yet (a
// new VIN) or gives no VIN at all. Until the answer, nothing of the
// connection is saved (store.ts, `notSaving`); the person may also choose to
// save nothing, which is how an unknown car is used without a profile.
import { t } from "../i18n";
import { prefs, profilesWithoutVin, STANDARD_PROFILE } from "../prefs";
import { activeOpener, button, h, restoreFocus } from "../ui";

/** A VIN can only be adopted by a profile that has no VIN yet. */
export type CarChoice = "new" | "off" | { newName: string } | { profileId: string };

export function chooseCar(
  vin: string | null,
  suggestedId: string | undefined,
  signal: AbortSignal,
  suggestedName?: string,
): Promise<CarChoice> {
  return new Promise((resolve) => {
    const opener = activeOpener();
    let answered = false;
    const answer = (choice: CarChoice) => () => {
      if (answered) return;
      answered = true;
      signal.removeEventListener("abort", cancel);
      box.close();
      box.remove();
      restoreFocus(opener);
      resolve(choice);
    };
    const cancel = answer("off");
    const eligible = vin ? profilesWithoutVin() : prefs().profiles.filter((p) => p.id !== STANDARD_PROFILE);
    const suggested = eligible.find((p) => p.id === suggestedId);
    const waiting = suggested ? [suggested, ...eligible.filter((p) => p !== suggested)] : eligible;
    const nameInput = h("input", {
      type: "text",
      maxlength: 40,
      value: suggestedName ?? "",
      placeholder: t("carSave.namePlaceholder"),
      onkeydown: (event: KeyboardEvent) => {
        if (event.key === "Enter") {
          event.preventDefault();
          createNew();
        }
      },
    }) as HTMLInputElement;
    const createNew = () => {
      const clean = nameInput.value.trim().slice(0, 40);
      answer(clean ? { newName: clean } : "new")();
    };
    const adopt = waiting.map((p) =>
      button(t(vin ? "carSave.adopt" : "carSave.adoptNoVin", { name: p.name }), answer({ profileId: p.id }), vin ? "secondary" : "primary"),
    );
    const create = button(t(vin ? "carSave.create" : "carSave.createNoVin"), createNew, vin || !waiting.length ? "primary" : "secondary");
    const box = h(
      "dialog",
      {
        class: "card sheet",
        "aria-labelledby": "car-choice-title",
        // Escape (or closing the window) means: do not save this car.
        oncancel: (event: Event) => {
          event.preventDefault();
          answer("off")();
        },
      },
      h("h2", { id: "car-choice-title" }, t("carSave.title")),
      h("p", null, vin ? t("carSave.newVin", { vin }) : t("carSave.noVin")),
      suggested ? h("p", null, t("carSave.suggested", { name: suggested.name })) : null,
      h("p", { class: "muted small" }, t("carSave.waiting")),
      h("label", { class: "field" }, h("span", null, t("carSave.nameLabel")), nameInput),
      h("div", { class: "actions stack" }, ...(vin ? [create, ...adopt] : [...adopt, create])),
      h("p", { class: "muted small" }, t("carSave.offHelp")),
      button(t("carSave.off"), answer("off"), "ghost"),
    );
    document.body.append(box);
    box.showModal();
    signal.addEventListener("abort", cancel, { once: true });
  });
}
