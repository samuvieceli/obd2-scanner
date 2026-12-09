// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from "vitest";
import { NOTICE_GAP_MS, noticeUnhandled, resetUnhandledNotice } from "./unhandled";

function shown(): string[] {
  return [...document.querySelectorAll(".toast")].map((el) => el.textContent ?? "");
}

describe("aviso de ação que falhou sem tratamento (I-2)", () => {
  beforeEach(() => {
    document.querySelectorAll(".toast").forEach((el) => el.remove());
    resetUnhandledNotice();
  });

  it("mostra uma mensagem curta de erro com o motivo", () => {
    expect(noticeUnhandled(new Error("adapter gone"), 1000)).toBe(true);
    const [text] = shown();
    expect(text).toContain("adapter gone");
    expect(document.querySelector(".toast-error")?.getAttribute("role")).toBe("alert");
  });

  it("mostra no máximo um aviso a cada poucos segundos", () => {
    expect(noticeUnhandled(new Error("a"), 1000)).toBe(true);
    expect(noticeUnhandled(new Error("b"), 1000 + NOTICE_GAP_MS - 1)).toBe(false);
    expect(noticeUnhandled(new Error("c"), 1000 + NOTICE_GAP_MS)).toBe(true);
    expect(shown()).toHaveLength(2);
  });

  it("não avisa ruído do navegador nem motivo vazio", () => {
    expect(noticeUnhandled("ResizeObserver loop completed with undelivered notifications", 1000)).toBe(false);
    expect(noticeUnhandled("Script error.", 1000)).toBe(false);
    expect(noticeUnhandled("  ", 1000)).toBe(false);
    expect(shown()).toEqual([]);
  });

  it("usa o texto traduzido dos erros do programa", () => {
    expect(noticeUnhandled({ code: "history_not_found", message: "x" }, 1000)).toBe(true);
    expect(shown()[0]).toMatch(/history/i);
  });
});
