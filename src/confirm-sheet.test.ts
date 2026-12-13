// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { confirmSheet } from "./ui";

afterEach(() => {
  document.body.innerHTML = "";
});

const dialog = () => document.querySelector("dialog");
const buttons = () => [...dialog()!.querySelectorAll("button")];

describe("confirmSheet on a real page", () => {
  it("shows the title and paragraphs, answers with the clicked button and leaves nothing behind", async () => {
    const answer = confirmSheet("Primeira linha.\n\nSegunda linha.", { title: "Apagar?", okLabel: "Apagar", cancelLabel: "Manter" });
    expect(dialog()?.querySelector("h2")?.textContent).toBe("Apagar?");
    expect(dialog()?.getAttribute("aria-labelledby")).toBe(dialog()?.querySelector("h2")?.id);
    expect([...dialog()!.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["Primeira linha.", "Segunda linha."]);
    expect(buttons().map((b) => b.textContent)).toEqual(["Apagar", "Manter"]);
    buttons()[0].click();
    await expect(answer).resolves.toBe(true);
    expect(dialog()).toBeNull();
  });

  it("puts the focus on Cancel for a warning, and Escape (cancel) answers no", async () => {
    const answer = confirmSheet("Tem certeza?", { kind: "warning", okLabel: "Sim", cancelLabel: "Não" });
    expect(document.activeElement?.textContent).toBe("Não");
    dialog()!.dispatchEvent(new Event("cancel", { cancelable: true }));
    await expect(answer).resolves.toBe(false);
    expect(document.body.children.length).toBe(0);
  });

  it("sets aria-label when title is omitted and returns focus to opener on close", async () => {
    const trigger = document.createElement("button");
    trigger.textContent = "Abrir";
    document.body.append(trigger);
    trigger.focus();
    expect(document.activeElement).toBe(trigger);

    const answer = confirmSheet("Confirmar ação?");
    expect(dialog()?.getAttribute("aria-labelledby")).toBeNull();
    expect(dialog()?.getAttribute("aria-label")).toBeTruthy();

    buttons()[1].click();
    await expect(answer).resolves.toBe(false);
    expect(document.activeElement).toBe(trigger);
  });
});
