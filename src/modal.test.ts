// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { floatingHost, h, openModal, toast } from "./ui";

describe("janela sobre a tela com um jeito só (I-4)", () => {
  beforeEach(() => {
    document.body.innerHTML = "";
  });

  it("abre um <dialog> modal com nome e devolve o foco ao fechar", () => {
    const opener = h("button", null, "abrir");
    document.body.append(opener);
    opener.focus();
    const onClose = vi.fn();
    const { dialog, close } = openModal([h("p", null, "oi")], { label: "Resumo", onClose });
    expect(dialog.tagName).toBe("DIALOG");
    expect(dialog.getAttribute("aria-label")).toBe("Resumo");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(dialog.open).toBe(true);
    expect(floatingHost()).toBe(dialog);
    close();
    close();
    expect(dialog.isConnected).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(opener);
    expect(floatingHost()).toBe(document.body);
  });

  it("Esc fecha, e um clique fora do conteúdo fecha só quando pedido", () => {
    const first = openModal([h("p", null, "a")]);
    first.dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(first.dialog.isConnected).toBe(false);

    const kept = openModal([h("p", null, "b")]);
    kept.dialog.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(kept.dialog.isConnected).toBe(true);
    kept.close();

    const outside = openModal([h("p", null, "c")], { closeOnBackdrop: "click" });
    outside.dialog.querySelector("p")!.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(outside.dialog.isConnected).toBe(true);
    outside.dialog.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(outside.dialog.isConnected).toBe(false);
  });

  it("as mensagens aparecem dentro da janela aberta, e na página depois que ela fecha", () => {
    const { dialog, close } = openModal([h("p", null, "a")]);
    toast("dentro");
    expect(dialog.querySelector(".toasts")?.textContent).toContain("dentro");
    close();
    toast("fora");
    expect(document.body.querySelector(":scope > .toasts")?.textContent).toContain("fora");
  });
});
