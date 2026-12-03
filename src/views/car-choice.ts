// "Qual carro é este?": asked when the connected car has no profile yet (a
// new VIN) or gives no VIN at all. Until the answer, nothing of the
// connection is saved (store.ts, `notSaving`); the person may also choose to
// save nothing, which is how an unknown car is used without a profile.
import { t } from "../i18n";
import { profilesWithoutVin } from "../prefs";
import { button, h } from "../ui";

/** "new": create a profile; "off": save nothing; otherwise the id of a profile without VIN. */
export type CarChoice = "new" | "off" | { profileId: string };

export function chooseCar(vin: string | null): Promise<CarChoice> {
  return new Promise((resolve) => {
    let answered = false;
    const answer = (choice: CarChoice) => () => {
      if (answered) return;
      answered = true;
      box.close();
      box.remove();
      resolve(choice);
    };
    const waiting = profilesWithoutVin();
    const adopt = waiting.map((p) =>
      button(t(vin ? "carSave.adopt" : "carSave.adoptNoVin", { name: p.name }), answer({ profileId: p.id }), vin ? "secondary" : "primary"),
    );
    const create = button(t(vin ? "carSave.create" : "carSave.createNoVin"), answer("new"), vin || !waiting.length ? "primary" : "secondary");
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
      h("p", { class: "muted small" }, t("carSave.waiting")),
      h("div", { class: "actions stack" }, ...(vin ? [create, ...adopt] : [...adopt, create])),
      h("p", { class: "muted small" }, t("carSave.offHelp")),
      button(t("carSave.off"), answer("off"), "ghost"),
    );
    document.body.append(box);
    box.showModal();
  });
}
